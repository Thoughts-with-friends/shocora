//! Small coreinit services: barriers, MMIO registers, the C runtime's locks,
//! fibers, `va_list` printing and thread queues.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ small system calls │   │ coreinit/system.rs       │   │ results            │
//! │                    │──►│ ──────────────────────── │──►│                    │
//! │                    │   │ misc. coreinit services  │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! A grab bag of small services: barriers, hardware registers, C runtime locks and similar.
//! Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;
use wiiu_memory::GuestPtr;

use super::{
    printf::{self, VarArgs},
    static_data,
    thread::{Reschedule, ThreadState, Wait, block, sync},
};
use crate::{
    hle::{HleContext, HleError},
    process::INTERNAL_LIBRARY,
};

/// Longest guest string read for formatting.
const MAX_STRING: u32 = 0x1000;

/// `OSEnableInterrupts`: returns the previous state, like `OSDisableInterrupts`.
#[hle_export(lib = "coreinit", name = "OSEnableInterrupts")]
fn os_enable_interrupts(ctx: &mut HleContext<'_>) -> bool {
    !std::mem::replace(super::thread::api::interrupts_disabled(ctx), false)
}

/// As Cemu: only ranges inside 0xE8000000..0xEC000000 count as valid.
#[hle_export(lib = "coreinit", name = "OSIsAddressRangeDCValid")]
fn os_is_address_range_dc_valid(_ctx: &mut HleContext<'_>, address: u32, size: u32) -> bool {
    const VALID: std::ops::Range<u32> = 0xE800_0000..0xEC00_0000;
    VALID.contains(&address) && VALID.contains(&address.wrapping_add(size).wrapping_sub(1))
}

/// The debugger never runs; the guest reads the shutdown reason as "none".
#[hle_export(lib = "coreinit", name = "OSGetCurrentContext")]
fn os_get_current_context(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.coreinit.threads.current
}

// ---- Thread queues ---------------------------------------------------------

/// `OSSleepThread`: restarts once `OSWakeupThread` has made the thread ready.
#[hle_export(lib = "coreinit", name = "OSSleepThread")]
fn os_sleep_thread(ctx: &mut HleContext<'_>, queue: u32) {
    let threads = &mut ctx.os.coreinit.threads;
    let woken = threads.current_mut().is_some_and(|t| t.woken_from_queue == Some(queue));
    if woken {
        if let Some(thread) = threads.current_mut() {
            thread.woken_from_queue = None;
        }
    } else {
        block(ctx, Wait::Cond(queue));
    }
}

#[hle_export(lib = "coreinit", name = "OSWakeupThread")]
fn os_wakeup_thread(ctx: &mut HleContext<'_>, queue: u32) {
    let threads = &mut ctx.os.coreinit.threads;
    for thread in threads.threads.values_mut() {
        if thread.state == ThreadState::Waiting(Wait::Cond(queue)) && thread.pending_cond.is_none()
        {
            thread.state = ThreadState::Ready;
            thread.woken_from_queue = Some(queue);
        }
    }
    threads.request(Reschedule::Priority);
}

/// Runs a suspended thread regardless of how many times it was suspended.
#[hle_export(lib = "coreinit", name = "OSContinueThread")]
fn os_continue_thread(ctx: &mut HleContext<'_>, thread: u32) {
    if let Some(record) = ctx.os.coreinit.threads.threads.get_mut(&thread) {
        record.suspend_count = 0;
        if record.state == ThreadState::Suspended {
            record.state = ThreadState::Ready;
        }
    }
    ctx.os.coreinit.threads.request(Reschedule::Priority);
}

// ---- Green Hills runtime locks ---------------------------------------------

/// As Cemu: the lock is an `OSMutex` taken from the default heap, its address kept in
/// the slot. r3 is left at the mutex, as Cemu's `OSInitMutex` leaves it.
#[hle_export(lib = "coreinit", name = "__ghs_mtx_init")]
fn ghs_mtx_init(ctx: &mut HleContext<'_>, slot: GuestPtr<u32>) -> Result<u32, HleError> {
    let mutex = super::mem::exp_api::default_heap_alloc(ctx, static_data::OS_MUTEX_SIZE, 8);
    slot.write(ctx.memory, mutex)?;
    if mutex != 0 {
        sync::init_guest_mutex(ctx, mutex, 0)?;
    }
    Ok(mutex)
}

