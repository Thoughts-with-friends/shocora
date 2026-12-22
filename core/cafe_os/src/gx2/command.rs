//! Command submission, display lists, timestamps, flips and events (port of
//! Cemu's GX2_Command, GX2_Event and the swap logic of GX2.cpp).
//!
//! A flush hands the commands to the GPU, which may run on a thread of its own: a timestamp
//! is retired once the GPU has executed its command buffer, and the CPU waits for that only
//! where a title asks to (`GX2DrawDone`, `GX2WaitTimeStamp`).
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲    ▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ finished command   │   │ gx2/command.rs           │   │ commands sent to   │
//! │ lists              │──►│ ──────────────────────── │──►│ GPU                │
//! │                    │   │ command submission       │   │ frame flips        │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Hands the commands GX2 wrote to the GPU, and handles display lists, timestamps and showing
//! finished frames. Terms such as HLE, JIT or shader are explained in
//! `docs/guide/wiiu_term.md`.
#![allow(clippy::cast_possible_truncation)]

use wiiu_gpu::command::{opcode, pm4::type3_header};
use wiiu_hle_macros::hle_export;

use super::{flush, physical};
use crate::{
    coreinit::thread::{Reschedule, ThreadState, Wait, block},
    hle::{HleContext, HleError, HleExport, callback::GuestCall},
};

/// `GX2CallbackEventType`.
pub mod event {
    pub const TIMESTAMP_TOP: u32 = 0;
    pub const TIMESTAMP_BOTTOM: u32 = 1;
    pub const VSYNC: u32 = 2;
    pub const FLIP: u32 = 3;
    pub const COUNT: usize = 5;
}

/// Thread queues (not guest addresses) of the threads waiting for an event.
const VSYNC_QUEUE: u32 = 0xFFFF_FE00;
const FLIP_QUEUE: u32 = 0xFFFF_FE04;
/// `GX2SwapScanBuffers` waits once the guest is this many flips ahead.
const MAX_PENDING_FLIPS: u32 = 5;

fn sleep_on(ctx: &mut HleContext<'_>, queue: u32) -> bool {
    let woken =
        ctx.os.coreinit.threads.current_mut().is_some_and(|t| t.woken_from_queue == Some(queue));
    if woken {
        if let Some(thread) = ctx.os.coreinit.threads.current_mut() {
            thread.woken_from_queue = None;
        }
        return false;
    }
    block(ctx, Wait::Cond(queue));
    true
}

fn wake(os: &mut crate::CafeOs, queue: u32) {
    for thread in os.coreinit.threads.threads.values_mut() {
        if thread.state == ThreadState::Waiting(Wait::Cond(queue)) {
            thread.state = ThreadState::Ready;
            thread.woken_from_queue = Some(queue);
        }
    }
    os.coreinit.threads.request(Reschedule::Priority);
}

/// Waits until the GPU has executed command buffer `timestamp`. The thread blocks, so the
/// other threads and cores go on meanwhile; once the GPU is there, the HLE call starts over,
/// and this returns `false`. Returns whether the thread blocked.
pub(crate) fn wait_for_gpu(ctx: &mut HleContext<'_>, timestamp: u64) -> bool {
    let now = ctx.os.timebase.ticks_since_boot();
    let thread = ctx.os.coreinit.threads.current;
    if ctx
        .os
        .coreinit
        .threads
        .current_mut()
        .is_some_and(|t| matches!(t.woke_from, Some(Wait::Gpu(_))))
    {
        ctx.os.coreinit.threads.take_woke_from();
        gpu_wait_diag::woke(thread, now);
    }
    if ctx.gpu.retired_timestamp() >= timestamp {
        return false;
    }
    // A callback borrows the core of a thread it must not block.
    if ctx.os.callbacks.active() || ctx.os.coreinit.threads.current_mut().is_none() {
        let start = std::time::Instant::now();
        ctx.gpu.wait_timestamp(timestamp);
        gpu_wait_diag::synchronous(start.elapsed(), now);
        return false;
    }
    gpu_wait_diag::blocked(thread, ctx.cpu.lr, now);
    block(ctx, Wait::Gpu(timestamp));
    true
}

