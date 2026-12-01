//! Small system libraries with a handful of exports each: `drmapp`, `nn_ccr`, `nn_temp`,
//! `nn_ec`, `nn_uds`, `nn_cmpt`, `nn_pdm`, `nn_idbe`, `nn_sl`, `nn_ndm`, `nn_spm`, `nsyshid`, `nsyskbd` and `nlibnss`.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ game asks a small  │   │ small_libs.rs            │   │ the answers Cemu   │
//! │ system library     │──►│ ──────────────────────── │──►│ gives              │
//! │                    │   │ small system libraries   │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Each function answers as Cemu's version does (`src/Cafe/OS/libs/<library>`): checks that
//! are always finished, a keyboard that is never connected, an empty play diary. Terms such as
//! HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::{
    hle::{HleContext, HleError, HleExport},
    process::INTERNAL_LIBRARY,
};

// drmapp: the title's rights checks, always finished.

#[hle_export(lib = "drmapp", name = "NupChkIsFinished__3RplFv")]
fn drmapp_nup_chk_is_finished(_ctx: &mut HleContext<'_>) -> u32 {
    1
}

#[hle_export(lib = "drmapp", name = "PatchChkIsFinished__3RplFv")]
fn drmapp_patch_chk_is_finished(_ctx: &mut HleContext<'_>) -> u32 {
    1
}

#[hle_export(lib = "drmapp", name = "AocChkIsFinished__3RplFv")]
fn drmapp_aoc_chk_is_finished(_ctx: &mut HleContext<'_>) -> u32 {
    1
}

#[hle_export(lib = "drmapp", name = "TicketChkIsFinished__3RplFv")]
fn drmapp_ticket_chk_is_finished(_ctx: &mut HleContext<'_>) -> u32 {
    1
}

// nn_ccr

/// Not booted from the Caffeine (TV remote) applet.
#[hle_export(lib = "nn_ccr", name = "CCRSysCaffeineBootCheck")]
fn ccr_sys_caffeine_boot_check(_ctx: &mut HleContext<'_>) -> i32 {
    -1
}

// nn_temp

/// Cemu's first temporary directory id, and how it makes the next one.
const TEMP_ID_SEED: u64 = 0xdc1b_04bd_961f_2c04;

fn next_temp_id(id: u64) -> u64 {
    id.rotate_left(3).wrapping_add(0x56_e28b_d5f4)
}

/// `TEMPCreateAndInitTempDir(maxSize, pref, idOut)`: writes a fresh temporary directory id.
#[hle_export(lib = "nn_temp", name = "TEMPCreateAndInitTempDir")]
fn temp_create_and_init_temp_dir(
    ctx: &mut HleContext<'_>,
    _max_size: u32,
    _preference: u32,
    id_out: u32,
) -> Result<i32, HleError> {
    let id = *ctx.os.temp_id.get_or_insert(TEMP_ID_SEED);
    ctx.os.temp_id = Some(next_temp_id(id));
    #[allow(clippy::cast_possible_truncation, reason = "the two halves of the id")]
    {
        ctx.memory.write_u32(id_out, (id >> 32) as u32)?;
        ctx.memory.write_u32(id_out + 4, id as u32)?;
    }
    Ok(0)
}

// nn_ec

/// `nn::ec::Money::Money(const char*, const char*, const char*)`: returns `this` untouched.
#[hle_export(lib = "nn_ec", name = "__ct__Q3_2nn2ec5MoneyFPCcN21")]
fn ec_money_ctor(_ctx: &mut HleContext<'_>, this: u32) -> u32 {
    this
}

// nn_uds

/// The static initializer of `uds_Api.cpp`: returns a small workspace, allocated once.
#[hle_export(lib = "nn_uds", name = "__sti___11_uds_Api_cpp_f5d9abb2")]
fn uds_api_static_init(ctx: &mut HleContext<'_>) -> u32 {
    match ctx.os.uds_workspace {
        Some(workspace) => workspace,
        None => {
            let workspace = ctx.os.registry.allocate_data(32, 32);
            ctx.os.uds_workspace = Some(workspace);
            workspace
        }
    }
}

