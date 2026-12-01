//! `sysapp`: launching the console's own applications (Mii Maker, settings, the manual) and
//! reading the arguments they were started with, as Cemu's `sysapp.cpp`.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "open the manual", │   │ sysapp.rs                │   │ empty arguments,   │
//! │ "what was I        │──►│ ──────────────────────── │──►│ title ids, restart │
//! │ started with?"     │   │ system applications      │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! A title here is always started directly, never by another application, so the argument
//! records come back cleared as in Cemu (whose copy-data area is empty then). Launching another
//! system application is not possible; relaunching the running title is. Terms such as HLE,
//! JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::{
    coreinit::{exit, settings::region},
    hle::{HleContext, HleError, HleExport},
};

/// Title ids of the system applications per region group (JPN, USA, EUR), in Cemu's order:
/// Wii U Menu, System Settings, Parental Controls, User Settings, Mii Maker, Account Settings,
/// Daily Log, Notifications, Health and Safety, Electronic Manual, Wii U Chat, Data Transfer.
const SYSTEM_APPLICATIONS: [[u64; 3]; 12] = [
    [0x5_0010_1004_0000, 0x5_0010_1004_0100, 0x5_0010_1004_0200],
    [0x5_0010_1004_7000, 0x5_0010_1004_7100, 0x5_0010_1004_7200],
    [0x5_0010_1004_8000, 0x5_0010_1004_8100, 0x5_0010_1004_8200],
    [0x5_0010_1004_9000, 0x5_0010_1004_9100, 0x5_0010_1004_9200],
    [0x5_0010_1004_A000, 0x5_0010_1004_A100, 0x5_0010_1004_A200],
    [0x5_0010_1004_B000, 0x5_0010_1004_B100, 0x5_0010_1004_B200],
    [0x5_0010_1004_C000, 0x5_0010_1004_C100, 0x5_0010_1004_C200],
    [0x5_0010_1004_D000, 0x5_0010_1004_D100, 0x5_0010_1004_D200],
    [0x5_0010_1004_E000, 0x5_0010_1004_E100, 0x5_0010_1004_E200],
    [0x5_001B_1005_9000, 0x5_001B_1005_9100, 0x5_001B_1005_9200],
    [0x5_0010_1005_A000, 0x5_0010_1005_A100, 0x5_0010_1005_A200],
    [0x5_0010_1006_2000, 0x5_0010_1006_2100, 0x5_0010_1006_2200],
];
/// Sizes of the argument records the getters clear.
const MII_STUDIO_ARGS_SIZE: u32 = 0x20;
const SETTINGS_ARGS_SIZE: u32 = 0x1C;
const ESHOP_ARGS_SIZE: u32 = 0x18;
const ACCOUNT_ARGS_SIZE: u32 = 0x18;
/// `_SYSGetLauncherArgs` record: 0x18 bytes before SDK 2.11.03, 0x28 from then on.
const LAUNCHER_ARGS_OLD_SIZE: u32 = 0x18;
const LAUNCHER_ARGS_SIZE: u32 = 0x28;
const LAUNCHER_ARGS_NEW_SDK: u32 = 21103;

/// Clears `size` bytes at `args`; a null pointer is left alone.
fn clear(ctx: &mut HleContext<'_>, args: u32, size: u32) -> Result<u32, HleError> {
    if args != 0 {
        ctx.memory.fill(args, size, 0)?;
    }
    Ok(0)
}

