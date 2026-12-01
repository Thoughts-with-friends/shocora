//! `nn_fp`: the friend list and presence, as Cemu's `nn_fp.cpp` over its IOSU `fpd` service
//! without an online friend session.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "who are my        │   │ nn/fp.rs                 │   │ no friends, own    │
//! │ friends, am I      │──►│ ──────────────────────── │──►│ account, offline   │
//! │ online?"           │   │ friend presence          │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Cemu's `fpd` answers from its Nintendo Network friend session; with online play off there
//! is none, and this file gives the same answers: the own account's name, Mii and playing
//! game, empty friend lists, zeroed friend records, `IsOnline` false, `LoginAsync` succeeding
//! (Splatoon soft-locks otherwise) and the other online requests failing in their callback.
//! Asynchronous calls return at once; their callback gets a pointer to the result. Terms such
//! as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use super::{ACCOUNT_ID, act::write_mii};
use crate::hle::{HleContext, HleError, HleExport, callback::GuestCall};

/// `nn::Result`s of module FP (`BUILD_NN_RESULT`).
const RESULT_NOT_INITIALIZED: u32 = 0xC0C0_0580;
const RESULT_INVALID_PARAM: u32 = (6 << 29) | (12 << 20) | 0x680;
const RESULT_REQUEST_FAILED: u32 = (7 << 29) | (12 << 20);
/// Record sizes of the outputs.
const ACCOUNT_ID_LENGTH: u32 = 17;
const NICKNAME_SIZE: u32 = 11;
const MII_SIZE: u32 = 0x60;
const GAME_KEY_SIZE: u32 = 0x10;
const PREFERENCE_SIZE: u32 = 4;
const COMMENT_SIZE: u32 = 0x24;
const MY_COMMENT_LENGTH: u32 = 0x11;
const GAME_MODE_MESSAGE_LENGTH: u32 = 0x80;
const FRIEND_DATA_SIZE: u32 = 0x228;
const FRIEND_REQUEST_SIZE: u32 = 0x168;
const BASIC_INFO_SIZE: u32 = 0x98;
const PRESENCE_SIZE: u32 = 0x34;
/// `FriendPresence`: valid and online flags, then the game mode.
mod presence {
    pub const IS_VALID: u32 = 0x00;
    pub const IS_ONLINE: u32 = 0x01;
    pub const JOIN_FLAG_MASK: u32 = 0x04;
    pub const MATCHMAKE_TYPE: u32 = 0x08;
    pub const JOIN_GAME_ID: u32 = 0x0C;
    pub const JOIN_GAME_MODE: u32 = 0x10;
    pub const HOST_PID: u32 = 0x14;
    pub const GROUP_ID: u32 = 0x18;
}
/// `JoinFlagMask` 2: only friends of the host may join.
const JOIN_FRIENDS_ONLY: u32 = 2;
/// Guest words that results handed to callbacks by pointer live in.
const RESULT_SLOTS: u32 = 16;

/// What Cemu's `g_fp` keeps that matters offline.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default)]
pub struct FpState {
    init_counter: u32,
    admin: bool,
    logged_in: bool,
    results: u32,
    next_result: u32,
}

fn initialized(ctx: &HleContext<'_>) -> bool {
    ctx.os.fp.init_counter > 0
}

/// Queues `callback(&result, param)`, as the IPC completion of an async request does.
fn complete(
    ctx: &mut HleContext<'_>,
    callback: u32,
    param: u32,
    result: u32,
) -> Result<u32, HleError> {
    if ctx.os.fp.results == 0 {
        let base = ctx.os.registry.allocate_data(RESULT_SLOTS * 4, 4);
        ctx.os.registry.commit(ctx.memory)?;
        ctx.os.fp.results = base;
    }
    let slot = ctx.os.fp.results + (ctx.os.fp.next_result % RESULT_SLOTS) * 4;
    ctx.os.fp.next_result = ctx.os.fp.next_result.wrapping_add(1);
    ctx.memory.write_u32(slot, result)?;
    if callback != 0 {
        ctx.os.callbacks.push(GuestCall { function: callback, args: vec![slot, param] });
    }
    Ok(0)
}