// nn_cmpt

/// `CMPTAcctGetPcConf(conf)`: no parental control restrictions.
#[hle_export(lib = "nn_cmpt", name = "CMPTAcctGetPcConf")]
fn cmpt_acct_get_pc_conf(ctx: &mut HleContext<'_>, conf: u32) -> Result<u32, HleError> {
    for word in 0..3 {
        ctx.memory.write_u32(conf + 4 * word, 0)?;
    }
    Ok(0)
}

#[hle_export(lib = "nn_cmpt", name = "CMPTGetDataSize")]
fn cmpt_get_data_size(ctx: &mut HleContext<'_>, size_out: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(size_out, 0xC_0000)?;
    Ok(0)
}

// nn_pdm: the play diary and statistics, which shocora does not record.

/// Entries of the play diary and play statistics, as in Cemu's `iosu_pdm.h`.
const PLAY_DIARY_ENTRIES_MAX: u32 = 18250;
const PLAY_STATS_ENTRIES: u32 = 256;

#[hle_export(lib = "nn_pdm", name = "GetPlayDiaryMaxLength__Q2_2nn3pdmFPi")]
fn pdm_get_play_diary_max_length(ctx: &mut HleContext<'_>, count: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(count, PLAY_DIARY_ENTRIES_MAX)?;
    Ok(0)
}

#[hle_export(lib = "nn_pdm", name = "GetPlayStatsMaxLength__Q2_2nn3pdmFPi")]
fn pdm_get_play_stats_max_length(ctx: &mut HleContext<'_>, count: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(count, PLAY_STATS_ENTRIES)?;
    Ok(0)
}

/// An empty diary: no entries read.
#[hle_export(lib = "nn_pdm", name = "GetPlayDiary__Q2_2nn3pdmFPiPQ3_2nn3pdm9PlayDiaryiT3")]
fn pdm_get_play_diary(ctx: &mut HleContext<'_>, read: u32) -> Result<u32, HleError> {
    ctx.memory.write_u32(read, 0)?;
    Ok(0)
}

// nsyskbd: no USB keyboard.

/// Keyboard channels.
const KBD_CHANNELS: u32 = 4;

/// `KBDGetChannelStatus(channel, status)`: 1, disconnected.
#[hle_export(lib = "nsyskbd", name = "KBDGetChannelStatus")]
fn kbd_get_channel_status(
    ctx: &mut HleContext<'_>,
    _channel: u32,
    status: u32,
) -> Result<u32, HleError> {
    ctx.memory.write_u32(status, 1)?;
    Ok(0)
}

/// `KBDGetKey(channel, state)`: no key; the 14-byte state names the channel.
#[hle_export(lib = "nsyskbd", name = "KBDGetKey")]
fn kbd_get_key(ctx: &mut HleContext<'_>, channel: u32, state: u32) -> Result<u32, HleError> {
    if channel >= KBD_CHANNELS || state == 0 {
        return Ok(0);
    }
    let mut bytes = [0_u8; 0xE];
    #[allow(clippy::cast_possible_truncation, reason = "below KBD_CHANNELS")]
    {
        bytes[0] = channel as u8;
    }
    ctx.memory.write_bytes(state, &bytes)?;
    Ok(0)
}

// nn_idbe: title icons from the network, which shocora does not reach.

/// `sizeof(nnIdbeEncryptedIcon_t)`, and where the TGA image starts in the decrypted icon.
const IDBE_ENCRYPTED_SIZE: usize = 0x1_2082;
const IDBE_TGA_OFFSET: u32 = 0x2030;

/// `DownloadIconFile(icon, titleId, ...)`: offline, the icon does not exist, so it is zeroed
/// as Cemu does when the download fails.
#[hle_export(lib = "nn_idbe", name = "DownloadIconFile__Q2_2nn4idbeFPvULUsb")]
fn idbe_download_icon_file(ctx: &mut HleContext<'_>, icon: u32) -> Result<u32, HleError> {
    ctx.memory.fill(icon, IDBE_ENCRYPTED_SIZE as u32, 0)?;
    Ok(1)
}

