//! `nn_olv`: Miiverse posts and topics, ported from Cemu's `nn_olv.cpp` and
//! `nn_olv_PostTypes.cpp`.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//! ```
//!
//! Miiverse is gone, and Cemu runs it offline: the getters read the structures the title
//! holds, downloads answer "offline", and the post app is cancelled. The structures keep
//! Cemu's layouts (`DownloadedDataBase` is `0xC008` bytes, and so on). Raw topic data a title
//! got elsewhere (`GetSystemTopicDataListFromRawData`) is parsed as Cemu parses it with
//! pugixml. Terms such as HLE are explained in `docs/guide/wiiu_term.md`.
//!
//! Deviation: Cemu's post app starts a guest thread that waits 2 s and brings the title back
//! to the foreground. Titles here never leave the foreground, so it only reports success.
#![allow(clippy::cast_possible_truncation)]

use std::io::Read;

use wiiu_hle_macros::hle_export;

use crate::hle::{HleContext, HleError, HleExport};

const MODULE_OLV: u32 = 17;
const MODULE_ACT: u32 = 7;

const fn result(level: u32, code: u32) -> u32 {
    (level << 29) | (MODULE_OLV << 20) | (code << 7)
}

const SUCCESS: u32 = (MODULE_OLV << 20) | (1 << 7);
const INVALID_PARAMETER: u32 = result(6, 201);
const NOT_ENOUGH_SIZE: u32 = result(6, 203);
const INVALID_PTR: u32 = result(6, 204);
const OFFLINE_MODE_REQUEST: u32 = result(6, 207);
const MISSING_DATA: u32 = result(6, 208);
const INVALID_TEXT_FIELD: u32 = result(5, 2006);
/// "Cancelled post app".
const POST_APP_CANCELLED: u32 = result(5, 301);

/// `DownloadedDataBase` (`0xC008` bytes).
mod base {
    pub const FLAGS: u32 = 0x0;
    pub const USER_PID: u32 = 0x4;
    pub const POST_ID: u32 = 0x8;
    pub const POST_DATE: u32 = 0x28;
    pub const FEELING: u32 = 0x30;
    pub const REGION_ID: u32 = 0x34;
    pub const PLATFORM_ID: u32 = 0x38;
    pub const LANGUAGE_ID: u32 = 0x39;
    pub const COUNTRY_ID: u32 = 0x3A;
    pub const BODY_TEXT: u32 = 0x3C;
    pub const BODY_TEXT_LENGTH: u32 = 0x23C;
    pub const MEMO: u32 = 0x240;
    pub const MEMO_CAPACITY: usize = 0xA000;
    pub const MEMO_SIZE: u32 = 0xA240;
    pub const TOPIC_TAG: u32 = 0xA244;
    pub const APP_DATA: u32 = 0xA374;
    pub const APP_DATA_CAPACITY: usize = 0x400;
    pub const APP_DATA_LENGTH: u32 = 0xA774;
    pub const EXTERNAL_IMAGE_SIZE: u32 = 0xA97C;
    pub const EXTERNAL_URL: u32 = 0xA980;
    pub const MII: u32 = 0xAA80;
    pub const MII_SIZE: u32 = 96;
    pub const MII_NICKNAME: u32 = 0xAAE0;

    pub const HAS_BODY_TEXT: u32 = 0x01;
    pub const HAS_BODY_MEMO: u32 = 0x02;
    pub const HAS_EXTERNAL_IMAGE: u32 = 0x04;
    pub const HAS_MII_DATA: u32 = 0x10;
    pub const HAS_EXTERNAL_URL: u32 = 0x20;
    pub const HAS_APP_DATA: u32 = 0x40;
    pub const HAS_EMPATHY_ADDED: u32 = 0x80;
    pub const IS_AUTOPOST: u32 = 0x100;
    pub const IS_SPOILER: u32 = 0x200;
    pub const IS_NOT_AUTOPOST: u32 = 0x400;
}

/// `DownloadedPostData` (`0xC208` bytes): a [`base`] and these.
mod post {
    pub const COMMUNITY_ID: u32 = 0xC008;
    pub const EMPATHY_COUNT: u32 = 0xC00C;
    pub const COMMENT_COUNT: u32 = 0xC010;
}

/// `DownloadedTopicData` (`0x1000` bytes).
mod topic {
    pub const FLAGS: u32 = 0x0;
    pub const COMMUNITY_ID: u32 = 0x4;
    pub const SIZE: u32 = 0x1000;

    pub const IS_RECOMMENDED: u32 = 0x01;
    pub const HAS_TITLE: u32 = 0x02;
    pub const HAS_ICON_DATA: u32 = 0x04;
}

/// `hidden::DownloadedSystemPostData` (`0xC408` bytes): a post and its title.
mod system_post {
    pub const TITLE_ID: u32 = 0xC208;
    pub const SIZE: u32 = 0xC408;
}

/// `hidden::DownloadedSystemTopicData` (`0x13000` bytes): a topic and these.
mod system_topic {
    pub const TITLE_ID: u32 = 0x1000;
    pub const TITLE_TEXT: u32 = 0x1008;
    pub const TITLE_TEXT_LENGTH: u32 = 128;
    pub const ICON: u32 = 0x1208;
    pub const ICON_CAPACITY: u32 = 0x1002C;
    pub const ICON_SIZE: u32 = 0x11234;
    pub const TITLE_IDS_COUNT: u32 = 0x11338;
}

/// `hidden::DownloadedSystemTopicDataList` (`0xC1000` bytes).
mod topic_list {
    pub const SIZE: u32 = 0xC1000;
    pub const COUNT: u32 = 0x0;
    pub const TOPICS: u32 = 0x8;
    /// One topic, its post count and its post pointers.
    pub const WRAPPED_SIZE: u32 = 0x134B8;
    pub const POST_COUNT: u32 = 0x13000;
    pub const POSTS: u32 = 0x13004;
    pub const MAX_TOPICS: u32 = 10;
    pub const MAX_POSTS_PER_TOPIC: u32 = 300;
}

/// `DownloadPostDataListParam` (`0x1000` bytes).
mod param {
    pub const SIZE: u32 = 0x1000;
    pub const FLAGS: u32 = 0x0;
    pub const COMMUNITY_ID: u32 = 0x4;
    pub const SEARCH_PID: u32 = 0x8;
    pub const LANGUAGE_ID: u32 = 0x38;
    pub const HAS_LANGUAGE_ID: u32 = 0x39;
    pub const POST_DATA_MAX_NUM: u32 = 0x3C;
    pub const SEARCH_KEYS: u32 = 0x40;
    pub const SEARCH_KEY_SIZE: u32 = 0x130;
    pub const SEARCH_KEY_LENGTH: u32 = 152;
    pub const MAX_SEARCH_KEYS: u32 = 5;
    pub const POST_IDS: u32 = 0x630;
    pub const POST_ID_SIZE: u32 = 32;
    pub const MAX_POST_IDS: u32 = 20;
    pub const POST_DATE: u32 = 0x8B0;
    pub const BODY_TEXT_MAX_LENGTH: u32 = 0x8C0;