/// TEMPORARY diagnostic: how long guest threads wait for the GPU thread.
mod gpu_wait_diag {
    use std::{collections::HashMap, sync::Mutex, time::Duration};

    /// Timebase ticks per second (Espresso bus clock / 4).
    const TICKS: u64 = 62_156_250;

    #[derive(Default)]
    struct Diag {
        start: HashMap<u32, (u64, u32)>,
        blocks: u64,
        ticks: u64,
        by_lr: HashMap<u32, (u64, u64)>,
        sync: (u64, Duration),
        report_at: u64,
    }

    static DIAG: Mutex<Option<Diag>> = Mutex::new(None);

    fn with(f: impl FnOnce(&mut Diag)) {
        let mut guard = DIAG.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(guard.get_or_insert_with(Diag::default));
    }

    pub fn blocked(thread: u32, lr: u32, now: u64) {
        with(|d| {
            d.start.insert(thread, (now, lr));
        });
    }

    pub fn synchronous(took: Duration, now: u64) {
        with(|d| {
            d.sync.0 += 1;
            d.sync.1 += took;
            report(d, now);
        });
    }

    pub fn woke(thread: u32, now: u64) {
        with(|d| {
            if let Some((start, lr)) = d.start.remove(&thread) {
                let ticks = now.saturating_sub(start);
                d.blocks += 1;
                d.ticks += ticks;
                let entry = d.by_lr.entry(lr).or_default();
                entry.0 += 1;
                entry.1 += ticks;
            }
            report(d, now);
        });
    }

    fn report(d: &mut Diag, now: u64) {
        if d.report_at == 0 {
            d.report_at = now + 10 * TICKS;
        }
        if now < d.report_at {
            return;
        }
        let mut top: Vec<_> = d.by_lr.iter().map(|(lr, (n, t))| (*t, *n, *lr)).collect();
        top.sort_unstable_by(|a, b| b.cmp(a));
        top.truncate(4);
        let top: Vec<String> = top
            .iter()
            .map(|(t, n, lr)| format!("lr {lr:#010x} x{n} {}ms", t * 1000 / TICKS))
            .collect();
        log::warn!(
            "gpu waits/10s: blocked {} for {} ms; sync {} for {} ms; {}",
            d.blocks,
            d.ticks * 1000 / TICKS,
            d.sync.0,
            d.sync.1.as_millis(),
            top.join(", ")
        );
        let start = std::mem::take(&mut d.start);
        *d = Diag { start, report_at: now + 10 * TICKS, ..Diag::default() };
    }
}

pub(super) fn notify_event(os: &mut crate::CafeOs, kind: u32) {
    let (function, user_data) =
        os.gx2.event_callbacks.get(kind as usize).copied().unwrap_or((0, 0));
    if function != 0 {
        os.callbacks.push(GuestCall { function, args: vec![kind, user_data] });
    }
}

impl super::Gx2State {
    /// Vertical blanks per flip.
    pub(crate) fn effective_swap_interval(&self) -> u32 {
        self.forced_swap_interval.unwrap_or_else(|| self.swap_interval.max(self.min_swap_interval))
    }
}

