//! Time: `OSGetTime`, `OSGetTick`, `OSTicksToCalendarTime`, ...
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "what time is it?" │   │ coreinit/time.rs         │   │ ticks, calendar    │
//! │                    │──►│ ──────────────────────── │──►│ date               │
//! │                    │   │ time and clock           │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Gives the game the current time, in console clock ticks or as a calendar date. Terms such as
//! HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
#![allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]

use wiiu_hle_macros::hle_export;
use wiiu_memory::GuestPtr;
use wiiu_peripherals::CalendarTime;

use crate::hle::{HleContext, HleError};

/// Ticks since 2000-01-01.
#[hle_export(lib = "coreinit", name = "OSGetTime")]
fn os_get_time(ctx: &mut HleContext<'_>) -> i64 {
    ctx.os.timebase.ticks_since_epoch() as i64
}

/// Ticks since boot.
#[hle_export(lib = "coreinit", name = "OSGetSystemTime")]
fn os_get_system_time(ctx: &mut HleContext<'_>) -> i64 {
    ctx.os.timebase.ticks_since_boot() as i64
}

#[hle_export(lib = "coreinit", name = "OSGetTick")]
fn os_get_tick(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.timebase.ticks_since_epoch() as u32
}

#[hle_export(lib = "coreinit", name = "OSGetSystemTick")]
fn os_get_system_tick(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.timebase.ticks_since_boot() as u32
}

/// Fills an `OSCalendarTime` (ten `int32`s).
#[hle_export(lib = "coreinit", name = "OSTicksToCalendarTime")]
fn os_ticks_to_calendar_time(
    ctx: &mut HleContext<'_>,
    ticks: i64,
    out: GuestPtr<i32>,
) -> Result<(), HleError> {
    write_calendar(ctx, out, &CalendarTime::from_ticks(ticks))
}

pub(crate) fn write_calendar(
    ctx: &mut HleContext<'_>,
    out: GuestPtr<i32>,
    t: &CalendarTime,
) -> Result<(), HleError> {
    let fields = [
        t.second,
        t.minute,
        t.hour,
        t.day,
        t.month,
        t.year,
        t.weekday,
        t.yearday,
        t.millisecond,
        t.microsecond,
    ];
    for (i, value) in fields.into_iter().enumerate() {
        out.add(i as u32).write(ctx.memory, value)?;
    }
    Ok(())
}

/// Leap days in the years before `year` (Cemu's `getLeapDaysUntilYear`).
const fn leap_days_until(year: i64) -> i64 {
    if year == 0 {
        return 0;
    }
    (year + 3) / 4 - (year - 1) / 100 + (year - 1) / 400
}

/// `OSCalendarTimeToTicks(calendar)`: ticks since 2000-01-01, as Cemu counts them. The
/// month is taken modulo 12 (Project Zero passes an invalid one).
#[hle_export(lib = "coreinit", name = "OSCalendarTimeToTicks")]
fn os_calendar_time_to_ticks(
    ctx: &mut HleContext<'_>,
    calendar: GuestPtr<i32>,
) -> Result<i64, HleError> {
    const CUMULATIVE: [i64; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    /// Days from year 0 to 2000-01-01 in Cemu's count.
    const DAY_BIAS_2000: i64 = 0xB2575;
    let field = |i: u32| calendar.add(i).read(ctx.memory).map(i64::from);
    let (second, minute, hour, day) = (field(0)?, field(1)?, field(2)?, field(3)?);
    let (month, year) = (field(4)?.rem_euclid(12), field(5)?);
    let (millisecond, microsecond) = (field(8)?, field(9)?);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let month_start = CUMULATIVE[month as usize] + i64::from(leap && month >= 2);
    let days = month_start + day - 1 + year * 365 + leap_days_until(year) - DAY_BIAS_2000;
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second;
    let freq = wiiu_peripherals::timebase::FREQUENCY as i64;
    Ok(seconds * freq + millisecond * freq / 1000 + microsecond * freq / 1_000_000)
}

/// `FSTimeToCalendarTime(fsTime, calendar)`: `fsTime` counts microseconds since 1980-01-01.
#[hle_export(lib = "coreinit", name = "FSTimeToCalendarTime")]
fn fs_time_to_calendar_time(
    ctx: &mut HleContext<'_>,
    fs_time: i64,
    out: GuestPtr<i32>,
) -> Result<(), HleError> {
    /// Days from 1980-01-01 to 2000-01-01.
    const DAYS_1980_TO_2000: i64 = 7305;
    if out.address() == 0 {
        return Ok(());
    }
    let micros = fs_time.cast_unsigned();
    let seconds = (micros / 1_000_000) as i64 - DAYS_1980_TO_2000 * 86_400;
    let freq = wiiu_peripherals::timebase::FREQUENCY as i64;
    let mut t = CalendarTime::from_ticks(seconds * freq);
    let sub = (micros % 1_000_000) as i32;
    t.millisecond = sub / 1000;
    t.microsecond = sub % 1000;
    write_calendar(ctx, out, &t)
}

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    #[test]
    fn calendar_time_layout() {
        let mut env = TestEnv::new();
        // ticks = 0 in r3:r4, out pointer in r5
        env.call("coreinit", "OSTicksToCalendarTime", &[0, 0, SCRATCH]);
        assert_eq!(env.memory.read_u32(SCRATCH + 3 * 4).unwrap(), 1); // mday
        assert_eq!(env.memory.read_u32(SCRATCH + 5 * 4).unwrap(), 2000); // year
        let now = env.call("coreinit", "OSGetTime", &[]);
        assert_ne!(now, 0);
    }
}
