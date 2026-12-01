//! `nfc` and `ntag`: the GamePad's NFC reader and the tag format titles store data in, as
//! Cemu's `nfc.cpp` and `ntag.cpp` with no tag ever on the reader.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "read the tag      │   │ nfc.rs                   │   │ "no tag" once the  │
//! │ within 2 s"        │──►│ ──────────────────────── │──►│ time is up         │
//! │                    │   │ NFC reader               │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Each channel keeps Cemu's state machine: a read, write or raw command waits for a tag
//! until its discovery timeout, and `NFCProc` (which the title calls every frame) then calls
//! the title back with "no tag". `ntag` is a layer over the same channel whose callbacks get
//! `NTAG` result codes. Loading tag dumps is not ported, so a tag is never seen. Terms such as
//! HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;
use wiiu_peripherals::timebase::FREQUENCY;

use crate::hle::{HleContext, HleError, HleExport, callback::GuestCall};

const CHANNELS: usize = 2;
/// `NFC_MODE_*`.
const MODE_INVALID: i32 = -1;
const MODE_IDLE: i32 = 0;
const MODE_ACTIVE: i32 = 1;
/// `NFC_STATE_*`.
const STATE_UNINITIALIZED: u32 = 0;
const STATE_INITIALIZED: u32 = 1;
const STATE_IDLE: u32 = 2;
const STATE_READ: u32 = 3;
const STATE_WRITE: u32 = 4;
const STATE_ABORT: u32 = 5;
const STATE_SEND_RAW_DATA: u32 = 0xA;
/// `NFC_RESULT_BASE_*` and the detail codes ORed into them.
const BASE_READ: i32 = -0x200;
const BASE_WRITE: i32 = -0x300;
const BASE_ABORT: i32 = -0x700;
const BASE_SEND_RAW_DATA: i32 = -0xA00;
const BASE_SET_MODE: i32 = -0xB00;
const BASE_GET_TAG_INFO: i32 = -0x1400;
const NO_TAG: i32 = 0x01;
const UID_MISMATCH: i32 = 0x0A;
const UNINITIALIZED: i32 = 0x20;
const INVALID_STATE: i32 = 0x21;
const INVALID_MODE: i32 = 0x24;
const TAG_INFO_TIMEOUT: i32 = 0x7A;
/// `NTAG_RESULT_*`.
const NTAG_UNINITIALIZED: i32 = -0x3E7;
const NTAG_INVALID_STATE: i32 = -0x3E6;
const NTAG_NO_TAG: i32 = -0x3E5;
const NTAG_INVALID: i32 = -0x3E1;
const NTAG_UID_MISMATCH: i32 = -0x3DB;
/// Guest buffers the callbacks point into: `NFCTagInfo`, the read uid, `NTAGData`.
const TAG_INFO: u32 = 0x00;
const TAG_INFO_SIZE: u32 = 0x2D;
const READ_UID: u32 = 0x30;
const NTAG_DATA: u32 = 0x40;
const NTAG_DATA_SIZE: u32 = 0x8C;
const SCRATCH_PER_CHANNEL: u32 = 0x100;

/// Who started the operation in progress, which decides the callback it ends with.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Caller {
    #[default]
    Nfc,
    /// `NFCGetTagInfo` over a raw command.
    TagInfo,
    /// `NTAGRead`, and `NTAGWrite`, which reads the tag first.
    NtagRead,
    NtagWrite,
    NtagAbort,
}

/// `NFCContext` without the tag.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, Default)]
struct Channel {
    initialized: bool,
    state: u32,
    mode: i32,
    /// Timebase tick at which a waiting command gives up; `u64::MAX` waits for ever.
    deadline: u64,
    caller: Caller,
    callback: u32,
    context: u32,
    /// The abort's own callback; the command it ends never calls back.
    abort_callback: u32,
    abort_context: u32,
    abort_caller: Caller,
}

/// Both channels and the guest buffers handed to callbacks.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default)]
pub struct NfcState {
    channels: [Channel; CHANNELS],
    scratch: u32,
}

const fn result(base: i32, detail: i32) -> i32 {
    base | detail
}

/// `__NTAGConvertNFCResult`.
const fn ntag_result(result: i32) -> i32 {
    if result == 0 {
        return 0;
    }
    match result & 0xFF {
        UNINITIALIZED => NTAG_UNINITIALIZED,
        INVALID_STATE => NTAG_INVALID_STATE,
        NO_TAG => NTAG_NO_TAG,
        UID_MISMATCH => NTAG_UID_MISMATCH,
        _ => NTAG_INVALID,
    }
}