impl crate::CafeOs {
    /// The display's vertical blank: wakes waiters and raises events. One pending
    /// flip is shown once the swap interval has passed: a title swapping faster
    /// fills the queue and blocks in `GX2SwapScanBuffers`, which is what paces it.
    pub fn vsync(&mut self) {
        let now = self.timebase.ticks_since_boot();
        self.gx2.vsync_count += 1;
        self.gx2.last_vsync_time = now;
        notify_event(self, event::VSYNC);
        wake(self, VSYNC_QUEUE);
        let interval = u64::from(self.gx2.effective_swap_interval().max(1));
        if self.gx2.flip_requests != self.gx2.flips_executed
            && self.gx2.vsync_count - self.gx2.last_flip_vsync >= interval
        {
            self.gx2.flips_executed = self.gx2.flips_executed.wrapping_add(1);
            self.gx2.last_flip_vsync = self.gx2.vsync_count;
            self.gx2.last_flip_time = now;
            notify_event(self, event::FLIP);
            wake(self, FLIP_QUEUE);
        }
    }
}

#[hle_export(lib = "gx2", name = "GX2Flush")]
fn gx2_flush(ctx: &mut HleContext<'_>) -> Result<(), HleError> {
    flush(ctx)
}

#[hle_export(lib = "gx2", name = "GX2DrawDone")]
pub(super) fn gx2_draw_done(ctx: &mut HleContext<'_>) -> Result<bool, HleError> {
    // Cemu (Vulkan) always ends the pending readbacks here: the title reads them next.
    // Not again when the call starts over after the wait: that would ask for another wait.
    let restarted = ctx
        .os
        .coreinit
        .threads
        .current_mut()
        .is_some_and(|t| matches!(t.woke_from, Some(Wait::Gpu(_))));
    if !restarted {
        ctx.os.gx2.emit(opcode::HLE_SYNC_READBACKS, &[0]);
    }
    flush(ctx)?;
    wait_for_gpu(ctx, ctx.gpu.submitted_timestamp());
    Ok(true)
}

#[hle_export(lib = "gx2", name = "GX2WaitForVsync")]
fn gx2_wait_for_vsync(ctx: &mut HleContext<'_>) -> Result<(), HleError> {
    flush(ctx)?;
    sleep_on(ctx, VSYNC_QUEUE);
    Ok(())
}

#[hle_export(lib = "gx2", name = "GX2WaitForFlip")]
fn gx2_wait_for_flip(ctx: &mut HleContext<'_>) -> Result<(), HleError> {
    flush(ctx)?;
    if ctx.os.gx2.flip_requests != ctx.os.gx2.flips_executed {
        sleep_on(ctx, FLIP_QUEUE);
    }
    Ok(())
}

#[hle_export(lib = "gx2", name = "GX2WaitForFreeScanBuffer")]
fn gx2_wait_for_free_scan_buffer(ctx: &mut HleContext<'_>) -> Result<(), HleError> {
    gx2_wait_for_flip(ctx)
}

#[hle_export(lib = "gx2", name = "GX2SwapScanBuffers")]
fn gx2_swap_scan_buffers(ctx: &mut HleContext<'_>) -> Result<(), HleError> {
    let restarted = ctx
        .os
        .coreinit
        .threads
        .current_mut()
        .is_some_and(|t| t.woken_from_queue == Some(FLIP_QUEUE));
    if restarted {
        if let Some(thread) = ctx.os.coreinit.threads.current_mut() {
            thread.woken_from_queue = None;
        }
    } else {
        // A GPU thread frames behind holds the title back here, as a full command ring does.
        if let Some(timestamp) = ctx.gpu.frame_wait() {
            flush(ctx)?;
            if wait_for_gpu(ctx, timestamp) {
                return Ok(());
            }
        }
        ctx.os.gx2.flip_requests += 1;
        ctx.os.gx2.emit(opcode::HLE_SWAP_SCAN_BUFFERS, &[]);
        flush(ctx)?;
        ctx.gpu.end_frame();
    }
    if ctx.os.gx2.flip_requests.wrapping_sub(ctx.os.gx2.flips_executed) > MAX_PENDING_FLIPS {
        block(ctx, Wait::Cond(FLIP_QUEUE));
    }
    Ok(())
}

