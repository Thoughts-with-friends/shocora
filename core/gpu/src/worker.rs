//! The GPU as the CPU sees it, executing on the caller's thread or on one of its own.
//!
//! ```text
//!  GX2 (CPU thread) ──submit──► jobs ──► GPU thread: Engine (PM4, Latte) ──► render commands
//!        ▲                                         │
//!        └──── retired timestamp, waits ◄──────────┘
//! ```
//!
//! Like Cemu's `LatteThread`, the GPU thread works through command buffers while the CPU
//! goes on. Both see one guest memory, as Espresso and Latte do on the console, and the CPU
//! waits only where the console's waits for its GPU: `GX2DrawDone`, timestamps, or a GPU
//! that is frames behind.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                                        ▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ commands from GX2  │   │ worker.rs                │   │ commands executed  │
//! │                    │──►│ ──────────────────────── │──►│                    │
//! │                    │   │ GPU thread               │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Runs GPU commands on a thread of its own, so the CPU cores can carry on, like a real GPU
//! working in parallel. Terms such as HLE, JIT or shader are explained in
//! `docs/guide/wiiu_term.md`.
use std::{
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender, TrySendError},
    },
    time::Duration,
};

use wiiu_memory::Memory;

use crate::{
    GpuError, GpuState, GpuStats, RenderCommand, gpu::Engine, regs::RegisterFile,
    render::TextureUpload,
};

/// Frames the CPU may be ahead of the GPU thread before `GX2SwapScanBuffers` waits for it,
/// like the command ring of the console filling up.
const MAX_FRAMES_AHEAD: usize = 2;
/// A wait looks again this often whether the GPU thread is still there.
const WAIT_CHECK: Duration = Duration::from_millis(100);
/// Longest the GPU thread waits for the readbacks `GX2DrawDone` asked for. The renderer
/// answers within a few frames; a renderer that stopped must not hold the GPU forever.
const READBACK_WAIT: Duration = Duration::from_secs(1);

/// Where render commands go when the GPU thread hands them over itself: the render thread's
/// queue. `GX2DrawDone` needs the renderer to have the commands before it can read back.
pub type RenderSink = std::sync::mpsc::SyncSender<Vec<RenderCommand>>;

/// Work for the GPU thread, done in the order it was given.
enum Job {
    Submit { memory: Memory, words: Vec<u32> },
    CpuWrite { address: u32, size: u32 },
    Run(Box<dyn FnOnce(&mut Engine) + Send>),
}

/// What the GPU thread reports back.
#[derive(Default)]
struct Shared {
    /// Command buffers executed so far: the GPU's retired timestamp.
    retired: Mutex<u64>,
    retired_changed: Condvar,
    /// The same, for the thread scheduler, which looks without waiting.
    retired_now: Arc<AtomicU64>,
    /// Render commands produced and not yet taken by the front end. Held while a batch is
    /// handed to the renderer, so batches reach it in order whoever hands them over.
    commands: Mutex<Vec<RenderCommand>>,
    /// The renderer's queue, when the renderer has a thread of its own.
    sink: Mutex<Option<RenderSink>>,
    stats: Mutex<GpuStats>,
    /// The first error since it was last reported.
    error: Mutex<Option<GpuError>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The GPU thread and what the CPU keeps track of.
struct Worker {
    jobs: Option<Sender<Job>>,
    thread: Option<std::thread::JoinHandle<()>>,
    shared: Arc<Shared>,
    /// Command buffers handed over: the last submitted timestamp.
    submitted: u64,
    /// The submitted timestamp at each of the last swaps.
    frames: VecDeque<u64>,
    /// The engine's render target table (see [`crate::latte::TargetTable`]).
    targets: crate::latte::TargetTable,
}

impl Worker {
    fn spawn(mut engine: Engine) -> Self {
        let shared = Arc::new(Shared::default());
        let hook_shared = Arc::clone(&shared);
        engine.latte.stream = crate::latte::StreamHook(Some(Arc::new(move |commands| {
            let mut pending = lock(&hook_shared.commands);
            pending.append(commands);
            stream(&mut pending, &hook_shared);
            drop(pending);
        })));
        let submitted = engine.timestamp;
        let targets = engine.latte.targets.clone();
        *lock(&shared.retired) = submitted;
        shared.retired_now.store(submitted, Ordering::Release);
        let (jobs, receiver) = mpsc::channel();
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("shocora gpu".to_owned())
            .spawn(move || run(engine, &receiver, &thread_shared))
            .inspect_err(|error| log::error!("cannot start the GPU thread: {error}"))
            .ok();
        Self { jobs: Some(jobs), thread, shared, submitted, frames: VecDeque::new(), targets }
    }