fn channel<'a>(ctx: &'a mut HleContext<'_>, chan: u32) -> Option<&'a mut Channel> {
    ctx.os.nfc.channels.get_mut(chan as usize)
}

fn scratch(ctx: &mut HleContext<'_>, chan: u32) -> Result<u32, HleError> {
    if ctx.os.nfc.scratch == 0 {
        let size = SCRATCH_PER_CHANNEL * CHANNELS as u32;
        let base = ctx.os.registry.allocate_data(size, 64);
        ctx.os.registry.commit(ctx.memory)?;
        ctx.memory.fill(base, size, 0)?;
        ctx.os.nfc.scratch = base;
    }
    Ok(ctx.os.nfc.scratch + chan * SCRATCH_PER_CHANNEL)
}

fn deadline(ctx: &HleContext<'_>, milliseconds: u32) -> u64 {
    if milliseconds == 0 {
        return u64::MAX;
    }
    ctx.os.timebase.ticks_since_boot() + u64::from(milliseconds) * FREQUENCY / 1000
}

/// `NFCInitEx`: clears the channel and marks it initialized.
fn init(ctx: &mut HleContext<'_>, chan: u32) -> i32 {
    if let Some(channel) = channel(ctx, chan) {
        *channel = Channel { initialized: true, state: STATE_INITIALIZED, ..Channel::default() };
    }
    0
}

fn shutdown(ctx: &mut HleContext<'_>, chan: u32) -> i32 {
    if let Some(channel) = channel(ctx, chan) {
        *channel = Channel::default();
    }
    0
}

fn is_init(ctx: &mut HleContext<'_>, chan: u32) -> bool {
    channel(ctx, chan).is_some_and(|channel| channel.initialized)
}

/// `NFCGetMode`.
fn mode(ctx: &mut HleContext<'_>, chan: u32) -> i32 {
    match channel(ctx, chan) {
        Some(channel) if channel.initialized && channel.state != STATE_UNINITIALIZED => {
            channel.mode
        }
        _ => MODE_INVALID,
    }
}

/// Starts a command that waits for a tag: the checks `NFCRead`, `NFCWrite` and
/// `NFCSendRawData` share.
#[allow(clippy::too_many_arguments, reason = "the command's parts")]
fn start(
    ctx: &mut HleContext<'_>,
    chan: u32,
    base: i32,
    state: u32,
    timeout: u32,
    caller: Caller,
    callback: u32,
    context: u32,
) -> i32 {
    if !is_init(ctx, chan) {
        return result(base, UNINITIALIZED);
    }
    // An active channel is set idle first, which always succeeds here.
    let deadline = deadline(ctx, timeout);
    let Some(channel) = channel(ctx, chan) else { return result(base, UNINITIALIZED) };
    if channel.mode == MODE_ACTIVE {
        channel.mode = MODE_IDLE;
    }
    if channel.state != STATE_IDLE {
        return result(base, INVALID_STATE);
    }
    *channel = Channel { state, deadline, caller, callback, context, ..*channel };
    0
}

/// `NFCAbort`: the waiting command ends with the abort's callback instead.
fn abort(ctx: &mut HleContext<'_>, chan: u32, caller: Caller, callback: u32, context: u32) -> i32 {
    let Some(channel) = channel(ctx, chan).filter(|channel| channel.initialized) else {
        return result(BASE_ABORT, UNINITIALIZED);
    };
    if channel.state <= STATE_IDLE {
        return result(BASE_ABORT, INVALID_STATE);
    }
    channel.state = STATE_ABORT;
    channel.abort_callback = callback;
    channel.abort_context = context;
    channel.abort_caller = caller;
    0
}