#[hle_export(lib = "gx2", name = "GX2GetSwapStatus")]
fn gx2_get_swap_status(
    ctx: &mut HleContext<'_>,
    requests: u32,
    executed: u32,
    last_flip: u32,
    last_vsync: u32,
) -> Result<(), HleError> {
    ctx.memory.write_u32(requests, ctx.os.gx2.flip_requests)?;
    ctx.memory.write_u32(executed, ctx.os.gx2.flips_executed)?;
    ctx.memory.write_u64(last_flip, ctx.os.gx2.last_flip_time)?;
    ctx.memory.write_u64(last_vsync, ctx.os.gx2.last_vsync_time)?;
    Ok(())
}

#[hle_export(lib = "gx2", name = "GX2SetSwapInterval")]
fn gx2_set_swap_interval(ctx: &mut HleContext<'_>, interval: u32) {
    if interval < 20 {
        ctx.os.gx2.swap_interval = interval;
    }
}

#[hle_export(lib = "gx2", name = "GX2GetSwapInterval")]
fn gx2_get_swap_interval(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.gx2.effective_swap_interval()
}

#[hle_export(lib = "gx2", name = "GX2SetEventCallback")]
fn gx2_set_event_callback(ctx: &mut HleContext<'_>, kind: u32, function: u32, user_data: u32) {
    if let Some(slot) = ctx.os.gx2.event_callbacks.get_mut(kind as usize) {
        *slot = (function, user_data);
    }
}

#[hle_export(lib = "gx2", name = "GX2GetEventCallback")]
fn gx2_get_event_callback(
    ctx: &mut HleContext<'_>,
    kind: u32,
    function: u32,
    user_data: u32,
) -> Result<(), HleError> {
    let (f, u) = ctx.os.gx2.event_callbacks.get(kind as usize).copied().unwrap_or((0, 0));
    if function != 0 {
        ctx.memory.write_u32(function, f)?;
    }
    if user_data != 0 {
        ctx.memory.write_u32(user_data, u)?;
    }
    Ok(())
}

// ---- Timestamps ------------------------------------------------------------

#[hle_export(lib = "gx2", name = "GX2GetLastSubmittedTimeStamp")]
fn gx2_get_last_submitted_time_stamp(ctx: &mut HleContext<'_>) -> u64 {
    ctx.os.gx2.timestamp
}

/// GX2 counts the command buffers it flushed, the GPU those it was given: the same ones,
/// but the GPU's count may start elsewhere (a saved state of another build).
fn gpu_timestamp(ctx: &HleContext<'_>, time_stamp: u64) -> u64 {
    let offset = ctx.gpu.submitted_timestamp().wrapping_sub(ctx.os.gx2.timestamp);
    time_stamp.wrapping_add(offset)
}

#[hle_export(lib = "gx2", name = "GX2GetRetiredTimeStamp")]
fn gx2_get_retired_time_stamp(ctx: &mut HleContext<'_>) -> Result<u64, HleError> {
    flush(ctx)?;
    let behind = ctx.gpu.submitted_timestamp().saturating_sub(ctx.gpu.retired_timestamp());
    Ok(ctx.os.gx2.timestamp.saturating_sub(behind))
}

#[hle_export(lib = "gx2", name = "GX2WaitTimeStamp")]
fn gx2_wait_time_stamp(ctx: &mut HleContext<'_>, time_stamp: u64) -> Result<bool, HleError> {
    flush(ctx)?;
    wait_for_gpu(ctx, gpu_timestamp(ctx, time_stamp));
    Ok(true)
}

/// `GX2PipeEventType`.
const PIPE_TOP: u32 = 0;
const PIPE_BOTTOM: u32 = 1;
const PIPE_BOTTOM_AFTER_FLUSH: u32 = 2;

