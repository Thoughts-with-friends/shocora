//! Espresso timebase.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//! ▲▲▲▲▲▲▲▲▲▲▲▲▲▲▲▲▲▲  here
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ real time          │   │ timebase.rs              │   │ tick counter       │
//! │                    │──►│ ──────────────────────── │──►│                    │
//! │                    │   │ CPU time base            │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The console's clock counter that games measure time with. Terms such as HLE, JIT or shader
//! are explained in `docs/guide/wiiu_term.md`.
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Timebase frequency: bus clock (248.625 MHz) / 4.
pub const FREQUENCY: u64 = 62_156_250;

/// Seconds between the Unix epoch and the Wii U epoch (2000-01-01 00:00:00).
pub const WIIU_EPOCH_UNIX_SECONDS: u64 = 946_684_800;

/// Converts a duration to timebase ticks.
#[allow(clippy::cast_possible_truncation)]
#[inline]
pub const fn duration_to_ticks(duration: Duration) -> u64 {
    (duration.as_nanos() * FREQUENCY as u128 / 1_000_000_000) as u64
}

/// Converts timebase ticks to a duration.
#[allow(clippy::cast_possible_truncation)]
#[inline]
pub const fn ticks_to_duration(ticks: u64) -> Duration {
    Duration::from_nanos((ticks as u128 * 1_000_000_000 / FREQUENCY as u128) as u64)
}

/// How fast the guest's time runs compared to real time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GameSpeed {
    Half,
    #[default]
    Normal,
    Double,
    Triple,
    Quadruple,
    /// Debugging only (`SHOCORA_SPEED=8`): not offered in the GUI.
    Octuple,
}

impl GameSpeed {
    /// Every speed, slowest first.
    pub const ALL: [Self; 5] =
        [Self::Half, Self::Normal, Self::Double, Self::Triple, Self::Quadruple];

    /// The speed after this one when cycling through them.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Normal => Self::Double,
            Self::Double => Self::Triple,
            Self::Triple => Self::Quadruple,
            Self::Quadruple | Self::Octuple => Self::Half,
            Self::Half => Self::Normal,
        }
    }

    /// The speed as a multiple of half of real time, which keeps every speed a whole number.
    pub const fn halves(self) -> u32 {
        match self {
            Self::Half => 1,
            Self::Normal => 2,
            Self::Double => 4,
            Self::Triple => 6,
            Self::Quadruple => 8,
            Self::Octuple => 16,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Half => "0.5x",
            Self::Normal => "1x",
            Self::Double => "2x",
            Self::Triple => "3x",
            Self::Quadruple => "4x",
            Self::Octuple => "8x",
        }
    }
}

/// A command buffer the GPU thread works on for longer than this is stuck (a shader
/// compiled, a readback waited for): the rest of that time counts as a stall.
const STALL_GRACE: Duration = Duration::from_millis(50);

/// Host time the GPU thread was stuck so far, and since when it works on its current
/// command buffer.
static GPU_STALL: std::sync::Mutex<(Duration, Option<Instant>)> =
    std::sync::Mutex::new((Duration::ZERO, None));

fn gpu_stall_lock() -> std::sync::MutexGuard<'static, (Duration, Option<Instant>)> {
    GPU_STALL.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The GPU thread starts (`true`) or ends (`false`) a command buffer.
///
/// Above normal speed, guest time runs at normal speed while the GPU is stuck: a hitch of
/// the host (a shader compiled) would otherwise last eight times as long for the title, and
/// Xenoblade Chronicles X takes a GPU that long behind for hung, resets it and stops.
pub fn gpu_busy(busy: bool) {
    let mut stall = gpu_stall_lock();
    if busy {
        stall.1 = Some(Instant::now());
    } else if let Some(since) = stall.1.take() {
        stall.0 += since.elapsed().saturating_sub(STALL_GRACE);
    }
}

/// Host time the GPU thread has been stuck since it started.
fn slow_time() -> Duration {
    let stall = gpu_stall_lock();
    stall.0 + stall.1.map_or(Duration::ZERO, |since| since.elapsed().saturating_sub(STALL_GRACE))
}

/// Monotonic tick counter plus the wall-clock offset used by `OSGetTime`.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(into = "SavedTimeBase", from = "SavedTimeBase")]
pub struct TimeBase {
    /// When the current speed began.
    speed_start: Instant,
    /// Ticks since power-on at `speed_start`.
    ticks_at_speed_start: u64,
    speed: GameSpeed,
    /// Ticks since the Wii U epoch at power-on.
    epoch_ticks_at_boot: u64,
    /// [`slow_time`] at `speed_start`.
    stalled_at_speed_start: Duration,
}

