//! `nn_ac`: the console's internet connection, always up.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "am I online?      │   │ nn_ac.rs                 │   │ connected, with a  │
//! │ what is my IP?"    │──►│ ──────────────────────── │──►│ LAN address        │
//! │                    │   │ connection manager       │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Answers as Cemu's `nn_ac.cpp` does: connected, status OK, no last error. The address is
//! Cemu's fallback (192.168.0.100/24) rather than the host's own. Terms such as HLE, JIT or
//! shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::hle::{HleContext, HleError, HleExport};

/// `nn::Result` success of module `nn_ac` (13).
const AC_SUCCESS: u32 = 13 << 20;
/// Cemu's fallback address and mask.
const LOCAL_IP: u32 = u32::from_be_bytes([192, 168, 0, 100]);
const SUBNET_MASK: u32 = u32::from_be_bytes([255, 255, 255, 0]);

/// Writes `value` to `out` unless the title passed no pointer.
fn write_opt(ctx: &mut HleContext<'_>, out: u32, value: u32) -> Result<(), HleError> {
    if out != 0 {
        ctx.memory.write_u32(out, value)?;
    }
    Ok(())
}

#[hle_export(lib = "nn_ac", name = "Initialize__Q2_2nn2acFv")]
fn initialize(_ctx: &mut HleContext<'_>) -> u32 {
    AC_SUCCESS
}

/// 0 rather than a built result: Terraria expects 0 on success (Cemu's note).
#[hle_export(lib = "nn_ac", name = "Connect__Q2_2nn2acFv")]
fn connect(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

#[hle_export(lib = "nn_ac", name = "ConnectAsync__Q2_2nn2acFv")]
fn connect_async(_ctx: &mut HleContext<'_>) -> u32 {
    AC_SUCCESS
}

#[hle_export(lib = "nn_ac", name = "GetConnectResult__Q2_2nn2acFPQ2_2nn6Result")]
fn get_connect_result(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    write_opt(ctx, out, AC_SUCCESS)?;
    Ok(AC_SUCCESS)
}

#[hle_export(lib = "nn_ac", name = "GetLastErrorCode__Q2_2nn2acFPUi")]
fn get_last_error_code(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    write_opt(ctx, out, 0)?;
    Ok(AC_SUCCESS)
}

#[hle_export(lib = "nn_ac", name = "GetConnectStatus__Q2_2nn2acFPQ3_2nn2ac6Status")]
fn get_connect_status(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    write_opt(ctx, out, 0)?;
    Ok(AC_SUCCESS)
}

#[hle_export(lib = "nn_ac", name = "GetStatus__Q2_2nn2acFPQ3_2nn2ac6Status")]
fn get_status(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    write_opt(ctx, out, 0)?;
    Ok(AC_SUCCESS)
}

#[hle_export(lib = "nn_ac", name = "IsApplicationConnected__Q2_2nn2acFPb")]
fn is_application_connected(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    if out != 0 {
        ctx.memory.write_u8(out, 1)?;
    }
    Ok(AC_SUCCESS)
}

#[hle_export(lib = "nn_ac", name = "GetAssignedAddress__Q2_2nn2acFPUl")]
fn get_assigned_address(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, LOCAL_IP)?;
    Ok(AC_SUCCESS)
}

#[hle_export(lib = "nn_ac", name = "GetAssignedSubnet__Q2_2nn2acFPUl")]
fn get_assigned_subnet(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, SUBNET_MASK)?;
    Ok(AC_SUCCESS)
}

#[hle_export(lib = "nn_ac", name = "IsSystemConnected__Q2_2nn2acFPbPQ3_2nn2ac6ApType")]
fn is_system_connected(
    ctx: &mut HleContext<'_>,
    connected: u32,
    ap_type: u32,
) -> Result<u32, HleError> {
    ctx.memory.write_u32(ap_type, 0)?;
    ctx.memory.write_u8(connected, 1)?;
    Ok(0)
}

