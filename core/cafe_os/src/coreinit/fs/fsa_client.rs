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
//! │ "FSAOpenFileEx     │   │ coreinit/fs/             │   │ a file handle, or  │
//! │ /vol/content/a"    │──►│ fsa_client.rs            │──►│ an FSA_STATUS_*    │
//! │                    │   │ the FSA client calls     │   │ error              │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The `FSA*` calls, as Cemu's `coreinit_FS.cpp`: the lower-level, synchronous file API that
//! talks to `/dev/fsa` by its IOS handle instead of through an `FSClient` and command block.
//! A client is an open `/dev/fsa` handle; its working directory is kept by handle, apart from
//! the `FSClient`s. Failures are `FSA_RESULT` codes (`-0x30000 - n`), not `FSStatus`.
//! Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;
use wiiu_iosu::{DeviceHandle, DeviceKind, FsaError};
use wiiu_memory::GuestPtr;

use super::{Client, DIR_ENTRY_NAME, DIR_ENTRY_NAME_SIZE, mutate::FREE_SPACE, write_stat};
use crate::hle::{HleContext, HleError, HleExport};

/// `FSA_RESULT`.
mod result {
    pub const OK: i32 = 0;
    pub const NOT_INIT: i32 = -0x3_0001;
    pub const END_OF_DIRECTORY: i32 = -0x3_0004;
    pub const END_OF_FILE: i32 = -0x3_0005;
    pub const MAX_CLIENTS: i32 = -0x3_0012;
    pub const MAX_FILES: i32 = -0x3_0013;
    pub const MAX_DIRS: i32 = -0x3_0014;
    pub const ALREADY_EXISTS: i32 = -0x3_0016;
    pub const NOT_FOUND: i32 = -0x3_0017;
    pub const PERMISSION_ERROR: i32 = -0x3_001A;
    pub const INVALID_PARAM: i32 = -0x3_0021;
    pub const INVALID_PATH: i32 = -0x3_0022;
    pub const INVALID_BUFFER: i32 = -0x3_0023;
    pub const INVALID_ALIGNMENT: i32 = -0x3_0024;
    pub const INVALID_CLIENT_HANDLE: i32 = -0x3_0025;
    pub const INVALID_FILE_HANDLE: i32 = -0x3_0026;
    pub const INVALID_DIR_HANDLE: i32 = -0x3_0027;
    pub const NOT_FILE: i32 = -0x3_0028;
    pub const NOT_DIR: i32 = -0x3_0029;
    pub const OUT_OF_RESOURCES: i32 = -0x3_002C;
    pub const FATAL_ERROR: i32 = -0x3_0400;
}