/// Value written when the command reaches the pipe; flushed immediately, so
/// polling guests make progress. The GPU writes it after the commands before it, which a
/// title may be waiting for.
#[hle_export(lib = "gx2", name = "GX2SubmitUserTimeStamp")]
fn gx2_submit_user_time_stamp(
    ctx: &mut HleContext<'_>,
    out: u32,
    value: u64,
    kind: u32,
    interrupt: u32,
) -> Result<(), HleError> {
    // MEM_WRITE stores the low dword first; titles compare the words in that order.
    let (low, high) = (value as u32, (value >> 32) as u32);
    if let Some(at) = wiiu_mem_addr::effective_to_physical(out) {
        // Cemu's packets per pipe event: the timestamp write, then for an interrupt the
        // marker register write (0x304A top, 0x304B bottom after flush) and, at the bottom,
        // its bottom-of-pipe packet instead of the plain write.
        let write = [at | 2, 0, low, high];
        let interrupt = interrupt != 0;
        match kind {
            PIPE_TOP | PIPE_BOTTOM_AFTER_FLUSH => {
                ctx.os.gx2.emit(opcode::MEM_WRITE, &write);
                if interrupt {
                    let marker = if kind == PIPE_TOP { 0x304A } else { 0x304B };
                    ctx.os.gx2.push_raw(marker);
                    ctx.os.gx2.push_raw(0x4000_0000);
                    if kind == PIPE_BOTTOM_AFTER_FLUSH {
                        ctx.os.gx2.emit(opcode::HLE_BOTTOM_OF_PIPE_CB, &[at, low, high]);
                    }
                }
            }
            PIPE_BOTTOM if interrupt => {
                ctx.os.gx2.emit(opcode::HLE_BOTTOM_OF_PIPE_CB, &[at, low, high]);
            }
            PIPE_BOTTOM => ctx.os.gx2.emit(opcode::MEM_WRITE, &write),
            _ => log::warn!("GX2SubmitUserTimeStamp: unknown pipe event {kind}"),
        }
        flush(ctx)?;
    } else {
        flush(ctx)?;
        ctx.gpu.wait_idle();
        ctx.memory.write_u32(out, low)?;
        ctx.memory.write_u32(out + 4, high)?;
    }
    if interrupt != 0 {
        let kind = if kind == 0 { event::TIMESTAMP_TOP } else { event::TIMESTAMP_BOTTOM };
        // The handler reads what the GPU wrote: raised before the GPU thread got there, it
        // found the old value and the title waited for a signal that never came (Mario
        // Tennis spins 1.5 s, then resets the GPU).
        let stamp = ctx.gpu.submitted_timestamp();
        if ctx.gpu.retired_timestamp() >= stamp {
            notify_event(ctx.os, kind);
        } else {
            ctx.os.gx2.pending_interrupts.push((stamp, kind));
        }
    }
    Ok(())
}

/// GPU and CPU share one clock here.
#[hle_export(lib = "gx2", name = "GX2GPUTimeToCPUTime")]
const fn gx2_gpu_time_to_cpu_time(_ctx: &mut HleContext<'_>, time: u64) -> u64 {
    time
}

#[hle_export(lib = "gx2", name = "GX2SampleTopGPUCycle")]
fn gx2_sample_top_gpu_cycle(ctx: &mut HleContext<'_>, out: u32) -> Result<(), HleError> {
    let time = ctx.os.timebase.ticks_since_boot();
    Ok(ctx.memory.write_u64(out, time)?)
}

/// Like Cemu: never report a valid value, or titles start scaling their
/// resolution dynamically.
#[hle_export(lib = "gx2", name = "GX2SampleBottomGPUCycle")]
fn gx2_sample_bottom_gpu_cycle(ctx: &mut HleContext<'_>, out: u32) -> Result<(), HleError> {
    Ok(ctx.memory.write_u64(out, u64::MAX)?)
}

// ---- Display lists ---------------------------------------------------------