/// `NFCProc`: ends a command whose discovery time ran out (no tag came) or that was aborted.
fn proc(ctx: &mut HleContext<'_>, chan: u32) -> Result<(), HleError> {
    let now = ctx.os.timebase.ticks_since_boot();
    let Some(channel) = channel(ctx, chan).filter(|channel| channel.initialized) else {
        return Ok(());
    };
    if channel.state == STATE_INITIALIZED {
        channel.state = STATE_IDLE;
    }
    if channel.state != STATE_ABORT && channel.deadline >= now {
        return Ok(());
    }
    let ended = *channel;
    if matches!(ended.state, STATE_READ | STATE_WRITE | STATE_ABORT | STATE_SEND_RAW_DATA) {
        channel.state = STATE_IDLE;
    }
    channel.mode = MODE_IDLE;
    let scratch = scratch(ctx, chan)?;
    let call = |function: u32, args: Vec<u32>| GuestCall { function, args };
    let call = match ended.state {
        STATE_ABORT => {
            let args = vec![chan, 0, ended.abort_context];
            Some(call(ended.abort_callback, args))
        }
        STATE_READ => {
            let error = result(BASE_READ, NO_TAG);
            match ended.caller {
                Caller::NtagRead => {
                    let data = scratch + NTAG_DATA;
                    ctx.memory.fill(data, NTAG_DATA_SIZE, 0)?;
                    let args = vec![chan, ntag_result(error).cast_unsigned(), data, ended.context];
                    Some(call(ended.callback, args))
                }
                Caller::NtagWrite => {
                    let args = vec![chan, ntag_result(error).cast_unsigned(), ended.context];
                    Some(call(ended.callback, args))
                }
                _ => {
                    let uid = scratch + READ_UID;
                    let args = vec![chan, error.cast_unsigned(), uid, 0, 0, 0, 0, 0, ended.context];
                    Some(call(ended.callback, args))
                }
            }
        }
        STATE_WRITE => {
            let error = result(BASE_WRITE, NO_TAG).cast_unsigned();
            Some(call(ended.callback, vec![chan, error, ended.context]))
        }
        STATE_SEND_RAW_DATA => {
            if ended.caller == Caller::TagInfo {
                let error = result(BASE_GET_TAG_INFO, TAG_INFO_TIMEOUT).cast_unsigned();
                let info = scratch + TAG_INFO;
                ctx.memory.fill(info, TAG_INFO_SIZE, 0)?;
                Some(call(ended.callback, vec![chan, error, info, ended.context]))
            } else {
                let error = result(BASE_SEND_RAW_DATA, NO_TAG).cast_unsigned();
                Some(call(ended.callback, vec![chan, error, 0, 0, ended.context]))
            }
        }
        _ => None,
    };
    if let Some(call) = call.filter(|call| call.function != 0) {
        ctx.os.callbacks.push(call);
    }
    Ok(())
}

// ---- nfc ------------------------------------------------------------------------

#[hle_export(lib = "nfc", name = "NFCInit")]
fn nfc_init(ctx: &mut HleContext<'_>, chan: u32) -> i32 {
    init(ctx, chan)
}

#[hle_export(lib = "nfc", name = "NFCInitEx")]
fn nfc_init_ex(ctx: &mut HleContext<'_>, chan: u32, _power_mode: u32) -> i32 {
    init(ctx, chan)
}

#[hle_export(lib = "nfc", name = "NFCShutdown")]
fn nfc_shutdown(ctx: &mut HleContext<'_>, chan: u32) -> i32 {
    shutdown(ctx, chan)
}

#[hle_export(lib = "nfc", name = "NFCIsInit")]
fn nfc_is_init(ctx: &mut HleContext<'_>, chan: u32) -> bool {
    is_init(ctx, chan)
}

#[hle_export(lib = "nfc", name = "NFCProc")]
fn nfc_proc(ctx: &mut HleContext<'_>, chan: u32) -> Result<(), HleError> {
    proc(ctx, chan)
}

#[hle_export(lib = "nfc", name = "NFCGetMode")]
fn nfc_get_mode(ctx: &mut HleContext<'_>, chan: u32) -> i32 {
    mode(ctx, chan)
}

#[hle_export(lib = "nfc", name = "NFCSetMode")]
fn nfc_set_mode(ctx: &mut HleContext<'_>, chan: u32, mode: i32) -> i32 {
    match channel(ctx, chan) {
        Some(channel) if channel.initialized && channel.state != STATE_UNINITIALIZED => {
            channel.mode = mode;
            0
        }
        Some(channel) if channel.initialized => result(BASE_SET_MODE, INVALID_STATE),
        _ => result(BASE_SET_MODE, UNINITIALIZED),
    }
}