    /// Friends, followers or self only: no single searched person then.
    pub const ONLY_SOME_PEOPLE: u32 = 0x07;
}

/// The account is offline: no server, no offline database.
const ONLINE: bool = false;

fn read_u32(ctx: &HleContext<'_>, address: u32) -> Result<u32, HleError> {
    Ok(ctx.memory.read_u32(address)?)
}

fn has_flag(ctx: &HleContext<'_>, this: u32, flag: u32) -> Result<bool, HleError> {
    Ok(read_u32(ctx, this + base::FLAGS)? & flag != 0)
}

/// Copies up to `n` UTF-16 units and pads with zeros to `n`, as `olv_wstrncpy`.
fn wstrncpy(ctx: &mut HleContext<'_>, dst: u32, src: u32, n: u32) -> Result<(), HleError> {
    let mut ended = false;
    for i in 0..n {
        let unit = if ended { 0 } else { ctx.memory.read_u16(src + 2 * i)? };
        ended |= unit == 0;
        ctx.memory.write_u16(dst + 2 * i, unit)?;
    }
    Ok(())
}

/// Length of a UTF-16 string, at most `max`.
fn wstrnlen(ctx: &HleContext<'_>, address: u32, max: u32) -> Result<u32, HleError> {
    for i in 0..max {
        if ctx.memory.read_u16(address + 2 * i)? == 0 {
            return Ok(i);
        }
    }
    Ok(max)
}

/// zlib-inflates `size` bytes at `src` into at most `max` bytes at `dst`.
fn uncompress(
    ctx: &mut HleContext<'_>,
    dst: u32,
    max: u32,
    src: u32,
    size: u32,
) -> Result<Option<u32>, HleError> {
    let mut decoder = flate2::read::ZlibDecoder::new(ctx.memory.slice(src, size)?);
    let mut out = Vec::new();
    if decoder.by_ref().take(u64::from(max) + 1).read_to_end(&mut out).is_err()
        || out.len() > max as usize
    {
        return Ok(None);
    }
    ctx.memory.write_bytes(dst, &out)?;
    Ok(Some(out.len() as u32))
}

// ---- Error codes and the post app -------------------------------------------------------

/// Port of Cemu's `GetErrorCodeImpl`.
const fn error_code(code: u32) -> u32 {
    let version = (code >> 27) & 3;
    let module_mask = if version == 3 { 0x07F0_0000 } else { 0x1FF0_0000 };
    let failure = code & 0x8000_0000 != 0;
    let module = (code & module_mask) >> 20;
    if module == MODULE_ACT {
        // Banned account or device in the independent service.
        if code == result(5, 2805) || code == result(5, 2825) {
            return error_code(result(5, 1008));
        }
        if code == result(5, 2815) || code == result(5, 2835) {
            return error_code(result(5, 1009));
        }
        return 1_159_999;
    }
    if module == MODULE_OLV && failure {
        let value_mask = if version == 3 { 0x3FF } else { 0xF_FFFF };
        return ((code & value_mask) >> 7) + 1_150_000;
    }
    1_159_999
}

const _: () = assert!(error_code(0xA119_C600) == 1_155_004);

#[hle_export(lib = "nn_olv", name = "GetErrorCode__Q2_2nn3olvFRCQ2_2nn6Result")]
fn get_error_code(ctx: &mut HleContext<'_>, result: u32) -> Result<u32, HleError> {
    Ok(error_code(read_u32(ctx, result)?))
}

#[hle_export(
    lib = "nn_olv",
    name = "UploadPostDataByPostApp__Q2_2nn3olvFPCQ3_2nn3olv28UploadPostDataByPostAppParam"
)]
const fn upload_post_data_by_post_app(_ctx: &mut HleContext<'_>, _param: u32) -> u32 {
    SUCCESS
}

#[hle_export(
    lib = "nn_olv",
    name = "UploadCommentDataByPostApp__Q2_2nn3olvFPCQ3_2nn3olv31UploadCommentDataByPostAppParam"
)]
const fn upload_comment_data_by_post_app(_ctx: &mut HleContext<'_>, _param: u32) -> u32 {
    SUCCESS
}

#[hle_export(
    lib = "nn_olv",
    name = "UploadDirectMessageDataByPostApp__Q2_2nn3olvFPCQ3_2nn3olv37UploadDirectMessageDataByPostAppParam"
)]
const fn upload_direct_message_data_by_post_app(_ctx: &mut HleContext<'_>, _param: u32) -> u32 {
    SUCCESS
}

#[hle_export(lib = "nn_olv", name = "GetResultByPostApp__Q2_2nn3olvFv")]
const fn get_result_by_post_app(_ctx: &mut HleContext<'_>) -> u32 {
    POST_APP_CANCELLED
}

#[hle_export(
    lib = "nn_olv",
    name = "GetResultWithUploadedPostDataByPostApp__Q2_2nn3olvFPQ3_2nn3olv16UploadedPostData"
)]
const fn get_result_with_uploaded_post_data(_ctx: &mut HleContext<'_>, _data: u32) -> u32 {
    POST_APP_CANCELLED
}

#[hle_export(
    lib = "nn_olv",
    name = "GetResultWithUploadedDirectMessageDataByPostApp__Q2_2nn3olvFPQ3_2nn3olv25UploadedDirectMessageData"
)]
const fn get_result_with_uploaded_direct_message_data(
    _ctx: &mut HleContext<'_>,
    _data: u32,
) -> u32 {
    POST_APP_CANCELLED
}

#[hle_export(
    lib = "nn_olv",
    name = "GetResultWithUploadedCommentDataByPostApp__Q2_2nn3olvFPQ3_2nn3olv19UploadedCommentData"
)]
const fn get_result_with_uploaded_comment_data(_ctx: &mut HleContext<'_>, _data: u32) -> u32 {
    POST_APP_CANCELLED
}

/// An empty post id at offset 4, as Cemu answers (Mario Kart 8 needs one).
#[hle_export(lib = "nn_olv", name = "GetPostId__Q3_2nn3olv16UploadedPostDataCFv")]
fn uploaded_post_data_get_post_id(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    ctx.memory.write_u8(this + 4, 0)?;
    Ok(this + 4)
}