#[hle_export(lib = "gx2", name = "GX2BeginDisplayList")]
fn gx2_begin_display_list(ctx: &mut HleContext<'_>, address: u32, size: u32) {
    ctx.os.gx2.begin_display_list(address, size);
}

#[hle_export(lib = "gx2", name = "GX2BeginDisplayListEx")]
fn gx2_begin_display_list_ex(ctx: &mut HleContext<'_>, address: u32, size: u32, _profiling: u32) {
    ctx.os.gx2.begin_display_list(address, size);
}

/// `SHOCORA_DLDUMP=<file>`: the first 64 lists recorded at each address, for
/// comparison with Cemu's `CEMU_DLDUMP`.
fn dl_dump(address: u32, words: &[u32]) {
    use std::io::Write as _;
    type Dump = std::sync::Mutex<(std::fs::File, std::collections::HashMap<u32, u32>)>;
    static DUMP: std::sync::OnceLock<Option<Dump>> = std::sync::OnceLock::new();
    let dump = DUMP.get_or_init(|| {
        let file = std::fs::File::create(std::env::var_os("SHOCORA_DLDUMP")?).ok()?;
        Some(std::sync::Mutex::new((file, std::collections::HashMap::new())))
    });
    let Some(Ok(mut dump)) = dump.as_ref().map(std::sync::Mutex::lock) else { return };
    let count = dump.1.entry(address).or_insert(0);
    *count += 1;
    if *count > 64 {
        return;
    }
    let mut line = format!("L {address:08x} {:x}", words.len() * 4);
    for word in words {
        line.push_str(&format!(" {word:08x}"));
    }
    let _ = writeln!(dump.0, "{line}");
}

/// A type-2 packet: one word the command processor skips.
const TYPE2_FILLER: u32 = 0x8000_0000;

/// Copies the recorded words into the guest buffer and returns their size.
#[hle_export(lib = "gx2", name = "GX2EndDisplayList")]
pub(super) fn gx2_end_display_list(
    ctx: &mut HleContext<'_>,
    _address: u32,
) -> Result<u32, HleError> {
    let Some(mut list) = ctx.os.gx2.end_display_list() else {
        log::warn!("GX2EndDisplayList without a matching begin");
        return Ok(0);
    };
    // Padded to 32 bytes with type-2 fillers, as Cemu's `GX2Command_PadCurrentBuffer`.
    while list.words.len() % 8 != 0 {
        list.words.push(TYPE2_FILLER);
    }
    let bytes = 4 * list.words.len() as u32;
    if bytes > list.capacity {
        log::warn!("display list overflow: {bytes:#x} bytes in a {:#x}-byte buffer", list.capacity);
    }
    let count = list.words.len().min(list.capacity as usize / 4);
    // One bounds check for the whole list, then big-endian words straight into it; a list
    // across two regions goes word by word.
    let words = &list.words[..count];
    let written = match ctx.memory.slice_mut(list.address, count as u32 * 4) {
        Ok(out) => {
            for (bytes, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
                *bytes = word.to_be_bytes();
            }
            Ok(())
        }
        Err(_) => words
            .iter()
            .enumerate()
            .try_for_each(|(i, word)| ctx.memory.write_u32(list.address + 4 * i as u32, *word)),
    };
    dl_dump(list.address, words);
    ctx.os.gx2.recycle_display_list(list.words);
    written?;
    Ok(count as u32 * 4)
}

#[hle_export(lib = "gx2", name = "GX2GetDisplayListWriteStatus")]
fn gx2_get_display_list_write_status(ctx: &mut HleContext<'_>) -> bool {
    ctx.os.gx2.recording()
}

#[hle_export(lib = "gx2", name = "GX2GetCurrentDisplayList")]
fn gx2_get_current_display_list(
    ctx: &mut HleContext<'_>,
    address: u32,
    size: u32,
) -> Result<bool, HleError> {
    let Some((list, capacity)) = ctx.os.gx2.current_display_list() else { return Ok(false) };
    if address != 0 {
        ctx.memory.write_u32(address, list)?;
    }
    if size != 0 {
        ctx.memory.write_u32(size, capacity)?;
    }
    Ok(true)
}