/// Kept for a tag that never comes, so the callback is never called.
#[hle_export(lib = "nfc", name = "NFCSetTagDetectCallback")]
fn nfc_set_tag_detect_callback(
    _ctx: &mut HleContext<'_>,
    _chan: u32,
    _callback: u32,
    _context: u32,
) {
}

#[hle_export(lib = "nfc", name = "NFCAbort")]
fn nfc_abort(ctx: &mut HleContext<'_>, chan: u32, callback: u32, context: u32) -> i32 {
    abort(ctx, chan, Caller::Nfc, callback, context)
}

/// Like Cemu, a raw command must start discovery.
#[hle_export(lib = "nfc", name = "NFCSendRawData")]
#[allow(clippy::too_many_arguments, reason = "the guest call's parameters")]
fn nfc_send_raw_data(
    ctx: &mut HleContext<'_>,
    chan: u32,
    start_discovery: bool,
    discovery_timeout: u32,
    _command_timeout: u32,
    _command_size: u32,
    _response_size: u32,
    _command: u32,
    callback: u32,
    context: u32,
) -> i32 {
    if !is_init(ctx, chan) {
        return result(BASE_SEND_RAW_DATA, UNINITIALIZED);
    }
    if !start_discovery {
        return result(BASE_SEND_RAW_DATA, INVALID_MODE);
    }
    let state = STATE_SEND_RAW_DATA;
    start(ctx, chan, BASE_SEND_RAW_DATA, state, discovery_timeout, Caller::Nfc, callback, context)
}

/// A raw command whose callback gets the tag's `NFCTagInfo`; "no tag" becomes a timeout.
#[hle_export(lib = "nfc", name = "NFCGetTagInfo")]
fn nfc_get_tag_info(
    ctx: &mut HleContext<'_>,
    chan: u32,
    timeout: u32,
    callback: u32,
    context: u32,
) -> i32 {
    let base = BASE_SEND_RAW_DATA;
    let error =
        start(ctx, chan, base, STATE_SEND_RAW_DATA, timeout, Caller::TagInfo, callback, context);
    if error == result(BASE_SEND_RAW_DATA, NO_TAG) {
        return result(BASE_GET_TAG_INFO, TAG_INFO_TIMEOUT);
    }
    error
}

#[hle_export(lib = "nfc", name = "NFCRead")]
fn nfc_read(
    ctx: &mut HleContext<'_>,
    chan: u32,
    timeout: u32,
    _uid: u32,
    _uid_mask: u32,
    callback: u32,
    context: u32,
) -> i32 {
    start(ctx, chan, BASE_READ, STATE_READ, timeout, Caller::Nfc, callback, context)
}

#[hle_export(lib = "nfc", name = "NFCWrite")]
#[allow(clippy::too_many_arguments, reason = "the guest call's parameters")]
fn nfc_write(
    ctx: &mut HleContext<'_>,
    chan: u32,
    timeout: u32,
    _uid: u32,
    _uid_mask: u32,
    _size: u32,
    _data: u32,
    callback: u32,
    context: u32,
) -> i32 {
    start(ctx, chan, BASE_WRITE, STATE_WRITE, timeout, Caller::Nfc, callback, context)
}

// ---- ntag -----------------------------------------------------------------------

#[hle_export(lib = "ntag", name = "NTAGInit")]
fn ntag_init(ctx: &mut HleContext<'_>, chan: u32) -> i32 {
    ntag_result(init(ctx, chan))
}

#[hle_export(lib = "ntag", name = "NTAGInitEx")]
fn ntag_init_ex(ctx: &mut HleContext<'_>, chan: u32) -> i32 {
    ntag_result(init(ctx, chan))
}

#[hle_export(lib = "ntag", name = "NTAGShutdown")]
fn ntag_shutdown(ctx: &mut HleContext<'_>, chan: u32) -> i32 {
    ntag_result(shutdown(ctx, chan))
}

#[hle_export(lib = "ntag", name = "NTAGIsInit")]
fn ntag_is_init(ctx: &mut HleContext<'_>, chan: u32) -> bool {
    is_init(ctx, chan)
}

#[hle_export(lib = "ntag", name = "NTAGProc")]
fn ntag_proc(ctx: &mut HleContext<'_>, chan: u32) -> Result<(), HleError> {
    proc(ctx, chan)
}

