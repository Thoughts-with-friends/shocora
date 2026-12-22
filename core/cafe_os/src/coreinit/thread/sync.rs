//! Mutexes, spinlocks, condition variables, events, semaphores and rendezvous.
//!
//! Lock ownership lives in [`Scheduler::mutexes`](super::Scheduler::mutexes);
//! event and semaphore counters live in guest memory where games can see them.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ lock/wait/signal   │   │ coreinit/thread/sync.rs  │   │ threads            │
//! │                    │──►│ ──────────────────────── │──►│ woken/blocked      │
//! │                    │   │ locks, events,           │   │                    │
//! │                    │   │ semaphores               │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The tools threads use to wait for each other: mutexes, condition variables, events,
//! semaphores. Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use super::{
    Reschedule, ThreadState, Wait, block,
    scheduler::{MutexState, PendingCond},
};
use crate::hle::{HleContext, HleError};

/// Key of the Green Hills C runtime's global lock (not a guest address).
const GHS_LOCK_KEY: u32 = 0xFFFF_FFF0;

mod offset {
    pub const EVENT_STATE: u32 = 0x0C;
    pub const EVENT_MODE: u32 = 0x20;
    pub const SEMAPHORE_COUNT: u32 = 0x0C;
}

const EVENT_MAGIC: u32 = 0x6556_6E54; // "eVnT"
const SEMAPHORE_MAGIC: u32 = 0x734D_5048; // "sMPH"
/// `OS_EVENT_MODE_AUTO`: a successful wait resets the event.
const EVENT_MODE_AUTO: u32 = 1;

/// Outcome of trying to take a lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lock {
    Acquired,
    Contended,
}

fn try_lock(ctx: &mut HleContext<'_>, key: u32) -> Lock {
    let me = ctx.os.coreinit.threads.current;
    let state = ctx.os.coreinit.threads.mutexes.entry(key).or_insert(MutexState::FREE);
    if state.count == 0 {
        state.take(me, 1);
        Lock::Acquired
    } else if state.owner == me {
        state.count += 1;
        Lock::Acquired
    } else {
        Lock::Contended
    }
}

pub(crate) fn lock(ctx: &mut HleContext<'_>, key: u32) {
    if try_lock(ctx, key) == Lock::Contended {
        wait_for_mutex(ctx, key);
    }
}

/// Blocks the current thread until `key` is free.
fn wait_for_mutex(ctx: &mut HleContext<'_>, key: u32) {
    if let Some(state) = ctx.os.coreinit.threads.mutexes.get_mut(&key) {
        state.contended = true;
    }
    block(ctx, Wait::Mutex(key));
}

pub(crate) fn unlock(ctx: &mut HleContext<'_>, key: u32) {
    let scheduler = &mut ctx.os.coreinit.threads;
    let me = scheduler.current;
    let Some(state) = scheduler.mutexes.get_mut(&key) else { return };
    if state.owner == me && state.count > 0 {
        state.count -= 1;
        if state.count == 0 {
            state.owner = 0;
            // Most releases find nobody waiting: a scheduling decision would be wasted on them,
            // and titles release locks a million times a second.
            if state.contended {
                let waits = |state| match state {
                    ThreadState::Waiting(Wait::Mutex(m) | Wait::MutexTimeout { mutex: m, .. }) => {
                        m == key
                    }
                    _ => false,
                };
                if scheduler.threads.values().any(|t| waits(t.state)) {
                    scheduler.request(Reschedule::Priority);
                } else if let Some(state) = scheduler.mutexes.get_mut(&key) {
                    state.contended = false;
                }
            }
        }
    }
}

fn reset_lock(ctx: &mut HleContext<'_>, key: u32) {
    ctx.os.coreinit.threads.mutexes.remove(&key);
}

/// `OSMutex` fields titles read themselves.
mod mutex_field {
    pub const MAGIC: u32 = 0x00;
    pub const USER_DATA: u32 = 0x04;
    pub const OWNER: u32 = 0x1C;
    pub const LOCK_COUNT: u32 = 0x20;
}
const MUTEX_MAGIC: u32 = 0x6D55_7458; // "mUtX"