#[hle_export(lib = "nn_fp", name = "Initialize__Q2_2nn2fpFv")]
fn initialize(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.fp.init_counter += 1;
    0
}

#[hle_export(lib = "nn_fp", name = "InitializeAdmin__Q2_2nn2fpFv")]
fn initialize_admin(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.fp.admin = true;
    initialize(ctx)
}

#[hle_export(lib = "nn_fp", name = "IsInitialized__Q2_2nn2fpFv")]
fn is_initialized(ctx: &mut HleContext<'_>) -> u32 {
    u32::from(initialized(ctx))
}

#[hle_export(lib = "nn_fp", name = "IsInitializedAdmin__Q2_2nn2fpFv")]
fn is_initialized_admin(ctx: &mut HleContext<'_>) -> u32 {
    u32::from(initialized(ctx))
}

#[hle_export(lib = "nn_fp", name = "Finalize__Q2_2nn2fpFv")]
fn finalize(ctx: &mut HleContext<'_>) -> u32 {
    let fp = &mut ctx.os.fp;
    if fp.init_counter == 1 {
        *fp = FpState { results: fp.results, next_result: fp.next_result, ..FpState::default() };
    } else {
        fp.init_counter = fp.init_counter.saturating_sub(1);
    }
    0
}

#[hle_export(lib = "nn_fp", name = "FinalizeAdmin__Q2_2nn2fpFv")]
fn finalize_admin(ctx: &mut HleContext<'_>) -> u32 {
    finalize(ctx)
}

/// No notifications come without a friend session, so the handler is never called.
#[hle_export(
    lib = "nn_fp",
    name = "SetNotificationHandler__Q2_2nn2fpFUiPFQ3_2nn2fp16NotificationTypeUiPv_vPv"
)]
fn set_notification_handler(
    ctx: &mut HleContext<'_>,
    _mask: u32,
    _handler: u32,
    _param: u32,
) -> u32 {
    if initialized(ctx) { 0 } else { RESULT_NOT_INITIALIZED }
}

/// Succeeds with online play off, as Cemu (Splatoon waits for it for ever otherwise); the
/// title stays logged out.
#[hle_export(lib = "nn_fp", name = "LoginAsync__Q2_2nn2fpFPFQ2_2nn6ResultPv_vPv")]
fn login_async(ctx: &mut HleContext<'_>, callback: u32, param: u32) -> Result<u32, HleError> {
    if !initialized(ctx) {
        return Ok(RESULT_NOT_INITIALIZED);
    }
    complete(ctx, callback, param, 0)
}

#[hle_export(lib = "nn_fp", name = "HasLoggedIn__Q2_2nn2fpFv")]
fn has_logged_in(ctx: &mut HleContext<'_>) -> u32 {
    u32::from(initialized(ctx) && ctx.os.fp.logged_in)
}