    fn send(&self, job: Job) -> bool {
        self.jobs.as_ref().is_some_and(|jobs| jobs.send(job).is_ok())
    }

    fn alive(&self) -> bool {
        self.thread.as_ref().is_some_and(|thread| !thread.is_finished())
    }

    /// Waits until the command buffer `timestamp` has been executed.
    fn wait_retired(&self, timestamp: u64) {
        let target = timestamp.min(self.submitted);
        let mut retired = lock(&self.shared.retired);
        while *retired < target && self.alive() {
            retired = self
                .shared
                .retired_changed
                .wait_timeout(retired, WAIT_CHECK)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        drop(retired);
    }

    /// Waits until the GPU thread has done every job given so far.
    fn wait_idle(&self) {
        let (reply, answer) = mpsc::channel::<()>();
        if self.send(Job::Run(Box::new(move |_| {
            let _ = reply.send(());
        }))) {
            let _ = answer.recv();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Without anyone to give it jobs, the thread ends.
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The GPU thread.
fn run(mut engine: Engine, jobs: &Receiver<Job>, shared: &Shared) {
    let mut busy_nanos = 0;
    while let Ok(job) = jobs.recv() {
        let started = std::time::Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| match job {
            Job::Submit { mut memory, words } => {
                wiiu_peripherals::timebase::gpu_busy(true);
                let result = engine.submit_threaded(&mut memory, &words);
                if engine.awaited_readbacks() > 0 {
                    // The renderer must have everything up to the readbacks to answer them.
                    if deliver(&mut engine, shared) {
                        if !engine.wait_readbacks(&mut memory, READBACK_WAIT) {
                            log::warn!("GX2DrawDone: readbacks did not come back in time");
                        }
                    } else {
                        engine.forget_awaited_readbacks();
                    }
                }
                result
            }
            Job::CpuWrite { address, size } => {
                engine.note_cpu_write(address, size);
                Ok(())
            }
            Job::Run(work) => {
                // The front end must see what came before `work` before it sees its answer.
                publish(&mut engine, shared);
                work(&mut engine);
                Ok(())
            }
        }));
        // Also after a panic: a buffer that never ended must not count as stuck forever.
        wiiu_peripherals::timebase::gpu_busy(false);
        let error = match result {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error),
            Err(panic) => {
                let message = panic
                    .downcast_ref::<&str>()
                    .map(|text| (*text).to_owned())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_default();
                Some(GpuError::Panicked(message))
            }
        };
        if let Some(error) = error {
            lock(&shared.error).get_or_insert(error);
        }
        busy_nanos += started.elapsed().as_nanos() as u64;
        publish(&mut engine, shared);
        lock(&shared.stats).busy_nanos = busy_nanos;
    }
}

/// Hands the render commands so far straight to the renderer's queue; `false` without one.
fn deliver(engine: &mut Engine, shared: &Shared) -> bool {
    let commands = engine.take_render_commands();
    let mut pending = lock(&shared.commands);
    pending.extend(commands);
    let Some(sink) = lock(&shared.sink).clone() else { return false };
    let batch = std::mem::take(&mut *pending);
    // Sent while `pending` is held: the front end hands its batches over under the same lock.
    let sent = batch.is_empty() || sink.send(batch).is_ok();
    drop(pending);
    sent
}

/// Passes a long enough run of render commands on to the renderer while the frame is still
/// being drawn, as Cemu's GPU thread records each command as it comes: the renderer works
/// alongside, and `GX2DrawDone` waits only for the last few. A full queue keeps them for the
/// next try (or the front end's flip). Called with `pending` locked, so batches keep their
/// order.
fn stream(pending: &mut Vec<RenderCommand>, shared: &Shared) {
    /// Fewer than this go with the next run: every batch costs the renderer a hand-over.
    const STREAM_COMMANDS: usize = 512;
    if pending.len() < STREAM_COMMANDS {
        return;
    }
    let Some(sink) = lock(&shared.sink).clone() else { return };
    if let Err(TrySendError::Full(batch) | TrySendError::Disconnected(batch)) =
        sink.try_send(std::mem::take(pending))
    {
        *pending = batch;
    }
}

/// Hands render commands, counters and the retired timestamp to the CPU's side.
fn publish(engine: &mut Engine, shared: &Shared) {
    let commands = engine.take_render_commands();
    if !commands.is_empty() {
        let mut pending = lock(&shared.commands);
        pending.extend(commands);
        stream(&mut pending, shared);
        drop(pending);
    }
    {
        let mut stats = lock(&shared.stats);
        *stats = GpuStats { busy_nanos: stats.busy_nanos, ..engine.stats() };
    }
    *lock(&shared.retired) = engine.timestamp;
    shared.retired_now.store(engine.timestamp, Ordering::Release);
    shared.retired_changed.notify_all();
}

/// Tells the GPU thread what the CPU wrote, from any core and without `&mut Gpu`: in order
/// with the command buffers submitted meanwhile, as [`Gpu::note_cpu_write`] does.
#[derive(Clone)]
pub struct WriteNotifier(Sender<Job>);

impl WriteNotifier {
    #[inline]
    pub fn note(&self, address: u32, size: u32) {
        let _ = self.0.send(Job::CpuWrite { address, size });
    }
}

enum Mode {
    /// Command buffers run when they are submitted, on the caller's thread.
    Inline(Box<Engine>),
    Threaded(Worker),
}

/// Latte, as the CPU sees it: command buffers go in, render commands come out.
///
/// [`Gpu::new`] executes command buffers as they are submitted. [`Gpu::threaded`] hands them
/// to a thread of its own, like Cemu's GPU thread.
pub struct Gpu {
    mode: Mode,
}

impl std::fmt::Debug for Gpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let threaded = matches!(self.mode, Mode::Threaded(_));
        f.debug_struct("Gpu").field("threaded", &threaded).finish_non_exhaustive()
    }
}