#[hle_export(lib = "gx2", name = "GX2CallDisplayList")]
fn gx2_call_display_list(ctx: &mut HleContext<'_>, address: u32, size: u32) {
    ctx.os.gx2.emit(opcode::INDIRECT_BUFFER, &[physical(address), 0, size / 4]);
}

/// Bypasses the write gatherer: earlier commands must reach the GPU first.
#[hle_export(lib = "gx2", name = "GX2DirectCallDisplayList")]
pub(super) fn gx2_direct_call_display_list(
    ctx: &mut HleContext<'_>,
    address: u32,
    size: u32,
) -> Result<(), HleError> {
    ctx.os.gx2.emit(opcode::INDIRECT_BUFFER, &[physical(address), 0, size / 4]);
    if !ctx.os.gx2.recording() {
        flush(ctx)?;
    }
    Ok(())
}

#[hle_export(lib = "gx2", name = "GX2CopyDisplayList")]
fn gx2_copy_display_list(
    ctx: &mut HleContext<'_>,
    address: u32,
    size: u32,
) -> Result<(), HleError> {
    for i in 0..size / 4 {
        let word = ctx.memory.read_u32(address + 4 * i)?;
        ctx.os.gx2.push_raw(word);
    }
    Ok(())
}

const PATCH_FETCH_SHADER: u32 = 1;
const PATCH_VERTEX_SHADER: u32 = 2;
const PATCH_PIXEL_SHADER: u32 = 5;

/// `GX2ContextState::loadDL_size`.
const CONTEXT_LOAD_LIST_SIZE: u32 = 0x9804;
/// `GX2ContextState::loadDL_buffer`.
const CONTEXT_LOAD_LIST: u32 = 0x9E00;

pub const EXPORTS: &[HleExport] = &[
    GX2_FLUSH,
    GX2_DRAW_DONE,
    GX2_WAIT_FOR_VSYNC,
    GX2_WAIT_FOR_FLIP,
    GX2_WAIT_FOR_FREE_SCAN_BUFFER,
    GX2_SWAP_SCAN_BUFFERS,
    GX2_GET_SWAP_STATUS,
    GX2_SET_SWAP_INTERVAL,
    GX2_GET_SWAP_INTERVAL,
    GX2_SET_EVENT_CALLBACK,
    GX2_GET_EVENT_CALLBACK,
    GX2_GET_LAST_SUBMITTED_TIME_STAMP,
    GX2_GET_RETIRED_TIME_STAMP,
    GX2_WAIT_TIME_STAMP,
    GX2_SUBMIT_USER_TIME_STAMP,
    GX2_GPU_TIME_TO_CPU_TIME,
    GX2_SAMPLE_TOP_GPU_CYCLE,
    GX2_SAMPLE_BOTTOM_GPU_CYCLE,
    GX2_BEGIN_DISPLAY_LIST,
    GX2_BEGIN_DISPLAY_LIST_EX,
    GX2_END_DISPLAY_LIST,
    GX2_GET_DISPLAY_LIST_WRITE_STATUS,
    GX2_GET_CURRENT_DISPLAY_LIST,
    GX2_GET_CONTEXT_STATE_DISPLAY_LIST,
    GX2_CALL_DISPLAY_LIST,
    GX2_DIRECT_CALL_DISPLAY_LIST,
    GX2_COPY_DISPLAY_LIST,
    GX2_PATCH_DISPLAY_LIST,
    GX2_SET_DEFAULT_STATE,
    GX2_SETUP_CONTEXT_STATE_EX,
    GX2_SET_CONTEXT_STATE,
];

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;

mod display_list;
#[allow(unused_imports)]
pub(crate) use display_list::*;