#[hle_export(lib = "nn_fp", name = "IsOnline__Q2_2nn2fpFv")]
fn is_online(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

/// `GetFriendList`, `GetFriendRequestList`, `GetFriendListAll`: no entries.
fn empty_list(ctx: &mut HleContext<'_>, count_out: u32) -> Result<u32, HleError> {
    if !initialized(ctx) {
        return Ok(RESULT_NOT_INITIALIZED);
    }
    ctx.memory.write_u32(count_out, 0)?;
    Ok(0)
}

#[hle_export(lib = "nn_fp", name = "GetFriendList__Q2_2nn2fpFPUiT1UiT3")]
fn get_friend_list(
    ctx: &mut HleContext<'_>,
    _pids: u32,
    count_out: u32,
    _start: u32,
    _max: u32,
) -> Result<u32, HleError> {
    empty_list(ctx, count_out)
}

#[hle_export(lib = "nn_fp", name = "GetFriendRequestList__Q2_2nn2fpFPUiT1UiT3")]
fn get_friend_request_list(
    ctx: &mut HleContext<'_>,
    _pids: u32,
    count_out: u32,
    _start: u32,
    _max: u32,
) -> Result<u32, HleError> {
    empty_list(ctx, count_out)
}

#[hle_export(lib = "nn_fp", name = "GetFriendListAll__Q2_2nn2fpFPUiT1UiT3")]
fn get_friend_list_all(
    ctx: &mut HleContext<'_>,
    _pids: u32,
    count_out: u32,
    _start: u32,
    _max: u32,
) -> Result<u32, HleError> {
    empty_list(ctx, count_out)
}

/// Zeroes `count` records of `size` bytes: the answer for every friend asked about.
fn zeroed(ctx: &mut HleContext<'_>, out: u32, size: u32, count: u32) -> Result<u32, HleError> {
    if !initialized(ctx) {
        return Ok(RESULT_NOT_INITIALIZED);
    }
    if count != 0 && out != 0 {
        ctx.memory.fill(out, size * count, 0)?;
    }
    Ok(0)
}

#[hle_export(lib = "nn_fp", name = "GetFriendListEx__Q2_2nn2fpFPQ3_2nn2fp10FriendDataPCUiUi")]
fn get_friend_list_ex(
    ctx: &mut HleContext<'_>,
    out: u32,
    _pids: u32,
    count: u32,
) -> Result<u32, HleError> {
    zeroed(ctx, out, FRIEND_DATA_SIZE, count)
}

/// Cemu's `fpd` leaves the records as they are without a session.
#[hle_export(
    lib = "nn_fp",
    name = "GetFriendRequestListEx__Q2_2nn2fpFPQ3_2nn2fp13FriendRequestPCUiUi"
)]
fn get_friend_request_list_ex(ctx: &mut HleContext<'_>, _out: u32, _pids: u32, _count: u32) -> u32 {
    let _ = FRIEND_REQUEST_SIZE;
    if initialized(ctx) { 0 } else { RESULT_NOT_INITIALIZED }
}

#[hle_export(
    lib = "nn_fp",
    name = "GetBasicInfoAsync__Q2_2nn2fpFPQ3_2nn2fp9BasicInfoPCUiUiPFQ2_2nn6ResultPv_vPv"
)]
fn get_basic_info_async(
    ctx: &mut HleContext<'_>,
    out: u32,
    _pids: u32,
    count: u32,
    callback: u32,
    param: u32,
) -> Result<u32, HleError> {
    let result = zeroed(ctx, out, BASIC_INFO_SIZE, count)?;
    if result != 0 {
        return Ok(result);
    }
    complete(ctx, callback, param, 0)
}