#[hle_export(lib = "coreinit", name = "__ghs_mtx_dst")]
fn ghs_mtx_dst(ctx: &mut HleContext<'_>, slot: GuestPtr<u32>) -> Result<(), HleError> {
    let mutex = slot.read(ctx.memory)?;
    ctx.os.coreinit.threads.mutexes.remove(&mutex);
    if mutex != 0 {
        super::mem::exp_api::default_heap_free(ctx, mutex);
    }
    slot.write(ctx.memory, 0)?;
    Ok(())
}

#[hle_export(lib = "coreinit", name = "__ghs_mtx_lock")]
fn ghs_mtx_lock(ctx: &mut HleContext<'_>, slot: GuestPtr<u32>) -> Result<(), HleError> {
    let mutex = slot.read(ctx.memory)?;
    sync::lock(ctx, mutex);
    sync::sync_guest_mutex(ctx, mutex)
}

#[hle_export(lib = "coreinit", name = "__ghs_mtx_unlock")]
fn ghs_mtx_unlock(ctx: &mut HleContext<'_>, slot: GuestPtr<u32>) -> Result<(), HleError> {
    let mutex = slot.read(ctx.memory)?;
    sync::unlock(ctx, mutex);
    sync::sync_guest_mutex(ctx, mutex)
}

/// The lock slot of a `FILE` in `_iob`, as Cemu: `&_iob_lock[iob - _iob]`.
#[hle_export(lib = "coreinit", name = "__ghs_flock_ptr")]
const fn ghs_flock_ptr(_ctx: &mut HleContext<'_>, iob: u32) -> u32 {
    static_data::GHS_IOB_LOCK + 4 * (iob.wrapping_sub(static_data::GHS_IOB) / 16)
}

/// Sets up the C runtime's `FILE` table as Cemu's `PrepareGHSRuntime`: `stdin`, `stdout`
/// and `stderr` with their channels and per-file locks 0 to 2.
///
/// # Errors
/// Fails if the static data block is not mapped.
pub(crate) fn prepare_ghs_runtime(
    os: &mut crate::CafeOs,
    memory: &mut wiiu_memory::Memory,
) -> Result<(), wiiu_memory::MemoryError> {
    const FLAG_IN: u32 = 1;
    const FLAG_OUT: u32 = 2;
    let channel = |c: u32| c << 18;
    memory.write_u16(static_data::GHS_FOPEN_MAX, GHS_FOPEN_MAX as u16)?;
    memory.write_u32(static_data::GHS_ENVIRON, 0)?;
    memory.write_u32(static_data::GHS_ERRNO, 0)?;
    // Cemu sets the flags of stdout twice and leaves stderr without FLAG_OUT.
    let flags = [FLAG_IN | channel(0), FLAG_OUT | channel(1), channel(2)];
    for (i, flags) in (0_u32..).zip(flags) {
        memory.write_u32(static_data::GHS_IOB + 16 * i + 12, flags)?;
        memory.write_u32(static_data::GHS_IOB_LOCK + 4 * i, i)?;
        os.coreinit.ghs_flock_used[0] |= 1 << i;
    }
    Ok(())
}

/// Per-file locks, as Cemu's `GHS_FOPEN_MAX`.
const GHS_FOPEN_MAX: u32 = 100;
/// The thread's `errno` (`OSContext::ghs_errno`).
const THREAD_GHS_ERRNO: u32 = 0x300;
/// Exception-handling globals in the thread's C runtime block (`crt_t` at +0x3A0).
const THREAD_EH_GLOBALS: u32 = 0x408;
const THREAD_EH_MEM_MANAGE: u32 = 0x40C;
const THREAD_EH_STORE_GLOBALS: u32 = 0x430;
const THREAD_EH_STORE_GLOBALS_TDEH: u32 = 0x448;

/// The running thread's `errno`, or the shared one outside a thread.
fn errno_address(ctx: &HleContext<'_>) -> Option<u32> {
    let thread = ctx.os.coreinit.threads.current;
    (thread != 0).then_some(thread + THREAD_GHS_ERRNO)
}

#[hle_export(lib = "coreinit", name = "__gh_set_errno")]
fn gh_set_errno(ctx: &mut HleContext<'_>, value: u32) -> Result<(), HleError> {
    set_errno(ctx, value)
}

/// Sets the running thread's `errno` (Cemu's `coreinit::__gh_set_errno`).
///
/// # Errors
/// Fails if the thread's block cannot be written.
pub(crate) fn set_errno(ctx: &mut HleContext<'_>, value: u32) -> Result<(), HleError> {
    match errno_address(ctx) {
        Some(address) => ctx.memory.write_u32(address, value)?,
        None => ctx.os.coreinit.errno = value,
    }
    Ok(())
}