/// The format a tag must have; only checked when a tag is read, which never happens here.
#[hle_export(lib = "ntag", name = "NTAGSetFormatSettings")]
fn ntag_set_format_settings(_ctx: &mut HleContext<'_>, _settings: u32) {}

#[hle_export(lib = "ntag", name = "NTAGSetTagDetectCallback")]
fn ntag_set_tag_detect_callback(
    _ctx: &mut HleContext<'_>,
    _chan: u32,
    _callback: u32,
    _context: u32,
) {
}

#[hle_export(lib = "ntag", name = "NTAGAbort")]
fn ntag_abort(ctx: &mut HleContext<'_>, chan: u32, callback: u32, context: u32) -> i32 {
    ntag_result(abort(ctx, chan, Caller::NtagAbort, callback, context))
}

#[hle_export(lib = "ntag", name = "NTAGRead")]
fn ntag_read(
    ctx: &mut HleContext<'_>,
    chan: u32,
    timeout: u32,
    _uid: u32,
    _uid_mask: u32,
    callback: u32,
    context: u32,
) -> i32 {
    let base = BASE_READ;
    ntag_result(start(ctx, chan, base, STATE_READ, timeout, Caller::NtagRead, callback, context))
}

/// Reads the tag first (to keep its headers), as Cemu does.
#[hle_export(lib = "ntag", name = "NTAGWrite")]
#[allow(clippy::too_many_arguments, reason = "the guest call's parameters")]
fn ntag_write(
    ctx: &mut HleContext<'_>,
    chan: u32,
    timeout: u32,
    _uid: u32,
    _size: u32,
    _data: u32,
    callback: u32,
    context: u32,
) -> i32 {
    let base = BASE_READ;
    ntag_result(start(ctx, chan, base, STATE_READ, timeout, Caller::NtagWrite, callback, context))
}

/// Not implemented by Cemu either.
#[hle_export(lib = "ntag", name = "NTAGFormat")]
#[allow(clippy::too_many_arguments, reason = "the guest call's parameters")]
fn ntag_format(
    _ctx: &mut HleContext<'_>,
    _chan: u32,
    _timeout: u32,
    _uid: u32,
    _size: u32,
    _data: u32,
    _callback: u32,
    _context: u32,
) -> i32 {
    NTAG_INVALID
}

pub const EXPORTS: &[HleExport] = &[
    NFC_INIT,
    NFC_INIT_EX,
    NFC_SHUTDOWN,
    NFC_IS_INIT,
    NFC_PROC,
    NFC_GET_MODE,
    NFC_SET_MODE,
    NFC_SET_TAG_DETECT_CALLBACK,
    NFC_ABORT,
    NFC_SEND_RAW_DATA,
    NFC_GET_TAG_INFO,
    NFC_READ,
    NFC_WRITE,
    NTAG_INIT,
    NTAG_INIT_EX,
    NTAG_SHUTDOWN,
    NTAG_IS_INIT,
    NTAG_PROC,
    NTAG_SET_FORMAT_SETTINGS,
    NTAG_SET_TAG_DETECT_CALLBACK,
    NTAG_ABORT,
    NTAG_READ,
    NTAG_WRITE,
    NTAG_FORMAT,
];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::TestEnv;

    /// Intent: a read with a discovery timeout ends with "no tag" once `NFCProc` sees the
    /// time is up, as in Cemu with nothing on the reader.
    /// Pass: modes follow `NFCSetMode`; a second read while one waits is refused; after the
    /// timeout `NTAGProc` queues the callback with `NTAG_RESULT_NO_TAG`.
    #[test]
    fn read_times_out_with_no_tag() {
        let mut env = TestEnv::new();
        assert_eq!(env.call("nfc", "NFCGetMode", &[0]).cast_signed(), -1);
        assert_eq!(env.call("ntag", "NTAGInit", &[0]), 0);
        env.call("ntag", "NTAGProc", &[0]);
        assert_eq!(env.call("nfc", "NFCSetMode", &[0, 1]), 0);
        assert_eq!(env.call("nfc", "NFCGetMode", &[0]), 1);
        assert_eq!(env.call("ntag", "NTAGRead", &[0, 1, 0, 0, 0x1234, 7]), 0);
        assert_eq!(env.call("ntag", "NTAGRead", &[0, 1, 0, 0, 0x1234, 7]).cast_signed(), -0x3E6);
        std::thread::sleep(std::time::Duration::from_millis(5));
        env.call("ntag", "NTAGProc", &[0]);
        assert_eq!(env.os.callbacks.pending(), 1);
    }
}
