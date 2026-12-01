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
//! │ FS* calls          │   │ coreinit/fs/mutate/more_ │   │ changed files,     │
//! │                    │──►│ async.rs                 │──►│ mounts             │
//! │                    │   │ ──────────────────────── │   │                    │
//! │                    │   │ the rarer changing calls │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Async forms of truncate and free space, quota flushes, bind mounts and the mount source
//! iteration, as Cemu has them. Terms such as HLE, JIT or shader are explained in
//! `docs/guide/wiiu_term.md`.

use super::*;

#[hle_export(lib = "coreinit", name = "FSTruncateFileAsync")]
pub(super) fn fs_truncate_file_async(
    ctx: &mut HleContext<'_>,
    client: u32,
    block: GuestPtr<u8>,
    handle: u32,
    mask: u32,
    params: u32,
) -> Result<i32, HleError> {
    let status = fs_truncate_file(ctx, client, block.address(), handle, mask);
    complete_async(ctx, client, block, params, status)
}

#[hle_export(lib = "coreinit", name = "FSGetFreeSpaceSizeAsync")]
pub(super) fn fs_get_free_space_size_async(
    ctx: &mut HleContext<'_>,
    client: u32,
    block: GuestPtr<u8>,
    path: u32,
    out: u32,
    mask: u32,
    params: u32,
) -> Result<i32, HleError> {
    let status = fs_get_free_space_size(ctx, client, block.address(), path, out, mask)?;
    complete_async(ctx, client, block, params, status)
}

/// Saves are written through at once: there is no quota to flush.
#[hle_export(lib = "coreinit", name = "FSFlushQuota")]
pub(super) fn fs_flush_quota(
    _ctx: &mut HleContext<'_>,
    _client: u32,
    _block: u32,
    _path: u32,
    _mask: u32,
) -> i32 {
    status::OK
}

#[hle_export(lib = "coreinit", name = "FSFlushQuotaAsync")]
pub(super) fn fs_flush_quota_async(
    ctx: &mut HleContext<'_>,
    client: u32,
    block: GuestPtr<u8>,
    _path: u32,
    _mask: u32,
    params: u32,
) -> Result<i32, HleError> {
    complete_async(ctx, client, block, params, status::OK)
}

/// Mounts a device at a path. There is no SD card or MLC to bind (as `FSGetMountSource` has
/// no source), so this fails like Cemu does for a device it cannot mount.
#[hle_export(lib = "coreinit", name = "FSBindMount")]
pub(super) fn fs_bind_mount(
    ctx: &mut HleContext<'_>,
    _client: u32,
    _block: u32,
    source: u32,
    target: u32,
    _mask: u32,
) -> Result<i32, HleError> {
    let source = ctx.memory.read_c_string(source, 0x280)?;
    let target = ctx.memory.read_c_string(target, 0x280)?;
    log::warn!("FSBindMount({source}, {target}): no such device here");
    Ok(status::NOT_FOUND)
}

/// The next mount source after `FSGetMountSource`: there is never another.
#[hle_export(lib = "coreinit", name = "FSGetMountSourceNext")]
pub(super) fn fs_get_mount_source_next(
    _ctx: &mut HleContext<'_>,
    _client: u32,
    _block: u32,
    _kind: u32,
    _out: u32,
    _mask: u32,
) -> i32 {
    status::END
}
