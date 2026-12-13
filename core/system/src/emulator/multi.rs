//! The frame loop with the three cores side by side, like Cemu's multi-core mode.
//!
//! ```text
//!  run_frame ──► core 0 thread ─┐   guest code: in parallel, on shared memory
//!            ──► core 1 (here) ─┼─► HLE calls and scheduling: one core at a time,
//!            ──► core 2 thread ─┘   under the machine lock
//!                     │ deadline
//!                     ▼
//!                 vertical blank
//! ```
//!
//! Each core runs its own threads with its own registers until the vertical blank is due.
//! What the cores share in the OS (threads, mutexes, the GPU) is behind one lock, which a
//! core takes for an HLE call or a scheduling decision only: Cemu's coreinit does the same
//! with its scheduler lock. A core with nothing to run waits for another core's HLE call,
//! which is what makes threads runnable.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                         ▲▲▲                ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ one frame of time  │   │ emulator/multi.rs        │   │ frame of emulation │
//! │                    │──►│ ──────────────────────── │──►│                    │
//! │                    │   │ three cores at once      │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Runs the three CPU cores side by side on three PC threads, like the real console. Terms such
//! as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use std::{
    sync::{
        Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use wiiu_cafe_os::{
    CALLBACK_CORE, CafeOs, HleContext,
    coreinit::thread::{Outcome, Reschedule, TIME_SLICE},
    dispatch, fast,
};
use wiiu_cpu::{CpuError, CpuState, Jit, StepEvent, disassemble::disassemble};
use wiiu_gpu::{Gpu, WriteNotifier};
use wiiu_iosu::Iosu;
use wiiu_memory::Memory;
use wiiu_peripherals::TimeBase;

use super::{
    CORE_COUNT, Emulator, Status,
    bus::{CoreBus, HleRoutes, InlineCalls, Route},
};

/// A core with nothing to run looks again this often, for sleeps and alarms that are due.
const IDLE_WAIT: Duration = Duration::from_micros(500);
/// `OSYieldThread` calls answered at once after one that found no other thread to run on the
/// core. Titles spin on yields (Breath of the Wild about 95 000 a second on one core), and
/// each took the machine lock the other cores need; the time slice still rotates threads.
const YIELDS_SKIPPED: u32 = 7;
/// The core that spins instead of sleeping when it has nothing to run, as Cemu's main core
/// loops: a sleeping host thread woken while another program keeps every host CPU busy waits
/// for a whole scheduler quantum, and core 1 (the title's main and render threads) is on the
/// path of every frame.
const SPIN_CORE: u32 = 1;
/// How often a core whose thread waits for the GPU looks again.
const GPU_POLL: Duration = Duration::from_micros(100);
/// Closer to the frame deadline than this, an idle core spins instead of sleeping: a host
/// sleep may wake a timer tick late and hold up the vertical blank.
const SLEEP_FLOOR: Duration = Duration::from_micros(2000);
/// How long an idle core spins, waiting for a wake-up, before it sleeps.
const IDLE_SPIN_MICROS: u64 = 200;
/// Turns of a core's loop between looks at the clock for the vertical blank.
const DEADLINE_TURNS: u32 = 16;
/// Guest instructions in one turn after which the next turn looks at the clock anyway: sixteen
/// whole time slices are about 5 ms, a third of a frame the other cores spent waiting at the
/// end of every frame for the last one to notice the vertical blank.
const LONG_TURN: u64 = 4096;

/// What the cores share, behind the machine lock.
struct Machine<'a> {
    os: &'a mut CafeOs,
    gpu: &'a mut Gpu,
    iosu: &'a mut Iosu,
}

/// The machine lock, and a wake-up for each idle core when another core gave it work.
struct Shared<'a> {
    machine: Mutex<Machine<'a>>,
    /// One per core: a core is woken only when it has something to run, like Cemu, which
    /// wakes the core a thread became ready on. Waking every idle core on every change cost
    /// tens of thousands of lock round trips a second for nothing.
    wake: [Condvar; CORE_COUNT],
    /// Set with each wake-up, for the core that waits by spinning (see [`SPIN_CORE`]).
    woken: [AtomicBool; CORE_COUNT],
    /// Set when a core crashes or the title exits: the others stop too.
    stop: AtomicBool,
    /// Set by the first core that sees the frame's deadline pass.
    frame_over: AtomicBool,
    /// Host time each core waited for the lock, when profiling.
    lock_waits: [AtomicU64; CORE_COUNT],
    /// The guest thread each core runs, for the GX2 calls made without the lock. Only the
    /// core itself changes its thread, under the lock.
    running: [AtomicU32; CORE_COUNT],
    /// Cores whose host thread has started this frame, and how many will (see [`run_core`]).
    arrived: AtomicU32,
    expected: AtomicU32,
    profile: bool,
}

