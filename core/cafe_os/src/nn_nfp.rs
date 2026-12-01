//! `nn_nfp`: amiibo figures read through the GamePad's NFC reader, as Cemu's `nn_nfp.cpp`
//! with no figure on the reader.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "look for an       │   │ nn_nfp.rs                │   │ searching, never   │
//! │ amiibo"            │──►│ ──────────────────────── │──►│ finds one          │
//! │                    │   │ amiibo reader            │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The library's state machine follows Cemu: `Initialize`, then `StartDetection` puts it in the
//! search state, and mounting or reading a figure fails because none is ever touched to the
//! reader. Loading amiibo dumps (which needs the retail key file and the figure crypto) is not
//! ported, so the activate event is never signalled. Terms such as HLE, JIT or shader are
//! explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::hle::{HleContext, HleError, HleExport};

/// `NFP_STATE_*`.
const STATE_NONE: u32 = 0;
const STATE_INIT: u32 = 1;
const STATE_SEARCH: u32 = 2;
/// `nn::Result` module of NFP.
const MODULE_NFP: u32 = 27;
/// Success and the status level failures Cemu returns (`BUILD_NN_RESULT`).
const SUCCESS: u32 = MODULE_NFP << 20;
const STATUS_FAILURE: u32 = (5 << 29) | (MODULE_NFP << 20);
/// `GetNfpRegisterInfo` with a null pointer.
const RESULT_INVALID_POINTER: u32 = 0xC1B0_3780;
/// Sizes of the records the title passes in.
const REGISTER_INFO_SIZE: u32 = 0xA8;
const REGISTER_INFO_SET_SIZE: u32 = 0x74;
const AMIIBO_SETTINGS_ARGS_SIZE: u32 = 0x174;
/// `AmiiboSettingsArgs::mode`: launch normally (0 would ask to register owner and nickname).
const SETTINGS_ARGS_MODE: u32 = 0x10;
const MODE_LAUNCH_NORMALLY: u32 = 0x64;

/// What Cemu's `nfp_data` keeps that matters without a figure.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default)]
pub struct NfpState {
    initialized: bool,
    detecting: bool,
    activate_event: u32,
    deactivate_event: u32,
}

#[hle_export(lib = "nn_nfp", name = "Initialize__Q2_2nn3nfpFv")]
fn initialize(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.nfp = NfpState { initialized: true, ..NfpState::default() };
    0
}

#[hle_export(lib = "nn_nfp", name = "SetActivateEvent__Q2_2nn3nfpFP7OSEvent")]
fn set_activate_event(ctx: &mut HleContext<'_>, event: u32) -> u32 {
    ctx.os.nfp.activate_event = event;
    0
}

#[hle_export(lib = "nn_nfp", name = "SetDeactivateEvent__Q2_2nn3nfpFP7OSEvent")]
fn set_deactivate_event(ctx: &mut HleContext<'_>, event: u32) -> u32 {
    ctx.os.nfp.deactivate_event = event;
    0
}

#[hle_export(lib = "nn_nfp", name = "StartDetection__Q2_2nn3nfpFv")]
fn start_detection(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.nfp.detecting = true;
    SUCCESS
}

#[hle_export(lib = "nn_nfp", name = "StopDetection__Q2_2nn3nfpFv")]
fn stop_detection(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.nfp.detecting = false;
    SUCCESS
}

/// Never mounted and never with a figure: initialized, searching or neither.
#[hle_export(lib = "nn_nfp", name = "GetNfpState__Q2_2nn3nfpFv")]
fn get_nfp_state(ctx: &mut HleContext<'_>) -> u32 {
    let state = &ctx.os.nfp;
    match (state.initialized, state.detecting) {
        (false, _) => STATE_NONE,
        (true, true) => STATE_SEARCH,
        (true, false) => STATE_INIT,
    }
}

/// The calls that need a figure on the reader: Cemu fails them while there is none.
macro_rules! needs_figure {
    ($($fn_name:ident = $name:literal ($($arg:ident),*);)*) => {$(
        #[hle_export(lib = "nn_nfp", name = $name)]
        fn $fn_name(_ctx: &mut HleContext<'_>, $($arg: u32),*) -> u32 {
            $(let _ = $arg;)*
            STATUS_FAILURE
        }
    )*};
}

needs_figure! {
    get_tag_info = "GetTagInfo__Q2_2nn3nfpFPQ3_2nn3nfp7TagInfo" (info);
    mount = "Mount__Q2_2nn3nfpFv" ();
    mount_rom = "MountRom__Q2_2nn3nfpFv" ();
    get_nfp_common_info = "GetNfpCommonInfo__Q2_2nn3nfpFPQ3_2nn3nfp10CommonInfo" (info);
    get_nfp_rom_info = "GetNfpRomInfo__Q2_2nn3nfpFPQ3_2nn3nfp7RomInfo" (info);
    get_nfp_read_only_info = "GetNfpReadOnlyInfo__Q2_2nn3nfpFPQ3_2nn3nfp12ReadOnlyInfo" (info);
    open_application_area = "OpenApplicationArea__Q2_2nn3nfpFUi" (id);
    read_application_area = "ReadApplicationArea__Q2_2nn3nfpFPvUi" (buffer, size);
    write_application_area =
        "WriteApplicationArea__Q2_2nn3nfpFPCvUiRCQ3_2nn3nfp5TagId" (buffer, size, tag);
    create_application_area =
        "CreateApplicationArea__Q2_2nn3nfpFRCQ3_2nn3nfp25ApplicationAreaCreateInfo" (info);
    delete_application_area = "DeleteApplicationArea__Q2_2nn3nfpFv" ();
    flush = "Flush__Q2_2nn3nfpFv" ();
}

