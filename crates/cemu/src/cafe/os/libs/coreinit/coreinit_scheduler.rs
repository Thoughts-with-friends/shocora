//! Port of `src/Cafe/OS/libs/coreinit/coreinit_Scheduler.cpp`.
//!
//! The scheduler lock is taken and released by separate calls, so it is a raw lock. Cemu uses a
//! Windows `CRITICAL_SECTION` (a recursive pthread mutex elsewhere); `parking_lot`'s reentrant raw
//! mutex behaves the same.
use crate::cafe::hw::espresso::interpreter::ppc_interpreter_main::ppc_interpreter_get_current_instance;
use crate::cafe::os::common::os_util::MEMPTR;
use crate::cafe_export_register;
use crate::cemu::logging::cemu_logging::LogType;
use lock_api::RawReentrantMutex;
use std::cell::Cell;

thread_local! {
    /// `s_schedulerLockCount`
    static S_SCHEDULER_LOCK_COUNT: Cell<i32> = const { Cell::new(0) };
}

/// `s_csSchedulerLock`
static S_CS_SCHEDULER_LOCK: RawReentrantMutex<parking_lot::RawMutex, parking_lot::RawThreadId> =
    RawReentrantMutex::INIT;

fn add_count(d: i32) -> i32 {
    S_SCHEDULER_LOCK_COUNT.with(|c| {
        let v = c.get().wrapping_add(d);
        c.set(v);
        v
    })
}

/// `__OSLockScheduler`
pub fn __OSLockScheduler(_obj: MEMPTR) {
    S_CS_SCHEDULER_LOCK.lock();
    let n = add_count(1);
    debug_assert!(n <= 1, "scheduler lock does not allow recursion");
}

/// `__OSHasSchedulerLock`
pub fn __OSHasSchedulerLock() -> bool {
    S_SCHEDULER_LOCK_COUNT.with(Cell::get) > 0
}

/// `__OSTryLockScheduler`
pub fn __OSTryLockScheduler(_obj: MEMPTR) -> bool {
    if S_CS_SCHEDULER_LOCK.try_lock() {
        add_count(1);
        return true;
    }
    false
}

/// `__OSUnlockScheduler`
pub fn __OSUnlockScheduler(_obj: MEMPTR) {
    let n = add_count(-1);
    debug_assert!(n >= 0);
    // SAFETY: the calling thread holds the lock (`__OSLockScheduler` / `__OSTryLockScheduler`)
    unsafe { S_CS_SCHEDULER_LOCK.unlock() };
}

/// `OSIsInterruptEnabled`
pub fn OSIsInterruptEnabled() -> u32 {
    let h = ppc_interpreter_get_current_instance();
    if h.is_null() {
        return 0;
    }
    // SAFETY: the calling thread's PPC instance
    unsafe { (*h).core_interrupt_mask }
}

/// `OSDisableInterrupts`: disables interrupts and scheduling
pub fn OSDisableInterrupts() -> u32 {
    let h = ppc_interpreter_get_current_instance();
    if h.is_null() {
        return 0;
    }
    // SAFETY: as above
    let hCPU = unsafe { &mut *h };
    let prevInterruptMask = hCPU.core_interrupt_mask;
    if hCPU.core_interrupt_mask != 0 {
        // we have no efficient method to turn off scheduling completely, so instead we just
        // increase the remaining cycles
        if hCPU.remaining_cycles >= 0x4000_0000 {
            cemu_log!(
                LogType::Force,
                "OSDisableInterrupts(): Warning - Interrupts already disabled but the mask was still set? remCycles {:08x} LR {:08x}",
                hCPU.remaining_cycles,
                hCPU.spr.LR
            );
        }
        hCPU.remaining_cycles = hCPU.remaining_cycles.wrapping_add(0x4000_0000);
    }
    hCPU.core_interrupt_mask = 0;
    prevInterruptMask
}

/// `OSRestoreInterrupts`
pub fn OSRestoreInterrupts(interruptMask: u32) -> u32 {
    let h = ppc_interpreter_get_current_instance();
    if h.is_null() {
        return 0;
    }
    // SAFETY: as above
    let hCPU = unsafe { &mut *h };
    let prevInterruptMask = hCPU.core_interrupt_mask;
    if hCPU.core_interrupt_mask == 0 && interruptMask != 0 {
        hCPU.remaining_cycles = hCPU.remaining_cycles.wrapping_sub(0x4000_0000);
    }
    hCPU.core_interrupt_mask = interruptMask;
    prevInterruptMask
}

/// `OSEnableInterrupts` (Cemu does not check for a missing instance here)
pub fn OSEnableInterrupts() -> u32 {
    let h = ppc_interpreter_get_current_instance();
    assert!(!h.is_null());
    // SAFETY: as above
    let prevInterruptMask = unsafe { (*h).core_interrupt_mask };
    OSRestoreInterrupts(1);
    prevInterruptMask
}

/// `coreinit::InitializeSchedulerLock` (the lock itself is statically initialized)
pub fn InitializeSchedulerLock() {
    cafe_export_register!("coreinit", __OSLockScheduler, LogType::Placeholder);
    cafe_export_register!("coreinit", __OSUnlockScheduler, LogType::Placeholder);

    cafe_export_register!("coreinit", OSDisableInterrupts, LogType::CoreinitThread);
    cafe_export_register!("coreinit", OSEnableInterrupts, LogType::CoreinitThread);
    cafe_export_register!("coreinit", OSRestoreInterrupts, LogType::CoreinitThread);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::hw::espresso::interpreter::ppc_interpreter_main::ppc_interpreter_set_current_instance;
    use crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t;

    #[test]
    fn interrupts_shift_remaining_cycles() {
        let mut cpu = PPCInterpreter_t {
            core_interrupt_mask: 1,
            remaining_cycles: 100,
            ..PPCInterpreter_t::default()
        };
        ppc_interpreter_set_current_instance(&raw mut cpu);
        assert_eq!(OSDisableInterrupts(), 1);
        assert_eq!(cpu.remaining_cycles, 100 + 0x4000_0000);
        assert_eq!(OSRestoreInterrupts(1), 0);
        assert_eq!(cpu.remaining_cycles, 100);
        ppc_interpreter_set_current_instance(std::ptr::null_mut());
        assert_eq!(OSDisableInterrupts(), 0);
    }

    #[test]
    fn lock_count() {
        __OSLockScheduler(MEMPTR(0));
        assert!(__OSHasSchedulerLock());
        __OSUnlockScheduler(MEMPTR(0));
        assert!(!__OSHasSchedulerLock());
    }
}