/// `DecryptIconFile(output, input, mode)`: a downloaded icon never decrypts here (see above),
/// so the output gets Cemu's default: an empty 256x256 32-bit TGA header.
#[hle_export(lib = "nn_idbe", name = "DecryptIconFile__Q2_2nn4idbeFPvPCv")]
fn idbe_decrypt_icon_file(ctx: &mut HleContext<'_>, output: u32) -> Result<u32, HleError> {
    let mut header = [0_u8; 0x12];
    header[0x02] = 2; // uncompressed true colour
    header[0x0C..0x0E].copy_from_slice(&256_u16.to_le_bytes());
    header[0x0E..0x10].copy_from_slice(&256_u16.to_le_bytes());
    header[0x10] = 32;
    header[0x11] = 1 << 3;
    ctx.memory.write_bytes(output + IDBE_TGA_OFFSET, &header)?;
    Ok(1)
}

// nn_sl: the default title white list, empty as in Cemu.

/// `sizeof(nn::sl::WhiteList)`.
const WHITE_LIST_SIZE: usize = 0x264;

/// `nn::sl::GetDefaultWhiteListAccessor()`: an accessor object whose vtable holds a
/// destructor and `Get`, made on first use.
#[hle_export(lib = "nn_sl", name = "GetDefaultWhiteListAccessor__Q2_2nn2slFv")]
fn sl_get_default_white_list_accessor(ctx: &mut HleContext<'_>) -> Result<u32, HleError> {
    if let Some(accessor) = ctx.os.sl_accessor {
        return Ok(accessor);
    }
    // The object (a vtable pointer), then the vtable: rtti, dtor, Get, 8 bytes each.
    let accessor = ctx.os.registry.allocate_data(4 + 3 * 8, 8);
    let vtable = accessor + 4;
    let dtor = ctx.os.registry.function_stub(INTERNAL_LIBRARY, SL_WHITE_LIST_DTOR.name);
    let get = ctx.os.registry.function_stub(INTERNAL_LIBRARY, SL_WHITE_LIST_GET.name);
    ctx.os.registry.commit(ctx.memory)?;
    ctx.memory.write_u32(accessor, vtable)?;
    ctx.memory.write_u32(vtable + 8 + 4, dtor)?;
    ctx.memory.write_u32(vtable + 16 + 4, get)?;
    ctx.os.sl_accessor = Some(accessor);
    Ok(accessor)
}