/// `FSAGetStatusStr` texts, by code; anything else is `FSA_STATUS_???`.
const STATUS_TEXT: &[(i32, &str)] = &[
    (result::OK, "FSA_STATUS_OK"),
    (result::NOT_INIT, "FSA_STATUS_NOT_INIT"),
    (result::END_OF_DIRECTORY, "FSA_STATUS_END_OF_DIRECTORY"),
    (result::END_OF_FILE, "FSA_STATUS_END_OF_FILE"),
    (result::MAX_CLIENTS, "FSA_STATUS_MAX_CLIENTS"),
    (result::MAX_FILES, "FSA_STATUS_MAX_FILES"),
    (result::MAX_DIRS, "FSA_STATUS_MAX_DIRS"),
    (result::ALREADY_EXISTS, "FSA_STATUS_ALREADY_EXISTS"),
    (result::NOT_FOUND, "FSA_STATUS_NOT_FOUND"),
    (result::PERMISSION_ERROR, "FSA_STATUS_PERMISSION_ERROR"),
    (result::INVALID_PARAM, "FSA_STATUS_INVALID_PARAM"),
    (result::INVALID_PATH, "FSA_STATUS_INVALID_PATH"),
    (result::INVALID_BUFFER, "FSA_STATUS_INVALID_BUFFER"),
    (result::INVALID_ALIGNMENT, "FSA_STATUS_INVALID_ALIGNMENT"),
    (result::INVALID_CLIENT_HANDLE, "FSA_STATUS_INVALID_CLIENT_HANDLE"),
    (result::INVALID_FILE_HANDLE, "FSA_STATUS_INVALID_FILE_HANDLE"),
    (result::INVALID_DIR_HANDLE, "FSA_STATUS_INVALID_DIR_HANDLE"),
    (result::NOT_FILE, "FSA_STATUS_NOT_FILE"),
    (result::NOT_DIR, "FSA_STATUS_NOT_DIR"),
    (result::OUT_OF_RESOURCES, "FSA_STATUS_OUT_OF_RESOURCES"),
    (i32::MIN, "FSA_STATUS_???"),
];
/// Room per `STATUS_TEXT` entry in guest memory.
const STATUS_TEXT_SLOT: u32 = 0x24;
/// `FSADeviceInfo_t`: 32 GiB of 512-byte sectors, as Cemu.
const DEVICE_INFO_SIZE: u32 = 0x28;
const SECTOR_SIZE: u32 = 512;
const DEVICE_SIZE: u64 = 32 << 30;

const fn fsa_result(error: FsaError) -> i32 {
    match error {
        FsaError::NotFound => result::NOT_FOUND,
        FsaError::PermissionDenied => result::PERMISSION_ERROR,
        FsaError::InvalidHandle => result::INVALID_FILE_HANDLE,
        FsaError::EndOfDirectory => result::END_OF_DIRECTORY,
        FsaError::IsDirectory => result::NOT_FILE,
        FsaError::MediaError => result::FATAL_ERROR,
    }
}

fn status(outcome: Result<(), FsaError>) -> i32 {
    outcome.map_or_else(fsa_result, |()| result::OK)
}

fn is_client(ctx: &HleContext<'_>, client: u32) -> bool {
    ctx.iosu.device(DeviceHandle(client)) == Some(DeviceKind::Fsa)
}

/// `path` made absolute against the client's working directory.
fn path(ctx: &HleContext<'_>, client: u32, raw: u32) -> Result<String, HleError> {
    let text = ctx.memory.read_c_string(raw, 640)?;
    Ok(ctx.os.coreinit.fs.resolve_fsa(client, &text))
}

/// Returns early with `INVALID_CLIENT_HANDLE` unless `client` is an open `/dev/fsa` handle.
macro_rules! check_client {
    ($ctx:expr, $client:expr) => {
        if !is_client($ctx, $client) {
            return Ok(result::INVALID_CLIENT_HANDLE);
        }
    };
}

