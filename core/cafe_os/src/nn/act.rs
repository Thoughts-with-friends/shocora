//! Part of [`super`]: see its documentation.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "who is playing?   │   │ nn/act.rs                │   │ the one offline    │
//! │ their Mii? token?" │──►│ ──────────────────────── │──►│ account; no online │
//! │                    │   │ account details          │   │ tokens             │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The rest of Cemu's `nn_act.cpp`, answered for the single offline account the way Cemu's
//! IOSU answers for an account without a Nintendo Network ID: not a network account, principal
//! and simple address ids of 0, and online tokens refused with `NotANetworkAccount`.
//! Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.

use super::*;

/// `iosu::act::ACT_SLOT_CURRENT`.
const SLOT_CURRENT: u8 = 0xFE;
/// `ACTResult_NotANetworkAccount`: what online calls get for an offline account.
const RESULT_NOT_NETWORK_ACCOUNT: u32 = 0xA071_FE80;
/// `GetUtcOffsetEx` with a null pointer.
const RESULT_INVALID_POINTER: u32 = 0xC071_2C80;
/// `nn::Result` module of ACT and the error number base (`NN_ERRCODE_MODULE_PREFIX_ACT`).
const MODULE_ACT: u32 = 7;
const ERROR_CODE_BASE: u32 = 1_020_000;
/// `FFLStoreData` size and where its name is (`FFLData_t::miiName`, 10 UTF-16 units).
const MII_SIZE: u32 = 96;
const MII_NAME: u32 = 0x1A;
const MII_NAME_LENGTH: usize = 10;
/// `independentServiceToken_t` and `nexServiceToken_t`, cleared when refused.
const INDEPENDENT_TOKEN_SIZE: u32 = 0x201;
const NEX_TOKEN_SIZE: u32 = 0x25C;
const COUNTRY: &str = "US";
/// Cemu's placeholder.
const TIME_ZONE: &str = "Europe/London";

/// Whether `slot` names the account (directly or as the current one).
const fn is_account(slot: u8) -> bool {
    slot == ACCOUNT_SLOT || slot == SLOT_CURRENT
}

/// The transferable id Cemu builds from the account: here from the persistent id.
fn transferable_id() -> u64 {
    u64::from(PERSISTENT_ID) << 32 | 0x5348_4F43
}