// ---- DownloadedDataBase -----------------------------------------------------------------

#[hle_export(lib = "nn_olv", name = "TestFlags__Q3_2nn3olv18DownloadedDataBaseCFUi")]
fn base_test_flags(ctx: &mut HleContext<'_>, this: u32, flag: u32) -> Result<bool, HleError> {
    has_flag(ctx, this, flag)
}

#[hle_export(lib = "nn_olv", name = "GetUserPid__Q3_2nn3olv18DownloadedDataBaseCFv")]
fn base_get_user_pid(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    read_u32(ctx, this + base::USER_PID)
}

#[hle_export(lib = "nn_olv", name = "GetPostDate__Q3_2nn3olv18DownloadedDataBaseCFv")]
fn base_get_post_date(ctx: &mut HleContext<'_>, this: u32) -> Result<u64, HleError> {
    Ok(ctx.memory.read_u64(this + base::POST_DATE)?)
}

#[hle_export(lib = "nn_olv", name = "GetFeeling__Q3_2nn3olv18DownloadedDataBaseCFv")]
fn base_get_feeling(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let feeling = ctx.memory.read_u8(this + base::FEELING)?.cast_signed();
    // Cemu compares the signed byte: negative feelings come back as they are.
    Ok(if feeling >= 6 { 0 } else { i32::from(feeling).cast_unsigned() })
}

#[hle_export(lib = "nn_olv", name = "GetRegionId__Q3_2nn3olv18DownloadedDataBaseCFv")]
fn base_get_region_id(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    read_u32(ctx, this + base::REGION_ID)
}

#[hle_export(lib = "nn_olv", name = "GetPlatformId__Q3_2nn3olv18DownloadedDataBaseCFv")]
fn base_get_platform_id(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    Ok(u32::from(ctx.memory.read_u8(this + base::PLATFORM_ID)?))
}

#[hle_export(lib = "nn_olv", name = "GetLanguageId__Q3_2nn3olv18DownloadedDataBaseCFv")]
fn base_get_language_id(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    Ok(u32::from(ctx.memory.read_u8(this + base::LANGUAGE_ID)?))
}

#[hle_export(lib = "nn_olv", name = "GetCountryId__Q3_2nn3olv18DownloadedDataBaseCFv")]
fn base_get_country_id(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    Ok(u32::from(ctx.memory.read_u8(this + base::COUNTRY_ID)?))
}

#[hle_export(lib = "nn_olv", name = "GetExternalUrl__Q3_2nn3olv18DownloadedDataBaseCFv")]
fn base_get_external_url(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    Ok(if has_flag(ctx, this, base::HAS_EXTERNAL_URL)? { this + base::EXTERNAL_URL } else { 0 })
}