#[hle_export(lib = "nn_nfp", name = "Unmount__Q2_2nn3nfpFv")]
fn unmount(_ctx: &mut HleContext<'_>) -> u32 {
    SUCCESS
}

#[hle_export(lib = "nn_nfp", name = "IsExistApplicationArea__Q2_2nn3nfpFv")]
fn is_exist_application_area(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

/// Cleared: no figure, so no registered owner or nickname.
#[hle_export(lib = "nn_nfp", name = "GetNfpRegisterInfo__Q2_2nn3nfpFPQ3_2nn3nfp12RegisterInfo")]
fn get_nfp_register_info(ctx: &mut HleContext<'_>, info: u32) -> Result<u32, HleError> {
    if info == 0 {
        return Ok(RESULT_INVALID_POINTER);
    }
    ctx.memory.fill(info, REGISTER_INFO_SIZE, 0)?;
    Ok(SUCCESS)
}

#[hle_export(
    lib = "nn_nfp",
    name = "InitializeRegisterInfoSet__Q2_2nn3nfpFPQ3_2nn3nfp15RegisterInfoSet"
)]
fn initialize_register_info_set(ctx: &mut HleContext<'_>, set: u32) -> Result<u32, HleError> {
    ctx.memory.fill(set, REGISTER_INFO_SET_SIZE, 0)?;
    Ok(SUCCESS)
}

/// Cemu writes the owner into the loaded figure; with none, nothing is kept.
#[hle_export(lib = "nn_nfp", name = "SetNfpRegisterInfo__Q2_2nn3nfpFRCQ3_2nn3nfp15RegisterInfoSet")]
fn set_nfp_register_info(_ctx: &mut HleContext<'_>, _set: u32) -> u32 {
    SUCCESS
}

/// Asks to launch normally rather than register a figure.
#[hle_export(
    lib = "nn_nfp",
    name = "GetAmiiboSettingsArgs__Q2_2nn3nfpFPQ3_2nn3nfp18AmiiboSettingsArgs"
)]
fn get_amiibo_settings_args(ctx: &mut HleContext<'_>, args: u32) -> Result<u32, HleError> {
    ctx.memory.fill(args, AMIIBO_SETTINGS_ARGS_SIZE, 0)?;
    ctx.memory.write_u32(args + SETTINGS_ARGS_MODE, MODE_LAUNCH_NORMALLY)?;
    Ok(SUCCESS)
}

/// The error number shown to the user for an NFP result (Cemu's formula).
#[hle_export(lib = "nn_nfp", name = "GetErrorCode__Q2_2nn3nfpFRCQ2_2nn6Result")]
fn get_error_code(ctx: &mut HleContext<'_>, result: u32) -> Result<u32, HleError> {
    Ok(error_code(ctx.memory.read_u32(result)?))
}

const fn error_code(result: u32) -> u32 {
    let level = (result >> 27) & 3;
    let mask = if level == 3 { 0x07F0_0000 } else { 0x1FF0_0000 };
    if (result & mask) == 0x01B0_0000 && (result & 0x8000_0000) != 0 {
        let detail = if level == 3 { 0x3FF } else { 0xF_FFFF };
        return ((result & detail) >> 7) + 1_680_000;
    }
    1_680_000
}

pub const EXPORTS: &[HleExport] = &[
    INITIALIZE,
    SET_ACTIVATE_EVENT,
    SET_DEACTIVATE_EVENT,
    START_DETECTION,
    STOP_DETECTION,
    GET_NFP_STATE,
    GET_TAG_INFO,
    MOUNT,
    MOUNT_ROM,
    UNMOUNT,
    GET_NFP_COMMON_INFO,
    GET_NFP_ROM_INFO,
    GET_NFP_READ_ONLY_INFO,
    GET_NFP_REGISTER_INFO,
    INITIALIZE_REGISTER_INFO_SET,
    SET_NFP_REGISTER_INFO,
    IS_EXIST_APPLICATION_AREA,
    OPEN_APPLICATION_AREA,
    CREATE_APPLICATION_AREA,
    DELETE_APPLICATION_AREA,
    READ_APPLICATION_AREA,
    WRITE_APPLICATION_AREA,
    FLUSH,
    GET_AMIIBO_SETTINGS_ARGS,
    GET_ERROR_CODE,
];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::TestEnv;

    /// Intent: the NFP state machine follows Cemu with no figure on the reader.
    /// Pass: NONE before `Initialize`, INIT after, SEARCH while detecting; mounting fails.
    #[test]
    fn searches_but_never_finds_a_figure() {
        let mut env = TestEnv::new();
        assert_eq!(env.call("nn_nfp", "GetNfpState__Q2_2nn3nfpFv", &[]), 0);
        env.call("nn_nfp", "Initialize__Q2_2nn3nfpFv", &[]);
        assert_eq!(env.call("nn_nfp", "GetNfpState__Q2_2nn3nfpFv", &[]), 1);
        env.call("nn_nfp", "StartDetection__Q2_2nn3nfpFv", &[]);
        assert_eq!(env.call("nn_nfp", "GetNfpState__Q2_2nn3nfpFv", &[]), 2);
        assert_ne!(env.call("nn_nfp", "Mount__Q2_2nn3nfpFv", &[]) & 0x8000_0000, 0);
    }

    /// Intent: error numbers match Cemu's formula.
    /// Pass: an NFP failure with detail 0x10400 maps to 1680520; anything else to 1680000.
    #[test]
    fn error_codes_follow_cemu() {
        assert_eq!(super::error_code(0xA1B1_0400), 1_680_000 + (0x1_0400 >> 7));
        assert_eq!(super::error_code(0), 1_680_000);
    }
}
