//! Port of `src/Cafe/HW/Espresso/PPCTimer.cpp`.
//!
//! The guest time base is derived from the host TSC: elapsed TSC ticks are scaled by
//! `CORE_CLOCK / tsc_frequency`, then by the timer shift factor.
use super::r#const as espresso;
use crate::cemu::logging::cemu_logging::LogType;
use crate::config::active_settings;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// `_rdtscFrequency`
static RDTSC_FREQUENCY: AtomicU64 = AtomicU64::new(0);

/// `_rdtscLastMeasure`, `_rdtscAcc` and `_tickSummary`, guarded by `sTimerSpinlock`.
struct TimerState {
    rdtsc_last_measure: u64,
    rdtsc_acc: u128,
    tick_summary: u64,
}

/// `sTimerSpinlock`
static S_TIMER: Mutex<TimerState> =
    Mutex::new(TimerState { rdtsc_last_measure: 0, rdtsc_acc: 0, tick_summary: 0 });

fn timer() -> std::sync::MutexGuard<'static, TimerState> {
    S_TIMER.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(not(target_arch = "x86_64"))]
compile_error!("PPCTimer needs the x86-64 TSC");

/// `__rdtsc`
#[inline]
fn rdtsc() -> u64 {
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// `_mm_mfence`
#[inline]
fn mfence() {
    unsafe { core::arch::x86_64::_mm_mfence() };
}

/// `g_CPUFeatures.x86.invariant_tsc`: CPUID 0x80000007, EDX bit 8.
fn invariant_tsc() -> bool {
    use core::arch::x86_64::__cpuid;
    if __cpuid(0x8000_0000).eax < 0x8000_0007 {
        return false;
    }
    (__cpuid(0x8000_0007).edx & 0x100) != 0
}

/// `muldiv64`. Cemu divides by zero (a crash) when `d` is 0; the port returns 0 then.
pub fn muldiv64(a: u64, b: u64, d: u64) -> u64 {
    let diva = a.checked_div(d).unwrap_or(0);
    let moda = a.checked_rem(d).unwrap_or(0);
    let divb = b.checked_div(d).unwrap_or(0);
    let modb = b.checked_rem(d).unwrap_or(0);
    diva.wrapping_mul(b)
        .wrapping_add(moda.wrapping_mul(divb))
        .wrapping_add(moda.wrapping_mul(modb).checked_div(d).unwrap_or(0))
}

/// `PPCTimer_estimateRDTSCFrequency`. Cemu measures 3 s against `HighResolutionTimer`
/// (QueryPerformanceCounter); `Instant` is QueryPerformanceCounter on Windows.
pub fn ppc_timer_estimate_rdtsc_frequency() -> u64 {
    if !invariant_tsc() {
        cemu_log!(LogType::Force, "Invariant TSC not supported");
    }
    mfence();
    let tsc_start = rdtsc();
    let start = Instant::now();
    // wait roughly 3 seconds
    while start.elapsed() < Duration::from_millis(3000) {
        std::thread::sleep(Duration::from_millis(10));
    }
    mfence();
    let hrt_diff = start.elapsed();
    let tsc_end = rdtsc();
    // derive frequency approximation from measured time difference
    let tsc_diff = tsc_end.wrapping_sub(tsc_start);
    let hrt_freq = 1_000_000_000_u64;
    let hrt_diff_ns = u64::try_from(hrt_diff.as_nanos()).unwrap_or(u64::MAX);
    muldiv64(tsc_diff, hrt_freq, hrt_diff_ns)
}

/// `PPCTimer_initThread`
fn ppc_timer_init_thread() {
    RDTSC_FREQUENCY.store(ppc_timer_estimate_rdtsc_frequency(), Ordering::Relaxed);
}

/// `PPCTimer_init`
pub fn ppc_timer_init() {
    std::thread::spawn(ppc_timer_init_thread);
    timer().rdtsc_last_measure = rdtsc();
}

/// Sets the TSC frequency directly instead of measuring it (tests).
pub fn ppc_timer_set_frequency(frequency: u64) {
    RDTSC_FREQUENCY.store(frequency, Ordering::Relaxed);
}

/// `PPCTimer_start`
pub fn ppc_timer_start() {
    let mut t = timer();
    t.rdtsc_last_measure = rdtsc();
    t.tick_summary = 0;
}

/// `PPCTimer_getRawTsc`
pub fn ppc_timer_get_raw_tsc() -> u64 {
    rdtsc()
}

/// `PPCTimer_microsecondsToTsc`
pub fn ppc_timer_microseconds_to_tsc(us: u64) -> u64 {
    us.wrapping_mul(RDTSC_FREQUENCY.load(Ordering::Relaxed)).checked_div(1000000).unwrap_or(0)
}

/// `PPCTimer_tscToMicroseconds`
pub fn ppc_timer_tsc_to_microseconds(us: u64) -> u64 {
    let r = u128::from(us).wrapping_mul(1000000);
    // `_udiv128` keeps only the low 64 bits of the quotient
    r.checked_div(u128::from(RDTSC_FREQUENCY.load(Ordering::Relaxed))).unwrap_or(0) as u64
}

/// `PPCTimer_isReady`
pub fn ppc_timer_is_ready() -> bool {
    RDTSC_FREQUENCY.load(Ordering::Relaxed) != 0
}

/// `PPCTimer_waitForInit`
pub fn ppc_timer_wait_for_init() {
    while !ppc_timer_is_ready() {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `PPCTimer_getFromRDTSC` (thread safe). Before `PPCTimer_init` has measured the TSC
/// frequency Cemu would divide by zero; the port counts no time then.
pub fn ppc_timer_get_from_rdtsc() -> u64 {
    let mut t = timer();
    mfence();
    let rdtsc_current_measure = rdtsc();
    let mut rdtsc_dif = rdtsc_current_measure.wrapping_sub(t.rdtsc_last_measure);
    // optimized max(rdtscDif, 0) without conditionals
    rdtsc_dif &= !((rdtsc_dif as i64).wrapping_shr(63) as u64);

    let diff = u128::from(rdtsc_dif).wrapping_mul(u128::from(espresso::CORE_CLOCK));

    if rdtsc_current_measure > t.rdtsc_last_measure {
        t.rdtsc_last_measure = rdtsc_current_measure; // only travel forward in time
    }

    t.rdtsc_acc = t.rdtsc_acc.wrapping_add(diff);

    let frequency = u128::from(RDTSC_FREQUENCY.load(Ordering::Relaxed));
    let mut elapsed_tick = t.rdtsc_acc.checked_div(frequency).unwrap_or(0) as u64;
    t.rdtsc_acc = t.rdtsc_acc.checked_rem(frequency).unwrap_or(0);

    // timer scaling
    elapsed_tick = elapsed_tick.wrapping_shl(3); // *8
    let timer_shift_factor = active_settings::get_timer_shift_factor();
    elapsed_tick = elapsed_tick.wrapping_shr(u32::from(timer_shift_factor));

    t.tick_summary = t.tick_summary.wrapping_add(elapsed_tick);
    t.tick_summary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muldiv64_matches_u128() {
        let (a, b, d) = (0x1234_5678_9abc_u64, 1_000_000_000_u64, 3_000_000_007_u64);
        let exact =
            u128::from(a).wrapping_mul(u128::from(b)).checked_div(u128::from(d)).unwrap_or(0)
                as u64;
        assert_eq!(muldiv64(a, b, d), exact);
    }

    #[test]
    fn time_base_moves_forward() {
        ppc_timer_set_frequency(3_000_000_000);
        let a = ppc_timer_get_from_rdtsc();
        std::thread::sleep(Duration::from_millis(2));
        let b = ppc_timer_get_from_rdtsc();
        assert!(b > a);
        assert_eq!(ppc_timer_microseconds_to_tsc(1_000_000), 3_000_000_000);
        assert_eq!(ppc_timer_tsc_to_microseconds(3_000_000_000), 1_000_000);
    }
}
