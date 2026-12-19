//! Port of `src/Cafe/OS/libs/coreinit/coreinit_Spinlock.h` / `coreinit_Spinlock.cpp`.
use super::coreinit_scheduler::{
    __OSLockScheduler, __OSUnlockScheduler, OSDisableInterrupts, OSIsInterruptEnabled,
    OSRestoreInterrupts,
};
use super::coreinit_thread::{
    __CemuIsMulticoreMode, __OSUpdateThreadEffectivePriority, OSGetCurrentThread, OSYieldThread,
    thread_mut,
};
use super::coreinit_time::{EspressoTime, OSGetSystemTime};
use crate::cafe::hw::mmu::mmu::{MPTR, memory_get_virtual_offset_from_pointer};
use crate::cafe::os::common::os_util::MEMPTR;
use crate::cafe_export_register;
use crate::cemu::logging::cemu_logging::LogType;
use crate::common::betype::uint32be;
use std::sync::atomic::{AtomicU32, Ordering};

/// `OSSpinLock`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSSpinLock {
    /* +0x00 */ pub ownerThread: uint32be,
    /* +0x04 */ pub userData: uint32be,
    /* +0x08 */ pub count: uint32be,
    /* +0x0C */ pub interruptMask: uint32be,
}
const _: () = assert!(size_of::<OSSpinLock>() == 0x10);