#[hle_export(lib = "nn_olv", name = "GetMiiData__Q3_2nn3olv18DownloadedDataBaseCFP12FFLStoreData")]
fn base_get_mii_data_into(ctx: &mut HleContext<'_>, this: u32, out: u32) -> Result<u32, HleError> {
    if !has_flag(ctx, this, base::HAS_MII_DATA)? {
        return Ok(MISSING_DATA);
    }
    if out == 0 {
        return Ok(INVALID_PTR);
    }
    ctx.memory.copy_within(out, this + base::MII, base::MII_SIZE)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_olv", name = "GetMiiData__Q3_2nn3olv18DownloadedDataBaseCFv")]
fn base_get_mii_data(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    Ok(if has_flag(ctx, this, base::HAS_MII_DATA)? { this + base::MII } else { 0 })
}

#[hle_export(lib = "nn_olv", name = "GetMiiNickname__Q3_2nn3olv18DownloadedDataBaseCFv")]
fn base_get_mii_nickname(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let empty = ctx.memory.read_u16(this + base::MII_NICKNAME)? == 0;
    Ok(if empty { 0 } else { this + base::MII_NICKNAME })
}

#[hle_export(lib = "nn_olv", name = "GetBodyText__Q3_2nn3olv18DownloadedDataBaseCFPwUi")]
fn base_get_body_text(
    ctx: &mut HleContext<'_>,
    this: u32,
    out: u32,
    max_length: u32,
) -> Result<u32, HleError> {
    if out == 0 {
        return Ok(INVALID_PTR);
    }
    if max_length == 0 {
        return Ok(NOT_ENOUGH_SIZE);
    }
    if !has_flag(ctx, this, base::HAS_BODY_TEXT)? {
        return Ok(MISSING_DATA);
    }
    ctx.memory.fill(out, max_length.saturating_mul(2), 0)?;
    let length = read_u32(ctx, this + base::BODY_TEXT_LENGTH)?.min(max_length);
    wstrncpy(ctx, out, this + base::BODY_TEXT, length)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_olv", name = "GetBodyMemo__Q3_2nn3olv18DownloadedDataBaseCFPUcPUiUi")]
fn base_get_body_memo(
    ctx: &mut HleContext<'_>,
    this: u32,
    out: u32,
    size_out: u32,
    max_size: u32,
) -> Result<u32, HleError> {
    if out == 0 {
        return Ok(INVALID_PTR);
    }
    if max_size < 0x2582C {
        return Ok(NOT_ENOUGH_SIZE);
    }
    if !has_flag(ctx, this, base::HAS_BODY_MEMO)? {
        return Ok(MISSING_DATA);
    }
    let size = read_u32(ctx, this + base::MEMO_SIZE)?.min(base::MEMO_CAPACITY as u32);
    let Some(written) = uncompress(ctx, out, max_size, this + base::MEMO, size)? else {
        return Ok(INVALID_TEXT_FIELD);
    };
    if size_out != 0 {
        ctx.memory.write_u32(size_out, written)?;
    }
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_olv", name = "GetTopicTag__Q3_2nn3olv18DownloadedDataBaseCFv")]
const fn base_get_topic_tag(_ctx: &mut HleContext<'_>, this: u32) -> u32 {
    this + base::TOPIC_TAG
}

#[hle_export(lib = "nn_olv", name = "GetAppData__Q3_2nn3olv18DownloadedDataBaseCFPUcPUiUi")]
fn base_get_app_data(
    ctx: &mut HleContext<'_>,
    this: u32,
    out: u32,
    size_out: u32,
    max_size: u32,
) -> Result<u32, HleError> {
    if out == 0 {
        return Ok(INVALID_PTR);
    }
    if !has_flag(ctx, this, base::HAS_APP_DATA)? {
        return Ok(MISSING_DATA);
    }
    let size = max_size.min(read_u32(ctx, this + base::APP_DATA_LENGTH)?);
    ctx.memory.copy_within(out, this + base::APP_DATA, size)?;
    if size_out != 0 {
        ctx.memory.write_u32(size_out, size)?;
    }
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_olv", name = "GetAppDataSize__Q3_2nn3olv18DownloadedDataBaseCFv")]
fn base_get_app_data_size(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    read_u32(ctx, this + base::APP_DATA_LENGTH)
}

#[hle_export(lib = "nn_olv", name = "GetPostId__Q3_2nn3olv18DownloadedDataBaseCFv")]
const fn base_get_post_id(_ctx: &mut HleContext<'_>, this: u32) -> u32 {
    this + base::POST_ID
}

#[hle_export(
    lib = "nn_olv",
    name = "DownloadExternalImageData__Q3_2nn3olv18DownloadedDataBaseCFPvPUiUi"
)]
fn base_download_external_image_data(
    ctx: &mut HleContext<'_>,
    this: u32,
    _out: u32,
    _size_out: u32,
    _max_size: u32,
) -> Result<u32, HleError> {
    if !ONLINE {
        return Ok(OFFLINE_MODE_REQUEST);
    }
    if !has_flag(ctx, this, base::HAS_EXTERNAL_IMAGE)? {
        return Ok(MISSING_DATA);
    }
    Ok(result(5, 2003))
}

#[hle_export(lib = "nn_olv", name = "GetExternalImageDataSize__Q3_2nn3olv18DownloadedDataBaseCFv")]
fn base_get_external_image_data_size(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    if !has_flag(ctx, this, base::HAS_EXTERNAL_IMAGE)? {
        return Ok(0);
    }
    read_u32(ctx, this + base::EXTERNAL_IMAGE_SIZE)
}

// ---- DownloadedPostData, DownloadedTopicData and the system (hidden) kinds --------------

#[hle_export(lib = "nn_olv", name = "GetCommunityId__Q3_2nn3olv18DownloadedPostDataCFv")]
fn post_get_community_id(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    read_u32(ctx, this + post::COMMUNITY_ID)
}

#[hle_export(lib = "nn_olv", name = "GetEmpathyCount__Q3_2nn3olv18DownloadedPostDataCFv")]
fn post_get_empathy_count(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    read_u32(ctx, this + post::EMPATHY_COUNT)
}

#[hle_export(lib = "nn_olv", name = "GetCommentCount__Q3_2nn3olv18DownloadedPostDataCFv")]
fn post_get_comment_count(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    read_u32(ctx, this + post::COMMENT_COUNT)
}

#[hle_export(lib = "nn_olv", name = "GetPostId__Q3_2nn3olv18DownloadedPostDataCFv")]
const fn post_get_post_id(_ctx: &mut HleContext<'_>, this: u32) -> u32 {
    this + base::POST_ID
}

#[hle_export(lib = "nn_olv", name = "GetTitleId__Q4_2nn3olv6hidden24DownloadedSystemPostDataCFv")]
fn system_post_get_title_id(ctx: &mut HleContext<'_>, this: u32) -> Result<u64, HleError> {
    Ok(ctx.memory.read_u64(this + system_post::TITLE_ID)?)
}

#[hle_export(lib = "nn_olv", name = "GetCommunityId__Q3_2nn3olv19DownloadedTopicDataCFv")]
fn topic_get_community_id(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    read_u32(ctx, this + topic::COMMUNITY_ID)
}

#[hle_export(lib = "nn_olv", name = "TestFlags__Q4_2nn3olv6hidden25DownloadedSystemTopicDataCFUi")]
fn system_topic_test_flags(
    ctx: &mut HleContext<'_>,
    this: u32,
    flag: u32,
) -> Result<bool, HleError> {
    Ok(read_u32(ctx, this + topic::FLAGS)? & flag != 0)
}

#[hle_export(lib = "nn_olv", name = "GetTitleId__Q4_2nn3olv6hidden25DownloadedSystemTopicDataCFv")]
fn system_topic_get_title_id(ctx: &mut HleContext<'_>, this: u32) -> Result<u64, HleError> {
    Ok(ctx.memory.read_u64(this + system_topic::TITLE_ID)?)
}

#[hle_export(
    lib = "nn_olv",
    name = "GetTitleIdNum__Q4_2nn3olv6hidden25DownloadedSystemTopicDataCFv"
)]
fn system_topic_get_title_id_num(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    read_u32(ctx, this + system_topic::TITLE_IDS_COUNT)
}

#[hle_export(
    lib = "nn_olv",
    name = "GetTitleText__Q4_2nn3olv6hidden25DownloadedSystemTopicDataCFPwUi"
)]
fn system_topic_get_title_text(
    ctx: &mut HleContext<'_>,
    this: u32,
    out: u32,
    max_length: u32,
) -> Result<u32, HleError> {
    if read_u32(ctx, this + topic::FLAGS)? & topic::HAS_TITLE == 0 {
        return Ok(MISSING_DATA);
    }
    if out == 0 {
        return Ok(INVALID_PTR);
    }
    ctx.memory.fill(out, max_length.saturating_mul(2), 0)?;
    let length = max_length.min(system_topic::TITLE_TEXT_LENGTH);
    wstrncpy(ctx, out, this + system_topic::TITLE_TEXT, length)?;
    Ok(SUCCESS)
}

#[hle_export(
    lib = "nn_olv",
    name = "GetTitleIconData__Q4_2nn3olv6hidden25DownloadedSystemTopicDataCFPUcPUiUi"
)]
fn system_topic_get_title_icon_data(
    ctx: &mut HleContext<'_>,
    this: u32,
    out: u32,
    size_out: u32,
    max_size: u32,
) -> Result<u32, HleError> {
    if read_u32(ctx, this + topic::FLAGS)? & topic::HAS_ICON_DATA == 0 {
        return Ok(MISSING_DATA);
    }
    if out == 0 {
        return Ok(INVALID_PTR);
    }
    if max_size < system_topic::ICON_CAPACITY {
        return Ok(NOT_ENOUGH_SIZE);
    }
    let size = read_u32(ctx, this + system_topic::ICON_SIZE)?.min(system_topic::ICON_CAPACITY);
    let Some(written) = uncompress(ctx, out, max_size, this + system_topic::ICON, size)? else {
        return Ok(INVALID_TEXT_FIELD);
    };
    ctx.memory.write_u32(size_out, written)?;
    Ok(SUCCESS)
}

/// The wrapped topic `index` of a list.
const fn wrapped_topic(list: u32, index: u32) -> u32 {
    list + topic_list::TOPICS + index * topic_list::WRAPPED_SIZE
}

