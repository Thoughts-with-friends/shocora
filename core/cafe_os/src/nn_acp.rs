//! `nn_acp`: application information the system keeps (title ids, meta directories, network
//! time, age checks).
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "which title am I, │   │ nn_acp.rs                │   │ title ids, paths,  │
//! │ what time is it?"  │──►│ ──────────────────────── │──►│ network time       │
//! │                    │   │ application config       │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Answers as Cemu's `nn_acp.cpp` does. The calls Cemu answers from `meta.xml` and the save
//! directory through its IOSU ACP device are in [`meta_xml`]. Terms such as HLE, JIT or shader are explained in
//! `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;
use wiiu_memory::GuestPtr;
use wiiu_peripherals::CalendarTime;

use crate::{
    coreinit::time::write_calendar,
    hle::{HleContext, HleError, HleExport},
};

pub mod meta_xml;

/// `ACPStatus::SUCCESS`.
const SUCCESS: u32 = 0;
/// Internal storage (MLC), the only device here.
const DEVICE_MLC: u32 = 3;

#[hle_export(lib = "nn_acp", name = "ACPGetApplicationBox")]
fn acp_get_application_box(
    ctx: &mut HleContext<'_>,
    out: u32,
    _title: u64,
) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, DEVICE_MLC)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_acp", name = "ACPCheckApplicationDeviceEmulation")]
fn acp_check_application_device_emulation(
    ctx: &mut HleContext<'_>,
    out: u32,
) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, 0)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_acp", name = "ACPUpdateSaveTimeStamp")]
fn acp_update_save_time_stamp(_ctx: &mut HleContext<'_>, _persistent: u32, _title: u64) -> u32 {
    SUCCESS
}

#[hle_export(lib = "nn_acp", name = "ACPCheckTitleNotReferAccountLaunch")]
fn acp_check_title_not_refer_account_launch(_ctx: &mut HleContext<'_>, _title: u64) -> u32 {
    SUCCESS
}

/// The running title (Cemu gives applets the menu's id instead; only games run here).
#[hle_export(lib = "nn_acp", name = "ACPGetTitleIdOfMainApplication")]
fn acp_get_title_id_of_main_application(
    ctx: &mut HleContext<'_>,
    out: u32,
) -> Result<u32, HleError> {
    let title = ctx.os.title_id;
    ctx.memory.write_u32(out, (title >> 32) as u32)?;
    #[allow(clippy::cast_possible_truncation, reason = "the low half of the id")]
    ctx.memory.write_u32(out + 4, title as u32)?;
    Ok(SUCCESS)
}

/// The title's `meta` directory: system titles and applets under `sys`, the rest under `usr`.
fn meta_dir(title: u64) -> String {
    let (high, low) = ((title >> 32) as u32, (title & 0xFFFF_FFFF) as u32);
    let kind = if matches!(high & 0xFF, 0x10 | 0x30) { "sys" } else { "usr" };
    format!("/vol/storage_mlc01/{kind}/title/{high:08x}/{low:08x}/meta")
}

#[hle_export(lib = "nn_acp", name = "ACPGetTitleMetaDirByDevice")]
fn acp_get_title_meta_dir_by_device(
    ctx: &mut HleContext<'_>,
    title: u64,
    path: u32,
    _path_size: u32,
    _device: u32,
) -> Result<u32, HleError> {
    ctx.memory.write_c_string(path, &meta_dir(title))?;
    Ok(SUCCESS)
}

/// Every age is old enough.
#[hle_export(lib = "nn_acp", name = "ACPIsOverAgeEx")]
fn acp_is_over_age_ex(_ctx: &mut HleContext<'_>, _age: u32, _slot: u32) -> u32 {
    1
}

/// `ACPGetNetworkTime(time, valid)`: the clock's time; `valid` 1, which the eShop and
/// games check.
#[hle_export(lib = "nn_acp", name = "ACPGetNetworkTime")]
fn acp_get_network_time(ctx: &mut HleContext<'_>, time: u32, valid: u32) -> Result<u32, HleError> {
    let ticks = ctx.os.timebase.ticks_since_epoch();
    ctx.memory.write_u32(time, (ticks >> 32) as u32)?;
    #[allow(clippy::cast_possible_truncation, reason = "the low half of the time")]
    ctx.memory.write_u32(time + 4, ticks as u32)?;
    ctx.memory.write_u32(valid, 1)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_acp", name = "ACPConvertNetworkTimeToOSCalendarTime")]
fn acp_convert_network_time_to_os_calendar_time(
    ctx: &mut HleContext<'_>,
    time: i64,
    out: GuestPtr<i32>,
) -> Result<u32, HleError> {
    write_calendar(ctx, out, &CalendarTime::from_ticks(time))?;
    Ok(SUCCESS)
}

pub const EXPORTS: &[HleExport] = &[
    ACP_GET_APPLICATION_BOX,
    ACP_CHECK_APPLICATION_DEVICE_EMULATION,
    ACP_UPDATE_SAVE_TIME_STAMP,
    ACP_CHECK_TITLE_NOT_REFER_ACCOUNT_LAUNCH,
    ACP_GET_TITLE_ID_OF_MAIN_APPLICATION,
    ACP_GET_TITLE_META_DIR_BY_DEVICE,
    ACP_IS_OVER_AGE_EX,
    ACP_GET_NETWORK_TIME,
    ACP_CONVERT_NETWORK_TIME_TO_OS_CALENDAR_TIME,
];

#[cfg(test)]
mod tests {
    use super::meta_dir;

    /// Intent: meta directories follow Cemu's layout.
    /// Pass: games under `usr`, system titles under `sys`.
    #[test]
    fn meta_dirs_split_system_and_user_titles() {
        assert_eq!(
            meta_dir(0x0005_0000_101C_9500),
            "/vol/storage_mlc01/usr/title/00050000/101c9500/meta"
        );
        assert_eq!(
            meta_dir(0x0005_0010_1004_0200),
            "/vol/storage_mlc01/sys/title/00050010/10040200/meta"
        );
    }
}