/// `ownerThread.atomic_compare_exchange(expected, desired)` on the big endian guest pointer
fn owner_cas(spinlock: *mut OSSpinLock, expected: MPTR, desired: MPTR) -> bool {
    // SAFETY: `ownerThread` is the first, 4 byte aligned member of a guest spinlock
    let owner = unsafe { AtomicU32::from_ptr(spinlock.cast::<u32>()) };
    owner
        .compare_exchange(expected.swap_bytes(), desired.swap_bytes(), Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

fn owner(spinlock: *mut OSSpinLock) -> MPTR {
    // SAFETY: as in `owner_cas`
    unsafe { AtomicU32::from_ptr(spinlock.cast::<u32>()) }.load(Ordering::Acquire).swap_bytes()
}

/// # Safety
/// `spinlock` points to a guest spinlock
unsafe fn sl<'a>(spinlock: *mut OSSpinLock) -> &'a mut OSSpinLock {
    // SAFETY: as documented
    unsafe { &mut *spinlock }
}

/// `__OSBoostThread`
pub fn __OSBoostThread(thread: MPTR) {
    __OSLockScheduler(MEMPTR(0));
    // SAFETY: the current thread, under the scheduler lock
    let thread = unsafe { thread_mut(thread) };
    thread.stateFlags |= 0x20000;
    thread.context.boostCount.set(thread.context.boostCount.value().wrapping_add(1));
    __OSUpdateThreadEffectivePriority(thread); // sets thread->effectivePriority to zero since boostCount != 0
    __OSUnlockScheduler(MEMPTR(0));
}

/// `__OSDeboostThread`
pub fn __OSDeboostThread(thread: MPTR) {
    __OSLockScheduler(MEMPTR(0));
    // SAFETY: as above
    let thread = unsafe { thread_mut(thread) };
    debug_assert!(thread.context.boostCount.value() != 0);
    thread.context.boostCount.set(thread.context.boostCount.value().wrapping_sub(1));
    if thread.context.boostCount.value() == 0 {
        thread.stateFlags &= !0x20000;
        __OSUpdateThreadEffectivePriority(thread);
        // todo - reschedule if lower priority than other threads on current core?
    }
    __OSUnlockScheduler(MEMPTR(0));
}

/// `OSInitSpinLock`
pub fn OSInitSpinLock(spinlock: MPTR) {
    let spinlock = p(spinlock);
    // SAFETY: a guest spinlock
    let s = unsafe { sl(spinlock) };
    s.userData.set(memory_get_virtual_offset_from_pointer(spinlock.cast()));
    s.ownerThread.set(0);
    s.count.set(0);
    s.interruptMask.set(1);
}

fn add_count(spinlock: *mut OSSpinLock, d: u32) {
    // SAFETY: a guest spinlock owned by the current thread
    let s = unsafe { sl(spinlock) };
    s.count.set(s.count.value().wrapping_add(d));
}

/// `OSAcquireSpinLock`
pub fn OSAcquireSpinLock(spinlock: MPTR) -> bool {
    let spinlock = p(spinlock);
    let currentThread = OSGetCurrentThread();
    if owner(spinlock) == currentThread {
        add_count(spinlock, 1);
        return true;
    }
    // loop until lock acquired
    while !owner_cas(spinlock, 0, currentThread) {
        OSYieldThread();
    }
    __OSBoostThread(currentThread);
    true
}

/// `OSTryAcquireSpinLock`
pub fn OSTryAcquireSpinLock(spinlock: MPTR) -> bool {
    let spinlock = p(spinlock);
    let currentThread = OSGetCurrentThread();
    if owner(spinlock) == currentThread {
        add_count(spinlock, 1);
        return true;
    }
    // try acquire once
    if !owner_cas(spinlock, 0, currentThread) {
        return false;
    }
    __OSBoostThread(currentThread);
    true
}

fn timeout_value(timeout: u64) -> u64 {
    debug_assert!(timeout.wrapping_shr(63) == 0); // negative?
    OSGetSystemTime().wrapping_add(EspressoTime::ConvertNsToTimerTicks(timeout).cast_unsigned())
}

/// `OSTryAcquireSpinLockWithTimeout` (used by CoD: Ghosts)
pub fn OSTryAcquireSpinLockWithTimeout(spinlock: MPTR, timeout: u64) -> bool {
    let spinlock = p(spinlock);
    let currentThread = OSGetCurrentThread();
    if owner(spinlock) == currentThread {
        add_count(spinlock, 1);
        return true;
    }
    // loop until lock acquired or timeout occurred
    let timeoutValue = timeout_value(timeout);
    while !owner_cas(spinlock, 0, currentThread) {
        OSYieldThread();
        if OSGetSystemTime() >= timeoutValue {
            return false;
        }
    }
    __OSBoostThread(currentThread);
    true
}

/// `OSReleaseSpinLock`
pub fn OSReleaseSpinLock(spinlock: MPTR) -> bool {
    let spinlock = p(spinlock);
    let currentThread = OSGetCurrentThread();
    debug_assert!(owner(spinlock) == currentThread);
    // SAFETY: a guest spinlock owned by the current thread
    let s = unsafe { sl(spinlock) };
    if s.count.value() != 0 {
        s.count.set(s.count.value().wrapping_sub(1));
        return true;
    }
    // release spinlock
    while !owner_cas(spinlock, currentThread, 0) {}
    __OSDeboostThread(currentThread);
    true
}

/// `OSUninterruptibleSpinLock_Acquire` (frequently used by VC DS)
pub fn OSUninterruptibleSpinLock_Acquire(spinlock: MPTR) -> bool {
    let spinlock = p(spinlock);
    let currentThread = OSGetCurrentThread();
    debug_assert!(currentThread != 0);
    if owner(spinlock) == currentThread {
        add_count(spinlock, 1);
        return true;
    }
    // loop until lock acquired
    if __CemuIsMulticoreMode() {
        while !owner_cas(spinlock, 0, currentThread) {
            std::hint::spin_loop();
        }
    } else {
        // we are in single-core mode and the lock will never be released unless we let other
        // threads resume work. To avoid an infinite loop we have no choice but to yield the thread
        // even it is in an uninterruptible state
        static LOG_ONCE: std::sync::Once = std::sync::Once::new();
        if OSIsInterruptEnabled() == 0 {
            LOG_ONCE.call_once(|| {
                cemu_log!(
                LogType::APIErrors,
                "OSUninterruptibleSpinLock_Acquire(): Lock is occupied which requires a wait but current thread is already in an uninterruptible state (Avoid cascaded OSDisableInterrupts and/or OSUninterruptibleSpinLock)"
                );
            });
        }
        while !owner_cas(spinlock, 0, currentThread) {
            OSYieldThread();
        }
    }
    __OSBoostThread(currentThread);
    let mask = OSDisableInterrupts();
    // SAFETY: now owned by the current thread
    unsafe { sl(spinlock) }.interruptMask.set(mask);
    debug_assert!(owner(spinlock) == currentThread);
    true
}

/// `OSUninterruptibleSpinLock_TryAcquire`
pub fn OSUninterruptibleSpinLock_TryAcquire(spinlock: MPTR) -> bool {
    let spinlock = p(spinlock);
    let currentThread = OSGetCurrentThread();
    if owner(spinlock) == currentThread {
        add_count(spinlock, 1);
        return true;
    }
    // try acquire once
    if !owner_cas(spinlock, 0, currentThread) {
        return false;
    }
    __OSBoostThread(currentThread);
    let mask = OSDisableInterrupts();
    // SAFETY: now owned by the current thread
    unsafe { sl(spinlock) }.interruptMask.set(mask);
    true
}

/// `OSUninterruptibleSpinLock_TryAcquireWithTimeout`
pub fn OSUninterruptibleSpinLock_TryAcquireWithTimeout(spinlock: MPTR, timeout: u64) -> bool {
    let spinlock = p(spinlock);
    let currentThread = OSGetCurrentThread();
    if owner(spinlock) == currentThread {
        add_count(spinlock, 1);
        return true;
    }
    // loop until lock acquired or timeout occurred
    let timeoutValue = timeout_value(timeout);
    while !owner_cas(spinlock, 0, currentThread) {
        OSYieldThread();
        if OSGetSystemTime() >= timeoutValue {
            return false;
        }
    }
    __OSBoostThread(currentThread);
    let mask = OSDisableInterrupts();
    // SAFETY: now owned by the current thread
    unsafe { sl(spinlock) }.interruptMask.set(mask);
    true
}

/// `OSUninterruptibleSpinLock_Release`
pub fn OSUninterruptibleSpinLock_Release(spinlock: MPTR) -> bool {
    let spinlock = p(spinlock);
    let currentThread = OSGetCurrentThread();
    debug_assert!(owner(spinlock) == currentThread);
    // SAFETY: a guest spinlock owned by the current thread
    let s = unsafe { sl(spinlock) };
    if s.count.value() != 0 {
        s.count.set(s.count.value().wrapping_sub(1));
        return true;
    }
    // release spinlock
    OSRestoreInterrupts(s.interruptMask.value());
    s.interruptMask.set(1);
    while !owner_cas(spinlock, currentThread, 0) {}
    __OSDeboostThread(currentThread);
    true
}

fn p(spinlock: MPTR) -> *mut OSSpinLock {
    crate::cafe::hw::mmu::mmu::memory_get_pointer_from_virtual_offset(spinlock).cast()
}

mod exports {
    use super::MEMPTR;

    pub fn OSInitSpinLock(s: MEMPTR) {
        super::OSInitSpinLock(s.0);
    }
    pub fn OSAcquireSpinLock(s: MEMPTR) -> bool {
        super::OSAcquireSpinLock(s.0)
    }
    pub fn OSTryAcquireSpinLock(s: MEMPTR) -> bool {
        super::OSTryAcquireSpinLock(s.0)
    }
    pub fn OSTryAcquireSpinLockWithTimeout(s: MEMPTR, timeout: u64) -> bool {
        super::OSTryAcquireSpinLockWithTimeout(s.0, timeout)
    }
    pub fn OSReleaseSpinLock(s: MEMPTR) -> bool {
        super::OSReleaseSpinLock(s.0)
    }
    pub fn OSUninterruptibleSpinLock_Acquire(s: MEMPTR) -> bool {
        super::OSUninterruptibleSpinLock_Acquire(s.0)
    }
    pub fn OSUninterruptibleSpinLock_TryAcquire(s: MEMPTR) -> bool {
        super::OSUninterruptibleSpinLock_TryAcquire(s.0)
    }
    pub fn OSUninterruptibleSpinLock_TryAcquireWithTimeout(s: MEMPTR, timeout: u64) -> bool {
        super::OSUninterruptibleSpinLock_TryAcquireWithTimeout(s.0, timeout)
    }
    pub fn OSUninterruptibleSpinLock_Release(s: MEMPTR) -> bool {
        super::OSUninterruptibleSpinLock_Release(s.0)
    }
}

/// `coreinit::InitializeSpinlock`
pub fn InitializeSpinlock() {
    cafe_export_register!("coreinit", exports::OSInitSpinLock, LogType::Placeholder);
    cafe_export_register!("coreinit", exports::OSAcquireSpinLock, LogType::Placeholder);
    cafe_export_register!("coreinit", exports::OSTryAcquireSpinLock, LogType::Placeholder);
    cafe_export_register!("coreinit", exports::OSTryAcquireSpinLockWithTimeout, LogType::Placeholder);
    cafe_export_register!("coreinit", exports::OSReleaseSpinLock, LogType::Placeholder);

    cafe_export_register!("coreinit", exports::OSUninterruptibleSpinLock_Acquire, LogType::Placeholder);
    cafe_export_register!("coreinit", exports::OSUninterruptibleSpinLock_TryAcquire, LogType::Placeholder);
    cafe_export_register!(
        "coreinit",
        exports::OSUninterruptibleSpinLock_TryAcquireWithTimeout,
        LogType::Placeholder
    );
    cafe_export_register!("coreinit", exports::OSUninterruptibleSpinLock_Release, LogType::Placeholder);
}
