//! `nn_nim`: system updates and title downloads, of which there are none.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "is there an       │   │ nn_nim.rs                │   │ no update, no      │
//! │ update? packages?" │──►│ ──────────────────────── │──►│ packages           │
//! │                    │   │ download manager         │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Answers as Cemu's `nn_nim.cpp` does with no downloads queued: no network update needed,
//! zero title packages, scheduler running. Terms such as HLE, JIT or shader are explained in
//! `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::hle::{HleContext, HleError, HleExport};

/// Size of one icon database entry.
const IDBE_SIZE: u32 = 0x12060;
/// `nn::Result` module of IOS errors.
const MODULE_IOS: u32 = 4;

#[hle_export(lib = "nn_nim", name = "NeedsNetworkUpdate__Q2_2nn3nimFPb")]
fn needs_network_update(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u8(out, 0)?;
    Ok(0)
}

#[hle_export(
    lib = "nn_nim",
    name = "GetUpdatePackageProgress__Q2_2nn3nimFPQ3_2nn3nim21UpdatePackageProgress"
)]
fn get_update_package_progress(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    for offset in [0, 4, 0x18] {
        ctx.memory.write_u32(out + offset, 0)?;
    }
    Ok(0)
}

#[hle_export(
    lib = "nn_nim",
    name = "NeedsNotifyToUsers__Q3_2nn3nim4utilFPCQ3_2nn3nim21UpdatePackageProgress"
)]
fn needs_notify_to_users(_ctx: &mut HleContext<'_>, _progress: u32) -> u32 {
    0
}

#[hle_export(
    lib = "nn_nim",
    name = "NeedsNotifyToUsers__Q3_2nn3nim4utilFPCQ3_2nn3nim16TitlePackageInfoPCQ3_2nn3nim11ResultError"
)]
fn needs_notify_to_users_title_package(_ctx: &mut HleContext<'_>, _info: u32, _error: u32) -> u32 {
    0
}

#[hle_export(lib = "nn_nim", name = "GetNumTitlePackages__Q2_2nn3nimFv")]
fn get_num_title_packages(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

/// No packages: the list is left as it is.
#[hle_export(lib = "nn_nim", name = "ListTitlePackagesStatically__Q2_2nn3nimFPULUi")]
fn list_title_packages_statically(_ctx: &mut HleContext<'_>, _list: u32, _max: u32) -> u32 {
    0
}

#[hle_export(
    lib = "nn_nim",
    name = "GetTitlePackageInfos__Q2_2nn3nimFPQ3_2nn3nim16TitlePackageInfoPCULUi"
)]
fn get_title_package_infos(_ctx: &mut HleContext<'_>, _infos: u32, _ids: u32, _count: u32) -> u32 {
    0
}

/// No icons are downloaded: each entry comes back zeroed.
#[hle_export(
    lib = "nn_nim",
    name = "GetIconDatabaseEntries__Q2_2nn3nimFPQ3_2nn3nim17IconDatabaseEntryPCULUi"
)]
fn get_icon_database_entries(
    ctx: &mut HleContext<'_>,
    entries: u32,
    _ids: u32,
    count: i32,
) -> Result<u32, HleError> {
    for i in 0..count.max(0).cast_unsigned() {
        ctx.memory.fill(entries + i * IDBE_SIZE, IDBE_SIZE, 0)?;
    }
    Ok(0)
}

/// Downloads enabled (a first byte of 1 would show them as running, a second as paused).
#[hle_export(
    lib = "nn_nim",
    name = "QuerySchedulerStatus__Q2_2nn3nimFPQ3_2nn3nim15SchedulerStatus"
)]
fn query_scheduler_status(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, 0)?;
    Ok(0)
}

#[hle_export(
    lib = "nn_nim",
    name = "GetECommerceInfrastructureCountry__Q2_2nn3nimFPQ3_2nn3nim7Country"
)]
fn get_ecommerce_infrastructure_country(
    ctx: &mut HleContext<'_>,
    out: u32,
) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, 0)?;
    Ok(0)
}