impl<'a> Shared<'a> {
    /// Wakes the cores [`cores_to_wake`] chose.
    fn wake_cores(&self, wake: [bool; CORE_COUNT]) {
        for ((condvar, flag), woken) in self.wake.iter().zip(&self.woken).zip(wake) {
            if woken {
                flag.store(true, Ordering::Release);
                condvar.notify_one();
            }
        }
    }

    /// Remembers the thread `core` runs now.
    fn note_running(&self, core: u32, machine: &Machine<'_>) {
        let thread = machine.os.coreinit.threads.cores[core as usize];
        self.running[core as usize].store(thread, Ordering::Relaxed);
    }

    /// The machine, for `core`.
    fn lock(&self, core: u32) -> MutexGuard<'_, Machine<'a>> {
        if !self.profile {
            return self.machine.lock().unwrap_or_else(PoisonError::into_inner);
        }

        let timer = Instant::now();
        let guard = self.machine.lock().unwrap_or_else(PoisonError::into_inner);
        self.lock_waits[core as usize]
            .fetch_add(timer.elapsed().as_nanos() as u64, Ordering::Relaxed);

        guard
    }
}

/// What one core did during the frame.
#[derive(Default)]
struct CoreReport {
    instructions: u64,
    hle_calls: u64,
    /// HLE calls translated code answered without leaving it (also in `hle_calls`).
    inline_calls: u64,
    core: usize,
    guest_nanos: u64,
    hle_nanos: u64,
    idle_nanos: u64,
    fast_nanos: u64,
    core_nanos: u64,
    /// Idle waits, those that ended by timeout and then found work, and host time waiting.
    waits: u64,
    timeout_wakes: u64,
    wait_nanos: u64,
    locked_calls: u64,
    /// When the core's thread started running (profiling).
    started_at: Option<Instant>,
    /// Calls per HLE entry, locked and lock-free (profiling).
    calls: std::collections::HashMap<u32, u64>,
    /// The longest step that began before the deadline and ended after it: what kept the
    /// core from stopping on time (profiling). `(kind, HLE index, nanos)`.
    straddle: Option<(StepKind, u32, u64)>,
    /// Idle waits that ran out, by how far past the asked time they ended (profiling):
    /// `[sleeping, spinning][bucket]`, see [`EmuStats::wait_overshoots`](super::EmuStats).
    overshoots: [[u64; 8]; 2],
    crash: Option<String>,
}

/// What a core was doing (profiling of late frame ends).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StepKind {
    Guest,
    Locked,
    Gx2,
    Fast,
    Idle,
    SliceEnd,
}

impl CoreReport {
    /// Notes a step that ran from `start` to now, if it crossed `deadline`.
    fn note_step(&mut self, start: Option<Instant>, deadline: Instant, kind: StepKind, index: u32) {
        let Some(start) = start else { return };
        let end = Instant::now();
        if start < deadline && end > deadline {
            let nanos = (end - start).as_nanos() as u64;
            if self.straddle.is_none_or(|(_, _, longest)| nanos > longest) {
                self.straddle = Some((kind, index, nanos));
            }
        }
    }
}

/// What every core needs to run.
#[derive(Clone, Copy)]
struct CoreSetup<'s, 'a> {
    shared: &'s Shared<'a>,
    jit: &'s Jit,
    /// Where each HLE call goes: without the lock (copies, GX2 packets) or under it.
    routes: &'s HleRoutes,
    writes: Option<&'s WriteNotifier>,
    timebase: TimeBase,
    deadline: Instant,
    jit_memory: bool,
    profile: bool,
}