#[hle_export(
    lib = "nn_olv",
    name = "GetDownloadedSystemTopicDataNum__Q4_2nn3olv6hidden29DownloadedSystemTopicDataListCFv"
)]
fn list_get_topic_num(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    read_u32(ctx, this + topic_list::COUNT)
}

#[hle_export(
    lib = "nn_olv",
    name = "GetDownloadedSystemPostDataNum__Q4_2nn3olv6hidden29DownloadedSystemTopicDataListCFi"
)]
fn list_get_post_num(ctx: &mut HleContext<'_>, this: u32, topic: u32) -> Result<u32, HleError> {
    if topic >= topic_list::MAX_TOPICS {
        return Ok(0);
    }
    read_u32(ctx, wrapped_topic(this, topic) + topic_list::POST_COUNT)
}

#[hle_export(
    lib = "nn_olv",
    name = "GetDownloadedSystemTopicData__Q4_2nn3olv6hidden29DownloadedSystemTopicDataListCFi"
)]
const fn list_get_topic(_ctx: &mut HleContext<'_>, this: u32, topic: u32) -> u32 {
    if topic >= topic_list::MAX_TOPICS { 0 } else { wrapped_topic(this, topic) }
}

#[hle_export(
    lib = "nn_olv",
    name = "GetDownloadedSystemPostData__Q4_2nn3olv6hidden29DownloadedSystemTopicDataListCFiT1"
)]
fn list_get_post(
    ctx: &mut HleContext<'_>,
    this: u32,
    topic: i32,
    post: i32,
) -> Result<u32, HleError> {
    // Cemu compares the signed indices with the unsigned limits: negative ones fail too.
    let (Ok(topic), Ok(post)) = (u32::try_from(topic), u32::try_from(post)) else {
        return Ok(0);
    };
    if topic >= topic_list::MAX_TOPICS || post >= topic_list::MAX_POSTS_PER_TOPIC {
        return Ok(0);
    }
    read_u32(ctx, wrapped_topic(this, topic) + topic_list::POSTS + 4 * post)
}

// ---- DownloadPostDataListParam ----------------------------------------------------------

#[hle_export(lib = "nn_olv", name = "__ct__Q3_2nn3olv25DownloadPostDataListParamFv")]
fn param_construct(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    ctx.memory.fill(this, param::SIZE, 0)?;
    Ok(this)
}

