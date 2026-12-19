//! Port of `src/Cafe/OS/libs/coreinit/coreinit_Time.h` / `coreinit_Time.cpp` (so far: the clocks).
use crate::cafe::hw::espresso::interpreter::ppc_interpreter_main::{
    PPC_CYCLES_SINCE_2000_TIMER_CLOCK, ppc_interpreter_get_main_core_cycle_counter,
};
use std::sync::atomic::Ordering;

/// `coreinit::EspressoTime`
pub mod EspressoTime {
    use crate::cafe::hw::espresso::r#const as Espresso;

    /// `TimerTicks`
    pub type TimerTicks = i64;

    /// `GetTimerClock`
    pub const fn GetTimerClock() -> i64 {
        Espresso::TIMER_CLOCK.cast_signed()
    }

    /// `ConvertNsToTimerTicks`
    pub const fn ConvertNsToTimerTicks(ns: u64) -> TimerTicks {
        (GetTimerClock().cast_unsigned() / 31250)
            .wrapping_mul(ns)
            .wrapping_div(32000)
            .cast_signed()
    }
}

/// `coreinit_GetMFTB`: bus clock is 1/5th of core clock, timer clock is 1/4th of bus clock
pub fn coreinit_GetMFTB() -> u64 {
    ppc_interpreter_get_main_core_cycle_counter() / 20
}

/// `OSGetSystemTime`
pub fn OSGetSystemTime() -> u64 {
    coreinit_GetMFTB()
}

/// `OSGetTime`
pub fn OSGetTime() -> u64 {
    OSGetSystemTime().wrapping_add(PPC_CYCLES_SINCE_2000_TIMER_CLOCK.load(Ordering::Relaxed))
}

/// `OSGetSystemTick`
pub fn OSGetSystemTick() -> u32 {
    #[allow(clippy::cast_possible_truncation)]
    let t = coreinit_GetMFTB() as u32;
    t
}

/// `OSGetTick`
pub fn OSGetTick() -> u32 {
    #[allow(clippy::cast_possible_truncation)]
    let t = OSGetTime() as u32;
    t
}