/// Writes the owner and lock count of an `OSMutex` to guest memory, as coreinit keeps them
/// there: titles check `lockCount` before unlocking (Xenoblade Chronicles X skipped the
/// unlock of a mutex that read as free and deadlocked a worker).
pub(crate) fn sync_guest_mutex(ctx: &mut HleContext<'_>, mutex: u32) -> Result<(), HleError> {
    let (owner, count) =
        ctx.os.coreinit.threads.mutexes.get(&mutex).map_or((0, 0), |state| {
            if state.count == 0 { (0, 0) } else { (state.owner, state.count) }
        });
    ctx.memory.write_u32(mutex + mutex_field::OWNER, owner)?;
    ctx.memory.write_u32(mutex + mutex_field::LOCK_COUNT, count)?;
    Ok(())
}

pub(crate) fn init_guest_mutex(
    ctx: &mut HleContext<'_>,
    mutex: u32,
    user_data: u32,
) -> Result<(), HleError> {
    reset_lock(ctx, mutex);
    ctx.memory.write_u32(mutex + mutex_field::MAGIC, MUTEX_MAGIC)?;
    ctx.memory.write_u32(mutex + mutex_field::USER_DATA, user_data)?;
    sync_guest_mutex(ctx, mutex)
}

#[hle_export(lib = "coreinit", name = "OSInitMutex")]
fn os_init_mutex(ctx: &mut HleContext<'_>, mutex: u32) -> Result<(), HleError> {
    init_guest_mutex(ctx, mutex, 0)
}

#[hle_export(lib = "coreinit", name = "OSInitMutexEx")]
fn os_init_mutex_ex(ctx: &mut HleContext<'_>, mutex: u32, name: u32) -> Result<(), HleError> {
    init_guest_mutex(ctx, mutex, name)
}

#[hle_export(lib = "coreinit", name = "OSLockMutex")]
fn os_lock_mutex(ctx: &mut HleContext<'_>, mutex: u32) -> Result<(), HleError> {
    lock(ctx, mutex);
    sync_guest_mutex(ctx, mutex)
}

#[hle_export(lib = "coreinit", name = "OSTryLockMutex")]
fn os_try_lock_mutex(ctx: &mut HleContext<'_>, mutex: u32) -> Result<bool, HleError> {
    let acquired = try_lock(ctx, mutex) == Lock::Acquired;
    sync_guest_mutex(ctx, mutex)?;
    Ok(acquired)
}

#[hle_export(lib = "coreinit", name = "OSUnlockMutex")]
fn os_unlock_mutex(ctx: &mut HleContext<'_>, mutex: u32) -> Result<(), HleError> {
    unlock(ctx, mutex);
    sync_guest_mutex(ctx, mutex)
}

#[hle_export(lib = "coreinit", name = "OSFastMutex_Init")]
fn os_fast_mutex_init(ctx: &mut HleContext<'_>, mutex: u32, _name: u32) {
    reset_lock(ctx, mutex);
}

#[hle_export(lib = "coreinit", name = "OSFastMutex_Lock")]
fn os_fast_mutex_lock(ctx: &mut HleContext<'_>, mutex: u32) {
    lock(ctx, mutex);
}

#[hle_export(lib = "coreinit", name = "OSFastMutex_TryLock")]
fn os_fast_mutex_try_lock(ctx: &mut HleContext<'_>, mutex: u32) -> bool {
    try_lock(ctx, mutex) == Lock::Acquired
}

#[hle_export(lib = "coreinit", name = "OSFastMutex_Unlock")]
fn os_fast_mutex_unlock(ctx: &mut HleContext<'_>, mutex: u32) {
    unlock(ctx, mutex);
}

#[hle_export(lib = "coreinit", name = "OSInitSpinLock")]
fn os_init_spin_lock(ctx: &mut HleContext<'_>, spinlock: u32) {
    reset_lock(ctx, spinlock);
}

#[hle_export(lib = "coreinit", name = "OSUninterruptibleSpinLock_Acquire")]
fn os_uninterruptible_spin_lock_acquire(ctx: &mut HleContext<'_>, spinlock: u32) -> bool {
    lock(ctx, spinlock);
    true
}

#[hle_export(lib = "coreinit", name = "OSUninterruptibleSpinLock_TryAcquire")]
fn os_uninterruptible_spin_lock_try_acquire(ctx: &mut HleContext<'_>, spinlock: u32) -> bool {
    try_lock(ctx, spinlock) == Lock::Acquired
}

#[hle_export(lib = "coreinit", name = "OSUninterruptibleSpinLock_Release")]
fn os_uninterruptible_spin_lock_release(ctx: &mut HleContext<'_>, spinlock: u32) -> bool {
    unlock(ctx, spinlock);
    true
}