/// A [`TimeBase`] without its host clock: time goes on from `ticks` when loaded.
#[derive(serde::Serialize, serde::Deserialize)]
struct SavedTimeBase {
    ticks: u64,
    speed: GameSpeed,
    epoch_ticks_at_boot: u64,
}

impl From<TimeBase> for SavedTimeBase {
    fn from(base: TimeBase) -> Self {
        Self {
            ticks: base.ticks_since_boot(),
            speed: base.speed,
            epoch_ticks_at_boot: base.epoch_ticks_at_boot,
        }
    }
}

impl From<SavedTimeBase> for TimeBase {
    fn from(saved: SavedTimeBase) -> Self {
        Self {
            speed_start: Instant::now(),
            ticks_at_speed_start: saved.ticks,
            speed: saved.speed,
            epoch_ticks_at_boot: saved.epoch_ticks_at_boot,
            stalled_at_speed_start: slow_time(),
        }
    }
}

impl TimeBase {
    pub fn new() -> Self {
        let since_unix = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let since_wiiu = since_unix.saturating_sub(Duration::from_secs(WIIU_EPOCH_UNIX_SECONDS));
        Self {
            speed_start: Instant::now(),
            ticks_at_speed_start: 0,
            speed: GameSpeed::Normal,
            epoch_ticks_at_boot: duration_to_ticks(since_wiiu),
            stalled_at_speed_start: slow_time(),
        }
    }

    /// Time runs at `speed` from now on, continuing from where it is.
    #[inline]
    pub fn set_speed(&mut self, speed: GameSpeed) {
        self.ticks_at_speed_start = self.ticks_since_boot();
        self.speed_start = Instant::now();
        self.stalled_at_speed_start = slow_time();
        self.speed = speed;
    }

    /// Ticks since power-on (`mftb`, `OSGetSystemTime`).
    #[inline]
    pub fn ticks_since_boot(&self) -> u64 {
        let halves = u64::from(self.speed.halves());
        let elapsed = duration_to_ticks(self.speed_start.elapsed());
        let fast = elapsed * halves / 2;
        if halves <= 2 {
            return self.ticks_at_speed_start + fast;
        }
        // Stuck GPU time runs at normal speed: never slower, so time still only goes on.
        let stalled = slow_time().saturating_sub(self.stalled_at_speed_start);
        let stalled = duration_to_ticks(stalled).min(elapsed);
        self.ticks_at_speed_start + fast - stalled * (halves - 2) / 2
    }

    /// Host time until `ticks` more guest ticks have passed at the current speed.
    #[inline]
    pub fn host_duration(&self, ticks: u64) -> Duration {
        ticks_to_duration(ticks.saturating_mul(2) / u64::from(self.speed.halves().max(1)))
    }

    /// Ticks since 2000-01-01 (`OSGetTime`).
    #[inline]
    pub fn ticks_since_epoch(&self) -> u64 {
        self.epoch_ticks_at_boot + self.ticks_since_boot()
    }
}

impl Default for TimeBase {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_conversions() {
        assert_eq!(duration_to_ticks(Duration::from_secs(1)), FREQUENCY);
        assert_eq!(ticks_to_duration(FREQUENCY * 3), Duration::from_secs(3));
        let tb = TimeBase::new();
        assert!(tb.ticks_since_epoch() > FREQUENCY * 60 * 60 * 24 * 365 * 20);
    }

    #[test]
    fn speeds_cycle_in_the_order_players_expect() {
        let mut speed = GameSpeed::Normal;
        let mut seen = Vec::new();
        for _ in 0..5 {
            speed = speed.next();
            seen.push(speed.label());
        }
        assert_eq!(seen, ["2x", "3x", "4x", "0.5x", "1x"]);
    }

    #[test]
    fn time_keeps_going_forward_through_speed_changes() {
        let mut tb = TimeBase::new();
        let mut last = tb.ticks_since_boot();
        for speed in [GameSpeed::Quadruple, GameSpeed::Half, GameSpeed::Normal] {
            tb.set_speed(speed);
            std::thread::sleep(Duration::from_millis(2));
            let now = tb.ticks_since_boot();
            assert!(now > last, "{speed:?}: {now} after {last}");
            last = now;
        }
    }

    #[test]
    fn faster_time_gains_ticks_faster() {
        let mut tb = TimeBase::new();
        tb.set_speed(GameSpeed::Quadruple);
        let wait = Duration::from_millis(20);
        std::thread::sleep(wait);
        // At least four times what passed; sleeping can only take longer.
        assert!(tb.ticks_since_boot() >= duration_to_ticks(wait) * 4);
    }
}