impl Emulator {
    /// [`Self::run_frame`] with each core on a host thread of its own.
    pub(super) fn run_frame_multi_core(&mut self, deadline: Instant) {
        if let Some(ended) = self.frame_ended.take() {
            self.stats.outside_nanos += ended.elapsed().as_nanos() as u64;
        }
        self.os.coreinit.threads.multi_core = true;

        let timebase = self.os.timebase;
        let running = self.os.coreinit.threads.cores.map(AtomicU32::new);
        let writes = self.gpu.write_notifier();
        let routes = HleRoutes::for_os(self.hle_routes.take(), &self.os, writes.is_some());
        let (jit_memory, profile) = (self.config.jit, self.config.profile);

        // Cores 0 and 2 see guest memory through handles of their own.
        let mut memories: Vec<Memory> = (0..CORE_COUNT).map(|_| self.memory.share()).collect();

        let shared = Shared {
            machine: Mutex::new(Machine {
                os: &mut self.os,
                gpu: &mut self.gpu,
                iosu: &mut self.iosu,
            }),
            wake: Default::default(),
            woken: Default::default(),
            stop: AtomicBool::new(false),
            frame_over: AtomicBool::new(false),
            lock_waits: Default::default(),
            running,
            arrived: AtomicU32::new(0),
            expected: AtomicU32::new(CORE_COUNT as u32),
            profile,
        };

        let setup = CoreSetup {
            shared: &shared,
            jit: &self.jit,
            routes: &routes,
            writes: writes.as_ref(),
            timebase,
            deadline,
            jit_memory,
            profile,
        };

        let main_memory = &mut self.memory;
        let spawned_at = Instant::now();
        if self.core_threads.is_none() {
            let names: Vec<String> = (0..CORE_COUNT as u32)
                .filter(|&core| core != CALLBACK_CORE)
                .map(|core| format!("shocora core {core}"))
                .collect();
            self.core_threads = core_threads::CoreThreads::new(&names);
        }
        let reports: Vec<CoreReport> = {
            let mut side: Vec<Option<CoreReport>> = (0..CORE_COUNT).map(|_| None).collect();
            let mut main = None;
            let mut frame = self.core_threads.as_ref().map(core_threads::CoreThreads::frame);
            for ((core, (cpu, memory)), out) in
                self.cores.iter_mut().zip(memories.iter_mut()).enumerate().zip(side.iter_mut())
            {
                if core as u32 == CALLBACK_CORE {
                    main = Some(cpu);
                    continue;
                }
                // SAFETY: `frame` is joined below, before anything the job borrows (the
                // cores, their memories, `setup`, `side`) goes away; while unwinding its
                // drop waits instead.
                let spawned = frame.as_mut().is_some_and(|frame| unsafe {
                    frame.spawn(move || *out = Some(run_core(core as u32, cpu, memory, setup)))
                });
                if !spawned {
                    shared.expected.fetch_sub(1, Ordering::AcqRel);
                    log::error!("cannot run core {core}");
                }
            }

            let mut reports = Vec::new();
            if let Some(cpu) = main {
                reports.push(run_core(CALLBACK_CORE, cpu, main_memory, setup));
            }
            if let Some(frame) = frame {
                frame.join();
            }
            for (core, report) in side.into_iter().enumerate() {
                if core as u32 == CALLBACK_CORE {
                    continue;
                }
                reports.push(report.unwrap_or_else(|| CoreReport {
                    crash: Some("a core thread panicked".to_owned()),
                    ..CoreReport::default()
                }));
            }
            reports
        };

        if profile {
            let now = Instant::now();
            self.stats.join_late_nanos += now.saturating_duration_since(deadline).as_nanos() as u64;
            for report in &reports {
                self.stats.start_late_nanos += report
                    .started_at
                    .map_or(0, |at| at.saturating_duration_since(spawned_at).as_nanos() as u64);
            }
        }

        let lock_nanos: u64 =
            shared.lock_waits.iter().map(|wait| wait.load(Ordering::Relaxed)).sum();
        self.stats.lock_nanos += lock_nanos;

        // Regions a core mapped (an HLE call) belong to all of them.
        for memory in &memories {
            self.memory.adopt_regions(memory);
        }

        for report in reports {
            self.stats.instructions += report.instructions;
            self.stats.hle_calls += report.hle_calls;
            self.stats.inline_calls += report.inline_calls;
            self.stats.guest_nanos += report.guest_nanos;
            self.stats.hle_nanos += report.hle_nanos;
            self.stats.idle_nanos += report.idle_nanos;
            self.stats.fast_nanos += report.fast_nanos;
            self.stats.core_nanos += report.core_nanos;
            if let Some(slot) = self.stats.core_waits.get_mut(report.core) {
                slot[0] += report.waits;
                slot[1] += report.timeout_wakes;
                slot[2] += report.wait_nanos;
                slot[3] += shared.lock_waits[report.core].load(Ordering::Relaxed);
                slot[4] += report.locked_calls;
            }
            if let Some(slot) = self.stats.wait_overshoots.get_mut(report.core) {
                for (total, counts) in
                    slot.iter_mut().flatten().zip(report.overshoots.iter().flatten())
                {
                    *total += counts;
                }
            }
            if let Some((kind, index, nanos)) = report.straddle {
                let entry = self.straddles.entry((kind, index)).or_insert((0, 0));
                entry.0 += 1;
                entry.1 += nanos;
            }
            if let Some(calls) = self.core_calls.get_mut(report.core) {
                for (index, count) in &report.calls {
                    *calls.entry(*index).or_insert(0) += count;
                }
            }

            if let Some(nanos) = self.stats.core_guest_nanos.get_mut(report.core) {
                *nanos += report.guest_nanos;
            }

            if let Some(message) = report.crash {
                if self.status == Status::Running {
                    log::error!("emulation stopped: {message}");
                    self.status = Status::Crashed(message);
                }
            }
        }
        self.hle_routes = Some(routes);
        self.frame_ended = Some(Instant::now());
    }
}

