//! `OSAlarm`: one-shot and periodic timers that call a guest handler.
//!
//! Deadlines use `OSGetTime` ticks (since 2000-01-01). Due alarms are turned
//! into [`GuestCall`]s by [`Alarms::fire_due`]; the handler receives the alarm
//! and an `OSContext` pointer.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ game sets a timer  │   │ coreinit/alarm.rs        │   │ handler called on  │
//! │                    │──►│ ──────────────────────── │──►│ time               │
//! │                    │   │ alarms (timers)          │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Lets the game run a function after a delay or periodically, like an alarm clock. Terms such
//! as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use std::collections::BTreeMap;

use wiiu_hle_macros::hle_export;

use crate::hle::{HleContext, HleError, callback::GuestCall};

mod offset {
    pub const MAGIC: u32 = 0x00;
    pub const NAME: u32 = 0x04;
    pub const HANDLER: u32 = 0x0C;
    pub const TAG: u32 = 0x10;
    pub const NEXT_TIME: u32 = 0x18;
    pub const PERIOD: u32 = 0x28;
    pub const START_TIME: u32 = 0x30;
    pub const USER_DATA: u32 = 0x38;
    pub const ALARM_QUEUE: u32 = 0x50;
    pub const CONTEXT: u32 = 0x54;
}

/// `OSAlarmQueue` fields.
mod queue_offset {
    pub const MAGIC: u32 = 0x00;
    pub const NAME: u32 = 0x04;
    pub const HEAD: u32 = 0x1C;
    pub const TAIL: u32 = 0x20;
}
/// `sizeof(OSAlarmQueue)`.
const ALARM_QUEUE_SIZE: u32 = 0x24;
/// `"aLmQ"`.
const ALARM_QUEUE_MAGIC: u32 = 0x614C_6D51;

/// `sizeof(OSAlarm)`.
const ALARM_SIZE: u32 = 0x58;
/// `"aLrM"`.
const ALARM_MAGIC: u32 = 0x614C_724D;

/// Host-side state of one armed alarm.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ArmedAlarm {
    pub handler: u32,
    pub deadline: u64,
    /// 0 for one-shot alarms.
    pub period: u64,
    pub tag: u32,
    /// The `OSAlarmQueue` the alarm goes to when it fires, instead of running its handler.
    #[serde(default)]
    pub queue: u32,
    /// Start of the period, for re-arming a periodic queued alarm.
    #[serde(default)]
    pub start: u64,
}

/// All armed alarms, keyed by `OSAlarm` address.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default)]
pub struct Alarms {
    pub armed: BTreeMap<u32, ArmedAlarm>,
    /// `OSContext` passed to handlers (allocated on first use).
    pub context: u32,
    /// Fired alarms waiting in each `OSAlarmQueue`, oldest first.
    #[serde(default)]
    pub queued: BTreeMap<u32, std::collections::VecDeque<u32>>,
}

impl Alarms {
    /// Calls for every alarm due at `now`; re-arms periodic ones.
    pub fn fire_due(&mut self, now: u64) -> Vec<GuestCall> {
        let context = self.context;
        let mut calls = Vec::new();
        let queued = &mut self.queued;
        self.armed.retain(|alarm, state| {
            if state.deadline > now {
                return true;
            }
            // Like Cemu: a queued alarm leaves the armed set and waits in its queue; a
            // periodic one is armed again when it is taken out.
            if state.queue != 0 {
                queued.entry(state.queue).or_default().push_back(*alarm);
                return false;
            }
            calls.push(GuestCall { function: state.handler, args: vec![*alarm, context] });
            if state.period == 0 {
                return false;
            }
            // Skip periods missed while the guest was not running.
            let missed = (now - state.deadline) / state.period;
            state.deadline += (missed + 1) * state.period;
            true
        });
        calls
    }

    /// Earliest deadline of any armed alarm.
    #[inline]
    pub fn next_deadline(&self) -> Option<u64> {
        self.armed.values().map(|a| a.deadline).min()
    }
}

