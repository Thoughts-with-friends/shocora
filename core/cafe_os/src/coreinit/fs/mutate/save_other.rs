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
//! │ "open the save of  │   │ coreinit/fs/mutate/      │   │ a file or folder   │
//! │ the first game"    │──►│ save_other.rs            │──►│ handle, or "not    │
//! │                    │   │ other titles' saves      │   │ found"             │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! `nn_save` calls that reach into another title's save data (a sequel reading its
//! predecessor's), as Cemu's `nn_save.cpp`: the title is named by its full id, or by its
//! unique id (plus a variation byte), and its save lives under
//! `/vol/storage_mlc01/usr/save/<high>/<low>/user/`. Also the shared-data path helpers and
//! `SAVEChangeDirAsync`. Terms such as HLE, JIT or shader are explained in
//! `docs/guide/wiiu_term.md`.

use super::*;

/// `SAVE_UNIQUE_TO_TITLE_ID_VARIATION`: a normal application's title id.
const fn unique_title(unique: u32, variation: u8) -> u64 {
    let high = (unique as u64 >> 24) | 0x5_0000;
    let low = (unique << 8) | 0x1000_0000 | variation as u32;
    (high << 32) | low as u64
}

/// `GetAbsoluteFullPathOtherApplication` for a title on internal storage (`ACPGetApplicationBox`
/// says every title is there).
fn other_path(
    ctx: &HleContext<'_>,
    title: u64,
    slot: u8,
    raw: GuestPtr<u8>,
) -> Result<String, HleError> {
    let relative =
        if raw.is_null() { String::new() } else { ctx.memory.read_c_string(raw.address(), 640)? };
    let user =
        if slot == COMMON_SLOT { "common".to_owned() } else { format!("{PERSISTENT_ID:08x}") };
    Ok(format!(
        "/vol/storage_mlc01/usr/save/{:08x}/{:08x}/user/{user}/{}",
        title >> 32,
        title & 0xFFFF_FFFF,
        relative.trim_start_matches('/')
    ))
}

/// One sync and one async export per way of naming the title, for an operation `$op` whose
/// own parameters follow the path.
macro_rules! other_application {
    (
        $op:ident $args:tt;
        $($fn_name:ident, $async_name:ident = $name:literal, $name_async:literal
            ($($id:ident: $id_ty:ty),*) => $title:expr;)*
    ) => {$(
        other_application!(@one $op $args; $fn_name, $async_name = $name, $name_async
            ($($id: $id_ty),*) => $title);
    )*};
    (
        @one $op:ident ($($arg:ident: $ty:ty),*);
        $fn_name:ident, $async_name:ident = $name:literal, $name_async:literal
            ($($id:ident: $id_ty:ty),*) => $title:expr
    ) => {
        #[hle_export(lib = "nn_save", name = $name)]
        #[allow(clippy::too_many_arguments, reason = "the guest call's parameters")]
        pub(super) fn $fn_name(
            ctx: &mut HleContext<'_>,
            _client: u32,
            _block: u32,
            $($id: $id_ty,)*
            slot: u8,
            raw: GuestPtr<u8>,
            $($arg: $ty,)*
            _mask: u32,
        ) -> Result<i32, HleError> {
            let path = other_path(ctx, $title, slot, raw)?;
            $op(ctx, &path, $($arg),*)
        }

        #[hle_export(lib = "nn_save", name = $name_async)]
        #[allow(clippy::too_many_arguments, reason = "the guest call's parameters")]
        pub(super) fn $async_name(
            ctx: &mut HleContext<'_>,
            client: u32,
            block: GuestPtr<u8>,
            $($id: $id_ty,)*
            slot: u8,
            raw: GuestPtr<u8>,
            $($arg: $ty,)*
            _mask: u32,
            params: u32,
        ) -> Result<i32, HleError> {
            let path = other_path(ctx, $title, slot, raw)?;
            let status = $op(ctx, &path, $($arg),*)?;
            complete_async(ctx, client, block, params, status)
        }
    };
}

other_application! {
    open_dir(handle_out: GuestPtr<u32>);
    save_open_dir_other_application, save_open_dir_other_application_async =
        "SAVEOpenDirOtherApplication", "SAVEOpenDirOtherApplicationAsync"
        (title: u64) => title;
    save_open_dir_other_normal_application, save_open_dir_other_normal_application_async =
        "SAVEOpenDirOtherNormalApplication", "SAVEOpenDirOtherNormalApplicationAsync"
        (unique: u32) => unique_title(unique, 0);
    save_open_dir_other_normal_application_variation,
        save_open_dir_other_normal_application_variation_async =
        "SAVEOpenDirOtherNormalApplicationVariation",
        "SAVEOpenDirOtherNormalApplicationVariationAsync"
        (unique: u32, variation: u8) => unique_title(unique, variation);
}

other_application! {
    open_file(mode: GuestPtr<u8>, handle_out: GuestPtr<u32>);
    save_open_file_other_application, save_open_file_other_application_async =
        "SAVEOpenFileOtherApplication", "SAVEOpenFileOtherApplicationAsync"
        (title: u64) => title;
    save_open_file_other_normal_application, save_open_file_other_normal_application_async =
        "SAVEOpenFileOtherNormalApplication", "SAVEOpenFileOtherNormalApplicationAsync"
        (unique: u32) => unique_title(unique, 0);
    save_open_file_other_normal_application_variation,
        save_open_file_other_normal_application_variation_async =
        "SAVEOpenFileOtherNormalApplicationVariation",
        "SAVEOpenFileOtherNormalApplicationVariationAsync"
        (unique: u32, variation: u8) => unique_title(unique, variation);
}