impl Default for Gpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Gpu {
    /// A GPU executing command buffers as they are submitted.
    #[inline]
    pub fn new() -> Self {
        Self { mode: Mode::Inline(Box::default()) }
    }

    /// A GPU with a thread of its own.
    #[inline]
    pub fn threaded() -> Self {
        Self { mode: Mode::Threaded(Worker::spawn(Engine::default())) }
    }

    /// Where GX2 files the full descriptors of the render targets it binds.
    pub fn target_table(&self) -> crate::latte::TargetTable {
        match &self.mode {
            Mode::Inline(engine) => engine.latte.targets.clone(),
            Mode::Threaded(worker) => worker.targets.clone(),
        }
    }

    /// Whether command buffers run on a thread of their own.
    #[inline]
    pub const fn is_threaded(&self) -> bool {
        matches!(self.mode, Mode::Threaded(_))
    }

    /// Runs `work` on the engine after everything submitted so far; `None` if that failed.
    fn call<R: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut Engine) -> R + Send + 'static,
    ) -> Option<R> {
        match &mut self.mode {
            Mode::Inline(engine) => Some(work(engine)),
            Mode::Threaded(worker) => {
                let (reply, answer) = mpsc::channel();
                let job = Job::Run(Box::new(move |engine| {
                    let _ = reply.send(work(engine));
                }));
                if !worker.send(job) {
                    return None;
                }
                let result = answer.recv().ok();
                // What `work` produced is published once the job is over.
                worker.wait_idle();
                result
            }
        }
    }

    /// Asks the renderer for what the GPU drew, which guest memory does not hold. The answer
    /// comes once the commands queued so far have reached the renderer; without one, the
    /// receiver just reports its sender gone.
    pub fn request_surfaces(&mut self) -> Receiver<Vec<TextureUpload>> {
        self.call(Engine::request_surfaces).unwrap_or_else(|| mpsc::channel().1)
    }

    /// What a saved state keeps of the GPU, once it has executed everything submitted.
    pub fn save_state(&mut self, surfaces: Vec<TextureUpload>) -> Option<GpuState> {
        self.call(move |engine| engine.save_state(surfaces))
    }

    /// Goes on from `state`; the host renderer starts over like at a boot.
    pub fn restore_state(&mut self, state: GpuState, resolution_factor: u32) {
        let timestamp = state.timestamp;
        self.call(move |engine| engine.restore_state(state, resolution_factor));
        if let Mode::Threaded(worker) = &mut self.mode {
            worker.submitted = timestamp;
            worker.frames.clear();
            *lock(&worker.shared.retired) = timestamp;
            worker.shared.retired_now.store(timestamp, Ordering::Release);
        }
    }

    /// Executes a PM4 command buffer living in `memory`, now or on the GPU thread.
    ///
    /// # Errors
    /// Fails on malformed packets or accesses outside guest memory. On the GPU thread, the
    /// error of an earlier command buffer is reported by a later call.
    pub fn submit(&mut self, memory: &mut Memory, words: &[u32]) -> Result<(), GpuError> {
        match &mut self.mode {
            Mode::Inline(engine) => engine.submit(memory, words),
            Mode::Threaded(worker) => {
                let error = lock(&worker.shared.error).take();
                if let Some(error) = error {
                    return Err(error);
                }
                worker.submitted += 1;
                let job = Job::Submit { memory: memory.share(), words: words.to_vec() };
                if worker.send(job) { Ok(()) } else { Err(GpuError::Stopped) }
            }
        }
    }

    /// The last command buffer submitted.
    #[inline]
    pub fn submitted_timestamp(&self) -> u64 {
        match &self.mode {
            Mode::Inline(engine) => engine.timestamp,
            Mode::Threaded(worker) => worker.submitted,
        }
    }

    /// The last command buffer the GPU has executed.
    #[inline]
    pub fn retired_timestamp(&self) -> u64 {
        match &self.mode {
            Mode::Inline(engine) => engine.timestamp,
            Mode::Threaded(worker) => *lock(&worker.shared.retired),
        }
    }

    /// Waits until the command buffer `timestamp` has been executed.
    #[inline]
    pub fn wait_timestamp(&self, timestamp: u64) {
        if let Mode::Threaded(worker) = &self.mode {
            worker.wait_retired(timestamp);
        }
    }

    /// Waits until the GPU has done everything it was given (`GX2DrawDone`).
    #[inline]
    pub fn wait_idle(&self) {
        if let Mode::Threaded(worker) = &self.mode {
            worker.wait_idle();
        }
    }

    /// The retired timestamp as it changes, for whoever checks waits without `&Gpu`; `None`
    /// when command buffers are executed as they are submitted.
    pub fn retired_counter(&self) -> Option<Arc<AtomicU64>> {
        match &self.mode {
            Mode::Inline(_) => None,
            Mode::Threaded(worker) => Some(Arc::clone(&worker.shared.retired_now)),
        }
    }

    /// Before the title swaps its scan buffers: the command buffer to wait for when the CPU
    /// is [`MAX_FRAMES_AHEAD`] frames ahead of the GPU, like a full command ring.
    pub fn frame_wait(&mut self) -> Option<u64> {
        let Mode::Threaded(worker) = &mut self.mode else { return None };
        let retired = worker.shared.retired_now.load(Ordering::Acquire);
        while worker.frames.front().is_some_and(|frame| *frame <= retired) {
            worker.frames.pop_front();
        }
        (worker.frames.len() >= MAX_FRAMES_AHEAD).then(|| worker.frames.front().copied()).flatten()
    }

    /// The title swapped its scan buffers: the frame ends with what was submitted so far.
    pub fn end_frame(&mut self) {
        if let Mode::Threaded(worker) = &mut self.mode {
            worker.frames.push_back(worker.submitted);
        }
    }

    /// Draws the title's pictures this many times larger, as far as that stays within
    /// [`ResolutionScale::MAX_WIDTH`](crate::render::ResolutionScale::MAX_WIDTH).
    #[inline]
    pub fn set_resolution_factor(&mut self, factor: u32) {
        self.call(move |engine| engine.set_resolution_factor(factor));
    }

    /// Uses the `[TextureRedefine]` rules of the enabled graphic packs.
    #[inline]
    pub fn set_texture_rules(&mut self, rules: Vec<wiiu_graphic_pack::TextureRule>) {
        self.call(move |engine| engine.set_texture_rules(rules));
    }

    /// Makes the host renderer forget everything of the previous boot.
    #[inline]
    pub fn reset_renderer(&mut self) {
        self.call(Engine::reset_renderer);
    }

    /// Blanks both screens (boot / shutdown).
    #[inline]
    pub fn blank_screens(&mut self) {
        self.call(Engine::blank_screens);
    }

    /// Drains pending render commands for the host renderer.
    #[inline]
    pub fn take_render_commands(&mut self) -> Vec<RenderCommand> {
        self.with_render_commands(|commands| commands)
    }

    /// Drains pending render commands into `hand_over`, which gives them to the renderer:
    /// the GPU thread hands nothing to [the renderer's queue](Self::set_render_sink)
    /// meanwhile, so batches keep their order.
    pub fn with_render_commands<R>(
        &mut self,
        hand_over: impl FnOnce(Vec<RenderCommand>) -> R,
    ) -> R {
        match &mut self.mode {
            Mode::Inline(engine) => hand_over(engine.take_render_commands()),
            Mode::Threaded(worker) => {
                let mut pending = lock(&worker.shared.commands);
                hand_over(std::mem::take(&mut *pending))
            }
        }
    }

    /// The render thread's queue: the GPU thread hands commands to it itself when
    /// `GX2DrawDone` waits for readbacks (Cemu's GPU thread reads back on its own). Without
    /// one (the renderer runs on the CPU's side), the GPU does not wait for them.
    pub fn set_render_sink(&mut self, sink: Option<RenderSink>) {
        if let Mode::Threaded(worker) = &self.mode {
            *lock(&worker.shared.sink) = sink;
        }
    }

    /// Render commands waiting for the host, to keep the queue bounded.
    #[inline]
    pub fn pending_commands(&self) -> usize {
        match &self.mode {
            Mode::Inline(engine) => engine.pending_commands(),
            Mode::Threaded(worker) => lock(&worker.shared.commands).len(),
        }
    }

    /// The CPU wrote `[address, address + size)` (effective) for the GPU to read: the title
    /// flushed it from the data cache, or the system wrote it.
    #[inline]
    pub fn note_cpu_write(&mut self, address: u32, size: u32) {
        match &mut self.mode {
            Mode::Inline(engine) => engine.note_cpu_write(address, size),
            Mode::Threaded(worker) => {
                worker.send(Job::CpuWrite { address, size });
            }
        }
    }

    /// A way to note CPU writes from other threads, when the GPU has a thread of its own.
    pub fn write_notifier(&self) -> Option<WriteNotifier> {
        match &self.mode {
            Mode::Inline(_) => None,
            Mode::Threaded(worker) => worker.jobs.clone().map(WriteNotifier),
        }
    }

    /// The command processor's registers, once everything submitted has been executed.
    pub fn registers(&mut self) -> RegisterFile {
        self.call(|engine| engine.registers().clone()).unwrap_or_default()
    }

    pub fn stats(&self) -> GpuStats {
        match &self.mode {
            Mode::Inline(engine) => engine.stats(),
            Mode::Threaded(worker) => *lock(&worker.shared.stats),
        }
    }
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