#[hle_export(lib = "coreinit", name = "FSAInit")]
fn fsa_init(_ctx: &mut HleContext<'_>) {}

#[hle_export(lib = "coreinit", name = "FSAShutdown")]
fn fsa_shutdown(_ctx: &mut HleContext<'_>) {}

#[hle_export(lib = "coreinit", name = "FSAAddClient")]
fn fsa_add_client(ctx: &mut HleContext<'_>, _attach: u32) -> i32 {
    match ctx.iosu.open("/dev/fsa") {
        Ok(handle) => {
            ctx.os.coreinit.fs.fsa_clients.insert(handle.0, Client::default());
            handle.0.cast_signed()
        }
        Err(_) => result::PERMISSION_ERROR,
    }
}

#[hle_export(lib = "coreinit", name = "FSAAddClientEx")]
fn fsa_add_client_ex(ctx: &mut HleContext<'_>, attach: u32) -> i32 {
    fsa_add_client(ctx, attach)
}

#[hle_export(lib = "coreinit", name = "FSADelClient")]
fn fsa_del_client(ctx: &mut HleContext<'_>, client: u32) -> i32 {
    if client == 0 {
        return result::INVALID_CLIENT_HANDLE;
    }
    if is_client(ctx, client) {
        let _ = ctx.iosu.close(DeviceHandle(client));
        ctx.os.coreinit.fs.fsa_clients.remove(&client);
    }
    result::OK
}

#[hle_export(lib = "coreinit", name = "FSAOpenFileEx")]
#[allow(clippy::too_many_arguments, reason = "the guest call's parameters")]
fn fsa_open_file_ex(
    ctx: &mut HleContext<'_>,
    client: u32,
    raw: u32,
    mode: u32,
    _create_mode: u32,
    _open_flag: u32,
    _prealloc: u32,
    handle_out: GuestPtr<u32>,
) -> Result<i32, HleError> {
    check_client!(ctx, client);
    let file = path(ctx, client, raw)?;
    let mode = ctx.memory.read_c_string(mode, 16)?;
    match ctx.iosu.fsa.open_file(&file, &mode) {
        Ok(handle) => {
            handle_out.write(ctx.memory, handle)?;
            Ok(result::OK)
        }
        Err(error) => Ok(fsa_result(error)),
    }
}

#[hle_export(lib = "coreinit", name = "FSACloseFile")]
fn fsa_close_file(ctx: &mut HleContext<'_>, client: u32, handle: u32) -> Result<i32, HleError> {
    check_client!(ctx, client);
    Ok(status(ctx.iosu.fsa.close_file(handle)))
}

#[hle_export(lib = "coreinit", name = "FSAFlushFile")]
fn fsa_flush_file(ctx: &mut HleContext<'_>, client: u32, handle: u32) -> Result<i32, HleError> {
    check_client!(ctx, client);
    Ok(status(ctx.iosu.fsa.file_info(handle).map(|_| ())))
}

/// Elements read, or an `FSA_RESULT`.
#[hle_export(lib = "coreinit", name = "FSAReadFile")]
fn fsa_read_file(
    ctx: &mut HleContext<'_>,
    client: u32,
    buffer: u32,
    size: u32,
    count: u32,
    handle: u32,
    _flags: u32,
) -> Result<i32, HleError> {
    check_client!(ctx, client);
    if buffer == 0 {
        return Ok(result::INVALID_BUFFER);
    }
    let len = size.saturating_mul(count);
    if let Ok(buf) = ctx.memory.slice_mut(buffer, len) {
        return Ok(match ctx.iosu.fsa.read_file_into(handle, buf) {
            Ok(read) => {
                ctx.gpu.note_cpu_write(buffer, read as u32);
                (read as u32).checked_div(size).unwrap_or(0).cast_signed()
            }
            Err(error) => fsa_result(error),
        });
    }
    match ctx.iosu.fsa.read_file(handle, len as usize) {
        Ok(bytes) => {
            ctx.memory.write_bytes(buffer, &bytes)?;
            ctx.gpu.note_cpu_write(buffer, bytes.len() as u32);
            Ok((bytes.len() as u32).checked_div(size).unwrap_or(0).cast_signed())
        }
        Err(error) => Ok(fsa_result(error)),
    }
}

/// Elements written, or an `FSA_RESULT`.
#[hle_export(lib = "coreinit", name = "FSAWriteFile")]
fn fsa_write_file(
    ctx: &mut HleContext<'_>,
    client: u32,
    buffer: u32,
    size: u32,
    count: u32,
    handle: u32,
    _flags: u32,
) -> Result<i32, HleError> {
    check_client!(ctx, client);
    if buffer == 0 {
        return Ok(result::INVALID_BUFFER);
    }
    let mut bytes = vec![0; size.saturating_mul(count) as usize];
    ctx.memory.read_bytes(buffer, &mut bytes)?;
    Ok(ctx.iosu.fsa.write_file(handle, &bytes).map_or_else(fsa_result, |written| {
        (written as u32).checked_div(size).unwrap_or(0).cast_signed()
    }))
}

#[hle_export(lib = "coreinit", name = "FSASetPosFile")]
fn fsa_set_pos_file(
    ctx: &mut HleContext<'_>,
    client: u32,
    handle: u32,
    position: u32,
) -> Result<i32, HleError> {
    check_client!(ctx, client);
    Ok(status(ctx.iosu.fsa.set_position(handle, u64::from(position))))
}

#[hle_export(lib = "coreinit", name = "FSATruncateFile")]
fn fsa_truncate_file(ctx: &mut HleContext<'_>, client: u32, handle: u32) -> Result<i32, HleError> {
    check_client!(ctx, client);
    Ok(status(ctx.iosu.fsa.truncate(handle)))
}

#[hle_export(lib = "coreinit", name = "FSAGetStatFile")]
fn fsa_get_stat_file(
    ctx: &mut HleContext<'_>,
    client: u32,
    handle: u32,
    out: u32,
) -> Result<i32, HleError> {
    check_client!(ctx, client);
    match ctx.iosu.fsa.file_info(handle) {
        Ok((_, size)) => {
            write_stat(ctx.memory, out, wiiu_iosu::FsaStat { is_directory: false, size })?;
            Ok(result::OK)
        }
        Err(error) => Ok(fsa_result(error)),
    }
}

#[hle_export(lib = "coreinit", name = "FSAGetStat")]
fn fsa_get_stat(
    ctx: &mut HleContext<'_>,
    client: u32,
    raw: u32,
    out: u32,
) -> Result<i32, HleError> {
    check_client!(ctx, client);
    if out == 0 {
        return Ok(result::INVALID_BUFFER);
    }
    let file = path(ctx, client, raw)?;
    match ctx.iosu.fsa.stat(&file) {
        Ok(stat) => {
            write_stat(ctx.memory, out, stat)?;
            Ok(result::OK)
        }
        Err(error) => Ok(fsa_result(error)),
    }
}

#[hle_export(lib = "coreinit", name = "FSAGetFreeSpaceSize")]
fn fsa_get_free_space_size(
    ctx: &mut HleContext<'_>,
    client: u32,
    _path: u32,
    out: u32,
) -> Result<i32, HleError> {
    check_client!(ctx, client);
    if out == 0 {
        return Ok(result::INVALID_BUFFER);
    }
    ctx.memory.write_u64(out, FREE_SPACE)?;
    Ok(result::OK)
}

#[hle_export(lib = "coreinit", name = "FSAGetDeviceInfo")]
fn fsa_get_device_info(
    ctx: &mut HleContext<'_>,
    client: u32,
    _path: u32,
    out: u32,
) -> Result<i32, HleError> {
    check_client!(ctx, client);
    if out == 0 {
        return Ok(result::INVALID_BUFFER);
    }
    ctx.memory.fill(out, DEVICE_INFO_SIZE, 0)?;
    ctx.memory.write_u64(out + 0x08, DEVICE_SIZE / u64::from(SECTOR_SIZE))?;
    ctx.memory.write_u32(out + 0x10, SECTOR_SIZE)?;
    Ok(result::OK)
}

#[hle_export(lib = "coreinit", name = "FSAMakeDir")]
fn fsa_make_dir(
    ctx: &mut HleContext<'_>,
    client: u32,
    raw: u32,
    _mode: u32,
) -> Result<i32, HleError> {
    check_client!(ctx, client);
    let dir = path(ctx, client, raw)?;
    if ctx.iosu.fsa.stat(&dir).is_ok() {
        return Ok(result::ALREADY_EXISTS);
    }
    Ok(status(ctx.iosu.fsa.make_dir(&dir)))
}

#[hle_export(lib = "coreinit", name = "FSARemove")]
fn fsa_remove(ctx: &mut HleContext<'_>, client: u32, raw: u32) -> Result<i32, HleError> {
    check_client!(ctx, client);
    let file = path(ctx, client, raw)?;
    Ok(status(ctx.iosu.fsa.remove(&file)))
}

#[hle_export(lib = "coreinit", name = "FSARename")]
fn fsa_rename(ctx: &mut HleContext<'_>, client: u32, from: u32, to: u32) -> Result<i32, HleError> {
    check_client!(ctx, client);
    let (from, to) = (path(ctx, client, from)?, path(ctx, client, to)?);
    Ok(status(ctx.iosu.fsa.rename(&from, &to)))
}

#[hle_export(lib = "coreinit", name = "FSAChangeDir")]
fn fsa_change_dir(ctx: &mut HleContext<'_>, client: u32, raw: u32) -> Result<i32, HleError> {
    check_client!(ctx, client);
    let dir = path(ctx, client, raw)?;
    ctx.os.coreinit.fs.fsa_clients.entry(client).or_default().cwd = dir;
    Ok(result::OK)
}

#[hle_export(lib = "coreinit", name = "FSAChangeMode")]
fn fsa_change_mode(
    ctx: &mut HleContext<'_>,
    client: u32,
    _path: u32,
    _mode: u32,
) -> Result<i32, HleError> {
    check_client!(ctx, client);
    Ok(result::OK)
}

#[hle_export(lib = "coreinit", name = "FSAOpenDir")]
fn fsa_open_dir(
    ctx: &mut HleContext<'_>,
    client: u32,
    raw: u32,
    handle_out: GuestPtr<u32>,
) -> Result<i32, HleError> {
    check_client!(ctx, client);
    let dir = path(ctx, client, raw)?;
    match ctx.iosu.fsa.open_dir(&dir) {
        Ok(handle) => {
            handle_out.write(ctx.memory, handle)?;
            Ok(result::OK)
        }
        Err(FsaError::IsDirectory) => Ok(result::NOT_DIR),
        Err(error) => Ok(fsa_result(error)),
    }
}

#[hle_export(lib = "coreinit", name = "FSAReadDir")]
fn fsa_read_dir(
    ctx: &mut HleContext<'_>,
    client: u32,
    handle: u32,
    entry: u32,
) -> Result<i32, HleError> {
    check_client!(ctx, client);
    match ctx.iosu.fsa.read_dir(handle) {
        Ok((name, stat)) => {
            write_stat(ctx.memory, entry, stat)?;
            let name: String = name.chars().take(DIR_ENTRY_NAME_SIZE - 1).collect();
            ctx.memory.write_c_string(entry + DIR_ENTRY_NAME, &name)?;
            Ok(result::OK)
        }
        Err(FsaError::InvalidHandle) => Ok(result::INVALID_DIR_HANDLE),
        Err(error) => Ok(fsa_result(error)),
    }
}

#[hle_export(lib = "coreinit", name = "FSARewindDir")]
fn fsa_rewind_dir(ctx: &mut HleContext<'_>, client: u32, handle: u32) -> Result<i32, HleError> {
    check_client!(ctx, client);
    Ok(status(ctx.iosu.fsa.rewind_dir(handle)))
}

#[hle_export(lib = "coreinit", name = "FSACloseDir")]
fn fsa_close_dir(ctx: &mut HleContext<'_>, client: u32, handle: u32) -> Result<i32, HleError> {
    check_client!(ctx, client);
    Ok(status(ctx.iosu.fsa.close_dir(handle)))
}

/// Volumes are mounted at boot; mounting the SD card again is accepted, as Cemu.
#[hle_export(lib = "coreinit", name = "FSAMount")]
fn fsa_mount(
    ctx: &mut HleContext<'_>,
    client: u32,
    _source: u32,
    _target: u32,
    _flags: u32,
    _args: u32,
    _length: u32,
) -> Result<i32, HleError> {
    check_client!(ctx, client);
    Ok(result::OK)
}

#[hle_export(lib = "coreinit", name = "FSAUnmount")]
fn fsa_unmount(_ctx: &mut HleContext<'_>, _client: u32, _target: u32, _flags: u32) -> i32 {
    result::OK
}

/// A pointer to the status's name, written to guest memory on first use.
#[hle_export(lib = "coreinit", name = "FSAGetStatusStr")]
fn fsa_get_status_str(ctx: &mut HleContext<'_>, code: i32) -> Result<u32, HleError> {
    if ctx.os.coreinit.fs.fsa_strings == 0 {
        let size = STATUS_TEXT_SLOT * STATUS_TEXT.len() as u32;
        let base = ctx.os.registry.allocate_data(size, 4);
        ctx.os.registry.commit(ctx.memory)?;
        for (i, (_, text)) in STATUS_TEXT.iter().enumerate() {
            ctx.memory.write_c_string(base + i as u32 * STATUS_TEXT_SLOT, text)?;
        }
        ctx.os.coreinit.fs.fsa_strings = base;
    }
    let index = STATUS_TEXT.iter().position(|(c, _)| *c == code).unwrap_or(STATUS_TEXT.len() - 1);
    Ok(ctx.os.coreinit.fs.fsa_strings + index as u32 * STATUS_TEXT_SLOT)
}

pub const FSA_EXPORTS: &[HleExport] = &[
    FSA_INIT,
    FSA_SHUTDOWN,
    FSA_ADD_CLIENT,
    FSA_ADD_CLIENT_EX,
    FSA_DEL_CLIENT,
    FSA_OPEN_FILE_EX,
    FSA_CLOSE_FILE,
    FSA_FLUSH_FILE,
    FSA_READ_FILE,
    FSA_WRITE_FILE,
    FSA_SET_POS_FILE,
    FSA_TRUNCATE_FILE,
    FSA_GET_STAT_FILE,
    FSA_GET_STAT,
    FSA_GET_FREE_SPACE_SIZE,
    FSA_GET_DEVICE_INFO,
    FSA_MAKE_DIR,
    FSA_REMOVE,
    FSA_RENAME,
    FSA_CHANGE_DIR,
    FSA_CHANGE_MODE,
    FSA_OPEN_DIR,
    FSA_READ_DIR,
    FSA_REWIND_DIR,
    FSA_CLOSE_DIR,
    FSA_MOUNT,
    FSA_UNMOUNT,
    FSA_GET_STATUS_STR,
];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    /// Intent: an FSA client opens, stats and reads a missing path the FSA way.
    /// Pass: FSAAddClient gives a positive handle; a missing file is FSA_STATUS_NOT_FOUND
    /// (-0x30017); a bogus client is INVALID_CLIENT_HANDLE; the status string names the code.
    #[test]
    fn client_reports_fsa_codes() {
        let mut env = TestEnv::new();
        let client = env.call("coreinit", "FSAAddClient", &[0]);
        assert!(client.cast_signed() > 0);
        let (path, mode, out) = (SCRATCH, SCRATCH + 0x100, SCRATCH + 0x200);
        env.memory.write_bytes(path, b"/vol/content/missing\0").unwrap();
        env.memory.write_bytes(mode, b"r\0").unwrap();
        let open = env.call("coreinit", "FSAOpenFileEx", &[client, path, mode, 0, 0, 0, out]);
        assert_eq!(open.cast_signed(), -0x3_0017);
        let bogus = env.call("coreinit", "FSAGetStat", &[0x7777, path, out]);
        assert_eq!(bogus.cast_signed(), -0x3_0025);
        let text = env.call("coreinit", "FSAGetStatusStr", &[open]);
        assert_eq!(env.memory.read_c_string(text, 64).unwrap(), "FSA_STATUS_NOT_FOUND");
        assert_eq!(env.call("coreinit", "FSADelClient", &[client]), 0);
    }
}