#[hle_export(lib = "coreinit", name = "OSAcquireSpinLock")]
fn os_acquire_spin_lock(ctx: &mut HleContext<'_>, spinlock: u32) -> bool {
    lock(ctx, spinlock);
    true
}

#[hle_export(lib = "coreinit", name = "OSTryAcquireSpinLock")]
fn os_try_acquire_spin_lock(ctx: &mut HleContext<'_>, spinlock: u32) -> bool {
    try_lock(ctx, spinlock) == Lock::Acquired
}

/// Cemu yields until the lock is free or `timeout` (ns) passes. Here the thread waits for the
/// release or the deadline, whichever comes first, and the call runs again when it wakes.
fn try_lock_with_timeout(ctx: &mut HleContext<'_>, key: u32, timeout_ns: u64) -> bool {
    let woke = ctx.os.coreinit.threads.take_woke_from();
    if try_lock(ctx, key) == Lock::Acquired {
        return true;
    }
    let now = ctx.os.timebase.ticks_since_boot();
    // Woken by a release another thread won, the wait goes on to the first deadline.
    let deadline = match woke {
        Some(Wait::MutexTimeout { mutex, deadline }) if mutex == key => deadline,
        _ => {
            let ticks = u128::from(timeout_ns) * u128::from(wiiu_peripherals::timebase::FREQUENCY)
                / 1_000_000_000;
            now.saturating_add(u64::try_from(ticks).unwrap_or(u64::MAX))
        }
    };
    if now >= deadline {
        return false;
    }
    if let Some(state) = ctx.os.coreinit.threads.mutexes.get_mut(&key) {
        state.contended = true;
    }
    block(ctx, Wait::MutexTimeout { mutex: key, deadline });
    false
}

#[hle_export(lib = "coreinit", name = "OSTryAcquireSpinLockWithTimeout")]
fn os_try_acquire_spin_lock_with_timeout(
    ctx: &mut HleContext<'_>,
    spinlock: u32,
    timeout: u64,
) -> bool {
    try_lock_with_timeout(ctx, spinlock, timeout)
}

#[hle_export(lib = "coreinit", name = "OSUninterruptibleSpinLock_TryAcquireWithTimeout")]
fn os_uninterruptible_spin_lock_try_acquire_with_timeout(
    ctx: &mut HleContext<'_>,
    spinlock: u32,
    timeout: u64,
) -> bool {
    try_lock_with_timeout(ctx, spinlock, timeout)
}