/// 0: the principal id of an account without a Nintendo Network ID.
#[hle_export(lib = "nn_fp", name = "GetMyPrincipalId__Q2_2nn2fpFv")]
fn get_my_principal_id(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

#[hle_export(lib = "nn_fp", name = "GetMyAccountId__Q2_2nn2fpFPc")]
fn get_my_account_id(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    if !initialized(ctx) {
        return Ok(RESULT_NOT_INITIALIZED);
    }
    ctx.memory.fill(out, ACCOUNT_ID_LENGTH, 0)?;
    ctx.memory.write_bytes(out, ACCOUNT_ID.as_bytes())?;
    Ok(0)
}

#[hle_export(lib = "nn_fp", name = "GetMyScreenName__Q2_2nn2fpFPw")]
fn get_my_screen_name(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    if !initialized(ctx) {
        return Ok(RESULT_NOT_INITIALIZED);
    }
    ctx.memory.fill(out, NICKNAME_SIZE * 2, 0)?;
    for (i, unit) in (0..NICKNAME_SIZE - 1).zip(ACCOUNT_ID.encode_utf16()) {
        ctx.memory.write_u16(out + i * 2, unit)?;
    }
    Ok(0)
}

#[hle_export(lib = "nn_fp", name = "GetMyMii__Q2_2nn2fpFP12FFLStoreData")]
fn get_my_mii(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    if !initialized(ctx) {
        return Ok(RESULT_NOT_INITIALIZED);
    }
    write_mii(ctx, out)?;
    Ok(0)
}

/// The running title and no version, cleared for anything but a game (`0005_0000_*`).
#[hle_export(lib = "nn_fp", name = "GetMyPlayingGame__Q2_2nn2fpFPQ3_2nn2fp7GameKey")]
fn get_my_playing_game(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    if !initialized(ctx) {
        return Ok(RESULT_NOT_INITIALIZED);
    }
    ctx.memory.fill(out, GAME_KEY_SIZE, 0)?;
    let title = ctx.os.title_id;
    if title >> 32 == 0x0005_0000 {
        ctx.memory.write_u64(out, title)?;
    }
    Ok(0)
}

#[hle_export(lib = "nn_fp", name = "GetMyPreference__Q2_2nn2fpFPQ3_2nn2fp10Preference")]
fn get_my_preference(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    zeroed(ctx, out, PREFERENCE_SIZE, 1)
}

#[hle_export(lib = "nn_fp", name = "GetMyComment__Q2_2nn2fpFPQ3_2nn2fp7Comment")]
fn get_my_comment(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    zeroed(ctx, out, COMMENT_SIZE, 1)
}

#[hle_export(lib = "nn_fp", name = "GetFriendAccountId__Q2_2nn2fpFPA17_cPCUiUi")]
fn get_friend_account_id(
    ctx: &mut HleContext<'_>,
    out: u32,
    _pids: u32,
    count: u32,
) -> Result<u32, HleError> {
    zeroed(ctx, out, ACCOUNT_ID_LENGTH, count)
}

#[hle_export(lib = "nn_fp", name = "GetFriendScreenName__Q2_2nn2fpFPA11_wPCUiUibPUc")]
fn get_friend_screen_name(
    ctx: &mut HleContext<'_>,
    out: u32,
    _pids: u32,
    count: u32,
    _replace_non_ascii: u32,
    languages: u32,
) -> Result<u32, HleError> {
    let result = zeroed(ctx, out, NICKNAME_SIZE * 2, count)?;
    if result == 0 && languages != 0 && count != 0 {
        ctx.memory.fill(languages, count, 0)?;
    }
    Ok(result)
}

#[hle_export(lib = "nn_fp", name = "GetFriendMii__Q2_2nn2fpFP12FFLStoreDataPCUiUi")]
fn get_friend_mii(
    ctx: &mut HleContext<'_>,
    out: u32,
    _pids: u32,
    count: u32,
) -> Result<u32, HleError> {
    zeroed(ctx, out, MII_SIZE, count)
}

#[hle_export(lib = "nn_fp", name = "GetFriendPresence__Q2_2nn2fpFPQ3_2nn2fp14FriendPresencePCUiUi")]
fn get_friend_presence(
    ctx: &mut HleContext<'_>,
    out: u32,
    _pids: u32,
    count: u32,
) -> Result<u32, HleError> {
    zeroed(ctx, out, PRESENCE_SIZE, count)
}

/// `RELATIONSHIP_INVALID` (0) for everyone.
#[hle_export(lib = "nn_fp", name = "GetFriendRelationship__Q2_2nn2fpFPUcPCUiUi")]
fn get_friend_relationship(
    ctx: &mut HleContext<'_>,
    out: u32,
    _pids: u32,
    count: u32,
) -> Result<u32, HleError> {
    zeroed(ctx, out, 1, count)
}

/// Cemu's checks of a friend's game mode; a host that only lets friends join is never one
/// here, since nobody is a friend.
#[hle_export(lib = "nn_fp", name = "IsJoinable__Q2_2nn2fpFPCQ3_2nn2fp14FriendPresenceUL")]
fn is_joinable(ctx: &mut HleContext<'_>, presence: u32, join_mask: u64) -> Result<u32, HleError> {
    let byte = |offset| ctx.memory.read_u8(presence + offset);
    let word = |offset| ctx.memory.read_u32(presence + offset);
    let mode = word(presence::JOIN_GAME_MODE)?;
    if byte(presence::IS_VALID)? == 0
        || byte(presence::IS_ONLINE)? == 0
        || word(presence::JOIN_GAME_ID)? == 0
        || word(presence::MATCHMAKE_TYPE)? == 0
        || word(presence::GROUP_ID)? == 0
        || mode >= 64
        || join_mask & (1 << mode) == 0
    {
        return Ok(0);
    }
    let _ = (presence::HOST_PID, JOIN_FRIENDS_ONLY);
    Ok(u32::from(word(presence::JOIN_FLAG_MASK)? == 1))
}

#[hle_export(lib = "nn_fp", name = "IsPreferenceValid__Q2_2nn2fpFv")]
fn is_preference_valid(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

/// The online requests: accepted, then failed in their callback (no friend session).
fn request_failed(ctx: &mut HleContext<'_>, callback: u32, param: u32) -> Result<u32, HleError> {
    if !initialized(ctx) {
        return Ok(RESULT_NOT_INITIALIZED);
    }
    complete(ctx, callback, param, RESULT_REQUEST_FAILED)
}

#[hle_export(lib = "nn_fp", name = "CheckSettingStatusAsync__Q2_2nn2fpFPUcPFQ2_2nn6ResultPv_vPv")]
fn check_setting_status_async(
    ctx: &mut HleContext<'_>,
    _status: u32,
    callback: u32,
    param: u32,
) -> Result<u32, HleError> {
    request_failed(ctx, callback, param)
}

/// Length of a zero-terminated UTF-16 string, up to `max`.
fn wide_length(ctx: &HleContext<'_>, text: u32, max: u32) -> Result<u32, HleError> {
    for i in 0..max {
        if ctx.memory.read_u16(text + i * 2)? == 0 {
            return Ok(i);
        }
    }
    Ok(max)
}

#[hle_export(lib = "nn_fp", name = "UpdateCommentAsync__Q2_2nn2fpFPCwPFQ2_2nn6ResultPv_vPv")]
fn update_comment_async(
    ctx: &mut HleContext<'_>,
    comment: u32,
    callback: u32,
    param: u32,
) -> Result<u32, HleError> {
    if initialized(ctx) && wide_length(ctx, comment, MY_COMMENT_LENGTH)? >= MY_COMMENT_LENGTH {
        return Ok(RESULT_INVALID_PARAM);
    }
    request_failed(ctx, callback, param)
}

#[hle_export(
    lib = "nn_fp",
    name = "UpdatePreferenceAsync__Q2_2nn2fpFPCQ3_2nn2fp10PreferencePFQ2_2nn6ResultPv_vPv"
)]
fn update_preference_async(
    ctx: &mut HleContext<'_>,
    _preference: u32,
    callback: u32,
    param: u32,
) -> Result<u32, HleError> {
    request_failed(ctx, callback, param)
}