other_application! {
    stat_into(out: u32);
    save_get_stat_other_application, save_get_stat_other_application_async =
        "SAVEGetStatOtherApplication", "SAVEGetStatOtherApplicationAsync"
        (title: u64) => title;
    save_get_stat_other_normal_application, save_get_stat_other_normal_application_async =
        "SAVEGetStatOtherNormalApplication", "SAVEGetStatOtherNormalApplicationAsync"
        (unique: u32) => unique_title(unique, 0);
    save_get_stat_other_normal_application_variation,
        save_get_stat_other_normal_application_variation_async =
        "SAVEGetStatOtherNormalApplicationVariation",
        "SAVEGetStatOtherNormalApplicationVariationAsync"
        (unique: u32, variation: u8) => unique_title(unique, variation);
}

/// Writes `path` with a terminating zero if it fits in `length` bytes.
fn write_path(
    ctx: &mut HleContext<'_>,
    out: u32,
    length: u32,
    path: &str,
) -> Result<i32, HleError> {
    if path.len() >= length as usize {
        return Ok(status::FATAL_ERROR);
    }
    ctx.memory.write_bytes(out, path.as_bytes())?;
    ctx.memory.write_u8(out + path.len() as u32, 0)?;
    Ok(status::OK)
}

/// Where a title's own shipped file `name` is (its content folder).
#[hle_export(lib = "nn_save", name = "SAVEGetSharedDataTitlePath")]
pub(super) fn save_get_shared_data_title_path(
    ctx: &mut HleContext<'_>,
    title: u64,
    name: GuestPtr<u8>,
    out: u32,
    length: u32,
) -> Result<i32, HleError> {
    let name = ctx.memory.read_c_string(name.address(), 640)?;
    let path = format!(
        "/vol/storage_mlc01/sys/title/{:08x}/{:08x}/content/{name}",
        title >> 32,
        title & 0xFFFF_FFFF
    );
    write_path(ctx, out, length, &path)
}

/// Where file `name` of a title's shared (`common`) save is.
#[hle_export(lib = "nn_save", name = "SAVEGetSharedSaveDataPath")]
pub(super) fn save_get_shared_save_data_path(
    ctx: &mut HleContext<'_>,
    title: u64,
    name: GuestPtr<u8>,
    out: u32,
    length: u32,
) -> Result<i32, HleError> {
    let name = ctx.memory.read_c_string(name.address(), 640)?;
    let path = format!(
        "/vol/storage_mlc01/usr/save/{:08x}/{:08x}/user/common/{name}",
        title >> 32,
        title & 0xFFFF_FFFF
    );
    write_path(ctx, out, length, &path)
}

#[hle_export(lib = "nn_save", name = "SAVEChangeDirAsync")]
pub(super) fn save_change_dir_async(
    ctx: &mut HleContext<'_>,
    client: u32,
    block: GuestPtr<u8>,
    slot: u8,
    raw: GuestPtr<u8>,
    _mask: u32,
    params: u32,
) -> Result<i32, HleError> {
    let dir = save_path(ctx, slot, raw)?;
    ctx.os.coreinit.fs.clients.entry(client).or_default().cwd = dir;
    complete_async(ctx, client, block, params, status::OK)
}

pub const SAVE_OTHER_EXPORTS: &[HleExport] = &[
    SAVE_OPEN_DIR_OTHER_APPLICATION,
    SAVE_OPEN_DIR_OTHER_APPLICATION_ASYNC,
    SAVE_OPEN_DIR_OTHER_NORMAL_APPLICATION,
    SAVE_OPEN_DIR_OTHER_NORMAL_APPLICATION_ASYNC,
    SAVE_OPEN_DIR_OTHER_NORMAL_APPLICATION_VARIATION,
    SAVE_OPEN_DIR_OTHER_NORMAL_APPLICATION_VARIATION_ASYNC,
    SAVE_OPEN_FILE_OTHER_APPLICATION,
    SAVE_OPEN_FILE_OTHER_APPLICATION_ASYNC,
    SAVE_OPEN_FILE_OTHER_NORMAL_APPLICATION,
    SAVE_OPEN_FILE_OTHER_NORMAL_APPLICATION_ASYNC,
    SAVE_OPEN_FILE_OTHER_NORMAL_APPLICATION_VARIATION,
    SAVE_OPEN_FILE_OTHER_NORMAL_APPLICATION_VARIATION_ASYNC,
    SAVE_GET_STAT_OTHER_APPLICATION,
    SAVE_GET_STAT_OTHER_APPLICATION_ASYNC,
    SAVE_GET_STAT_OTHER_NORMAL_APPLICATION,
    SAVE_GET_STAT_OTHER_NORMAL_APPLICATION_ASYNC,
    SAVE_GET_STAT_OTHER_NORMAL_APPLICATION_VARIATION,
    SAVE_GET_STAT_OTHER_NORMAL_APPLICATION_VARIATION_ASYNC,
    SAVE_GET_SHARED_DATA_TITLE_PATH,
    SAVE_GET_SHARED_SAVE_DATA_PATH,
    SAVE_CHANGE_DIR_ASYNC,
];

#[cfg(test)]
mod tests {
    /// Intent: unique ids turn into title ids as Cemu's `SAVE_UNIQUE_TO_TITLE_ID_VARIATION`.
    /// Pass: unique 0x101C9 with variation 2 is 0x00050000_1101C902 (high bits of the unique
    /// id go to the high word).
    #[test]
    fn unique_ids_become_title_ids() {
        assert_eq!(super::unique_title(0x0001_01C9, 2), 0x0005_0000_1101_C902);
        assert_eq!(super::unique_title(0x0100_0000, 0), 0x0005_0001_1000_0000);
    }
}