/// The machine lock already keeps HLE calls apart: the scheduler lock has nothing to add.
#[hle_export(lib = "coreinit", name = "__OSLockScheduler")]
fn os_lock_scheduler(_ctx: &mut HleContext<'_>, _object: u32) {}

#[hle_export(lib = "coreinit", name = "__OSUnlockScheduler")]
fn os_unlock_scheduler(_ctx: &mut HleContext<'_>, _object: u32) {}

#[hle_export(lib = "coreinit", name = "OSReleaseSpinLock")]
fn os_release_spin_lock(ctx: &mut HleContext<'_>, spinlock: u32) -> bool {
    unlock(ctx, spinlock);
    true
}

#[hle_export(lib = "coreinit", name = "__ghsLock")]
fn ghs_lock(ctx: &mut HleContext<'_>) {
    lock(ctx, GHS_LOCK_KEY);
}

#[hle_export(lib = "coreinit", name = "__ghsUnlock")]
fn ghs_unlock(ctx: &mut HleContext<'_>) {
    unlock(ctx, GHS_LOCK_KEY);
}

/// `OSWaitCond`: release `mutex`, wait for a signal, reacquire `mutex`.
fn wait_cond(ctx: &mut HleContext<'_>, cond: u32, mutex: u32) {
    let pending = ctx.os.coreinit.threads.current_mut().and_then(|t| t.pending_cond);
    match pending {
        Some(p) if p.cond == cond && p.signaled => {
            let me = ctx.os.coreinit.threads.current;
            let state = ctx.os.coreinit.threads.mutexes.entry(p.mutex).or_insert(MutexState::FREE);
            if state.count == 0 {
                state.take(me, p.count.max(1));
                if let Some(thread) = ctx.os.coreinit.threads.current_mut() {
                    thread.pending_cond = None;
                }
            } else {
                wait_for_mutex(ctx, p.mutex);
            }
        }
        _ => {
            let me = ctx.os.coreinit.threads.current;
            let count = match ctx.os.coreinit.threads.mutexes.get_mut(&mutex) {
                Some(state) if state.owner == me => {
                    let count = state.count;
                    state.take(0, 0);
                    count
                }
                _ => 1,
            };
            if let Some(thread) = ctx.os.coreinit.threads.current_mut() {
                thread.pending_cond = Some(PendingCond { cond, mutex, count, signaled: false });
            }
            block(ctx, Wait::Cond(cond));
        }
    }
}

/// Wakes every thread waiting on `cond`.
fn signal_cond(ctx: &mut HleContext<'_>, cond: u32) {
    for thread in ctx.os.coreinit.threads.threads.values_mut() {
        if let Some(pending) =
            thread.pending_cond.as_mut().filter(|p| p.cond == cond && !p.signaled)
        {
            pending.signaled = true;
            thread.state = ThreadState::Ready;
        }
    }
    ctx.os.coreinit.threads.request(Reschedule::Priority);
}

#[hle_export(lib = "coreinit", name = "OSInitCond")]
fn os_init_cond(_ctx: &mut HleContext<'_>, _cond: u32) {}

#[hle_export(lib = "coreinit", name = "OSInitCondEx")]
fn os_init_cond_ex(_ctx: &mut HleContext<'_>, _cond: u32, _name: u32) {}

#[hle_export(lib = "coreinit", name = "OSWaitCond")]
fn os_wait_cond(ctx: &mut HleContext<'_>, cond: u32, mutex: u32) -> Result<(), HleError> {
    wait_cond(ctx, cond, mutex);
    sync_guest_mutex(ctx, mutex)
}

#[hle_export(lib = "coreinit", name = "OSSignalCond")]
fn os_signal_cond(ctx: &mut HleContext<'_>, cond: u32) {
    signal_cond(ctx, cond);
}

#[hle_export(lib = "coreinit", name = "OSFastCond_Init")]
fn os_fast_cond_init(_ctx: &mut HleContext<'_>, _cond: u32, _name: u32) {}

#[hle_export(lib = "coreinit", name = "OSFastCond_Wait")]
fn os_fast_cond_wait(ctx: &mut HleContext<'_>, cond: u32, mutex: u32) {
    wait_cond(ctx, cond, mutex);
}

#[hle_export(lib = "coreinit", name = "OSFastCond_Signal")]
fn os_fast_cond_signal(ctx: &mut HleContext<'_>, cond: u32) {
    signal_cond(ctx, cond);
}

fn init_event(
    ctx: &mut HleContext<'_>,
    event: u32,
    signaled: bool,
    mode: u32,
) -> Result<(), HleError> {
    ctx.memory.write_u32(event, EVENT_MAGIC)?;
    ctx.memory.write_u32(event + offset::EVENT_STATE, u32::from(signaled))?;
    ctx.memory.write_u32(event + offset::EVENT_MODE, mode)?;
    Ok(())
}

/// Consumes a signaled event; returns `false` if it is not signaled.
fn take_event(ctx: &mut HleContext<'_>, event: u32) -> Result<bool, HleError> {
    if ctx.memory.read_u32(event + offset::EVENT_STATE)? == 0 {
        return Ok(false);
    }
    if ctx.memory.read_u32(event + offset::EVENT_MODE)? == EVENT_MODE_AUTO {
        ctx.memory.write_u32(event + offset::EVENT_STATE, 0)?;
    }
    Ok(true)
}

#[hle_export(lib = "coreinit", name = "OSInitEvent")]
fn os_init_event(
    ctx: &mut HleContext<'_>,
    event: u32,
    signaled: bool,
    mode: u32,
) -> Result<(), HleError> {
    init_event(ctx, event, signaled, mode)
}

#[hle_export(lib = "coreinit", name = "OSInitEventEx")]
fn os_init_event_ex(
    ctx: &mut HleContext<'_>,
    event: u32,
    signaled: bool,
    mode: u32,
    _name: u32,
) -> Result<(), HleError> {
    init_event(ctx, event, signaled, mode)
}

/// Whether `state` is a wait on `event`.
const fn waits_on_event(state: ThreadState, event: u32) -> bool {
    match state {
        ThreadState::Waiting(Wait::Event(waited)) => waited == event,
        ThreadState::Waiting(Wait::EventTimeout { event: waited, .. }) => waited == event,
        _ => false,
    }
}

/// Wakes threads waiting on `event`, most important first; they return from their wait whatever
/// happens to the event's state before they run. Returns how many woke.
fn wake_event_waiters(ctx: &mut HleContext<'_>, event: u32, limit: usize) -> usize {
    let threads = &mut ctx.os.coreinit.threads.threads;
    let mut woken = 0;
    // Each pass takes the most important waiter left (the first of equals, as a stable sort
    // would): a woken thread no longer waits. No list of waiters is built.
    while woken < limit {
        let next = threads
            .values_mut()
            .filter(|t| waits_on_event(t.state, event))
            .min_by_key(|t| t.priority);
        let Some(thread) = next else { break };
        thread.state = ThreadState::Ready;
        thread.woken_from_queue = Some(event);
        woken += 1;
    }
    woken
}

/// Port of Cemu's `OSSignalEvent[All]Internal`: an automatic event wakes `limit` threads and only
/// stays signaled if none waits; a manual one stays signaled and wakes them all.
fn signal_event(ctx: &mut HleContext<'_>, event: u32, limit: usize) -> Result<(), HleError> {
    if ctx.memory.read_u32(event + offset::EVENT_STATE)? != 0 {
        return Ok(());
    }
    if ctx.memory.read_u32(event + offset::EVENT_MODE)? == EVENT_MODE_AUTO {
        if wake_event_waiters(ctx, event, limit) == 0 {
            ctx.memory.write_u32(event + offset::EVENT_STATE, 1)?;
        }
    } else {
        ctx.memory.write_u32(event + offset::EVENT_STATE, 1)?;
        wake_event_waiters(ctx, event, usize::MAX);
    }
    ctx.os.coreinit.threads.request(Reschedule::Priority);
    Ok(())
}

/// Whether the restarted wait was ended by a signal that left the event unsignaled.
fn woken_by_signal(ctx: &mut HleContext<'_>, event: u32) -> bool {
    let woken = ctx
        .os
        .coreinit
        .threads
        .current_mut()
        .filter(|t| t.woken_from_queue == Some(event))
        .map(|t| t.woken_from_queue = None);
    woken.is_some()
}

#[hle_export(lib = "coreinit", name = "OSSignalEvent")]
fn os_signal_event(ctx: &mut HleContext<'_>, event: u32) -> Result<(), HleError> {
    signal_event(ctx, event, 1)
}

#[hle_export(lib = "coreinit", name = "OSSignalEventAll")]
fn os_signal_event_all(ctx: &mut HleContext<'_>, event: u32) -> Result<(), HleError> {
    signal_event(ctx, event, usize::MAX)
}

#[hle_export(lib = "coreinit", name = "OSResetEvent")]
fn os_reset_event(ctx: &mut HleContext<'_>, event: u32) -> Result<(), HleError> {
    ctx.memory.write_u32(event + offset::EVENT_STATE, 0)?;
    Ok(())
}

#[hle_export(lib = "coreinit", name = "OSWaitEvent")]
fn os_wait_event(ctx: &mut HleContext<'_>, event: u32) -> Result<(), HleError> {
    if woken_by_signal(ctx, event) {
        return Ok(());
    }
    if !take_event(ctx, event)? {
        block(ctx, Wait::Event(event));
    }
    Ok(())
}

/// Returns `true` if signaled, `false` on timeout.
#[hle_export(lib = "coreinit", name = "OSWaitEventWithTimeout")]
fn os_wait_event_with_timeout(
    ctx: &mut HleContext<'_>,
    event: u32,
    timeout: i64,
) -> Result<bool, HleError> {
    let woke = ctx.os.coreinit.threads.take_woke_from();
    if woken_by_signal(ctx, event) || take_event(ctx, event)? {
        return Ok(true);
    }
    if matches!(woke, Some(Wait::EventTimeout { .. })) {
        return Ok(false);
    }
    let deadline =
        ctx.os.timebase.ticks_since_boot().saturating_add(timeout.max(0).cast_unsigned());
    block(ctx, Wait::EventTimeout { event, deadline });
    Ok(false)
}

fn semaphore_count(ctx: &HleContext<'_>, semaphore: u32) -> Result<i32, HleError> {
    Ok(ctx.memory.read_u32(semaphore + offset::SEMAPHORE_COUNT)?.cast_signed())
}

fn set_semaphore_count(
    ctx: &mut HleContext<'_>,
    semaphore: u32,
    count: i32,
) -> Result<(), HleError> {
    Ok(ctx.memory.write_u32(semaphore + offset::SEMAPHORE_COUNT, count.cast_unsigned())?)
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;

mod semaphore;
#[allow(unused_imports)]
pub(crate) use semaphore::*;