#[hle_export(
    lib = "nn_fp",
    name = "GetRequestBlockSettingAsync__Q2_2nn2fpFPUcPCUiUiPFQ2_2nn6ResultPv_vPv"
)]
fn get_request_block_setting_async(
    ctx: &mut HleContext<'_>,
    _settings: u32,
    _pids: u32,
    _count: u32,
    callback: u32,
    param: u32,
) -> Result<u32, HleError> {
    request_failed(ctx, callback, param)
}

/// Synchronous: fails at once without a session (after Cemu's message length check).
fn update_game_mode_common(ctx: &HleContext<'_>, message: u32) -> Result<u32, HleError> {
    if !initialized(ctx) {
        return Ok(RESULT_NOT_INITIALIZED);
    }
    if wide_length(ctx, message, GAME_MODE_MESSAGE_LENGTH)? >= GAME_MODE_MESSAGE_LENGTH {
        return Ok(RESULT_INVALID_PARAM);
    }
    Ok(RESULT_REQUEST_FAILED)
}

#[hle_export(lib = "nn_fp", name = "UpdateGameMode__Q2_2nn2fpFPCQ3_2nn2fp8GameModePCwUi")]
fn update_game_mode_with_unused_param(
    ctx: &mut HleContext<'_>,
    _mode: u32,
    message: u32,
    _unused: u32,
) -> Result<u32, HleError> {
    update_game_mode_common(ctx, message)
}