/// Runs core `core` until the deadline.
fn run_core(
    core: u32,
    cpu: &mut CpuState,
    memory: &mut Memory,
    setup: CoreSetup<'_, '_>,
) -> CoreReport {
    let started = setup.profile.then(Instant::now);
    wait_for_other_cores(setup.shared, setup.deadline);
    let mut report = run_core_until(core, cpu, memory, setup);

    if let Some(started) = started {
        report.core_nanos = started.elapsed().as_nanos() as u64;
    }
    report.started_at = started;
    report
}

/// Holds the core until every core's host thread has started the frame.
///
/// The console's cores never stop, but here they all stop at the end of a frame, and the
/// threads of cores 0 and 2 can take a moment to start again. Without this, core 1, already
/// running, would get that moment as a head start over the others every frame.
fn wait_for_other_cores(shared: &Shared<'_>, deadline: Instant) {
    shared.arrived.fetch_add(1, Ordering::AcqRel);
    let mut spins = 0_u32;
    while shared.arrived.load(Ordering::Acquire) < shared.expected.load(Ordering::Acquire)
        && !shared.stop.load(Ordering::Relaxed)
    {
        spins = spins.wrapping_add(1);
        if spins.is_multiple_of(64) {
            if Instant::now() >= deadline {
                return;
            }
            std::thread::yield_now();
        } else {
            std::hint::spin_loop();
        }
    }
}

