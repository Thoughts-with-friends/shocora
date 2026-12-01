//! IM: the console's idle timers (screen dimming, automatic power down).
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "when does the     │   │ coreinit/im.rs           │   │ fixed periods, APD │
//! │ console dim/off?"  │──►│ ──────────────────────── │──►│ off                │
//! │                    │   │ idle timers              │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The values are Cemu's (`coreinit_IM.cpp`): automatic power down off, 30 minutes before
//! dimming or power down, a 600-second period. Dimming is never turned off (Cemu has only
//! `IMEnableDim`). Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::hle::{HleContext, HleError, HleExport};

const NONE: u32 = 0;
/// Seconds left before dimming or power down.
const TIME_BEFORE: u32 = 60 * 30;
/// Seconds of inactivity before power down.
const APD_PERIOD: u32 = 600;

#[hle_export(lib = "coreinit", name = "IMIsAPDEnabledBySysSettings")]
fn im_is_apd_enabled_by_sys_settings(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, 0)?;
    Ok(NONE)
}

#[hle_export(lib = "coreinit", name = "IMGetTimeBeforeAPD")]
fn im_get_time_before_apd(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, TIME_BEFORE)?;
    Ok(NONE)
}

#[hle_export(lib = "coreinit", name = "IMGetTimeBeforeDimming")]
fn im_get_time_before_dimming(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, TIME_BEFORE)?;
    Ok(NONE)
}

#[hle_export(lib = "coreinit", name = "IMEnableDim")]
fn im_enable_dim(_ctx: &mut HleContext<'_>) -> u32 {
    NONE
}

#[hle_export(lib = "coreinit", name = "IMIsDimEnabled")]
fn im_is_dim_enabled(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, 1)?;
    Ok(NONE)
}

#[hle_export(lib = "coreinit", name = "IMGetAPDPeriod")]
fn im_get_apd_period(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, APD_PERIOD)?;
    Ok(NONE)
}

/// `IM_GetParameter(handle, _, id, out, _, _)`: only id 0 (inactive seconds) is known.
#[hle_export(lib = "coreinit", name = "IM_GetParameter")]
fn im_get_parameter(
    ctx: &mut HleContext<'_>,
    _handle: i32,
    _unknown: i32,
    id: i32,
    out: u32,
) -> Result<u32, HleError> {
    if id == 0 {
        ctx.memory.write_u32(out, APD_PERIOD)?;
    } else {
        log::warn!("IM_GetParameter: unknown parameter {id}");
    }
    Ok(NONE)
}

/// `IM_GetRuntimeParameter(id, out)`: only id 8 (last session ended by power down) is known.
#[hle_export(lib = "coreinit", name = "IM_GetRuntimeParameter")]
fn im_get_runtime_parameter(ctx: &mut HleContext<'_>, id: i32, out: u32) -> Result<u32, HleError> {
    if id == 8 {
        ctx.memory.write_u32(out, 0)?;
    } else {
        log::warn!("IM_GetRuntimeParameter: unknown parameter {id}");
    }
    Ok(NONE)
}

/// Zeros, which keep the browser from panicking (Cemu's note).
#[hle_export(lib = "coreinit", name = "IM_GetHomeButtonParams")]
fn im_get_home_button_params(
    ctx: &mut HleContext<'_>,
    _handle: i32,
    _buffer: u32,
    out: u32,
) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, 0)?;
    ctx.memory.write_u32(out + 4, 0)?;
    Ok(NONE)
}

pub const EXPORTS: &[HleExport] = &[
    IM_IS_APD_ENABLED_BY_SYS_SETTINGS,
    IM_GET_TIME_BEFORE_APD,
    IM_GET_TIME_BEFORE_DIMMING,
    IM_ENABLE_DIM,
    IM_IS_DIM_ENABLED,
    IM_GET_APD_PERIOD,
    IM_GET_PARAMETER,
    IM_GET_RUNTIME_PARAMETER,
    IM_GET_HOME_BUTTON_PARAMS,
];
