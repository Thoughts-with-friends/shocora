//! The `MCP_*` title and device queries of coreinit, as Cemu's `coreinit_MCP.cpp` and its IOSU
//! `mcp` title list.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "which titles are  │   │ coreinit/mcp.rs          │   │ the running title, │
//! │ installed? which   │──►│ ──────────────────────── │──►│ storage devices,   │
//! │ storage?"          │   │ title manager queries    │   │ system version     │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Cemu lists every title it has scanned; here the only installed title is the running one,
//! so title lists hold that title (when it matches the filter). Devices, versions and the
//! update and eco queries answer as Cemu does. Terms such as HLE, JIT or shader are explained
//! in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::hle::{HleContext, HleError, HleExport, callback::GuestCall};

/// `MCPTitleInfo`.
mod title_info {
    pub const SIZE: u32 = 0x61;
    pub const ID_HIGH: u32 = 0x00;
    pub const ID_LOW: u32 = 0x04;
    pub const APP_PATH: u32 = 0x0C;
    pub const APP_TYPE: u32 = 0x44;
    pub const SDK_VERSION: u32 = 0x52;
    pub const DEVICE_NAME: u32 = 0x56;
}
/// `app.xml` app type of a game.
const APP_TYPE_GAME: u32 = 0x8000_0000;
/// `MCPDevice_t`.
mod device {
    pub const SIZE: u32 = 0x31B;
    pub const VOLUME_ID: u32 = 0x08;
    pub const STORAGE_PATH: u32 = 0x90;
    pub const FLAGS: u32 = 0x30F;
}
/// `BUILD_NN_RESULT(STATUS, MCP, 0)`: no such title.
const RESULT_NO_TITLE: u32 = (1 << 29) | (0x1F << 20);

/// The running title: the only one installed here.
fn titles(ctx: &HleContext<'_>, filter: impl Fn(u64, u32) -> bool) -> Vec<u64> {
    let title = ctx.os.title_id;
    if title != 0 && filter(title, APP_TYPE_GAME) { vec![title] } else { Vec::new() }
}

/// Writes up to `capacity` bytes of title records; the number written.
fn write_titles(
    ctx: &mut HleContext<'_>,
    list: u32,
    capacity: u32,
    titles: &[u64],
) -> Result<u32, HleError> {
    let mut written = 0;
    for &title in titles.iter().take((capacity / title_info::SIZE) as usize) {
        let entry = list + written * title_info::SIZE;
        ctx.memory.fill(entry, title_info::SIZE, 0)?;
        ctx.memory.write_u32(entry + title_info::ID_HIGH, (title >> 32) as u32)?;
        ctx.memory.write_u32(entry + title_info::ID_LOW, title as u32)?;
        let path = format!("/vol/storage_mlc01/usr/title/{:08x}/{:08x}", title >> 32, title as u32);
        ctx.memory.write_bytes(entry + title_info::APP_PATH, path.as_bytes())?;
        ctx.memory.write_u32(entry + title_info::APP_TYPE, APP_TYPE_GAME)?;
        ctx.memory.write_u32(entry + title_info::SDK_VERSION, ctx.os.sdk_version)?;
        ctx.memory.write_bytes(entry + title_info::DEVICE_NAME, b"mlc")?;
        written += 1;
    }
    Ok(written)
}

#[hle_export(lib = "coreinit", name = "MCP_TitleList")]
fn mcp_title_list(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    count_out: u32,
    list: u32,
    size: u32,
) -> Result<u32, HleError> {
    let titles = titles(ctx, |_, _| true);
    let count = write_titles(ctx, list, size, &titles)?;
    ctx.memory.write_u32(count_out, count)?;
    Ok(0)
}

#[hle_export(lib = "coreinit", name = "MCP_TitleListByAppType")]
fn mcp_title_list_by_app_type(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    app_type: u32,
    count_out: u32,
    list: u32,
    size: u32,
) -> Result<u32, HleError> {
    let titles = titles(ctx, |_, kind| kind == app_type);
    let count = write_titles(ctx, list, size, &titles)?;
    ctx.memory.write_u32(count_out, count)?;
    Ok(0)
}

/// Cemu's placeholder answer (it is unimplemented there).
#[hle_export(lib = "coreinit", name = "MCP_TitleListByDevice")]
fn mcp_title_list_by_device(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    _device: u32,
    count_out: u32,
    list: u32,
) -> Result<u32, HleError> {
    let titles = titles(ctx, |_, _| true);
    let count = write_titles(ctx, list, title_info::SIZE, &titles)?;
    ctx.memory.write_u32(count_out, count)?;
    Ok(0)
}