#[hle_export(lib = "nn_act", name = "Initialize__Q2_2nn3actFv")]
fn act_initialize(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

#[hle_export(lib = "nn_act", name = "CreateConsoleAccount__Q2_2nn3actFv")]
fn act_create_console_account(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

#[hle_export(lib = "nn_act", name = "GetSlotNoEx__Q2_2nn3actFRC7ACTUuid")]
fn act_get_slot_no_ex(ctx: &mut HleContext<'_>, uuid: u32) -> Result<u8, HleError> {
    let mut bytes = [0; 16];
    ctx.memory.read_bytes(uuid, &mut bytes)?;
    Ok(if bytes == ACCOUNT_UUID { ACCOUNT_SLOT } else { 0 })
}

#[hle_export(lib = "nn_act", name = "IsNetworkAccount__Q2_2nn3actFv")]
fn act_is_network_account(_ctx: &mut HleContext<'_>) -> bool {
    false
}

#[hle_export(lib = "nn_act", name = "IsNetworkAccountEx__Q2_2nn3actFUc")]
fn act_is_network_account_ex(_ctx: &mut HleContext<'_>, _slot: u8) -> bool {
    false
}

/// An empty id for other slots, as Cemu's IOSU leaves the string unset.
#[hle_export(lib = "nn_act", name = "GetAccountIdEx__Q2_2nn3actFPcUc")]
fn act_get_account_id_ex(ctx: &mut HleContext<'_>, out: u32, slot: u8) -> Result<u32, HleError> {
    ctx.memory.write_c_string(out, if is_account(slot) { ACCOUNT_ID } else { "" })?;
    Ok(0)
}

#[hle_export(lib = "nn_act", name = "GetSimpleAddressId__Q2_2nn3actFv")]
fn act_get_simple_address_id(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

#[hle_export(lib = "nn_act", name = "GetSimpleAddressIdEx__Q2_2nn3actFPUiUc")]
fn act_get_simple_address_id_ex(
    ctx: &mut HleContext<'_>,
    out: u32,
    _slot: u8,
) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, 0)?;
    Ok(0)
}

#[hle_export(lib = "nn_act", name = "GetPrincipalId__Q2_2nn3actFv")]
fn act_get_principal_id(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

#[hle_export(lib = "nn_act", name = "GetPrincipalIdEx__Q2_2nn3actFPUiUc")]
fn act_get_principal_id_ex(ctx: &mut HleContext<'_>, out: u32, _slot: u8) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, 0)?;
    Ok(0)
}

#[hle_export(lib = "nn_act", name = "GetTransferableId__Q2_2nn3actFUi")]
fn act_get_transferable_id(_ctx: &mut HleContext<'_>, _unique: u32) -> u64 {
    transferable_id()
}

#[hle_export(lib = "nn_act", name = "GetTransferableIdEx__Q2_2nn3actFPULUiUc")]
fn act_get_transferable_id_ex(
    ctx: &mut HleContext<'_>,
    out: u32,
    _unique: u32,
    slot: u8,
) -> Result<u32, HleError> {
    ctx.memory.write_u64(out, if is_account(slot) { transferable_id() } else { 0 })?;
    Ok(0)
}

#[hle_export(lib = "nn_act", name = "GetCountry__Q2_2nn3actFPc")]
fn act_get_country(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_c_string(out, COUNTRY)?;
    Ok(0)
}

#[hle_export(lib = "nn_act", name = "GetTimeZoneId__Q2_2nn3actFPc")]
fn act_get_time_zone_id(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    ctx.memory.write_c_string(out, TIME_ZONE)?;
    Ok(0)
}

/// Microseconds the console clock is ahead of UTC; the guest clock here is UTC.
#[hle_export(lib = "nn_act", name = "GetUtcOffset__Q2_2nn3actFv")]
fn act_get_utc_offset(_ctx: &mut HleContext<'_>) -> u64 {
    0
}

#[hle_export(lib = "nn_act", name = "GetUtcOffsetEx__Q2_2nn3actFPLUc")]
fn act_get_utc_offset_ex(ctx: &mut HleContext<'_>, out: u32, _slot: u8) -> Result<u32, HleError> {
    if out == 0 {
        return Ok(RESULT_INVALID_POINTER);
    }
    ctx.memory.write_u64(out, 0)?;
    Ok(0)
}

#[hle_export(lib = "nn_act", name = "EnableParentalControlCheck__Q2_2nn3actFb")]
fn act_enable_parental_control_check(ctx: &mut HleContext<'_>, enabled: bool) -> u32 {
    ctx.os.act_parental_check = enabled;
    0
}

#[hle_export(lib = "nn_act", name = "IsParentalControlCheckEnabled__Q2_2nn3actFv")]
fn act_is_parental_control_check_enabled(ctx: &mut HleContext<'_>) -> bool {
    ctx.os.act_parental_check
}

/// Cemu answers slot 1 for every account.
#[hle_export(lib = "nn_act", name = "GetParentalControlSlotNoEx__Q2_2nn3actFPUcUc")]
fn act_get_parental_control_slot_no_ex(
    ctx: &mut HleContext<'_>,
    out: u32,
    _slot: u8,
) -> Result<u32, HleError> {
    ctx.memory.write_u8(out, ACCOUNT_SLOT)?;
    Ok(0)
}

#[hle_export(lib = "nn_act", name = "GetHostServerSettings__Q2_2nn3actFPcT1Uc")]
fn act_get_host_server_settings(
    ctx: &mut HleContext<'_>,
    _first: u32,
    second: u32,
    _slot: u8,
) -> Result<u32, HleError> {
    ctx.memory.write_c_string(second, "")?;
    Ok(0)
}

/// Nintendo Friend System account: present, as Cemu says (Splatoon registers one otherwise).
#[hle_export(lib = "nn_act", name = "HasNfsAccount__Q2_2nn3actFv")]
fn act_has_nfs_account(_ctx: &mut HleContext<'_>) -> bool {
    true
}

/// A blank Mii with the account name.
pub(super) fn write_mii(ctx: &mut HleContext<'_>, out: u32) -> Result<(), HleError> {
    ctx.memory.fill(out, MII_SIZE, 0)?;
    // `FFLData_t::miiName` is little-endian.
    for (i, unit) in (0..).zip(ACCOUNT_ID.encode_utf16().take(MII_NAME_LENGTH)) {
        ctx.memory.write_u16(out + MII_NAME + i * 2, unit.swap_bytes())?;
    }
    Ok(())
}

#[hle_export(lib = "nn_act", name = "GetMii__Q2_2nn3actFP12FFLStoreData")]
fn act_get_mii(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    write_mii(ctx, out)?;
    Ok(0)
}

#[hle_export(lib = "nn_act", name = "GetMiiEx__Q2_2nn3actFP12FFLStoreDataUc")]
fn act_get_mii_ex(ctx: &mut HleContext<'_>, out: u32, _slot: u8) -> Result<u32, HleError> {
    write_mii(ctx, out)?;
    Ok(0)
}

#[hle_export(lib = "nn_act", name = "GetMiiNameEx__Q2_2nn3actFPwUc")]
fn act_get_mii_name_ex(ctx: &mut HleContext<'_>, out: u32, _slot: u8) -> Result<u32, HleError> {
    act_get_mii_name(ctx, out)
}

/// No image is written (as Cemu).
#[hle_export(lib = "nn_act", name = "GetMiiImageEx__Q2_2nn3actFPUiPvUi15ACTMiiImageTypeUc")]
fn act_get_mii_image_ex(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

/// Unimplemented in Cemu; the change is dropped.
#[hle_export(
    lib = "nn_act",
    name = "UpdateMii__Q2_2nn3actFUcRC12FFLStoreDataPCwPCvUiT4T5T4T5T4T5T4T5T4T5T4T5T4T5T4T5"
)]
fn act_update_mii(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

#[hle_export(lib = "nn_act", name = "GetUuidEx__Q2_2nn3actFP7ACTUuidUc")]
fn act_get_uuid_ex(ctx: &mut HleContext<'_>, out: u32, _slot: u8) -> Result<u32, HleError> {
    act_get_uuid(ctx, out)
}

#[hle_export(lib = "nn_act", name = "GetUuidEx__Q2_2nn3actFP7ACTUuidUcUi")]
fn act_get_uuid_ex_named(
    ctx: &mut HleContext<'_>,
    out: u32,
    _slot: u8,
    _name: u32,
) -> Result<u32, HleError> {
    act_get_uuid(ctx, out)
}

/// Refuses an online token: clears it and answers `NotANetworkAccount`.
fn refuse_token(ctx: &mut HleContext<'_>, token: u32, size: u32) -> Result<u32, HleError> {
    if token != 0 {
        ctx.memory.fill(token, size, 0)?;
    }
    Ok(RESULT_NOT_NETWORK_ACCOUNT)
}

#[hle_export(lib = "nn_act", name = "AcquireEcServiceToken__Q2_2nn3actFPc")]
fn act_acquire_ec_service_token(ctx: &mut HleContext<'_>, token: u32) -> Result<u32, HleError> {
    refuse_token(ctx, token, INDEPENDENT_TOKEN_SIZE)
}

#[hle_export(lib = "nn_act", name = "AcquireIndependentServiceToken__Q2_2nn3actFPcPCc")]
fn act_acquire_independent_service_token(
    ctx: &mut HleContext<'_>,
    token: u32,
    _client: u32,
) -> Result<u32, HleError> {
    refuse_token(ctx, token, INDEPENDENT_TOKEN_SIZE)
}

#[hle_export(lib = "nn_act", name = "AcquireIndependentServiceToken__Q2_2nn3actFPcPCcUi")]
fn act_acquire_independent_service_token_cached(
    ctx: &mut HleContext<'_>,
    token: u32,
    _client: u32,
    _cache_seconds: u32,
) -> Result<u32, HleError> {
    refuse_token(ctx, token, INDEPENDENT_TOKEN_SIZE)
}

#[hle_export(lib = "nn_act", name = "AcquireIndependentServiceToken__Q2_2nn3actFPcPCcUibT4")]
fn act_acquire_independent_service_token_ex(
    ctx: &mut HleContext<'_>,
    token: u32,
    _client: u32,
    _cache_seconds: u32,
) -> Result<u32, HleError> {
    refuse_token(ctx, token, INDEPENDENT_TOKEN_SIZE)
}

#[hle_export(
    lib = "nn_act",
    name = "AcquireNexServiceToken__Q2_2nn3actFP26ACTNexAuthenticationResultUi"
)]
fn act_acquire_nex_service_token(
    ctx: &mut HleContext<'_>,
    token: u32,
    _server: u32,
) -> Result<u32, HleError> {
    refuse_token(ctx, token, NEX_TOKEN_SIZE)
}

