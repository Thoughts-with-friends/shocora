//! `avm`: the audio/video manager's copy protection queries (HDCP, analog protection).
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ game asks about    │   │ avm.rs                   │   │ "protected" answers│
//! │ video protection   │──►│ ──────────────────────── │──►│                    │
//! │                    │   │ audio/video manager      │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Tells the game the video output is protected, as Cemu does (`avm/avm.cpp`). Terms such as
//! HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::hle::{HleContext, HleError, HleExport};

#[hle_export(lib = "avm", name = "AVMIsHDCPAvailable")]
fn avm_is_hdcp_available(_ctx: &mut HleContext<'_>) -> bool {
    true
}

#[hle_export(lib = "avm", name = "AVMIsHDCPOn")]
fn avm_is_hdcp_on(_ctx: &mut HleContext<'_>) -> bool {
    true
}

/// Writes 1 to `enabled` and returns `false`, as Cemu does.
#[hle_export(lib = "avm", name = "AVMGetAnalogContentsProtectionEnable")]
fn avm_get_analog_contents_protection_enable(
    ctx: &mut HleContext<'_>,
    enabled: u32,
) -> Result<bool, HleError> {
    ctx.memory.write_u32(enabled, 1)?;
    Ok(false)
}

#[hle_export(lib = "avm", name = "AVMIsAnalogContentsProtectionOn")]
fn avm_is_analog_contents_protection_on(_ctx: &mut HleContext<'_>) -> bool {
    true
}

#[hle_export(lib = "avm", name = "AVMSetAnalogContentsProtectionEnable")]
fn avm_set_analog_contents_protection_enable(_ctx: &mut HleContext<'_>, _state: u32) -> bool {
    true
}

pub const EXPORTS: &[HleExport] = &[
    AVM_IS_HDCP_AVAILABLE,
    AVM_IS_HDCP_ON,
    AVM_GET_ANALOG_CONTENTS_PROTECTION_ENABLE,
    AVM_IS_ANALOG_CONTENTS_PROTECTION_ON,
    AVM_SET_ANALOG_CONTENTS_PROTECTION_ENABLE,
];