#[hle_export(lib = "nn_ac", name = "IsConfigExisting__Q2_2nn2acFQ3_2nn2ac11ConfigIdNumPb")]
fn is_config_existing(ctx: &mut HleContext<'_>, _config: u32, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u8(out, 0)?;
    Ok(0)
}

// The C wrappers.

#[hle_export(lib = "nn_ac", name = "ACInitialize")]
fn ac_initialize(_ctx: &mut HleContext<'_>) -> u32 {
    AC_SUCCESS
}

#[hle_export(lib = "nn_ac", name = "ACIsSuccess")]
fn ac_is_success(ctx: &mut HleContext<'_>, result: u32) -> Result<u32, HleError> {
    Ok(u32::from(ctx.memory.read_u32(result)? & 0x8000_0000 == 0))
}

#[hle_export(lib = "nn_ac", name = "ACIsFailure")]
fn ac_is_failure(ctx: &mut HleContext<'_>, result: u32) -> Result<u32, HleError> {
    Ok(u32::from(ctx.memory.read_u32(result)? & 0x8000_0000 != 0))
}

#[hle_export(lib = "nn_ac", name = "ACGetConnectStatus")]
fn ac_get_connect_status(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    write_opt(ctx, out, 0)?;
    Ok(AC_SUCCESS)
}

#[hle_export(lib = "nn_ac", name = "ACGetStatus")]
fn ac_get_status(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    write_opt(ctx, out, 0)?;
    Ok(AC_SUCCESS)
}

#[hle_export(lib = "nn_ac", name = "ACConnectAsync")]
fn ac_connect_async(_ctx: &mut HleContext<'_>) -> u32 {
    AC_SUCCESS
}

#[hle_export(lib = "nn_ac", name = "ACIsApplicationConnected")]
fn ac_is_application_connected(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, 1)?;
    Ok(AC_SUCCESS)
}

#[hle_export(lib = "nn_ac", name = "ACGetAssignedAddress")]
fn ac_get_assigned_address(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, LOCAL_IP)?;
    Ok(AC_SUCCESS)
}

pub const EXPORTS: &[HleExport] = &[
    INITIALIZE,
    CONNECT,
    CONNECT_ASYNC,
    GET_CONNECT_RESULT,
    GET_LAST_ERROR_CODE,
    GET_CONNECT_STATUS,
    GET_STATUS,
    IS_APPLICATION_CONNECTED,
    GET_ASSIGNED_ADDRESS,
    GET_ASSIGNED_SUBNET,
    IS_SYSTEM_CONNECTED,
    IS_CONFIG_EXISTING,
    AC_INITIALIZE,
    AC_IS_SUCCESS,
    AC_IS_FAILURE,
    AC_GET_CONNECT_STATUS,
    AC_GET_STATUS,
    AC_CONNECT_ASYNC,
    AC_IS_APPLICATION_CONNECTED,
    AC_GET_ASSIGNED_ADDRESS,
];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    /// Intent: the connection looks up, as in Cemu.
    /// Pass: connected flags set, status OK, success checks follow the level bit.
    #[test]
    fn connection_is_up() {
        let mut env = TestEnv::new();
        assert_eq!(env.call("nn_ac", "Connect__Q2_2nn2acFv", &[]), 0);
        env.call("nn_ac", "IsApplicationConnected__Q2_2nn2acFPb", &[SCRATCH]);
        assert_eq!(env.memory.read_u8(SCRATCH).unwrap(), 1);
        env.memory.write_u32(SCRATCH, 0xC000_0000).unwrap();
        assert_eq!(env.call("nn_ac", "ACIsFailure", &[SCRATCH]), 1);
        assert_eq!(env.call("nn_ac", "ACIsSuccess", &[SCRATCH]), 0);
        env.call("nn_ac", "ACGetAssignedAddress", &[SCRATCH]);
        assert_eq!(env.memory.read_u32(SCRATCH).unwrap(), 0xC0A8_0064);
    }
}