#[hle_export(lib = "coreinit", name = "__gh_get_errno")]
fn gh_get_errno(ctx: &mut HleContext<'_>) -> Result<u32, HleError> {
    get_errno(ctx)
}

/// The running thread's `errno` (Cemu's `coreinit::__gh_get_errno`).
///
/// # Errors
/// Fails if the thread's block cannot be read.
pub(crate) fn get_errno(ctx: &HleContext<'_>) -> Result<u32, HleError> {
    match errno_address(ctx) {
        Some(address) => Ok(ctx.memory.read_u32(address)?),
        None => Ok(ctx.os.coreinit.errno),
    }
}

#[hle_export(lib = "coreinit", name = "__gh_errno_ptr")]
fn gh_errno_ptr(ctx: &mut HleContext<'_>) -> u32 {
    errno_address(ctx).unwrap_or(0)
}

#[hle_export(lib = "coreinit", name = "__get_eh_init_block")]
fn get_eh_init_block(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

/// `offset` inside the running thread, or 0 outside a thread.
fn in_thread(ctx: &HleContext<'_>, offset: u32) -> u32 {
    let thread = ctx.os.coreinit.threads.current;
    if thread == 0 { 0 } else { thread + offset }
}

#[hle_export(lib = "coreinit", name = "__get_eh_globals")]
fn get_eh_globals(ctx: &mut HleContext<'_>) -> Result<u32, HleError> {
    match in_thread(ctx, THREAD_EH_GLOBALS) {
        0 => Ok(0),
        address => Ok(ctx.memory.read_u32(address)?),
    }
}

#[hle_export(lib = "coreinit", name = "__get_eh_mem_manage")]
fn get_eh_mem_manage(ctx: &mut HleContext<'_>) -> u32 {
    in_thread(ctx, THREAD_EH_MEM_MANAGE)
}

#[hle_export(lib = "coreinit", name = "__get_eh_store_globals")]
fn get_eh_store_globals(ctx: &mut HleContext<'_>) -> u32 {
    in_thread(ctx, THREAD_EH_STORE_GLOBALS)
}

#[hle_export(lib = "coreinit", name = "__get_eh_store_globals_tdeh")]
fn get_eh_store_globals_tdeh(ctx: &mut HleContext<'_>) -> u32 {
    in_thread(ctx, THREAD_EH_STORE_GLOBALS_TDEH)
}

/// The lock key of per-file lock `index`.
const fn flock_key(index: u32) -> Option<u32> {
    if index >= GHS_FOPEN_MAX {
        return None;
    }
    Some(static_data::GHS_FLOCK_MUTEXES + static_data::OS_MUTEX_SIZE * index)
}

/// `__ghs_flock_create(flock)`: takes a free per-file lock and writes its index.
#[hle_export(lib = "coreinit", name = "__ghs_flock_create")]
fn ghs_flock_create(ctx: &mut HleContext<'_>, flock: u32) -> Result<(), HleError> {
    let used = &mut ctx.os.coreinit.ghs_flock_used;
    let Some(index) = (0..GHS_FOPEN_MAX).find(|&i| used[i as usize / 64] & (1 << (i % 64)) == 0)
    else {
        log::warn!("__ghs_flock_create: no lock available");
        return Ok(());
    };
    used[index as usize / 64] |= 1 << (index % 64);
    if let Some(key) = flock_key(index) {
        ctx.os.coreinit.threads.mutexes.remove(&key);
    }
    ctx.memory.write_u32(flock, index)?;
    Ok(())
}

#[hle_export(lib = "coreinit", name = "__ghs_flock_destroy")]
fn ghs_flock_destroy(ctx: &mut HleContext<'_>, index: u32) {
    if index < GHS_FOPEN_MAX {
        ctx.os.coreinit.ghs_flock_used[index as usize / 64] &= !(1 << (index % 64));
    }
}

#[hle_export(lib = "coreinit", name = "__ghs_flock_file")]
fn ghs_flock_file(ctx: &mut HleContext<'_>, index: u32) -> Result<(), HleError> {
    if let Some(key) = flock_key(index) {
        sync::lock(ctx, key);
        sync::sync_guest_mutex(ctx, key)?;
    }
    Ok(())
}

#[hle_export(lib = "coreinit", name = "__ghs_funlock_file")]
fn ghs_funlock_file(ctx: &mut HleContext<'_>, index: u32) -> Result<(), HleError> {
    if let Some(key) = flock_key(index) {
        sync::unlock(ctx, key);
        sync::sync_guest_mutex(ctx, key)?;
    }
    Ok(())
}

// ---- Fibers ----------------------------------------------------------------

/// `OSSwitchFiberEx`: calls `function` on `stack`; returning switches back.
#[hle_export(lib = "coreinit", name = "OSSwitchFiberEx")]
fn os_switch_fiber_ex(
    ctx: &mut HleContext<'_>,
    arg0: u32,
    arg1: u32,
    arg2: u32,
    arg3: u32,
    function: u32,
    stack: u32,
) -> Result<(), HleError> {
    let stub = ctx.os.registry.function_stub(INTERNAL_LIBRARY, FIBER_RETURN.name);
    ctx.os.registry.commit(ctx.memory)?;
    let me = ctx.os.coreinit.threads.current;
    ctx.os.coreinit.fibers.entry(me).or_default().push((ctx.cpu.gpr[1], ctx.cpu.lr));
    ctx.cpu.gpr[1] = (stack & !0xF).wrapping_sub(0x10);
    ctx.memory.write_u32(ctx.cpu.gpr[1], 0)?;
    ctx.cpu.gpr[3] = arg0;
    ctx.cpu.gpr[4] = arg1;
    ctx.cpu.gpr[5] = arg2;
    ctx.cpu.gpr[6] = arg3;
    ctx.cpu.lr = stub;
    ctx.cpu.pc = function;
    Ok(())
}

#[hle_export(lib = "coreinit", name = "OSSwitchFiber")]
fn os_switch_fiber(ctx: &mut HleContext<'_>, function: u32, stack: u32) -> Result<(), HleError> {
    os_switch_fiber_ex(ctx, 0, 0, 0, 0, function, stack)
}

/// The fiber's function returned: back to the caller of `OSSwitchFiberEx`.
#[hle_export(lib = "shocora", name = "__shocora_FiberReturn")]
fn fiber_return(ctx: &mut HleContext<'_>) -> Result<(), HleError> {
    let me = ctx.os.coreinit.threads.current;
    let (stack, lr) = ctx
        .os
        .coreinit
        .fibers
        .get_mut(&me)
        .and_then(Vec::pop)
        .ok_or_else(|| HleError::Fatal("fiber returned with no caller".into()))?;
    ctx.cpu.gpr[1] = stack;
    ctx.cpu.lr = lr;
    Ok(())
}

// ---- va_list printing ------------------------------------------------------

/// A guest `va_list` (SysV PowerPC): register save area plus overflow area.
struct VaList<'c, 'a> {
    ctx: &'c HleContext<'a>,
    gpr: u32,
    fpr: u32,
    overflow: u32,
    save_area: u32,
}

impl VarArgs for VaList<'_, '_> {
    fn next_int(&mut self) -> Result<u32, HleError> {
        if self.gpr < 8 {
            self.gpr += 1;
            return Ok(self.ctx.memory.read_u32(self.save_area + 4 * (self.gpr - 1))?);
        }
        self.overflow += 4;
        Ok(self.ctx.memory.read_u32(self.overflow - 4)?)
    }

    fn next_long(&mut self) -> Result<u64, HleError> {
        if self.gpr % 2 == 1 {
            self.gpr += 1;
        }
        if self.gpr < 7 {
            self.gpr += 2;
            let high = self.ctx.memory.read_u32(self.save_area + 4 * (self.gpr - 2))?;
            let low = self.ctx.memory.read_u32(self.save_area + 4 * (self.gpr - 1))?;
            return Ok((u64::from(high) << 32) | u64::from(low));
        }
        self.overflow = self.overflow.next_multiple_of(8) + 8;
        Ok(self.ctx.memory.read_u64(self.overflow - 8)?)
    }

    fn next_double(&mut self) -> Result<f64, HleError> {
        if self.fpr < 8 {
            self.fpr += 1;
            return Ok(self.ctx.memory.read_f64(self.save_area + 8 * 4 + 8 * (self.fpr - 1))?);
        }
        self.overflow = self.overflow.next_multiple_of(8) + 8;
        Ok(self.ctx.memory.read_f64(self.overflow - 8)?)
    }

    fn string_at(&mut self, address: u32) -> Result<String, HleError> {
        Ok(self.ctx.memory.read_c_string(address, MAX_STRING)?)
    }
}

fn format_va_list(ctx: &HleContext<'_>, format: u32, list: u32) -> Result<String, HleError> {
    let text = ctx.memory.read_c_string(format, MAX_STRING)?;
    let mut args = VaList {
        ctx,
        gpr: u32::from(ctx.memory.read_u8(list)?),
        fpr: u32::from(ctx.memory.read_u8(list + 1)?),
        overflow: ctx.memory.read_u32(list + 4)?,
        save_area: ctx.memory.read_u32(list + 8)?,
    };
    printf::format(&text, &mut args)
}

#[hle_export(lib = "coreinit", name = "OSVReport")]
fn os_v_report(ctx: &mut HleContext<'_>, format: u32, list: u32) -> Result<(), HleError> {
    let text = format_va_list(ctx, format, list)?;
    ctx.os.print(text);
    Ok(())
}

/// `COSVReport(module, level, format, list)`.
#[hle_export(lib = "coreinit", name = "COSVReport")]
fn cos_v_report(
    ctx: &mut HleContext<'_>,
    _module: u32,
    _level: u32,
    format: u32,
    list: u32,
) -> Result<(), HleError> {
    let text = format_va_list(ctx, format, list)?;
    ctx.os.print(text);
    Ok(())
}

#[hle_export(lib = "coreinit", name = "COSWarn")]
fn cos_warn(
    ctx: &mut HleContext<'_>,
    _module: u32,
    format: u32,
    va: crate::hle::VaStart,
) -> Result<(), HleError> {
    let text = format_va_start(ctx, format, va)?;
    ctx.os.print(text);
    Ok(())
}

/// `OSLogPrintf(a, b, c, format, ...)`, prefixed as Cemu does.
#[hle_export(lib = "coreinit", name = "OSLogPrintf")]
fn os_log_printf(
    ctx: &mut HleContext<'_>,
    a: i32,
    b: i32,
    c: i32,
    format: u32,
    va: crate::hle::VaStart,
) -> Result<(), HleError> {
    let text = format_va_start(ctx, format, va)?;
    ctx.os.print(format!("[OSLogPrintf-{a}-{b}-{c}] {text}"));
    Ok(())
}

#[hle_export(lib = "coreinit", name = "__OSGetProcessSDKVersion")]
fn os_get_process_sdk_version(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.sdk_version
}

/// Drivers are not run here (Cemu stubs these too).
#[hle_export(lib = "coreinit", name = "OSDriver_Register")]
fn os_driver_register(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

#[hle_export(lib = "coreinit", name = "OSDriver_Deregister")]
fn os_driver_deregister(_ctx: &mut HleContext<'_>, _module: u32, _driver: i32) -> u32 {
    0
}

/// `format` with the variadic arguments that follow the fixed ones.
fn format_va_start(
    ctx: &HleContext<'_>,
    format: u32,
    va: crate::hle::VaStart,
) -> Result<String, HleError> {
    struct Args<'c, 'a>(crate::hle::ArgReader, &'c HleContext<'a>);
    impl VarArgs for Args<'_, '_> {
        fn next_int(&mut self) -> Result<u32, HleError> {
            self.0.next_u32(self.1)
        }
        fn next_long(&mut self) -> Result<u64, HleError> {
            self.0.next_u64(self.1)
        }
        fn next_double(&mut self) -> Result<f64, HleError> {
            self.0.next_f64(self.1)
        }
        fn string_at(&mut self, address: u32) -> Result<String, HleError> {
            Ok(self.1.memory.read_c_string(address, MAX_STRING)?)
        }
    }
    let text = ctx.memory.read_c_string(format, MAX_STRING)?;
    printf::format(&text, &mut Args(va.0, ctx))
}

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    #[test]
    fn v_report_reads_the_save_area() {
        let mut env = TestEnv::new();
        let (list, save, format) = (SCRATCH, SCRATCH + 0x100, SCRATCH + 0x200);
        env.memory.write_u8(list, 1).unwrap();
        env.memory.write_u32(list + 8, save).unwrap();
        env.memory.write_u32(save + 4, 42).unwrap();
        env.memory.write_c_string(format, "x=%d").unwrap();
        env.call("coreinit", "OSVReport", &[format, list]);
        assert_eq!(env.os.console, ["x=42"]);
    }

    #[test]
    fn va_list_overflows_to_the_stack_area() {
        let mut env = TestEnv::new();
        let (list, overflow, format) = (SCRATCH, SCRATCH + 0x100, SCRATCH + 0x200);
        env.memory.write_u8(list, 8).unwrap();
        env.memory.write_u32(list + 4, overflow).unwrap();
        env.memory.write_u32(overflow, 7).unwrap();
        env.memory.write_c_string(format, "%d").unwrap();
        env.call("coreinit", "OSVReport", &[format, list]);
        assert_eq!(env.os.console, ["7"]);
    }
}