#[hle_export(lib = "coreinit", name = "MCP_TitleCount")]
fn mcp_title_count(ctx: &mut HleContext<'_>, _handle: u32) -> u32 {
    titles(ctx, |_, _| true).len() as u32
}

#[hle_export(lib = "coreinit", name = "MCP_GetTitleInfo")]
fn mcp_get_title_info(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    title: u64,
    out: u32,
) -> Result<u32, HleError> {
    let titles = titles(ctx, |id, _| id == title);
    write_titles(ctx, out, title_info::SIZE, &titles)?;
    Ok(0)
}

/// A title that is not installed is an error here (the eShop's `nn_vctl` relies on it).
#[hle_export(lib = "coreinit", name = "MCP_GetTitleInfoByTitleAndDevice")]
fn mcp_get_title_info_by_title_and_device(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    title: u64,
    _device: u32,
    out: u32,
) -> Result<u32, HleError> {
    let titles = titles(ctx, |id, _| id == title);
    if write_titles(ctx, out, title_info::SIZE, &titles)? == 0 {
        return Ok(RESULT_NO_TITLE);
    }
    Ok(0)
}

/// The record of the overlay application of `app_type` (the running title if it is one).
#[hle_export(lib = "coreinit", name = "MCP_GetOverlayAppInfo")]
fn mcp_get_overlay_app_info(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    app_type: u32,
    _unknown: u32,
    out: u32,
) -> Result<u32, HleError> {
    let titles = titles(ctx, |_, kind| kind == app_type);
    write_titles(ctx, out, title_info::SIZE, &titles)?;
    Ok(0)
}

/// Version 5.5.5, as Cemu.
#[hle_export(lib = "coreinit", name = "MCP_GetSystemVersion")]
fn mcp_get_system_version(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    out: u32,
) -> Result<u32, HleError> {
    for i in 0..3 {
        ctx.memory.write_u32(out + i * 4, 5)?;
    }
    Ok(0)
}

#[hle_export(lib = "coreinit", name = "MCP_Get4SecondOffStatus")]
fn mcp_get_4_second_off_status(_ctx: &mut HleContext<'_>, _handle: u32) -> u32 {
    0
}

/// Writes one `MCPDevice_t`.
fn write_device(
    ctx: &mut HleContext<'_>,
    at: u32,
    name: &str,
    volume: &str,
    path: &str,
    flags: u32,
) -> Result<(), HleError> {
    ctx.memory.fill(at, device::SIZE, 0)?;
    ctx.memory.write_bytes(at, name.as_bytes())?;
    ctx.memory.write_bytes(at + device::VOLUME_ID, volume.as_bytes())?;
    ctx.memory.write_bytes(at + device::STORAGE_PATH, path.as_bytes())?;
    ctx.memory.write_u32(at + device::FLAGS, flags)?;
    Ok(())
}

/// Cemu's short list: internal storage and the system flash, flags 1.
#[hle_export(lib = "coreinit", name = "MCP_DeviceList")]
fn mcp_device_list(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    count_out: u32,
    list: u32,
    size: u32,
) -> Result<u32, HleError> {
    if size < 2 * device::SIZE {
        return Ok(0);
    }
    write_device(ctx, list, "mlc", "", "/vol/storage_mlc01", 1)?;
    write_device(ctx, list + device::SIZE, "slc", "", "/vol/storage_slc01", 1)?;
    ctx.memory.write_u32(count_out, 2)?;
    Ok(0)
}

/// Cemu's full list: the system flash and internal storage, flags 2 | 8 (the menu checks both).
#[hle_export(lib = "coreinit", name = "MCP_FullDeviceList")]
fn mcp_full_device_list(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    count_out: u32,
    list: u32,
    size: u32,
) -> Result<u32, HleError> {
    if size < 2 * device::SIZE {
        return Ok(0);
    }
    ctx.memory.fill(list, size, 0)?;
    write_device(ctx, list, "slc", "VOLID_SLC", "/vol/system_slc", 2 | 8)?;
    write_device(ctx, list + device::SIZE, "mlc", "VOLID_MLC", "/vol/storage_mlc01", 2 | 8)?;
    ctx.memory.write_u32(count_out, 2)?;
    Ok(0)
}

#[hle_export(lib = "coreinit", name = "MCP_UpdateCheckContext")]
fn mcp_update_check_context(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    out: u32,
) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, 1)?;
    Ok(0)
}

