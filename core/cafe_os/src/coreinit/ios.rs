//! `IOS_Open`, `IOS_Close`, `IOS_Ioctl(v)` and their async forms: raw IPC to IOSU devices, as
//! Cemu's `coreinit_IPC.cpp`.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "open /dev/odm and │   │ coreinit/ios.rs          │   │ a device handle,   │
//! │ ask it something"  │──►│ ──────────────────────── │──►│ an answer, or      │
//! │                    │   │ raw IOSU requests        │   │ IOS_ERROR_INVALID  │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Most titles go through the libraries (`FS*`, `nn_*`), which this emulator answers directly;
//! a few talk to devices themselves. Opening works for the devices Cemu's IOSU registers.
//! The disc drive (`/dev/odm`) answers its state query as Cemu does ("no disc": the title runs
//! from installed content); other requests succeed without writing anything. Async requests
//! call back `(result, user)` like Cemu's IPC threads. Terms such as HLE, JIT or shader are
//! explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;
use wiiu_iosu::{DeviceHandle, DeviceKind};

use crate::hle::{HleContext, HleError, HleExport, callback::GuestCall};

const IOS_ERROR_OK: i32 = 0;
const IOS_ERROR_INVALID: i32 = -4;
/// `ODM_CMD_OPERATION_TYPE::CHECK_STATE`.
const ODM_CHECK_STATE: u32 = 4;
/// `ODM_STATE::NO_DISC`.
const ODM_NO_DISC: u32 = 10;

#[hle_export(lib = "coreinit", name = "IOS_Open")]
fn ios_open(ctx: &mut HleContext<'_>, path: u32, _flags: u32) -> Result<i32, HleError> {
    let path = ctx.memory.read_c_string(path, 32)?;
    Ok(ctx.iosu.open(&path).map_or(IOS_ERROR_INVALID, |handle| handle.0.cast_signed()))
}

#[hle_export(lib = "coreinit", name = "IOS_Close")]
fn ios_close(ctx: &mut HleContext<'_>, handle: u32) -> Result<i32, HleError> {
    Ok(ctx.iosu.close(DeviceHandle(handle)).map_or(IOS_ERROR_INVALID, |()| IOS_ERROR_OK))
}

/// Answers one `IOS_Ioctl`.
fn ioctl(
    ctx: &mut HleContext<'_>,
    handle: u32,
    request: u32,
    out: u32,
    out_size: u32,
) -> Result<i32, HleError> {
    match ctx.iosu.device(DeviceHandle(handle)) {
        None => Ok(IOS_ERROR_INVALID),
        Some(DeviceKind::Odm) if request == ODM_CHECK_STATE && out != 0 && out_size >= 4 => {
            ctx.memory.write_u32(out, ODM_NO_DISC)?;
            Ok(IOS_ERROR_OK)
        }
        Some(_) => Ok(IOS_ERROR_OK),
    }
}

/// Answers one `IOS_Ioctlv`.
fn ioctlv(ctx: &HleContext<'_>, handle: u32) -> i32 {
    if ctx.iosu.device(DeviceHandle(handle)).is_some() { IOS_ERROR_OK } else { IOS_ERROR_INVALID }
}

/// Queues the async result callback; the call itself reports the request as sent.
fn reply_async(ctx: &mut HleContext<'_>, result: i32, function: u32, user: u32) -> i32 {
    if result != IOS_ERROR_OK {
        return result;
    }
    if function != 0 {
        ctx.os.callbacks.push(GuestCall { function, args: vec![result.cast_unsigned(), user] });
    }
    IOS_ERROR_OK
}

#[hle_export(lib = "coreinit", name = "IOS_Ioctl")]
fn ios_ioctl(
    ctx: &mut HleContext<'_>,
    handle: u32,
    request: u32,
    _input: u32,
    _input_size: u32,
    out: u32,
    out_size: u32,
) -> Result<i32, HleError> {
    ioctl(ctx, handle, request, out, out_size)
}

#[hle_export(lib = "coreinit", name = "IOS_IoctlAsync")]
#[allow(clippy::too_many_arguments, reason = "the guest call's parameters")]
fn ios_ioctl_async(
    ctx: &mut HleContext<'_>,
    handle: u32,
    request: u32,
    _input: u32,
    _input_size: u32,
    out: u32,
    out_size: u32,
    function: u32,
    user: u32,
) -> Result<i32, HleError> {
    let result = ioctl(ctx, handle, request, out, out_size)?;
    Ok(reply_async(ctx, result, function, user))
}

#[hle_export(lib = "coreinit", name = "IOS_Ioctlv")]
fn ios_ioctlv(
    ctx: &mut HleContext<'_>,
    handle: u32,
    _request: u32,
    _in_count: u32,
    _out_count: u32,
    _vectors: u32,
) -> Result<i32, HleError> {
    Ok(ioctlv(ctx, handle))
}

#[hle_export(lib = "coreinit", name = "IOS_IoctlvAsync")]
#[allow(clippy::too_many_arguments, reason = "the guest call's parameters")]
fn ios_ioctlv_async(
    ctx: &mut HleContext<'_>,
    handle: u32,
    _request: u32,
    _in_count: u32,
    _out_count: u32,
    _vectors: u32,
    function: u32,
    user: u32,
) -> Result<i32, HleError> {
    let result = ioctlv(ctx, handle);
    Ok(reply_async(ctx, result, function, user))
}

pub const EXPORTS: &[HleExport] =
    &[IOS_OPEN, IOS_CLOSE, IOS_IOCTL, IOS_IOCTL_ASYNC, IOS_IOCTLV, IOS_IOCTLV_ASYNC];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    /// Intent: known devices open, unknown ones fail, and the disc drive reports "no disc".
    /// Pass: `/dev/odm` gives a positive handle, `/dev/nope` -4; CHECK_STATE writes 10; after
    /// closing, ioctl on the handle is -4.
    #[test]
    fn opens_devices_and_answers_disc_state() {
        let mut env = TestEnv::new();
        let (path, out) = (SCRATCH, SCRATCH + 0x40);
        env.memory.write_bytes(path, b"/dev/odm\0").unwrap();
        let handle = env.call("coreinit", "IOS_Open", &[path, 0]);
        assert!(handle.cast_signed() > 0);
        assert_eq!(env.call("coreinit", "IOS_Ioctl", &[handle, 4, 0, 0, out, 4]), 0);
        assert_eq!(env.memory.read_u32(out).unwrap(), 10);
        assert_eq!(env.call("coreinit", "IOS_Close", &[handle]), 0);
        assert_eq!(
            env.call("coreinit", "IOS_Ioctl", &[handle, 4, 0, 0, out, 4]),
            (-4_i32).cast_unsigned()
        );
        env.memory.write_bytes(path, b"/dev/nope\0").unwrap();
        assert_eq!(env.call("coreinit", "IOS_Open", &[path, 0]), (-4_i32).cast_unsigned());
    }
}