/// The accessor's destructor: the default accessor is never freed.
#[hle_export(lib = "shocora", name = "__shocora_nn_sl_WhiteListAccessor_dtor")]
fn sl_white_list_dtor(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

/// `WhiteListAccessor::Get(this, whiteList)`: an empty list.
#[hle_export(lib = "shocora", name = "__shocora_nn_sl_WhiteListAccessor_Get")]
fn sl_white_list_get(ctx: &mut HleContext<'_>, _this: u32, list: u32) -> Result<u32, HleError> {
    ctx.memory.write_bytes(list, &[0; WHITE_LIST_SIZE])?;
    Ok(0)
}

// nn_ndm: the network daemons, running until a title suspends them.

/// `BUILD_NN_RESULT(level, module, 0)`.
const fn nn_result(level: u32, module: u32) -> u32 {
    ((level & 7) << 29) | (module << 20)
}
const NN_LEVEL_SUCCESS: u32 = 0;
const NN_LEVEL_STATUS: u32 = 5;
const NN_MODULE_NDM: u32 = 11;
const NDM_DAEMONS: usize = 3;
const DAEMON_RUNNING: u32 = 1;
const DAEMON_SUSPENDED: u32 = 3;

/// What `nn_ndm` keeps: how often it was initialized and each daemon's status.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Default)]
pub struct NdmState {
    initialized: u32,
    /// `None` until a title changes one: all running.
    status: Option<[u32; NDM_DAEMONS]>,
}

impl NdmState {
    fn status(&mut self) -> &mut [u32; NDM_DAEMONS] {
        self.status.get_or_insert([DAEMON_RUNNING; NDM_DAEMONS])
    }
}

#[hle_export(lib = "nn_ndm", name = "Initialize__Q2_2nn3ndmFv")]
fn ndm_initialize(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.ndm.initialized += 1;
    nn_result(NN_LEVEL_SUCCESS, NN_MODULE_NDM)
}

#[hle_export(lib = "nn_ndm", name = "IsInitialized__Q2_2nn3ndmFv")]
fn ndm_is_initialized(ctx: &mut HleContext<'_>) -> u32 {
    u32::from(ctx.os.ndm.initialized != 0)
}

#[hle_export(lib = "nn_ndm", name = "Finalize__Q2_2nn3ndmFv")]
fn ndm_finalize(ctx: &mut HleContext<'_>) -> u32 {
    if ctx.os.ndm.initialized == 0 {
        return nn_result(NN_LEVEL_STATUS, NN_MODULE_NDM);
    }
    ctx.os.ndm.initialized -= 1;
    nn_result(NN_LEVEL_SUCCESS, NN_MODULE_NDM)
}

#[hle_export(
    lib = "nn_ndm",
    name = "GetDaemonStatus__Q2_2nn3ndmFPQ4_2nn3ndm7IDaemon6StatusQ4_2nn3ndm4Cafe10DaemonName"
)]
fn ndm_get_daemon_status(
    ctx: &mut HleContext<'_>,
    status_out: u32,
    daemon: u32,
) -> Result<u32, HleError> {
    let Some(&status) = ctx.os.ndm.status().get(daemon as usize) else {
        return Ok(nn_result(NN_LEVEL_STATUS, NN_MODULE_NDM));
    };
    ctx.memory.write_u32(status_out, status)?;
    Ok(nn_result(NN_LEVEL_SUCCESS, NN_MODULE_NDM))
}

fn set_daemons(ctx: &mut HleContext<'_>, mask: u32, status: u32) -> u32 {
    for (index, slot) in ctx.os.ndm.status().iter_mut().enumerate() {
        if mask & (1 << index) != 0 {
            *slot = status;
        }
    }
    nn_result(NN_LEVEL_SUCCESS, NN_MODULE_NDM)
}

#[hle_export(lib = "nn_ndm", name = "SuspendDaemons__Q2_2nn3ndmFUi")]
fn ndm_suspend_daemons(ctx: &mut HleContext<'_>, mask: u32) -> u32 {
    set_daemons(ctx, mask, DAEMON_SUSPENDED)
}

#[hle_export(lib = "nn_ndm", name = "ResumeDaemons__Q2_2nn3ndmFUi")]
fn ndm_resume_daemons(ctx: &mut HleContext<'_>, mask: u32) -> u32 {
    set_daemons(ctx, mask, DAEMON_RUNNING)
}

// nn_spm: storage. No USB storage, as in Cemu.

#[hle_export(lib = "nn_spm", name = "GetDefaultExtendedStorageVolumeId__Q2_2nn3spmFv")]
fn spm_get_default_extended_storage_volume_id(
    ctx: &mut HleContext<'_>,
    index: u32,
) -> Result<i32, HleError> {
    ctx.memory.write_bytes(index, &[0; 8])?;
    Ok(0)
}

#[hle_export(
    lib = "nn_spm",
    name = "GetExtendedStorageIndex__Q2_2nn3spmFPQ3_2nn3spm12StorageIndex"
)]
fn spm_get_extended_storage_index(ctx: &mut HleContext<'_>, index: u32) -> Result<i32, HleError> {
    ctx.memory.write_bytes(index, &[0; 8])?;
    Ok(-1)
}

/// One entry, left as the title gave it, like Cemu.
#[hle_export(lib = "nn_spm", name = "GetStorageList__Q2_2nn3spmFPQ3_2nn3spm15StorageListItemUi")]
fn spm_get_storage_list(_ctx: &mut HleContext<'_>) -> u32 {
    1
}