#[hle_export(lib = "nn_olv", name = "SetFlags__Q3_2nn3olv25DownloadPostDataListParamFUi")]
fn param_set_flags(ctx: &mut HleContext<'_>, this: u32, flags: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(this + param::FLAGS, flags)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_olv", name = "SetLanguageId__Q3_2nn3olv25DownloadPostDataListParamFUc")]
fn param_set_language_id(ctx: &mut HleContext<'_>, this: u32, id: u8) -> Result<u32, HleError> {
    ctx.memory.write_u8(this + param::LANGUAGE_ID, id)?;
    ctx.memory.write_u8(this + param::HAS_LANGUAGE_ID, 1)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_olv", name = "SetCommunityId__Q3_2nn3olv25DownloadPostDataListParamFUi")]
fn param_set_community_id(ctx: &mut HleContext<'_>, this: u32, id: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(this + param::COMMUNITY_ID, id)?;
    Ok(SUCCESS)
}

/// Port of `DownloadPostDataListParam::SetSearchKey`.
fn set_search_key(
    ctx: &mut HleContext<'_>,
    this: u32,
    key: u32,
    index: u8,
) -> Result<u32, HleError> {
    let slot = this + param::SEARCH_KEYS + u32::from(index) * param::SEARCH_KEY_SIZE;
    if key == 0 {
        // Cemu clears the slot before it checks the index.
        ctx.memory.fill(slot, param::SEARCH_KEY_SIZE, 0)?;
        return Ok(SUCCESS);
    }
    if u32::from(index) >= param::MAX_SEARCH_KEYS {
        return Ok(INVALID_PARAMETER);
    }
    ctx.memory.fill(slot, param::SEARCH_KEY_SIZE, 0)?;
    if wstrnlen(ctx, key, param::SEARCH_KEY_LENGTH)? > 50 {
        return Ok(INVALID_PARAMETER);
    }
    // SetStringUC2: up to the end of the key or one unit short of the slot.
    let length = wstrnlen(ctx, key, param::SEARCH_KEY_LENGTH - 1)?;
    wstrncpy(ctx, slot, key, length)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_olv", name = "SetSearchKey__Q3_2nn3olv25DownloadPostDataListParamFPCwUc")]
fn param_set_search_key(
    ctx: &mut HleContext<'_>,
    this: u32,
    key: u32,
    index: u8,
) -> Result<u32, HleError> {
    set_search_key(ctx, this, key, index)
}

#[hle_export(lib = "nn_olv", name = "SetSearchKey__Q3_2nn3olv25DownloadPostDataListParamFPCw")]
fn param_set_search_key_single(
    ctx: &mut HleContext<'_>,
    this: u32,
    key: u32,
) -> Result<u32, HleError> {
    if key == 0 {
        return Ok(INVALID_PARAMETER);
    }
    set_search_key(ctx, this, key, 0)
}

#[hle_export(lib = "nn_olv", name = "SetSearchPid__Q3_2nn3olv25DownloadPostDataListParamFUi")]
fn param_set_search_pid(ctx: &mut HleContext<'_>, this: u32, pid: u32) -> Result<u32, HleError> {
    if read_u32(ctx, this + param::FLAGS)? & param::ONLY_SOME_PEOPLE != 0 {
        return Ok(INVALID_PARAMETER);
    }
    ctx.memory.write_u32(this + param::SEARCH_PID, pid)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_olv", name = "SetPostId__Q3_2nn3olv25DownloadPostDataListParamFPCcUi")]
fn param_set_post_id(
    ctx: &mut HleContext<'_>,
    this: u32,
    post_id: u32,
    index: u32,
) -> Result<u32, HleError> {
    if index >= param::MAX_POST_IDS {
        return Ok(INVALID_PARAMETER);
    }
    let slot = this + param::POST_IDS + index * param::POST_ID_SIZE;
    ctx.memory.fill(slot, param::POST_ID_SIZE, 0)?;
    let id = ctx.memory.read_c_string(post_id, 64)?;
    if id.len() > 22 {
        return Ok(INVALID_PARAMETER);
    }
    ctx.memory.write_c_string(slot, &id)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_olv", name = "SetPostDate__Q3_2nn3olv25DownloadPostDataListParamFL")]
fn param_set_post_date(ctx: &mut HleContext<'_>, this: u32, date: u64) -> Result<u32, HleError> {
    ctx.memory.write_u64(this + param::POST_DATE, date)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_olv", name = "SetPostDataMaxNum__Q3_2nn3olv25DownloadPostDataListParamFUi")]
fn param_set_post_data_max_num(
    ctx: &mut HleContext<'_>,
    this: u32,
    max: u32,
) -> Result<u32, HleError> {
    if max == 0 {
        return Ok(INVALID_PARAMETER);
    }
    ctx.memory.write_u32(this + param::POST_DATA_MAX_NUM, max)?;
    Ok(SUCCESS)
}

#[hle_export(
    lib = "nn_olv",
    name = "SetBodyTextMaxLength__Q3_2nn3olv25DownloadPostDataListParamFUi"
)]
fn param_set_body_text_max_length(
    ctx: &mut HleContext<'_>,
    this: u32,
    length: u32,
) -> Result<u32, HleError> {
    if length >= 256 {
        return Ok(INVALID_PARAMETER);
    }
    ctx.memory.write_u32(this + param::BODY_TEXT_MAX_LENGTH, length)?;
    Ok(SUCCESS)
}

/// The URL needs the Miiverse server: offline, there is none.
#[hle_export(lib = "nn_olv", name = "GetRawDataUrl__Q3_2nn3olv25DownloadPostDataListParamCFPcUi")]
const fn param_get_raw_data_url(
    _ctx: &mut HleContext<'_>,
    _this: u32,
    _out: u32,
    _max: u32,
) -> u32 {
    OFFLINE_MODE_REQUEST
}

#[hle_export(
    lib = "nn_olv",
    name = "DownloadPostDataList__Q2_2nn3olvFPQ3_2nn3olv19DownloadedTopicDataPQ3_2nn3olv18DownloadedPostDataPUiUiPCQ3_2nn3olv25DownloadPostDataListParam"
)]
fn download_post_data_list(
    ctx: &mut HleContext<'_>,
    topic_out: u32,
    _posts: u32,
    count_out: u32,
    _max_count: u32,
    param: u32,
) -> Result<u32, HleError> {
    ctx.memory.fill(topic_out, topic::SIZE, 0)?;
    let community = read_u32(ctx, param + param::COMMUNITY_ID)?;
    ctx.memory.write_u32(topic_out + topic::COMMUNITY_ID, community)?;
    ctx.memory.write_u32(count_out, 0)?;
    // GetRawDataUrl fails offline.
    Ok(INVALID_PARAMETER)
}

// ---- Raw topic data ---------------------------------------------------------------------

/// An XML element: name, text and children, as much of pugixml as the parser below needs.
#[derive(Debug, Default)]
struct Element {
    name: String,
    text: String,
    children: Vec<Self>,
}

impl Element {
    fn child(&self, name: &str) -> Option<&Self> {
        self.children.iter().find(|child| child.name == name)
    }

    fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Self> {
        self.children.iter().filter(move |child| child.name == name)
    }

    /// `child_value()` of a child, if there is one.
    fn value(&self, name: &str) -> Option<&str> {
        self.child(name).map(|child| child.text.as_str())
    }
}

/// Replaces the five predefined entities and character references.
fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';') else { break };
        let entity = &rest[1..end];
        let decoded = match entity {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "apos" => Some('\''),
            "quot" => Some('"'),
            _ => entity
                .strip_prefix("#x")
                .map(|hex| u32::from_str_radix(hex, 16))
                .or_else(|| entity.strip_prefix('#').map(str::parse::<u32>))
                .and_then(Result::ok)
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Parses a document into its elements (the declaration, comments and attributes skipped).
/// `None` for markup that does not nest.
fn parse_xml(text: &str) -> Option<Element> {
    let mut stack = vec![Element::default()];
    let mut rest = text;
    while !rest.is_empty() {
        let Some(open) = rest.find('<') else {
            stack.last_mut()?.text.push_str(&unescape(rest));
            break;
        };
        if open > 0 {
            stack.last_mut()?.text.push_str(&unescape(&rest[..open]));
        }
        rest = &rest[open..];
        if let Some(body) = rest.strip_prefix("<!--") {
            rest = &body[body.find("-->")? + 3..];
        } else if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let end = body.find("]]>")?;
            stack.last_mut()?.text.push_str(&body[..end]);
            rest = &body[end + 3..];
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            rest = &rest[rest.find('>')? + 1..];
        } else if let Some(body) = rest.strip_prefix("</") {
            let end = body.find('>')?;
            let element = stack.pop()?;
            if element.name != body[..end].trim() || stack.is_empty() {
                return None;
            }
            stack.last_mut()?.children.push(element);
            rest = &body[end + 1..];
        } else {
            let end = rest.find('>')?;
            let tag = &rest[1..end];
            let (tag, closed) = tag.strip_suffix('/').map_or((tag, false), |t| (t, true));
            let name = tag.split_whitespace().next()?.to_owned();
            let element = Element { name, ..Element::default() };
            if closed {
                stack.last_mut()?.children.push(element);
            } else {
                stack.push(element);
            }
            rest = &rest[end + 1..];
        }
    }
    (stack.len() == 1).then(|| stack.pop()).flatten()
}

/// Standard base64, padding and whitespace allowed, as `NCrypto::base64Decode`.
fn base64_decode(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0_u32, 0);
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

/// `ConvertString`: the number, or 0 when the text is not one.
fn number<T: std::str::FromStr + Default>(text: &str) -> T {
    text.trim().parse().unwrap_or_default()
}

/// `SetStringUC2`: UTF-16 into `capacity` units, the last one a terminator. Returns the
/// units copied.
fn set_string_uc2(
    ctx: &mut HleContext<'_>,
    address: u32,
    capacity: u32,
    text: &str,
) -> Result<u32, HleError> {
    let mut copied = 0;
    for unit in text.encode_utf16().take(capacity as usize - 1) {
        ctx.memory.write_u16(address + 2 * copied, unit)?;
        copied += 1;
    }
    ctx.memory.write_u16(address + 2 * copied, 0)?;
    Ok(copied)
}

/// Port of `ParseXml_DownloadedDataBase`.
fn parse_data_base(ctx: &mut HleContext<'_>, at: u32, node: &Element) -> Result<bool, HleError> {
    let mut flags = read_u32(ctx, at + base::FLAGS)?;
    if let Some(body) = node.value("body") {
        let length = set_string_uc2(ctx, at + base::BODY_TEXT, 256, body)?;
        ctx.memory.write_u32(at + base::BODY_TEXT_LENGTH, length)?;
        if length > 0 {
            flags |= base::HAS_BODY_TEXT;
        }
    }
    if let Some(tag) = node.value("topic_tag") {
        set_string_uc2(ctx, at + base::TOPIC_TAG, 152, tag)?;
    }
    if let Some(feeling) = node.value("feeling_id") {
        let feeling: i8 = number(feeling);
        ctx.memory.write_u8(at + base::FEELING, feeling.cast_unsigned())?;
        if !(0..5).contains(&feeling) {
            log::warn!("nn_olv: feeling_id out of range");
            return Ok(false);
        }
    }
    if let Some(id) = node.value("id") {
        if id.len() > 22 {
            log::warn!("nn_olv: post id too long");
            return Ok(false);
        }
        ctx.memory.write_c_string(at + base::POST_ID, id)?;
    }
    if let Some(autopost) = node.value("is_autopost") {
        match number::<i8>(autopost) {
            1 => flags |= base::IS_AUTOPOST,
            0 => flags |= base::IS_NOT_AUTOPOST,
            _ => {
                log::warn!("nn_olv: is_autopost has an invalid value");
                return Ok(false);
            }
        }
    }
    if node.value("empathy_added").is_some_and(|v| number::<i32>(v) > 0) {
        flags |= base::HAS_EMPATHY_ADDED;
    }
    if node.value("is_spoiler").is_some_and(|v| number::<i32>(v) > 0) {
        flags |= base::IS_SPOILER;
    }
    if let Some(mii) = node.value("mii") {
        let mii = base64_decode(mii);
        if mii.len() != base::MII_SIZE as usize {
            log::warn!("nn_olv: Mii data of {} bytes", mii.len());
            return Ok(false);
        }
        ctx.memory.write_bytes(at + base::MII, &mii)?;
        flags |= base::HAS_MII_DATA;
    }
    if let Some(pid) = node.value("pid") {
        ctx.memory.write_u32(at + base::USER_PID, number(pid))?;
    }
    if let Some(name) = node.value("screen_name") {
        set_string_uc2(ctx, at + base::MII_NICKNAME, 16, name)?;
    }
    if let Some(region) = node.value("region_id") {
        ctx.memory.write_u32(at + base::REGION_ID, number(region))?;
    }
    for (tag, offset) in [
        ("platform_id", base::PLATFORM_ID),
        ("language_id", base::LANGUAGE_ID),
        ("country_id", base::COUNTRY_ID),
    ] {
        if let Some(value) = node.value(tag) {
            ctx.memory.write_u8(at + offset, number(value))?;
        }
    }
    if let Some(painting) = node.child("painting") {
        if let Some(content) = painting.value("content") {
            let memo = base64_decode(content);
            if memo.len() > base::MEMO_CAPACITY {
                log::warn!("nn_olv: painting content is too large");
                return Ok(false);
            }
            ctx.memory.write_bytes(at + base::MEMO, &memo)?;
            flags |= base::HAS_BODY_MEMO;
        }
        if let Some(size) = painting.value("size") {
            ctx.memory.write_u32(at + base::MEMO_SIZE, number(size))?;
        }
    }
    if let Some(app_data) = node.value("app_data") {
        let app_data = base64_decode(app_data);
        if app_data.len() > base::APP_DATA_CAPACITY {
            log::warn!("nn_olv: app data is too large");
            return Ok(false);
        }
        ctx.memory.write_bytes(at + base::APP_DATA, &app_data)?;
        ctx.memory.write_u32(at + base::APP_DATA_LENGTH, app_data.len() as u32)?;
        flags |= base::HAS_APP_DATA;
    }
    ctx.memory.write_u32(at + base::FLAGS, flags)?;
    Ok(true)
}

/// Port of `ParseXML_DownloadedSystemPostData` (and the post data it holds).
fn parse_system_post(ctx: &mut HleContext<'_>, at: u32, node: &Element) -> Result<bool, HleError> {
    if let Some(title) = node.value("title_id") {
        ctx.memory.write_u64(at + system_post::TITLE_ID, number(title))?;
    }
    for (tag, offset) in [
        ("community_id", post::COMMUNITY_ID),
        ("empathy_count", post::EMPATHY_COUNT),
        ("reply_count", post::COMMENT_COUNT),
    ] {
        if let Some(value) = node.value(tag) {
            ctx.memory.write_u32(at + offset, number(value))?;
        }
    }
    parse_data_base(ctx, at, node)
}

/// Port of `Parse_DownloadedSystemTopicData`.
fn parse_system_topic(ctx: &mut HleContext<'_>, at: u32, node: &Element) -> Result<(), HleError> {
    if let Some(community) = node.value("community_id") {
        ctx.memory.write_u32(at + topic::COMMUNITY_ID, number(community))?;
    }
    let mut flags = read_u32(ctx, at + topic::FLAGS)?;
    if let Some(name) = node.value("name") {
        set_string_uc2(ctx, at + system_topic::TITLE_TEXT, system_topic::TITLE_TEXT_LENGTH, name)?;
        flags |= topic::HAS_TITLE;
    }
    if node.value("is_recommended").is_some_and(|v| number::<u32>(v) != 0) {
        flags |= topic::IS_RECOMMENDED;
    }
    if let Some(title) = node.value("title_id") {
        ctx.memory.write_u64(at + system_topic::TITLE_ID, number(title))?;
    }
    if node.child("title_ids").is_some() {
        log::warn!("nn_olv: title_ids of a topic are not supported (nor in Cemu)");
    }
    if let Some(icon) = node.value("icon") {
        let icon = base64_decode(icon);
        if icon.len() > system_topic::ICON_CAPACITY as usize {
            log::warn!("nn_olv: topic icon is too large");
        } else {
            ctx.memory.write_u32(at + system_topic::ICON_SIZE, icon.len() as u32)?;
            ctx.memory.write_bytes(at + system_topic::ICON, &icon)?;
            flags |= topic::HAS_ICON_DATA;
        }
    }
    ctx.memory.write_u32(at + topic::FLAGS, flags)?;
    Ok(())
}

/// Port of `GetSystemTopicDataListFromRawData`. As in Cemu, a document that does not parse
/// returns -1, and a list that breaks a limit while being read returns 0 (`false`).
#[hle_export(
    lib = "nn_olv",
    name = "GetSystemTopicDataListFromRawData__Q3_2nn3olv6hiddenFPQ4_2nn3olv6hidden29DownloadedSystemTopicDataListPQ4_2nn3olv6hidden24DownloadedSystemPostDataPUiUiPCUcT4"
)]
fn get_system_topic_data_list_from_raw_data(
    ctx: &mut HleContext<'_>,
    list: u32,
    posts: u32,
    post_count_out: u32,
    post_count_max: u32,
    xml: u32,
    xml_size: u32,
) -> Result<u32, HleError> {
    let text = String::from_utf8_lossy(ctx.memory.slice(xml, xml_size)?);
    let Some(document) = parse_xml(text.trim_end_matches('\0')) else { return Ok(u32::MAX) };
    ctx.memory.fill(list, topic_list::SIZE, 0)?;
    let Some(topics) = document.child("result").and_then(|result| result.child("topics")) else {
        ctx.memory.write_u32(post_count_out, 0)?;
        return Ok(0);
    };
    let mut post_count = 0;
    let mut topic_count = 0;
    for node in topics.children_named("topic") {
        // Cemu tests `> 10` and writes an eleventh topic past the list; this stops at ten.
        if topic_count >= topic_list::MAX_TOPICS {
            log::warn!("nn_olv: more than {} topics", topic_list::MAX_TOPICS);
            return Ok(0);
        }
        let wrapped = wrapped_topic(list, topic_count);
        ctx.memory.fill(wrapped, topic_list::WRAPPED_SIZE, 0)?;
        parse_system_topic(ctx, wrapped, node)?;
        topic_count += 1;
        ctx.memory.write_u32(list + topic_list::COUNT, topic_count)?;
        let mut topic_posts = 0;
        let people = node.child("people");
        let entries = people.into_iter().flat_map(|people| people.children_named("person"));
        for person in entries {
            let Some(person_posts) = person.child("posts") else { continue };
            for post_node in person_posts.children_named("post") {
                if post_count >= post_count_max {
                    log::warn!("nn_olv: more posts than the title has room for");
                    return Ok(0);
                }
                let entry = posts + post_count * system_post::SIZE;
                ctx.memory.fill(entry, system_post::SIZE, 0)?;
                if !parse_system_post(ctx, entry, post_node)? {
                    log::warn!("nn_olv: a system post does not parse");
                    return Ok(0);
                }
                post_count += 1;
                if topic_posts >= topic_list::MAX_POSTS_PER_TOPIC {
                    log::warn!(
                        "nn_olv: more than {} posts in a topic",
                        topic_list::MAX_POSTS_PER_TOPIC
                    );
                    return Ok(0);
                }
                ctx.memory.write_u32(wrapped + topic_list::POSTS + 4 * topic_posts, entry)?;
                topic_posts += 1;
                ctx.memory.write_u32(wrapped + topic_list::POST_COUNT, topic_posts)?;
            }
        }
    }
    ctx.memory.write_u32(post_count_out, post_count)?;
    Ok(0)
}