#[hle_export(lib = "nn_fp", name = "UpdateGameMode__Q2_2nn2fpFPCQ3_2nn2fp8GameModePCw")]
fn update_game_mode(ctx: &mut HleContext<'_>, _mode: u32, message: u32) -> Result<u32, HleError> {
    update_game_mode_common(ctx, message)
}

#[hle_export(lib = "nn_fp", name = "AddFriendAsync__Q2_2nn2fpFUiPFQ2_2nn6ResultPv_vPv")]
fn add_friend_async_by_pid(
    ctx: &mut HleContext<'_>,
    _pid: u32,
    callback: u32,
    param: u32,
) -> Result<u32, HleError> {
    request_failed(ctx, callback, param)
}

#[hle_export(
    lib = "nn_fp",
    name = "AddFriendRequestAsync__Q2_2nn2fpFPCQ3_2nn2fp18RecentPlayRecordExPCwPFQ2_2nn6ResultPv_vPv"
)]
fn add_friend_request_by_play_record_async(
    ctx: &mut HleContext<'_>,
    _record: u32,
    _message: u32,
    callback: u32,
    param: u32,
) -> Result<u32, HleError> {
    request_failed(ctx, callback, param)
}

#[hle_export(
    lib = "nn_fp",
    name = "DeleteFriendFlagsAsync__Q2_2nn2fpFPCUiUiT2PFQ2_2nn6ResultPv_vPv"
)]
fn delete_friend_flags_async(
    ctx: &mut HleContext<'_>,
    _pids: u32,
    _count: u32,
    _unknown: u32,
    callback: u32,
    param: u32,
) -> Result<u32, HleError> {
    request_failed(ctx, callback, param)
}

#[hle_export(lib = "nn_fp", name = "RemoveFriendAsync__Q2_2nn2fpFUiPFQ2_2nn6ResultPv_vPv")]
fn remove_friend_async(
    ctx: &mut HleContext<'_>,
    _pid: u32,
    callback: u32,
    param: u32,
) -> Result<u32, HleError> {
    request_failed(ctx, callback, param)
}

#[hle_export(
    lib = "nn_fp",
    name = "MarkFriendRequestsAsReceivedAsync__Q2_2nn2fpFPCULUiPFQ2_2nn6ResultPv_vPv"
)]
fn mark_friend_requests_as_received_async(
    ctx: &mut HleContext<'_>,
    _ids: u32,
    _count: u32,
    callback: u32,
    param: u32,
) -> Result<u32, HleError> {
    request_failed(ctx, callback, param)
}

#[hle_export(lib = "nn_fp", name = "CancelFriendRequestAsync__Q2_2nn2fpFULPFQ2_2nn6ResultPv_vPv")]
fn cancel_friend_request_async(
    ctx: &mut HleContext<'_>,
    _id: u64,
    callback: u32,
    param: u32,
) -> Result<u32, HleError> {
    request_failed(ctx, callback, param)
}

#[hle_export(lib = "nn_fp", name = "DeleteFriendRequestAsync__Q2_2nn2fpFULPFQ2_2nn6ResultPv_vPv")]
fn delete_friend_request_async(
    ctx: &mut HleContext<'_>,
    _id: u64,
    callback: u32,
    param: u32,
) -> Result<u32, HleError> {
    request_failed(ctx, callback, param)
}