#[hle_export(lib = "nn_act", name = "AcquirePrincipalIdByAccountId__Q2_2nn3actFPUiPA17_CcUi")]
fn act_acquire_principal_id_by_account_id(
    ctx: &mut HleContext<'_>,
    out: u32,
    _ids: u32,
    _option: u32,
) -> Result<u32, HleError> {
    ctx.memory.write_u32(out, 0)?;
    Ok(RESULT_NOT_NETWORK_ACCOUNT)
}

#[hle_export(lib = "nn_act", name = "GetErrorCode__Q2_2nn3actFRCQ2_2nn6Result")]
fn act_get_error_code(ctx: &mut HleContext<'_>, result: u32) -> Result<u32, HleError> {
    Ok(error_code(ctx.memory.read_u32(result)?))
}

/// Cemu's `NNResultToErrorCode` for ACT results.
const fn error_code(result: u32) -> u32 {
    if (result >> 20) & 0x1FF != MODULE_ACT {
        return ERROR_CODE_BASE + 9999;
    }
    let code = (result & 0xF_FFFF) >> 7;
    ERROR_CODE_BASE + if code > 9999 { 9999 } else { code }
}

pub const EXPORTS: &[HleExport] = &[
    ACT_INITIALIZE,
    ACT_CREATE_CONSOLE_ACCOUNT,
    ACT_GET_SLOT_NO_EX,
    ACT_IS_NETWORK_ACCOUNT,
    ACT_IS_NETWORK_ACCOUNT_EX,
    ACT_GET_ACCOUNT_ID_EX,
    ACT_GET_SIMPLE_ADDRESS_ID,
    ACT_GET_SIMPLE_ADDRESS_ID_EX,
    ACT_GET_PRINCIPAL_ID,
    ACT_GET_PRINCIPAL_ID_EX,
    ACT_GET_TRANSFERABLE_ID,
    ACT_GET_TRANSFERABLE_ID_EX,
    ACT_GET_COUNTRY,
    ACT_GET_TIME_ZONE_ID,
    ACT_GET_UTC_OFFSET,
    ACT_GET_UTC_OFFSET_EX,
    ACT_ENABLE_PARENTAL_CONTROL_CHECK,
    ACT_IS_PARENTAL_CONTROL_CHECK_ENABLED,
    ACT_GET_PARENTAL_CONTROL_SLOT_NO_EX,
    ACT_GET_HOST_SERVER_SETTINGS,
    ACT_HAS_NFS_ACCOUNT,
    ACT_GET_MII,
    ACT_GET_MII_EX,
    ACT_GET_MII_NAME_EX,
    ACT_GET_MII_IMAGE_EX,
    ACT_UPDATE_MII,
    ACT_GET_UUID_EX,
    ACT_GET_UUID_EX_NAMED,
    ACT_ACQUIRE_EC_SERVICE_TOKEN,
    ACT_ACQUIRE_INDEPENDENT_SERVICE_TOKEN,
    ACT_ACQUIRE_INDEPENDENT_SERVICE_TOKEN_CACHED,
    ACT_ACQUIRE_INDEPENDENT_SERVICE_TOKEN_EX,
    ACT_ACQUIRE_NEX_SERVICE_TOKEN,
    ACT_ACQUIRE_PRINCIPAL_ID_BY_ACCOUNT_ID,
    ACT_GET_ERROR_CODE,
];

#[cfg(test)]
mod tests {
    /// Intent: ACT error numbers follow Cemu's `NNResultToErrorCode`.
    /// Pass: `NotANetworkAccount` maps to 1021021; a result of another module to 1029999.
    #[test]
    fn error_codes_follow_cemu() {
        assert_eq!(super::error_code(super::RESULT_NOT_NETWORK_ACCOUNT), 1_020_000 + 0x1FE80 / 128);
        assert_eq!(super::error_code(0xA1B0_0000), 1_029_999);
    }
}