pub const EXPORTS: &[HleExport] = &[
    GET_ERROR_CODE,
    UPLOAD_POST_DATA_BY_POST_APP,
    UPLOAD_COMMENT_DATA_BY_POST_APP,
    UPLOAD_DIRECT_MESSAGE_DATA_BY_POST_APP,
    GET_RESULT_BY_POST_APP,
    GET_RESULT_WITH_UPLOADED_POST_DATA,
    GET_RESULT_WITH_UPLOADED_DIRECT_MESSAGE_DATA,
    GET_RESULT_WITH_UPLOADED_COMMENT_DATA,
    UPLOADED_POST_DATA_GET_POST_ID,
    BASE_TEST_FLAGS,
    BASE_GET_USER_PID,
    BASE_GET_POST_DATE,
    BASE_GET_FEELING,
    BASE_GET_REGION_ID,
    BASE_GET_PLATFORM_ID,
    BASE_GET_LANGUAGE_ID,
    BASE_GET_COUNTRY_ID,
    BASE_GET_EXTERNAL_URL,
    BASE_GET_MII_DATA_INTO,
    BASE_GET_MII_DATA,
    BASE_GET_MII_NICKNAME,
    BASE_GET_BODY_TEXT,
    BASE_GET_BODY_MEMO,
    BASE_GET_TOPIC_TAG,
    BASE_GET_APP_DATA,
    BASE_GET_APP_DATA_SIZE,
    BASE_GET_POST_ID,
    BASE_DOWNLOAD_EXTERNAL_IMAGE_DATA,
    BASE_GET_EXTERNAL_IMAGE_DATA_SIZE,
    POST_GET_COMMUNITY_ID,
    POST_GET_EMPATHY_COUNT,
    POST_GET_COMMENT_COUNT,
    POST_GET_POST_ID,
    SYSTEM_POST_GET_TITLE_ID,
    TOPIC_GET_COMMUNITY_ID,
    SYSTEM_TOPIC_TEST_FLAGS,
    SYSTEM_TOPIC_GET_TITLE_ID,
    SYSTEM_TOPIC_GET_TITLE_ID_NUM,
    SYSTEM_TOPIC_GET_TITLE_TEXT,
    SYSTEM_TOPIC_GET_TITLE_ICON_DATA,
    LIST_GET_TOPIC_NUM,
    LIST_GET_POST_NUM,
    LIST_GET_TOPIC,
    LIST_GET_POST,
    PARAM_CONSTRUCT,
    PARAM_SET_FLAGS,
    PARAM_SET_LANGUAGE_ID,
    PARAM_SET_COMMUNITY_ID,
    PARAM_SET_SEARCH_KEY,
    PARAM_SET_SEARCH_KEY_SINGLE,
    PARAM_SET_SEARCH_PID,
    PARAM_SET_POST_ID,
    PARAM_SET_POST_DATE,
    PARAM_SET_POST_DATA_MAX_NUM,
    PARAM_SET_BODY_TEXT_MAX_LENGTH,
    PARAM_GET_RAW_DATA_URL,
    DOWNLOAD_POST_DATA_LIST,
    GET_SYSTEM_TOPIC_DATA_LIST_FROM_RAW_DATA,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_follow_cemu() {
        assert_eq!(error_code(0xA119_C600), 1_155_004);
        assert_eq!(error_code(SUCCESS), 1_159_999);
        assert_eq!(INVALID_PARAMETER, 0xC110_6480);
    }

    #[test]
    fn base64_and_xml_parse() {
        assert_eq!(base64_decode("aGVsbG8="), b"hello");
        let doc = parse_xml(
            "<?xml version=\"1.0\"?><result><topics><topic><name>A &amp; B</name>\
             <people><person><posts><post><id>x</id></post></posts></person></people>\
             </topic></topics></result>",
        )
        .unwrap();
        let topic = doc.child("result").unwrap().child("topics").unwrap().child("topic").unwrap();
        assert_eq!(topic.value("name"), Some("A & B"));
        assert!(parse_xml("<a><b></a>").is_none());
    }
}