fn run_core_until(
    core: u32,
    cpu: &mut CpuState,
    memory: &mut Memory,
    setup: CoreSetup<'_, '_>,
) -> CoreReport {
    let shared = setup.shared;
    let mut report = CoreReport { core: core as usize, ..CoreReport::default() };
    let mut slice = TIME_SLICE;

    // The scheduler has a look before anything runs: the core may have nothing to do.
    let mut reschedule = true;

    // The clock is looked at every few turns: a turn is often one short HLE call, and the
    // clock cost as much as the call.
    let mut turns = 0_u32;
    let mut timed_out = false;
    // Yields left to answer without the lock (see `YIELDS_SKIPPED`).
    let mut skip_yields = 0_u32;

    // Set after a long run of guest code: the next turn looks at the clock.
    let mut long_turn = false;

    while !shared.stop.load(Ordering::Relaxed) && !shared.frame_over.load(Ordering::Relaxed) {
        turns = turns.wrapping_add(1);
        if (reschedule || long_turn || turns.is_multiple_of(DEADLINE_TURNS))
            && Instant::now() >= setup.deadline
        {
            // The other cores stop at their next turn rather than at their next look at the
            // clock: the frame ends when the last core stops.
            shared.frame_over.store(true, Ordering::Relaxed);
            break;
        }
        long_turn = false;

        if reschedule {
            let timer = setup.profile.then(Instant::now);
            match find_work(core, cpu, memory, setup, &mut report) {
                Err(message) => return stop_with(shared, report, message),
                Ok((found, waited_out)) => {
                    if found && timed_out {
                        report.timeout_wakes += 1;
                    }
                    timed_out = waited_out;
                    reschedule = !found;
                }
            }
            if reschedule {
                if let Some(timer) = timer {
                    report.idle_nanos += timer.elapsed().as_nanos() as u64;
                }
                continue;
            }
        }

        let timer = setup.profile.then(Instant::now);
        let result = {
            let inline = InlineCalls {
                routes: setup.routes,
                writes: setup.writes,
                thread: &shared.running[core as usize],
                answered: 0,
                calls: setup.profile.then_some(&mut report.calls),
            };
            let mut bus = CoreBus {
                memory: &mut *memory,
                timebase: setup.timebase,
                jit_memory: setup.jit_memory,
                inline: Some(inline),
            };
            let result = setup.jit.run(cpu, &mut bus, slice);
            let answered = bus.inline.map_or(0, |inline| inline.answered);
            report.hle_calls += answered;
            report.inline_calls += answered;
            result
        };

        if let Some(timer) = timer {
            report.guest_nanos += timer.elapsed().as_nanos() as u64;
        }
        report.note_step(timer, setup.deadline, StepKind::Guest, 0);

        let (event, executed) = match result {
            Ok(outcome) => outcome,
            Err(error) => {
                let message = cpu_error(cpu, memory, &error);
                return stop_with(shared, report, message);
            }
        };
        report.instructions += executed;
        slice = slice.saturating_sub(executed);
        long_turn = executed >= LONG_TURN;

        match event {
            StepEvent::Continue => {
                if slice == 0 {
                    // Time slice used up: threads of equal priority on this core get a turn.
                    slice = TIME_SLICE;
                    let timer = setup.profile.then(Instant::now);
                    let mut machine = shared.lock(core);
                    let ended = end_time_slice(core, cpu, memory, &mut machine);
                    shared.note_running(core, &machine);
                    drop(machine);
                    report.note_step(timer, setup.deadline, StepKind::SliceEnd, 0);
                    match ended {
                        Err(message) => return stop_with(shared, report, message),
                        Ok(idle) => reschedule = idle,
                    }
                }
            }
            StepEvent::HleCall(index) => {
                report.hle_calls += 1;
                if setup.profile {
                    *report.calls.entry(index).or_insert(0) += 1;
                }
                let route = setup.routes.get(index);
                // Lock-free first; a call that cannot finish there runs under the lock.
                let (kind, outcome) = match route {
                    Route::Fast(call) => {
                        let timer = setup.profile.then(Instant::now);
                        let mut written = |address, size| {
                            if let Some(writes) = setup.writes {
                                writes.note(address, size);
                            }
                        };
                        let outcome = fast::run(call, cpu, memory, &setup.timebase, &mut written)
                            .map_err(|error| error.to_string());
                        (Some((StepKind::Fast, timer)), outcome)
                    }
                    Route::Gx2(call) => {
                        let timer = setup.profile.then(Instant::now);
                        let thread = shared.running[core as usize].load(Ordering::Relaxed);
                        let outcome = setup
                            .routes
                            .gx2
                            .run(call, cpu, memory, thread)
                            .map_err(|error| error.to_string());
                        (Some((StepKind::Gx2, timer)), outcome)
                    }
                    Route::Yield if skip_yields > 0 => {
                        skip_yields -= 1;
                        continue;
                    }
                    Route::Yield | Route::Locked => (None, Ok(false)),
                };
                if let Some((kind, timer)) = kind {
                    match outcome {
                        Err(error) => {
                            let message = format!("{error} (lr {:#010x})", cpu.lr);
                            return stop_with(shared, report, message);
                        }
                        Ok(done) => {
                            if let Some(timer) = timer {
                                report.fast_nanos += timer.elapsed().as_nanos() as u64;
                            }
                            report.note_step(timer, setup.deadline, kind, index);
                            if done {
                                continue;
                            }
                        }
                    }
                }
                let yielding = route == Route::Yield;
                let timer = setup.profile.then(Instant::now);
                let called = locked_call(core, index, cpu, memory, setup, &mut report);
                report.note_step(timer, setup.deadline, StepKind::Locked, index);
                match called {
                    Err(message) => return stop_with(shared, report, message),
                    Ok((idle, switched)) => {
                        reschedule = idle;
                        if yielding {
                            skip_yields = if switched { 0 } else { YIELDS_SKIPPED };
                        }
                    }
                }
            }
            StepEvent::SystemCall => {
                let message = format!("unsupported syscall at {:#010x}", cpu.pc);
                return stop_with(shared, report, message);
            }
            StepEvent::Trap => {
                let message = format!("trap at {:#010x}", cpu.pc.wrapping_sub(4));
                return stop_with(shared, report, message);
            }
        }
    }
    report
}