/// `ResultError(out, result, extra)`: keeps the code of IOS errors and invalid codes,
/// clears it for the rest.
#[hle_export(lib = "nn_nim", name = "Construct__Q3_2nn3nim11ResultErrorFQ2_2nn6Resulti")]
fn construct_result_error(
    ctx: &mut HleContext<'_>,
    out: u32,
    result: u32,
    extra: u32,
) -> Result<(), HleError> {
    let code = ctx.memory.read_u32(result)?;
    let alternative = code & 0x1800_0000 == 0x1800_0000;
    let keep = code == u32::MAX || alternative || (code >> 20) & 0x1FF == MODULE_IOS;
    ctx.memory.write_u32(out, if keep { code } else { 0 })?;
    ctx.memory.write_u32(out + 4, extra)?;
    Ok(())
}

/// Fills a 0x18-byte `TitlePackageTaskConfig` for installing `title` to internal storage.
#[hle_export(
    lib = "nn_nim",
    name = "MakeTitlePackageTaskConfigAutoUsingBgInstallPolicy__Q3_2nn3nim4utilFULiQ3_2nn4Cafe9TitleType"
)]
fn make_title_package_task_config(
    ctx: &mut HleContext<'_>,
    config: u32,
    title: u64,
    _region: u32,
    title_type: u32,
) -> Result<u32, HleError> {
    let m = &mut *ctx.memory;
    m.write_u32(config, (title >> 32) as u32)?;
    #[allow(clippy::cast_possible_truncation, reason = "the low half of the id")]
    m.write_u32(config + 4, title as u32)?;
    m.write_u32(config + 8, 0)?;
    #[allow(clippy::cast_possible_truncation, reason = "a byte field")]
    let bytes = [title_type as u8, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0];
    m.write_bytes(config + 0xC, &bytes)?;
    Ok(0)
}

/// Size unknown: -1.
#[hle_export(
    lib = "nn_nim",
    name = "CalculateTitleInstallSize__Q2_2nn3nimFPLRCQ3_2nn3nim22TitlePackageTaskConfigPCUsUi"
)]
fn calculate_title_install_size(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, u32::MAX)?;
    ctx.memory.write_u32(out + 4, u32::MAX)?;
    Ok(0)
}

pub const EXPORTS: &[HleExport] = &[
    NEEDS_NETWORK_UPDATE,
    GET_UPDATE_PACKAGE_PROGRESS,
    NEEDS_NOTIFY_TO_USERS,
    NEEDS_NOTIFY_TO_USERS_TITLE_PACKAGE,
    GET_NUM_TITLE_PACKAGES,
    LIST_TITLE_PACKAGES_STATICALLY,
    GET_TITLE_PACKAGE_INFOS,
    GET_ICON_DATABASE_ENTRIES,
    QUERY_SCHEDULER_STATUS,
    GET_ECOMMERCE_INFRASTRUCTURE_COUNTRY,
    CONSTRUCT_RESULT_ERROR,
    MAKE_TITLE_PACKAGE_TASK_CONFIG,
    CALCULATE_TITLE_INSTALL_SIZE,
];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    /// Intent: result errors keep only IOS codes, as Cemu's `ConstructResultError`.
    /// Pass: an IOS-module code is kept, another module's is cleared.
    #[test]
    fn result_error_keeps_ios_codes() {
        let mut env = TestEnv::new();
        let (out, code) = (SCRATCH, SCRATCH + 0x10);
        let name = "Construct__Q3_2nn3nim11ResultErrorFQ2_2nn6Resulti";
        env.memory.write_u32(code, 0xA040_0001).unwrap();
        env.call("nn_nim", name, &[out, code, 7]);
        assert_eq!(env.memory.read_u32(out).unwrap(), 0xA040_0001);
        assert_eq!(env.memory.read_u32(out + 4).unwrap(), 7);
        env.memory.write_u32(code, 0xA050_0001).unwrap();
        env.call("nn_nim", name, &[out, code, 7]);
        assert_eq!(env.memory.read_u32(out).unwrap(), 0);
    }
}