#[hle_export(lib = "nn_fp", name = "AcceptFriendRequestAsync__Q2_2nn2fpFULPFQ2_2nn6ResultPv_vPv")]
fn accept_friend_request_async(
    ctx: &mut HleContext<'_>,
    _id: u64,
    callback: u32,
    param: u32,
) -> Result<u32, HleError> {
    request_failed(ctx, callback, param)
}

pub const EXPORTS: &[HleExport] = &[
    INITIALIZE,
    INITIALIZE_ADMIN,
    IS_INITIALIZED,
    IS_INITIALIZED_ADMIN,
    FINALIZE,
    FINALIZE_ADMIN,
    SET_NOTIFICATION_HANDLER,
    LOGIN_ASYNC,
    HAS_LOGGED_IN,
    IS_ONLINE,
    GET_FRIEND_LIST,
    GET_FRIEND_REQUEST_LIST,
    GET_FRIEND_LIST_ALL,
    GET_FRIEND_LIST_EX,
    GET_FRIEND_REQUEST_LIST_EX,
    GET_BASIC_INFO_ASYNC,
    GET_MY_PRINCIPAL_ID,
    GET_MY_ACCOUNT_ID,
    GET_MY_SCREEN_NAME,
    GET_MY_MII,
    GET_MY_PLAYING_GAME,
    GET_MY_PREFERENCE,
    GET_MY_COMMENT,
    GET_FRIEND_ACCOUNT_ID,
    GET_FRIEND_SCREEN_NAME,
    GET_FRIEND_MII,
    GET_FRIEND_PRESENCE,
    GET_FRIEND_RELATIONSHIP,
    IS_JOINABLE,
    CHECK_SETTING_STATUS_ASYNC,
    IS_PREFERENCE_VALID,
    UPDATE_COMMENT_ASYNC,
    UPDATE_PREFERENCE_ASYNC,
    GET_REQUEST_BLOCK_SETTING_ASYNC,
    UPDATE_GAME_MODE_WITH_UNUSED_PARAM,
    UPDATE_GAME_MODE,
    ADD_FRIEND_ASYNC_BY_PID,
    ADD_FRIEND_REQUEST_BY_PLAY_RECORD_ASYNC,
    DELETE_FRIEND_FLAGS_ASYNC,
    REMOVE_FRIEND_ASYNC,
    MARK_FRIEND_REQUESTS_AS_RECEIVED_ASYNC,
    CANCEL_FRIEND_REQUEST_ASYNC,
    DELETE_FRIEND_REQUEST_ASYNC,
    ACCEPT_FRIEND_REQUEST_ASYNC,
];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    /// Intent: offline answers follow Cemu's `fpd` without a friend session.
    /// Pass: calls fail before `Initialize`; after it the friend list is empty, `IsOnline` is
    /// 0, `LoginAsync` queues its callback and an online request queues one too.
    #[test]
    fn offline_friend_service() {
        let mut env = TestEnv::new();
        assert_eq!(
            env.call("nn_fp", "GetFriendList__Q2_2nn2fpFPUiT1UiT3", &[0, SCRATCH, 0, 4]),
            0xC0C0_0580
        );
        env.call("nn_fp", "Initialize__Q2_2nn2fpFv", &[]);
        env.memory.write_u32(SCRATCH, 9).unwrap();
        assert_eq!(env.call("nn_fp", "GetFriendList__Q2_2nn2fpFPUiT1UiT3", &[0, SCRATCH, 0, 4]), 0);
        assert_eq!(env.memory.read_u32(SCRATCH).unwrap(), 0);
        assert_eq!(env.call("nn_fp", "IsOnline__Q2_2nn2fpFv", &[]), 0);
        env.call("nn_fp", "LoginAsync__Q2_2nn2fpFPFQ2_2nn6ResultPv_vPv", &[0x1000, 7]);
        env.call("nn_fp", "RemoveFriendAsync__Q2_2nn2fpFUiPFQ2_2nn6ResultPv_vPv", &[5, 0x1000, 7]);
        assert_eq!(env.os.callbacks.pending(), 2);
    }
}