#[hle_export(lib = "sysapp", name = "SYSClearSysArgs")]
fn sys_clear_sys_args(_ctx: &mut HleContext<'_>) {}

#[hle_export(lib = "sysapp", name = "_SYSGetMiiStudioArgs")]
fn sys_get_mii_studio_args(ctx: &mut HleContext<'_>, args: u32) -> Result<u32, HleError> {
    clear(ctx, args, MII_STUDIO_ARGS_SIZE)
}

#[hle_export(lib = "sysapp", name = "_SYSGetSettingsArgs")]
fn sys_get_settings_args(ctx: &mut HleContext<'_>, args: u32) -> Result<u32, HleError> {
    clear(ctx, args, SETTINGS_ARGS_SIZE)
}

#[hle_export(lib = "sysapp", name = "_SYSGetEShopArgs")]
fn sys_get_eshop_args(ctx: &mut HleContext<'_>, args: u32) -> Result<u32, HleError> {
    clear(ctx, args, ESHOP_ARGS_SIZE)
}

#[hle_export(lib = "sysapp", name = "_SYSGetAccountArgs")]
fn sys_get_account_args(ctx: &mut HleContext<'_>, args: u32) -> Result<u32, HleError> {
    clear(ctx, args, ACCOUNT_ARGS_SIZE)
}

#[hle_export(lib = "sysapp", name = "_SYSGetLauncherArgs")]
fn sys_get_launcher_args(ctx: &mut HleContext<'_>, args: u32) -> Result<u32, HleError> {
    let size = if ctx.os.sdk_version < LAUNCHER_ARGS_NEW_SDK {
        LAUNCHER_ARGS_OLD_SIZE
    } else {
        LAUNCHER_ARGS_SIZE
    };
    clear(ctx, args, size)
}

/// The standard result a called application returned: none here.
#[hle_export(lib = "sysapp", name = "SYSGetStandardResult")]
fn sys_get_standard_result(ctx: &mut HleContext<'_>, result: u32) -> Result<u32, HleError> {
    clear(ctx, result, 4)
}

/// Cemu answers 1 whatever it is asked.
#[hle_export(lib = "sysapp", name = "SYSGetVodArgs")]
fn sys_get_vod_args(_ctx: &mut HleContext<'_>) -> u32 {
    1
}

/// The title id of system application `index` for the console's region.
#[hle_export(lib = "sysapp", name = "_SYSGetSystemApplicationTitleId")]
fn sys_get_system_application_title_id(ctx: &mut HleContext<'_>, index: u32) -> u64 {
    let group = match ctx.os.settings.region {
        region::JPN => 0,
        region::EUR | 8 => 2,
        _ => 1,
    };
    SYSTEM_APPLICATIONS.get(index as usize).map_or(0, |ids| ids[group])
}

/// The process kind (UPID) a title id runs as, per Cemu's table, or -1.
#[hle_export(lib = "sysapp", name = "SYSGetUPIDFromTitleID")]
fn sys_get_upid_from_title_id(_ctx: &mut HleContext<'_>, title_id: u64) -> i32 {
    upid(title_id)
}

fn upid(title_id: u64) -> i32 {
    /// Applets 0x10..0x19 and 0x20..0x29 map the same way.
    const APPLETS: [i32; 10] = [5, 6, 8, 3, 0xA, 0xB, 9, 4, 0xC, 7];
    #[allow(clippy::cast_possible_truncation, reason = "the halves of the id")]
    let (high, low) = ((title_id >> 32) as u32, title_id as u32);
    if high & 0xFFFF_0000 != 0x5_0000 || low & 0xF000_0000 != 0x1000_0000 {
        return -1;
    }
    let unique = (low >> 12) & 0xFFFF;
    match high & 0xFF {
        0x30 => match unique {
            0x10..=0x19 => APPLETS[(unique - 0x10) as usize],
            0x20..=0x29 => APPLETS[(unique - 0x20) as usize],
            _ => -1,
        },
        0x10 if unique == 0x40 => 2,
        0x10 | 0x00 | 0x02 => 0xF,
        _ => -1,
    }
}

#[hle_export(lib = "sysapp", name = "SYSRelaunchTitle")]
fn sys_relaunch_title(ctx: &mut HleContext<'_>, argc: u32, argv: u32) -> u32 {
    exit::os_restart_game(ctx, argc, argv)
}

#[hle_export(lib = "sysapp", name = "_SYSLaunchTitleByPathFromLauncher")]
fn sys_launch_title_by_path_from_launcher(
    ctx: &mut HleContext<'_>,
    path: u32,
    length: u32,
) -> Result<u32, HleError> {
    exit::os_launch_title_by_pathl(ctx, path, length, 0)
}

/// Mii Maker cannot be started here (Cemu leaves it unimplemented too).
#[hle_export(lib = "sysapp", name = "_SYSLaunchMiiStudio")]
fn sys_launch_mii_studio(_ctx: &mut HleContext<'_>, _args: u32) {
    log::warn!("_SYSLaunchMiiStudio: Mii Maker cannot be started");
}

/// The title would go to the background while the manual shows; there is no manual here, so
/// it keeps running (Cemu starts the transition and never finishes it).
#[hle_export(lib = "sysapp", name = "SYSSwitchToEManual")]
fn sys_switch_to_emanual(_ctx: &mut HleContext<'_>) {
    log::info!("SYSSwitchToEManual: no electronic manual");
}

#[hle_export(lib = "sysapp", name = "_SYSSwitchToEManual")]
fn sys_switch_to_emanual_with_args(_ctx: &mut HleContext<'_>, _args: u32) {
    log::info!("_SYSSwitchToEManual: no electronic manual");
}

/// Only called by applications that another one started; nothing called this title, so the
/// call returns (Cemu's thread sleeps forever).
#[hle_export(lib = "sysapp", name = "_SYSReturnToCallerWithStandardResult")]
fn sys_return_to_caller_with_standard_result(_ctx: &mut HleContext<'_>, _result: u32) {
    log::warn!("_SYSReturnToCallerWithStandardResult: there is no caller");
}

pub const EXPORTS: &[HleExport] = &[
    SYS_CLEAR_SYS_ARGS,
    SYS_GET_MII_STUDIO_ARGS,
    SYS_GET_SETTINGS_ARGS,
    SYS_GET_ESHOP_ARGS,
    SYS_GET_ACCOUNT_ARGS,
    SYS_GET_LAUNCHER_ARGS,
    SYS_GET_STANDARD_RESULT,
    SYS_GET_VOD_ARGS,
    SYS_GET_SYSTEM_APPLICATION_TITLE_ID,
    SYS_GET_UPID_FROM_TITLE_ID,
    SYS_RELAUNCH_TITLE,
    SYS_LAUNCH_TITLE_BY_PATH_FROM_LAUNCHER,
    SYS_LAUNCH_MII_STUDIO,
    SYS_SWITCH_TO_EMANUAL,
    SYS_SWITCH_TO_EMANUAL_WITH_ARGS,
    SYS_RETURN_TO_CALLER_WITH_STANDARD_RESULT,
];

#[cfg(test)]
mod tests {
    use super::upid;

    /// Intent: UPIDs follow Cemu's table.
    /// Pass: a game is 0xF, the Wii U Menu 2, applet 0x13 is 3, a bad high word -1.
    #[test]
    fn upid_follows_cemu() {
        assert_eq!(upid(0x0005_0000_101C_9300), 0xF);
        assert_eq!(upid(0x0005_0010_1004_0000), 2);
        assert_eq!(upid(0x0005_0030_1001_3000), 3);
        assert_eq!(upid(0x0001_0000_1000_0000), -1);
    }
}