/// An HLE call under the machine lock. Returns whether the core is left with nothing to run.
fn locked_call(
    core: u32,
    index: u32,
    cpu: &mut CpuState,
    memory: &mut Memory,
    setup: CoreSetup<'_, '_>,
    report: &mut CoreReport,
) -> Result<(bool, bool), String> {
    report.locked_calls += 1;
    let timer = setup.profile.then(Instant::now);
    let mut guard = setup.shared.lock(core);
    let machine = &mut *guard;

    let threads = &mut machine.os.coreinit.threads;
    threads.enter_core(core);
    let requests = threads.requests;
    let thread = threads.current;

    let result = dispatch(
        &mut HleContext {
            cpu: &mut *cpu,
            memory: &mut *memory,
            os: &mut *machine.os,
            gpu: &mut *machine.gpu,
            iosu: &mut *machine.iosu,
        },
        index,
    );

    let os = &mut *machine.os;
    for (address, size) in os.code_invalidations.drain(..) {
        setup.jit.invalidate(address, size);
    }
    let switched = os.coreinit.threads.current != thread;
    os.coreinit.threads.leave_core(core);
    setup.shared.running[core as usize]
        .store(os.coreinit.threads.cores[core as usize], Ordering::Relaxed);

    result.map_err(|error| format!("{error} (lr {:#010x})", cpu.lr))?;
    let wake = cores_to_wake(os, core, memory, requests);

    if os.exit_code.is_some() {
        setup.shared.stop.store(true, Ordering::Relaxed);
    }

    let idle = !os.coreinit.threads.current_is_running() && !os.callback_active_on(core);
    if let Some(timer) = timer {
        let nanos = timer.elapsed().as_nanos() as u64;
        report.hle_nanos += nanos;
        os.registry.note_time(index, nanos);
    }

    drop(guard);
    setup.shared.wake_cores(wake);

    Ok((idle, switched))
}

/// The cores other than `core` to wake after a change under the machine lock: those with a
/// thread to run now, once something asked for a scheduling decision (`requests` moved on).
/// The callback core also looks after alarms and callbacks, so it hears of every change.
fn cores_to_wake(os: &CafeOs, core: u32, memory: &Memory, requests: u64) -> [bool; CORE_COUNT] {
    let mut wake = [false; CORE_COUNT];
    if os.coreinit.threads.requests == requests {
        return wake;
    }
    let now = os.timebase.ticks_since_boot();
    for (other, slot) in (0..).zip(wake.iter_mut()) {
        *slot = other != core
            && (other == CALLBACK_CORE || os.coreinit.threads.has_work_on(other, memory, now));
    }
    wake
}

