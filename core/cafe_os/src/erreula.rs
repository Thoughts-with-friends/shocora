//! `erreula`: the system's error and EULA viewer.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ title shows an     │   │ erreula.rs               │   │ dialog state, the  │
//! │ error dialog       │──►│ ──────────────────────── │──►│ chosen button      │
//! │                    │   │ error viewer             │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The state machine is Cemu's `erreula.cpp`: hidden → appearing → visible → disappearing,
//! each fade taking 80 ms, advanced by `ErrEulaCalc`. Cemu draws the dialog and waits for a
//! click; there is no dialog here, so the text goes to the log and a dialog with buttons
//! takes its first (left) button once visible. Terms such as HLE, JIT or shader are explained
//! in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;
use wiiu_memory::Memory;

use crate::hle::{HleContext, HleError, HleExport};

/// Fade in or out, in milliseconds.
const FADE_MS: u64 = 80;

const HIDDEN: u32 = 0;
const APPEARING: u32 = 1;
const VISIBLE: u32 = 2;
const DISAPPEARING: u32 = 3;

/// `ErrorDialogType`s with one or two buttons.
const TEXT_ONE_BUTTON: u32 = 2;
const TEXT_TWO_BUTTON: u32 = 3;

/// Which button the user chose.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Button {
    #[default]
    None,
    Left,
    Right,
}

/// The viewer between `ErrEulaCreate` and `ErrEulaDestroy`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Default)]
pub struct Viewer {
    state: u32,
    changed: u64,
    result: i32,
    button: Button,
    /// The dialog has buttons to choose from.
    buttons: bool,
}

impl Viewer {
    fn set_state(&mut self, state: u32, now: u64) {
        self.state = state;
        self.changed = now;
    }

    /// Cemu's `GetResultType`.
    const fn result_type(&self) -> u32 {
        match self.result {
            -1 => 0,
            ..10 => 1,
            9999.. => 2,
            40 => 4,
            _ => 3,
        }
    }
}

/// The library's state.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Default)]
pub struct ErrEulaState {
    viewer: Option<Viewer>,
    language: u32,
    home_nix_sign: bool,
}

/// A UTF-16 big-endian string from the guest.
fn read_text(memory: &Memory, mut address: u32) -> Result<String, HleError> {
    let mut units = Vec::new();
    while address != 0 && units.len() < 4096 {
        let unit = memory.read_u16(address)?;
        if unit == 0 {
            break;
        }
        units.push(unit);
        address += 2;
    }
    Ok(String::from_utf16_lossy(&units))
}

#[hle_export(
    lib = "erreula",
    name = "ErrEulaCreate__3RplFPUcQ3_2nn7erreula10RegionTypeQ3_2nn7erreula8LangTypeP8FSClient"
)]
fn err_eula_create(
    ctx: &mut HleContext<'_>,
    _work: u32,
    _region: u32,
    language: u32,
    _client: u32,
) {
    let now = ctx.os.timebase.ticks_since_boot();
    let mut viewer = Viewer { result: -1, ..Viewer::default() };
    viewer.set_state(HIDDEN, now);
    ctx.os.erreula.viewer = Some(viewer);
    ctx.os.erreula.language = language;
}

#[hle_export(lib = "erreula", name = "ErrEulaDestroy__3RplFv")]
fn err_eula_destroy(ctx: &mut HleContext<'_>) {
    ctx.os.erreula.viewer = None;
}

#[hle_export(lib = "erreula", name = "ErrEulaIsDecideSelectButtonError__3RplFv")]
fn is_decide_select_button_error(ctx: &mut HleContext<'_>) -> bool {
    ctx.os.erreula.viewer.as_ref().is_some_and(|v| v.button != Button::None)
}

/// "Not left", as Cemu answers.
#[hle_export(lib = "erreula", name = "ErrEulaIsDecideSelectLeftButtonError__3RplFv")]
fn is_decide_select_left_button_error(ctx: &mut HleContext<'_>) -> bool {
    ctx.os.erreula.viewer.as_ref().is_some_and(|v| v.button != Button::Left)
}

/// "Not right", as Cemu answers.
#[hle_export(lib = "erreula", name = "ErrEulaIsDecideSelectRightButtonError__3RplFv")]
fn is_decide_select_right_button_error(ctx: &mut HleContext<'_>) -> bool {
    ctx.os.erreula.viewer.as_ref().is_some_and(|v| v.button != Button::Right)
}

#[hle_export(lib = "erreula", name = "ErrEulaGetResultCode__3RplFv")]
fn get_result_code(ctx: &mut HleContext<'_>) -> i32 {
    ctx.os.erreula.viewer.as_ref().map_or(-1, |v| v.result)
}

#[hle_export(lib = "erreula", name = "ErrEulaGetResultType__3RplFv")]
fn get_result_type(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.erreula.viewer.as_ref().map_or(0, Viewer::result_type)
}

