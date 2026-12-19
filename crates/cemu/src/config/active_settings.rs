//! Port of `src/config/ActiveSettings.h` (only what the ported code calls so far).
use std::sync::atomic::{AtomicU8, Ordering};

/// `ActiveSettings::s_timer_shift`: right shift factor, 0 -> 8x, 3 -> 1x, 4 -> 0.5x
static S_TIMER_SHIFT: AtomicU8 = AtomicU8::new(3);

/// `ActiveSettings::GetTimerShiftFactor`
pub fn get_timer_shift_factor() -> u8 {
    S_TIMER_SHIFT.load(Ordering::Relaxed)
}

/// `ActiveSettings::SetTimerShiftFactor`
pub fn set_timer_shift_factor(shift_factor: u8) {
    S_TIMER_SHIFT.store(shift_factor, Ordering::Relaxed);
}