/// Looks for something to run; with nothing, waits until another core changes something or
/// time passes. Returns whether the core has something.
#[allow(
    clippy::significant_drop_tightening,
    reason = "the guard is handed to the wait, which releases it"
)]
fn find_work(
    core: u32,
    cpu: &mut CpuState,
    memory: &mut Memory,
    setup: CoreSetup<'_, '_>,
    report: &mut CoreReport,
) -> Result<(bool, bool), String> {
    // Profiling: which part of looking for work ran past the deadline (index = part × 10 + core).
    let step = setup.profile.then(Instant::now);
    let mut machine = setup.shared.lock(core);
    report.note_step(step, setup.deadline, StepKind::Idle, core);
    let step = setup.profile.then(Instant::now);
    let requests = machine.os.coreinit.threads.requests;
    let found = housekeeping(core, cpu, memory, &mut machine);
    report.note_step(step, setup.deadline, StepKind::Idle, 10 + core);
    setup.shared.note_running(core, &machine);
    // Alarms and callbacks may have made threads of other cores runnable.
    let wake = cores_to_wake(machine.os, core, memory, requests);

    if found != Ok(false) {
        drop(machine);
        setup.shared.wake_cores(wake);
        return found.map(|found| (found, false));
    }
    setup.shared.wake_cores(wake);

    let started = Instant::now();
    // A sleep that ends sooner than the usual look, or a wait for the GPU (which tells nobody
    // when it gets there), shortens the wait.
    let os = &*machine.os;
    let (sleep_end, gpu) = os.coreinit.threads.idle_wake_hint(core);
    let mut look = if gpu { GPU_POLL } else { IDLE_WAIT };
    if let Some(end) = sleep_end {
        let ticks = end.saturating_sub(os.timebase.ticks_since_boot());
        look = look.min(os.timebase.host_duration(ticks));
    }
    // A host sleep overshoots by up to a timer tick (about 1 ms on Windows even at 1 ms timer
    // resolution), and every overshoot past the deadline holds up the vertical blank for all
    // cores. So a sleep stops short of the deadline, and the last stretch is spun.
    let remaining = setup.deadline.saturating_duration_since(started);
    let spin = core == SPIN_CORE || remaining <= SLEEP_FLOOR || spin_all();
    let (timed_out, asked) = if spin {
        drop(machine);
        let asked = remaining.min(look);
        (spin_until_woken(&setup.shared.woken[core as usize], started + asked), asked)
    } else {
        let wait = (remaining - SLEEP_FLOOR).min(look);
        let woken = &setup.shared.woken[core as usize];
        // Spin a little before sleeping: guest threads hand work to each other across cores
        // many times a frame, and waking a sleeping host thread took long enough that
        // Breath of the Wild ran 15 fps where every core spinning gave 22.
        let spin_for = idle_spin().min(wait);
        let machine = if spin_for.is_zero() {
            Some(machine)
        } else {
            drop(machine);
            if spin_until_woken(woken, started + spin_for) {
                let machine = setup.shared.lock(core);
                // A wake between the spin and the lock left its flag: no sleeping then.
                (!woken.swap(false, Ordering::Acquire)).then_some(machine)
            } else {
                None
            }
        };
        let timed_out = machine.is_some_and(|machine| {
            let timed_out = setup.shared.wake[core as usize]
                .wait_timeout(machine, wait - spin_for)
                .map_or(true, |(_, result)| result.timed_out());
            woken.store(false, Ordering::Release);
            timed_out
        });
        (timed_out, wait)
    };
    report.waits += 1;
    let waited = started.elapsed();
    report.wait_nanos += waited.as_nanos() as u64;
    if setup.profile && timed_out {
        let over = waited.saturating_sub(asked).as_micros() as u64;
        // Buckets: <250 µs, <500 µs, <1 ms, <2, <4, <8, <16, 16 ms and more.
        let bucket = (over / 125).checked_ilog2().map_or(0, |log| log as usize).min(7);
        report.overshoots[usize::from(spin)][bucket] += 1;
    }
    report.note_step(setup.profile.then_some(started), setup.deadline, StepKind::Idle, 20 + core);

    Ok((false, timed_out))
}

/// How long an idle core spins before it sleeps (`SHOCORA_IDLE_SPIN_US` overrides it).
fn idle_spin() -> Duration {
    static SPIN: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *SPIN.get_or_init(|| {
        let micros = std::env::var("SHOCORA_IDLE_SPIN_US")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(IDLE_SPIN_MICROS);
        Duration::from_micros(micros)
    })
}

/// Diagnostic: every idle core spins instead of sleeping (`SHOCORA_SPIN_ALL`).
fn spin_all() -> bool {
    static SPIN_ALL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SPIN_ALL.get_or_init(|| std::env::var_os("SHOCORA_SPIN_ALL").is_some())
}

/// Waits for a wake-up of the spinning core without giving up the host CPU. Returns whether
/// the wait ran out instead.
fn spin_until_woken(woken: &AtomicBool, until: Instant) -> bool {
    let mut spins = 0_u32;
    loop {
        if woken.swap(false, Ordering::Acquire) {
            return false;
        }
        spins = spins.wrapping_add(1);
        if spins.is_multiple_of(64) {
            if Instant::now() >= until {
                return true;
            }
            std::thread::yield_now();
        } else {
            std::hint::spin_loop();
        }
    }
}

mod core_threads;
pub(crate) use core_threads::CoreThreads;
mod housekeeping_part;
#[allow(unused_imports)]
pub(crate) use housekeeping_part::*;
