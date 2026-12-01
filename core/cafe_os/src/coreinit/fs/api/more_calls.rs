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
//! │ FS* calls          │   │ coreinit/fs/api/more_cal │   │ file handles,      │
//! │                    │──►│ ls.rs                    │──►│ positions, the     │
//! │                    │   │ ──────────────────────── │   │ working directory  │
//! │                    │   │ the rarer FS calls       │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The FS calls Cemu has that the rest of `api` did not: the async forms of the working
//! directory and file position calls, `FSOpenFileEx`, `FSAppendFile` and the command block's
//! user data. Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.

use super::*;

/// Offset of the user data in a command block's body (Cemu's `FSCmdBlockBody::userData`).
const CMD_BLOCK_USER_DATA: u32 = 0x994;

/// The body of a command block: the block, aligned up to 64 bytes (Cemu's
/// `__FSGetCmdBlockBody`).
const fn cmd_block_body(block: u32) -> u32 {
    (block + 0x3F) & !0x3F
}

/// `FSOpenFile` with a create mode, flags and preallocation, which files here do not need.
#[hle_export(lib = "coreinit", name = "FSOpenFileEx")]
pub(super) fn fs_open_file_ex(
    ctx: &mut HleContext<'_>,
    client: u32,
    block: GuestPtr<u8>,
    raw_path: GuestPtr<u8>,
    mode: GuestPtr<u8>,
    _create_mode: u32,
    _open_flag: u32,
    _prealloc_size: u32,
    handle_out: GuestPtr<u32>,
    error_mask: u32,
) -> Result<i32, HleError> {
    fs_open_file(ctx, client, block, raw_path, mode, handle_out, error_mask)
}

#[hle_export(lib = "coreinit", name = "FSOpenFileExAsync")]
pub(super) fn fs_open_file_ex_async(
    ctx: &mut HleContext<'_>,
    client: u32,
    block: GuestPtr<u8>,
    raw_path: GuestPtr<u8>,
    mode: GuestPtr<u8>,
    _create_mode: u32,
    _open_flag: u32,
    _prealloc_size: u32,
    handle_out: GuestPtr<u32>,
    error_mask: u32,
    params: u32,
) -> Result<i32, HleError> {
    let status = fs_open_file(ctx, client, block, raw_path, mode, handle_out, error_mask)?;
    complete_async(ctx, client, block, params, status)
}

/// Cemu's IOSU answers with `count` and changes nothing; so does this.
fn append(ctx: &HleContext<'_>, handle: u32, count: u32) -> i32 {
    finish(ctx.iosu.fsa.file_info(handle).map(|_| count.cast_signed()), "FSAppendFile", "")
}

#[hle_export(lib = "coreinit", name = "FSAppendFile")]
pub(super) fn fs_append_file(
    ctx: &mut HleContext<'_>,
    _client: u32,
    _block: GuestPtr<u8>,
    _size: u32,
    count: u32,
    handle: u32,
    _error_mask: u32,
) -> i32 {
    append(ctx, handle, count)
}

#[hle_export(lib = "coreinit", name = "FSAppendFileAsync")]
pub(super) fn fs_append_file_async(
    ctx: &mut HleContext<'_>,
    client: u32,
    block: GuestPtr<u8>,
    _size: u32,
    count: u32,
    handle: u32,
    _error_mask: u32,
    params: u32,
) -> Result<i32, HleError> {
    let status = append(ctx, handle, count);
    complete_async(ctx, client, block, params, status)
}

#[hle_export(lib = "coreinit", name = "FSChangeDirAsync")]
pub(super) fn fs_change_dir_async(
    ctx: &mut HleContext<'_>,
    client: u32,
    block: GuestPtr<u8>,
    raw_path: GuestPtr<u8>,
    error_mask: u32,
    params: u32,
) -> Result<i32, HleError> {
    let status = fs_change_dir(ctx, client, block, raw_path, error_mask)?;
    complete_async(ctx, client, block, params, status)
}

#[hle_export(lib = "coreinit", name = "FSGetCwdAsync")]
pub(super) fn fs_get_cwd_async(
    ctx: &mut HleContext<'_>,
    client: u32,
    block: GuestPtr<u8>,
    buffer: GuestPtr<u8>,
    size: u32,
    error_mask: u32,
    params: u32,
) -> Result<i32, HleError> {
    let status = fs_get_cwd(ctx, client, block, buffer, size, error_mask)?;
    complete_async(ctx, client, block, params, status)
}

#[hle_export(lib = "coreinit", name = "FSGetPosFileAsync")]
pub(super) fn fs_get_pos_file_async(
    ctx: &mut HleContext<'_>,
    client: u32,
    block: GuestPtr<u8>,
    handle: u32,
    position_out: GuestPtr<u32>,
    error_mask: u32,
    params: u32,
) -> Result<i32, HleError> {
    let status = fs_get_pos_file(ctx, client, block, handle, position_out, error_mask)?;
    complete_async(ctx, client, block, params, status)
}

#[hle_export(lib = "coreinit", name = "FSIsEofAsync")]
pub(super) fn fs_is_eof_async(
    ctx: &mut HleContext<'_>,
    client: u32,
    block: GuestPtr<u8>,
    handle: u32,
    error_mask: u32,
    params: u32,
) -> Result<i32, HleError> {
    let status = fs_is_eof(ctx, client, block, handle, error_mask);
    complete_async(ctx, client, block, params, status)
}

#[hle_export(lib = "coreinit", name = "FSSetUserData")]
pub(super) fn fs_set_user_data(
    ctx: &mut HleContext<'_>,
    block: u32,
    data: u32,
) -> Result<(), HleError> {
    if block != 0 {
        ctx.memory.write_u32(cmd_block_body(block) + CMD_BLOCK_USER_DATA, data)?;
    }
    Ok(())
}

#[hle_export(lib = "coreinit", name = "FSGetUserData")]
pub(super) fn fs_get_user_data(ctx: &mut HleContext<'_>, block: u32) -> Result<u32, HleError> {
    if block == 0 {
        return Ok(0);
    }
    Ok(ctx.memory.read_u32(cmd_block_body(block) + CMD_BLOCK_USER_DATA)?)
}

/// The command the client is running: commands finish within their call here, so none is.
#[hle_export(lib = "coreinit", name = "FSGetCurrentCmdBlock")]
pub(super) fn fs_get_current_cmd_block(_ctx: &mut HleContext<'_>, _client: u32) -> u32 {
    0
}