/// `ErrEulaAppearError(arg)`: type at +0, error code at +0x10, text at +0x18.
#[hle_export(lib = "erreula", name = "ErrEulaAppearError__3RplFRCQ3_2nn7erreula9AppearArg")]
fn err_eula_appear_error(ctx: &mut HleContext<'_>, arg: u32) -> Result<(), HleError> {
    let kind = ctx.memory.read_u32(arg)?;
    let code = ctx.memory.read_u32(arg + 0x10)?;
    let text = read_text(ctx.memory, ctx.memory.read_u32(arg + 0x18)?)?;
    log::warn!(
        "erreula: error dialog (type {kind}, code {:03}-{:04}): {text}",
        code / 10000,
        code % 10000
    );
    let now = ctx.os.timebase.ticks_since_boot();
    if let Some(viewer) = &mut ctx.os.erreula.viewer {
        viewer.button = Button::None;
        viewer.result = -1;
        viewer.buttons = matches!(kind, TEXT_ONE_BUTTON | TEXT_TWO_BUTTON);
        viewer.set_state(APPEARING, now);
    }
    Ok(())
}

#[hle_export(lib = "erreula", name = "ErrEulaDisappearError__3RplFv")]
fn err_eula_disappear_error(ctx: &mut HleContext<'_>) {
    let now = ctx.os.timebase.ticks_since_boot();
    if let Some(viewer) = &mut ctx.os.erreula.viewer
        && viewer.state == VISIBLE
    {
        viewer.set_state(DISAPPEARING, now);
    }
}

#[hle_export(lib = "erreula", name = "ErrEulaGetStateErrorViewer__3RplFv")]
fn err_eula_get_state_error_viewer(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.erreula.viewer.as_ref().map_or(HIDDEN, |v| v.state)
}

/// Advances the fades; a visible dialog with buttons takes the left one (result 0).
#[hle_export(lib = "erreula", name = "ErrEulaCalc__3RplFRCQ3_2nn7erreula14ControllerInfo")]
fn err_eula_calc(ctx: &mut HleContext<'_>, _controllers: u32) {
    let now = ctx.os.timebase.ticks_since_boot();
    let fade = wiiu_peripherals::timebase::FREQUENCY * FADE_MS / 1000;
    let Some(viewer) = &mut ctx.os.erreula.viewer else { return };
    if matches!(viewer.state, APPEARING | DISAPPEARING) && now.saturating_sub(viewer.changed) > fade
    {
        let next = if viewer.state == APPEARING { VISIBLE } else { HIDDEN };
        viewer.set_state(next, now);
    }
    if viewer.state == VISIBLE && viewer.buttons && viewer.button == Button::None {
        viewer.button = Button::Left;
        viewer.result = 0;
    }
}

#[hle_export(
    lib = "erreula",
    name = "ErrEulaAppearHomeNixSign__3RplFRCQ3_2nn7erreula14HomeNixSignArg"
)]
fn appear_home_nix_sign(ctx: &mut HleContext<'_>, _arg: u32) {
    ctx.os.erreula.home_nix_sign = true;
}

#[hle_export(lib = "erreula", name = "ErrEulaChangeLang__3RplFQ3_2nn7erreula8LangType")]
fn change_lang(ctx: &mut HleContext<'_>, language: u32) {
    ctx.os.erreula.language = language;
}

#[hle_export(lib = "erreula", name = "ErrEulaIsAppearHomeNixSign__3RplFv")]
fn is_appear_home_nix_sign(ctx: &mut HleContext<'_>) -> bool {
    ctx.os.erreula.home_nix_sign
}

#[hle_export(lib = "erreula", name = "ErrEulaDisappearHomeNixSign__3RplFv")]
fn disappear_home_nix_sign(ctx: &mut HleContext<'_>) {
    ctx.os.erreula.home_nix_sign = false;
}

pub const EXPORTS: &[HleExport] = &[
    ERR_EULA_CREATE,
    ERR_EULA_DESTROY,
    IS_DECIDE_SELECT_BUTTON_ERROR,
    IS_DECIDE_SELECT_LEFT_BUTTON_ERROR,
    IS_DECIDE_SELECT_RIGHT_BUTTON_ERROR,
    GET_RESULT_CODE,
    GET_RESULT_TYPE,
    ERR_EULA_APPEAR_ERROR,
    ERR_EULA_DISAPPEAR_ERROR,
    ERR_EULA_GET_STATE_ERROR_VIEWER,
    ERR_EULA_CALC,
    APPEAR_HOME_NIX_SIGN,
    CHANGE_LANG,
    IS_APPEAR_HOME_NIX_SIGN,
    DISAPPEAR_HOME_NIX_SIGN,
];

#[cfg(test)]
mod tests {
    use super::Viewer;

    /// Intent: result types follow Cemu's ranges.
    /// Pass: -1 none, small codes finish, 40 password, 9999+ next, others jump.
    #[test]
    fn result_types_follow_cemu() {
        let kind = |result| Viewer { result, ..Viewer::default() }.result_type();
        assert_eq!([kind(-1), kind(0), kind(40), kind(9999), kind(500)], [0, 1, 4, 2, 3]);
    }
}