fn init(ctx: &mut HleContext<'_>, alarm: u32, name: u32) -> Result<(), HleError> {
    ctx.memory.fill(alarm, ALARM_SIZE, 0)?;
    ctx.memory.write_u32(alarm + offset::MAGIC, ALARM_MAGIC)?;
    ctx.memory.write_u32(alarm + offset::NAME, name)?;
    ctx.os.coreinit.alarms.armed.remove(&alarm);
    Ok(())
}

fn arm(
    ctx: &mut HleContext<'_>,
    alarm: u32,
    deadline: u64,
    period: u64,
    handler: u32,
) -> Result<(), HleError> {
    arm_in(ctx, alarm, deadline, period, handler, 0)
}

/// [`arm`], with fired alarms going to `queue` when it is not 0.
fn arm_in(
    ctx: &mut HleContext<'_>,
    alarm: u32,
    deadline: u64,
    period: u64,
    handler: u32,
    queue: u32,
) -> Result<(), HleError> {
    // Alarms that fired and still wait in their alarm queue cannot be set.
    if ctx.os.coreinit.alarms.queued.values().any(|q| q.contains(&alarm)) {
        return Ok(());
    }
    ctx.memory.write_u32(alarm + offset::ALARM_QUEUE, queue)?;
    ctx.memory.write_u64(alarm + offset::NEXT_TIME, deadline)?;
    ctx.memory.write_u64(alarm + offset::PERIOD, period)?;
    if ctx.os.coreinit.alarms.context == 0 {
        ctx.os.coreinit.alarms.context = ctx.os.registry.allocate_data(0x320, 8);
    }
    ctx.memory.write_u32(alarm + offset::HANDLER, handler)?;
    let tag = ctx.memory.read_u32(alarm + offset::TAG)?;
    let start = deadline;
    ctx.os
        .coreinit
        .alarms
        .armed
        .insert(alarm, ArmedAlarm { handler, deadline, period, tag, queue, start });
    Ok(())
}

/// The first periodic deadline after now, counting from `start` (Cemu's `__OSInitiateAlarm`).
const fn next_period(start: u64, period: u64, now: u64) -> u64 {
    if start >= now { start } else { start + ((now - start) / period + 1) * period }
}

/// Writes the guest `head`/`tail` of `queue` from the host list.
fn sync_queue(ctx: &mut HleContext<'_>, queue: u32) -> Result<(), HleError> {
    let list = ctx.os.coreinit.alarms.queued.get(&queue);
    let head = list.and_then(|q| q.front().copied()).unwrap_or(0);
    let tail = list.and_then(|q| q.back().copied()).unwrap_or(0);
    ctx.memory.write_u32(queue + queue_offset::HEAD, head)?;
    ctx.memory.write_u32(queue + queue_offset::TAIL, tail)?;
    if head == 0 {
        ctx.os.coreinit.threads.alarm_queues_ready.remove(&queue);
    }
    Ok(())
}

#[hle_export(lib = "coreinit", name = "OSInitAlarmQueue")]
fn os_init_alarm_queue(ctx: &mut HleContext<'_>, queue: u32) -> Result<(), HleError> {
    os_init_alarm_queue_ex(ctx, queue, 0)
}

#[hle_export(lib = "coreinit", name = "OSInitAlarmQueueEx")]
fn os_init_alarm_queue_ex(ctx: &mut HleContext<'_>, queue: u32, name: u32) -> Result<(), HleError> {
    ctx.memory.fill(queue, ALARM_QUEUE_SIZE, 0)?;
    ctx.memory.write_u32(queue + queue_offset::MAGIC, ALARM_QUEUE_MAGIC)?;
    ctx.memory.write_u32(queue + queue_offset::NAME, name)?;
    ctx.os.coreinit.alarms.queued.remove(&queue);
    ctx.os.coreinit.threads.alarm_queues_ready.remove(&queue);
    Ok(())
}