#[hle_export(lib = "coreinit", name = "MCP_TitleListUpdateGetNext")]
fn mcp_title_list_update_get_next(_ctx: &mut HleContext<'_>, _handle: u32, _callback: u32) -> u32 {
    0
}

/// Calls back with success at once.
#[hle_export(lib = "coreinit", name = "MCP_UpdateClearContextAsync")]
fn mcp_update_clear_context_async(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    callback: u32,
) -> Result<u32, HleError> {
    let function = ctx.memory.read_u32(callback)?;
    if function != 0 {
        ctx.os.callbacks.push(GuestCall { function, args: vec![0] });
    }
    Ok(0)
}

#[hle_export(lib = "coreinit", name = "MCP_InstallUtilGetTitleEnability")]
fn mcp_install_util_get_title_enability(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    out: u32,
    _title: u32,
) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, 1)?;
    Ok(0)
}

/// Caffeine (quick start) on, so the menu does not offer to set it up.
#[hle_export(lib = "coreinit", name = "MCP_GetEcoSettings")]
fn mcp_get_eco_settings(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    caffeine: u32,
    flag2: u32,
    flag3: u32,
) -> Result<u32, HleError> {
    ctx.memory.write_u32(caffeine, 1)?;
    ctx.memory.write_u32(flag2, 0)?;
    ctx.memory.write_u32(flag3, 0)?;
    Ok(0)
}

#[hle_export(lib = "coreinit", name = "MCP_RightCheckLaunchable")]
fn mcp_right_check_launchable(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    _title: u64,
    out: u32,
) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, 1)?;
    Ok(0)
}

#[hle_export(lib = "coreinit", name = "MCP_GetTitleId")]
fn mcp_get_title_id(ctx: &mut HleContext<'_>, _handle: u32, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u64(out, ctx.os.title_id)?;
    Ok(0)
}

/// Demos have 99 launches left.
#[hle_export(lib = "coreinit", name = "MCP_DemoLaunchGetRemainder")]
fn mcp_demo_launch_get_remainder(
    ctx: &mut HleContext<'_>,
    _handle: u32,
    _title: u64,
    out: u32,
) -> Result<u32, HleError> {
    if out != 0 {
        ctx.memory.write_u32(out, 99)?;
    }
    Ok(0)
}

pub const EXPORTS: &[HleExport] = &[
    MCP_TITLE_LIST,
    MCP_TITLE_LIST_BY_APP_TYPE,
    MCP_TITLE_LIST_BY_DEVICE,
    MCP_TITLE_COUNT,
    MCP_GET_TITLE_INFO,
    MCP_GET_TITLE_INFO_BY_TITLE_AND_DEVICE,
    MCP_GET_OVERLAY_APP_INFO,
    MCP_GET_SYSTEM_VERSION,
    MCP_GET_4_SECOND_OFF_STATUS,
    MCP_DEVICE_LIST,
    MCP_FULL_DEVICE_LIST,
    MCP_UPDATE_CHECK_CONTEXT,
    MCP_TITLE_LIST_UPDATE_GET_NEXT,
    MCP_UPDATE_CLEAR_CONTEXT_ASYNC,
    MCP_INSTALL_UTIL_GET_TITLE_ENABILITY,
    MCP_GET_ECO_SETTINGS,
    MCP_RIGHT_CHECK_LAUNCHABLE,
    MCP_GET_TITLE_ID,
    MCP_DEMO_LAUNCH_GET_REMAINDER,
];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    /// Intent: the running title is the one installed title MCP reports.
    /// Pass: the count is 1, the list holds the title id, an unknown title is an error.
    #[test]
    fn running_title_is_installed() {
        let mut env = TestEnv::new();
        env.os.title_id = 0x0005_0000_101C_9400;
        assert_eq!(env.call("coreinit", "MCP_TitleCount", &[1]), 1);
        env.call("coreinit", "MCP_TitleList", &[1, SCRATCH, SCRATCH + 0x10, 0x61 * 4]);
        assert_eq!(env.memory.read_u32(SCRATCH).unwrap(), 1);
        assert_eq!(env.memory.read_u32(SCRATCH + 0x14).unwrap(), 0x101C_9400);
        let result = env.call(
            "coreinit",
            "MCP_GetTitleInfoByTitleAndDevice",
            &[1, 0, 0x0005_0000, 0x1234_5678, 0, SCRATCH + 0x100],
        );
        assert_ne!(result, 0);
    }
}