#[hle_export(
    lib = "nn_spm",
    name = "GetStorageInfo__Q2_2nn3spmFPQ3_2nn3spm11StorageInfoQ3_2nn3spm12StorageIndex"
)]
fn spm_get_storage_info(_ctx: &mut HleContext<'_>) -> i32 {
    0
}

/// `VolumeId::Compare(other)`: `strncmp` of the 16-character ids.
#[hle_export(lib = "nn_spm", name = "Compare__Q3_2nn3spm8VolumeIdCFRCQ3_2nn3spm8VolumeId")]
fn spm_volume_id_compare(ctx: &mut HleContext<'_>, this: u32, other: u32) -> Result<i32, HleError> {
    let a = ctx.memory.slice(this, 16)?.to_vec();
    let b = ctx.memory.slice(other, 16)?;
    for (x, y) in a.iter().zip(b) {
        if x != y || *x == 0 {
            return Ok(i32::from(*x) - i32::from(*y));
        }
    }
    Ok(0)
}

#[hle_export(lib = "nn_spm", name = "WaitStateUpdated__Q2_2nn3spmFPUL")]
fn spm_wait_state_updated(ctx: &mut HleContext<'_>, state: u32) -> Result<i32, HleError> {
    ctx.memory.write_bytes(state, &1_u64.to_be_bytes())?;
    Ok(0)
}

// nsyshid: USB HID devices. shocora attaches none, so a client is never called back and
// every device call finds no device (-1), as Cemu answers for an unknown handle.

#[hle_export(lib = "nsyshid", name = "HIDAddClient")]
fn hid_add_client(_ctx: &mut HleContext<'_>) -> i32 {
    0
}

#[hle_export(lib = "nsyshid", name = "HIDDelClient")]
fn hid_del_client(_ctx: &mut HleContext<'_>) -> i32 {
    0
}

#[hle_export(lib = "nsyshid", name = "HIDGetDescriptor")]
fn hid_get_descriptor(_ctx: &mut HleContext<'_>) -> i32 {
    -1
}

#[hle_export(lib = "nsyshid", name = "HIDSetIdle")]
fn hid_set_idle(_ctx: &mut HleContext<'_>) -> i32 {
    -1
}

#[hle_export(lib = "nsyshid", name = "HIDSetProtocol")]
fn hid_set_protocol(_ctx: &mut HleContext<'_>) -> i32 {
    -1
}

#[hle_export(lib = "nsyshid", name = "HIDSetReport")]
fn hid_set_report(_ctx: &mut HleContext<'_>) -> i32 {
    -1
}

#[hle_export(lib = "nsyshid", name = "HIDRead")]
fn hid_read(_ctx: &mut HleContext<'_>) -> i32 {
    -1
}

#[hle_export(lib = "nsyshid", name = "HIDWrite")]
fn hid_write(_ctx: &mut HleContext<'_>) -> i32 {
    -1
}

/// `HIDDecodeError(error, a, b)`: Cemu's placeholder answer.
#[hle_export(lib = "nsyshid", name = "HIDDecodeError")]
fn hid_decode_error(
    ctx: &mut HleContext<'_>,
    _error: u32,
    first: u32,
    second: u32,
) -> Result<i32, HleError> {
    ctx.memory.write_u32(first, 0x3FF)?;
    ctx.memory.write_u32(second, (-0x7FFF_i32).cast_unsigned())?;
    Ok(0)
}

// nlibnss

/// `NSSExportDeviceCertChain`: no certificate, lengths of 0x100, failed (0).
#[hle_export(lib = "nlibnss", name = "NSSExportDeviceCertChain")]
fn nss_export_device_cert_chain(
    ctx: &mut HleContext<'_>,
    _cert: u32,
    cert_length: u32,
    _cert2: u32,
    cert2_length: u32,
) -> Result<i32, HleError> {
    ctx.memory.write_u32(cert_length, 0x100)?;
    ctx.memory.write_u32(cert2_length, 0x100)?;
    Ok(0)
}

#[hle_export(lib = "nlibnss", name = "NSSSignatureGetSignatureLength")]
fn nss_signature_get_signature_length(_ctx: &mut HleContext<'_>) -> i32 {
    0x1C
}