/// Fires once, `delay` ticks from now, into `queue`.
#[hle_export(lib = "coreinit", name = "OSSetAlarmEx")]
fn os_set_alarm_ex(
    ctx: &mut HleContext<'_>,
    alarm: u32,
    delay: u64,
    handler: u32,
    queue: u32,
) -> Result<bool, HleError> {
    if delay.cast_signed() <= 0 {
        return Ok(true);
    }
    let deadline = ctx.os.timebase.ticks_since_epoch().saturating_add(delay);
    arm_in(ctx, alarm, deadline, 0, handler, queue)?;
    Ok(true)
}

/// Fires at `start`, then every `period` ticks, into `queue`.
#[hle_export(lib = "coreinit", name = "OSSetPeriodicAlarmEx")]
fn os_set_periodic_alarm_ex(
    ctx: &mut HleContext<'_>,
    alarm: u32,
    start: u64,
    period: u64,
    handler: u32,
    queue: u32,
) -> Result<bool, HleError> {
    if period.cast_signed() <= 0 {
        return Ok(true);
    }
    let now = ctx.os.timebase.ticks_since_epoch();
    ctx.memory.write_u64(alarm + offset::START_TIME, start)?;
    arm_in(ctx, alarm, next_period(start, period, now), period, handler, queue)?;
    if let Some(armed) = ctx.os.coreinit.alarms.armed.get_mut(&alarm) {
        armed.start = start;
    }
    Ok(true)
}

/// Takes the oldest fired alarm out of `queue`; waits for one unless `no_wait`.
#[hle_export(lib = "coreinit", name = "OSGetAlarmFromQueue")]
fn os_get_alarm_from_queue(
    ctx: &mut HleContext<'_>,
    queue: u32,
    alarm_out: u32,
    context_out: u32,
    no_wait: bool,
) -> Result<bool, HleError> {
    ctx.os.coreinit.threads.take_woke_from();
    let Some(alarm) = ctx.os.coreinit.alarms.queued.get_mut(&queue).and_then(|q| q.pop_front())
    else {
        if no_wait {
            ctx.memory.write_u32(alarm_out, 0)?;
            ctx.memory.write_u32(context_out, 0)?;
            return Ok(false);
        }
        crate::coreinit::thread::block(ctx, crate::coreinit::thread::Wait::AlarmQueue(queue));
        return Ok(false);
    };
    sync_queue(ctx, queue)?;
    let context = ctx.os.coreinit.alarms.context;
    ctx.memory.write_u32(alarm + offset::CONTEXT, context)?;
    // Periodic alarms are only set again once they are taken out of their alarm queue.
    let period = ctx.memory.read_u64(alarm + offset::PERIOD)?;
    if period != 0 {
        let start = ctx.memory.read_u64(alarm + offset::START_TIME)?;
        let handler = ctx.memory.read_u32(alarm + offset::HANDLER)?;
        let now = ctx.os.timebase.ticks_since_epoch();
        arm_in(ctx, alarm, next_period(start, period, now), period, handler, queue)?;
        if let Some(armed) = ctx.os.coreinit.alarms.armed.get_mut(&alarm) {
            armed.start = start;
        }
    }
    ctx.memory.write_u32(alarm_out, alarm)?;
    ctx.memory.write_u32(context_out, context)?;
    Ok(true)
}

#[hle_export(lib = "coreinit", name = "OSCreateAlarm")]
fn os_create_alarm(ctx: &mut HleContext<'_>, alarm: u32) -> Result<(), HleError> {
    init(ctx, alarm, 0)
}

#[hle_export(lib = "coreinit", name = "OSCreateAlarmEx")]
fn os_create_alarm_ex(ctx: &mut HleContext<'_>, alarm: u32, name: u32) -> Result<(), HleError> {
    init(ctx, alarm, name)
}

/// Fires once, `delay` ticks from now.
#[hle_export(lib = "coreinit", name = "OSSetAlarm")]
fn os_set_alarm(
    ctx: &mut HleContext<'_>,
    alarm: u32,
    delay: u64,
    handler: u32,
) -> Result<bool, HleError> {
    let deadline = ctx.os.timebase.ticks_since_epoch().saturating_add(delay);
    arm(ctx, alarm, deadline, 0, handler)?;
    Ok(true)
}

/// Fires at absolute time `start`, then every `period` ticks.
#[hle_export(lib = "coreinit", name = "OSSetPeriodicAlarm")]
fn os_set_periodic_alarm(
    ctx: &mut HleContext<'_>,
    alarm: u32,
    start: u64,
    period: u64,
    handler: u32,
) -> Result<bool, HleError> {
    let now = ctx.os.timebase.ticks_since_epoch();
    let deadline = if start == 0 { now + period } else { start };
    arm(ctx, alarm, deadline, period.max(1), handler)?;
    Ok(true)
}

#[hle_export(lib = "coreinit", name = "OSCancelAlarm")]
fn os_cancel_alarm(ctx: &mut HleContext<'_>, alarm: u32) -> bool {
    ctx.os.coreinit.alarms.armed.remove(&alarm).is_some()
}

#[hle_export(lib = "coreinit", name = "OSCancelAlarms")]
fn os_cancel_alarms(ctx: &mut HleContext<'_>, tag: u32) {
    ctx.os.coreinit.alarms.armed.retain(|_, a| a.tag != tag);
}

#[hle_export(lib = "coreinit", name = "OSSetAlarmTag")]
fn os_set_alarm_tag(ctx: &mut HleContext<'_>, alarm: u32, tag: u32) -> Result<(), HleError> {
    ctx.memory.write_u32(alarm + offset::TAG, tag)?;
    if let Some(armed) = ctx.os.coreinit.alarms.armed.get_mut(&alarm) {
        armed.tag = tag;
    }
    Ok(())
}

#[hle_export(lib = "coreinit", name = "OSSetAlarmUserData")]
fn os_set_alarm_user_data(ctx: &mut HleContext<'_>, alarm: u32, data: u32) -> Result<(), HleError> {
    Ok(ctx.memory.write_u32(alarm + offset::USER_DATA, data)?)
}

#[hle_export(lib = "coreinit", name = "OSGetAlarmUserData")]
fn os_get_alarm_user_data(ctx: &mut HleContext<'_>, alarm: u32) -> Result<u32, HleError> {
    Ok(ctx.memory.read_u32(alarm + offset::USER_DATA)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Intent: an alarm set with an `OSAlarmQueue` goes to that queue when it fires instead
    /// of running its handler, as Cemu's alarm thread does.
    /// Pass: nothing is called, the alarm leaves the armed set and waits in its queue.
    #[test]
    fn queued_alarms_wait_in_their_queue() {
        let mut alarms = Alarms::default();
        let queued =
            ArmedAlarm { handler: 0x100, deadline: 10, queue: 0x500, ..Default::default() };
        alarms.armed.insert(0x10, queued);
        assert_eq!(alarms.fire_due(20), []);
        assert!(alarms.armed.is_empty());
        assert_eq!(alarms.queued[&0x500], [0x10]);
    }

    #[test]
    fn periodic_alarms_skip_missed_periods() {
        let mut alarms = Alarms { context: 0x99, ..Alarms::default() };
        alarms
            .armed
            .insert(0x10, ArmedAlarm { handler: 0x100, deadline: 50, ..ArmedAlarm::default() });
        alarms.armed.insert(
            0x20,
            ArmedAlarm { handler: 0x200, deadline: 100, period: 10, ..ArmedAlarm::default() },
        );
        assert_eq!(alarms.fire_due(40), []);
        let fired = alarms.fire_due(125);
        assert_eq!(fired.len(), 2);
        assert_eq!(fired[1], GuestCall { function: 0x200, args: vec![0x20, 0x99] });
        assert!(!alarms.armed.contains_key(&0x10), "one-shot alarms disarm");
        assert_eq!(alarms.next_deadline(), Some(130));
    }
}