pub const EXPORTS: &[HleExport] = &[
    DRMAPP_NUP_CHK_IS_FINISHED,
    DRMAPP_PATCH_CHK_IS_FINISHED,
    DRMAPP_AOC_CHK_IS_FINISHED,
    DRMAPP_TICKET_CHK_IS_FINISHED,
    CCR_SYS_CAFFEINE_BOOT_CHECK,
    TEMP_CREATE_AND_INIT_TEMP_DIR,
    EC_MONEY_CTOR,
    UDS_API_STATIC_INIT,
    CMPT_ACCT_GET_PC_CONF,
    CMPT_GET_DATA_SIZE,
    PDM_GET_PLAY_DIARY_MAX_LENGTH,
    PDM_GET_PLAY_STATS_MAX_LENGTH,
    PDM_GET_PLAY_DIARY,
    KBD_GET_CHANNEL_STATUS,
    KBD_GET_KEY,
    NDM_INITIALIZE,
    NDM_IS_INITIALIZED,
    NDM_FINALIZE,
    NDM_GET_DAEMON_STATUS,
    NDM_SUSPEND_DAEMONS,
    NDM_RESUME_DAEMONS,
    SPM_GET_DEFAULT_EXTENDED_STORAGE_VOLUME_ID,
    SPM_GET_EXTENDED_STORAGE_INDEX,
    SPM_GET_STORAGE_LIST,
    SPM_GET_STORAGE_INFO,
    SPM_VOLUME_ID_COMPARE,
    SPM_WAIT_STATE_UPDATED,
    SL_GET_DEFAULT_WHITE_LIST_ACCESSOR,
    SL_WHITE_LIST_DTOR,
    SL_WHITE_LIST_GET,
    IDBE_DOWNLOAD_ICON_FILE,
    IDBE_DECRYPT_ICON_FILE,
    HID_ADD_CLIENT,
    HID_DEL_CLIENT,
    HID_GET_DESCRIPTOR,
    HID_SET_IDLE,
    HID_SET_PROTOCOL,
    HID_SET_REPORT,
    HID_READ,
    HID_WRITE,
    HID_DECODE_ERROR,
    NSS_EXPORT_DEVICE_CERT_CHAIN,
    NSS_SIGNATURE_GET_SIGNATURE_LENGTH,
];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    /// Intent: the small libraries answer as Cemu's do.
    /// Pass: rights checks are finished, the keyboard is disconnected, temporary directory
    /// ids differ, the uds workspace is allocated once, and the play diary is empty.
    #[test]
    fn small_libraries_answer_like_cemu() {
        let mut env = TestEnv::new();
        assert_eq!(env.call("drmapp", "AocChkIsFinished__3RplFv", &[]), 1);
        assert_eq!(env.call("nsyskbd", "KBDGetChannelStatus", &[0, SCRATCH]), 0);
        assert_eq!(env.memory.read_u32(SCRATCH).unwrap(), 1);

        env.call("nn_temp", "TEMPCreateAndInitTempDir", &[0, 0, SCRATCH]);
        let first = env.memory.read_u32(SCRATCH).unwrap();
        env.call("nn_temp", "TEMPCreateAndInitTempDir", &[0, 0, SCRATCH]);
        assert_ne!(env.memory.read_u32(SCRATCH).unwrap(), first);

        let workspace = env.call("nn_uds", "__sti___11_uds_Api_cpp_f5d9abb2", &[]);
        assert_ne!(workspace, 0);
        assert_eq!(env.call("nn_uds", "__sti___11_uds_Api_cpp_f5d9abb2", &[]), workspace);

        env.memory.write_u32(SCRATCH + 8, 7).unwrap();
        env.call("nn_pdm", "GetPlayDiary__Q2_2nn3pdmFPiPQ3_2nn3pdm9PlayDiaryiT3", &[SCRATCH + 8]);
        assert_eq!(env.memory.read_u32(SCRATCH + 8).unwrap(), 0);
    }
}
