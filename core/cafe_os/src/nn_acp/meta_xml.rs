//! `nn_acp` calls that answer from a title's `meta.xml` and save directory, as Cemu's IOSU
//! ACP device does (`iosu_acp.cpp`).
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "what does my      │   │ nn_acp/meta_xml.rs       │   │ ACPMetaXml record, │
//! │ meta.xml say?"     │──►│ ──────────────────────── │──►│ save directories   │
//! │                    │   │ title metadata           │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Only the running title is installed here: its `meta.xml` is `/vol/meta/meta.xml` and its
//! save is `/vol/save`. Other titles get the zeroed records Cemu gives for a missing file.
//! The save keeps no `meta.xml` of its own, so the save's metadata is the title's.
use wiiu_hle_macros::hle_export;

use super::SUCCESS;
use crate::hle::{HleContext, HleError, HleExport};

/// Size of `ACPMetaXml`.
pub const META_XML_SIZE: usize = 0x3440;
/// Size of `ACPMetaData` (boot movie, boot logo and three unknown words).
const META_DATA_SIZE: u32 = 0x1AB00;
const BOOT_MOVIE_SIZE: usize = 0x13B38;
const BOOT_LOGO_OFFSET: u32 = 0x13B38;
const BOOT_LOGO_SIZE: usize = 0x6FBC;
/// Size of one `ACPSaveDirInfo`.
const SAVE_DIR_INFO_SIZE: u32 = 0x80;

/// How a `meta.xml` element is stored in `ACPMetaXml`.
#[derive(Clone, Copy)]
enum Field {
    Hex64,
    Dec32,
    Hex32,
    /// A NUL-terminated string in a buffer of this size.
    Text(usize),
}

/// `ACPMetaXml` fields in Cemu's order and offsets; each name is the `meta.xml` element.
const FIELDS: &[(&str, Field, usize)] = &[
    ("title_id", Field::Hex64, 0x00),
    ("boss_id", Field::Hex64, 0x08),
    ("os_version", Field::Hex64, 0x10),
    ("app_size", Field::Hex64, 0x18),
    ("common_save_size", Field::Hex64, 0x20),
    ("account_save_size", Field::Hex64, 0x28),
    ("common_boss_size", Field::Hex64, 0x30),
    ("account_boss_size", Field::Hex64, 0x38),
    ("join_game_mode_mask", Field::Hex64, 0x40),
    ("version", Field::Dec32, 0x48),
    ("product_code", Field::Text(0x20), 0x4C),
    ("content_platform", Field::Text(0x20), 0x6C),
    ("company_code", Field::Text(8), 0x8C),
    ("mastering_date", Field::Text(0x20), 0x94),
    ("logo_type", Field::Dec32, 0xB4),
    ("app_launch_type", Field::Dec32, 0xB8),
    ("invisible_flag", Field::Dec32, 0xBC),
    ("no_managed_flag", Field::Dec32, 0xC0),
    ("no_event_log", Field::Dec32, 0xC4),
    ("no_icon_database", Field::Dec32, 0xC8),
    ("launching_flag", Field::Dec32, 0xCC),
    ("install_flag", Field::Dec32, 0xD0),
    ("closing_msg", Field::Dec32, 0xD4),
    ("title_version", Field::Dec32, 0xD8),
    ("group_id", Field::Hex32, 0xDC),
    ("save_no_rollback", Field::Dec32, 0xE0),
    ("bg_daemon_enable", Field::Dec32, 0xE4),
    ("join_game_id", Field::Hex32, 0xE8),
    ("olv_accesskey", Field::Dec32, 0xEC),
    ("wood_tin", Field::Dec32, 0xF0),
    ("e_manual", Field::Dec32, 0xF4),
    ("e_manual_version", Field::Dec32, 0xF8),
    ("region", Field::Hex32, 0xFC),
    ("pc_cero", Field::Dec32, 0x100),
    ("pc_esrb", Field::Dec32, 0x104),
    ("pc_bbfc", Field::Dec32, 0x108),
    ("pc_usk", Field::Dec32, 0x10C),
    ("pc_pegi_gen", Field::Dec32, 0x110),
    ("pc_pegi_fin", Field::Dec32, 0x114),
    ("pc_pegi_prt", Field::Dec32, 0x118),
    ("pc_pegi_bbfc", Field::Dec32, 0x11C),
    ("pc_cob", Field::Dec32, 0x120),
    ("pc_grb", Field::Dec32, 0x124),
    ("pc_cgsrr", Field::Dec32, 0x128),
    ("pc_oflc", Field::Dec32, 0x12C),
    ("pc_reserved0", Field::Dec32, 0x130),
    ("pc_reserved1", Field::Dec32, 0x134),
    ("pc_reserved2", Field::Dec32, 0x138),
    ("pc_reserved3", Field::Dec32, 0x13C),
    ("ext_dev_nunchaku", Field::Dec32, 0x140),
    ("ext_dev_classic", Field::Dec32, 0x144),
    ("ext_dev_urcc", Field::Dec32, 0x148),
    ("ext_dev_board", Field::Dec32, 0x14C),
    ("ext_dev_usb_keyboard", Field::Dec32, 0x150),
    ("ext_dev_etc", Field::Dec32, 0x154),
    ("ext_dev_etc_name", Field::Text(0x200), 0x158),
    ("eula_version", Field::Dec32, 0x358),
    ("drc_use", Field::Dec32, 0x35C),
    ("network_use", Field::Dec32, 0x360),
    ("online_account_use", Field::Dec32, 0x364),
    ("direct_boot", Field::Dec32, 0x368),
];

/// Languages of the long name, short name and publisher arrays, in order.
const LANGUAGES: [&str; 12] =
    ["ja", "en", "fr", "de", "it", "es", "zhs", "ko", "nl", "pt", "ru", "zht"];

/// The text of the first `<name>` element, entities decoded; `None` when it is missing.
fn element<'t>(xml: &'t str, name: &str) -> Option<std::borrow::Cow<'t, str>> {
    let open = format!("<{name}");
    let mut from = 0;
    loop {
        let at = from + xml[from..].find(&open)?;
        let rest = &xml[at + open.len()..];
        // `<name>` or `<name attr="…">`, not `<name_longer>`.
        if rest.starts_with('>') || rest.starts_with(char::is_whitespace) {
            let start = at + open.len() + rest.find('>')? + 1;
            if xml[..start].ends_with("/>") {
                return Some("".into());
            }
            let end = start + xml[start..].find(&format!("</{name}>"))?;
            return Some(unescape(&xml[start..end]));
        }
        if rest.starts_with("/>") {
            return Some("".into());
        }
        from = at + open.len();
    }
}

fn unescape(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('&') {
        return text.into();
    }
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
        .into()
}

/// Parses like `sscanf("%x")`/`"%u"`: leading digits only, 0 when there are none.
fn parse_number(text: &str, radix: u32) -> u64 {
    let text = text.trim();
    let text = if radix == 16 {
        text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")).unwrap_or(text)
    } else {
        text
    };
    let digits = text.find(|c: char| !c.is_digit(radix)).map_or(text, |end| &text[..end]);
    u64::from_str_radix(digits, radix).unwrap_or(0)
}

/// `ACPMetaXml` from the text of a `meta.xml` (Cemu's `parseSaveMetaXml`).
pub fn encode_meta_xml(xml: &str) -> Vec<u8> {
    let mut out = vec![0_u8; META_XML_SIZE];
    let put = |out: &mut [u8], at: usize, bytes: &[u8]| {
        out[at..at + bytes.len()].copy_from_slice(bytes);
    };
    let put_text = |out: &mut [u8], at: usize, size: usize, text: &str| {
        let len = text.len().min(size - 1);
        out[at..at + len].copy_from_slice(&text.as_bytes()[..len]);
    };
    for &(name, field, at) in FIELDS {
        let Some(text) = element(xml, name) else { continue };
        match field {
            Field::Hex64 => put(&mut out, at, &parse_number(&text, 16).to_be_bytes()),
            #[allow(clippy::cast_possible_truncation, reason = "a 32-bit field, as sscanf %u")]
            Field::Dec32 => put(&mut out, at, &(parse_number(&text, 10) as u32).to_be_bytes()),
            #[allow(clippy::cast_possible_truncation, reason = "a 32-bit field, as sscanf %x")]
            Field::Hex32 => put(&mut out, at, &(parse_number(&text, 16) as u32).to_be_bytes()),
            Field::Text(size) => put_text(&mut out, at, size, &text),
        }
    }
    for i in 0..8 {
        if let Some(text) = element(xml, &format!("reserved_flag{i}")) {
            #[allow(clippy::cast_possible_truncation, reason = "a 32-bit field")]
            put(&mut out, 0x36C + 4 * i, &(parse_number(&text, 10) as u32).to_be_bytes());
        }
    }
    for (i, language) in LANGUAGES.iter().enumerate() {
        for (prefix, base, size) in
            [("longname", 0x38C, 0x200), ("shortname", 0x1B8C, 0x100), ("publisher", 0x278C, 0x100)]
        {
            if let Some(text) = element(xml, &format!("{prefix}_{language}")) {
                put_text(&mut out, base + size * i, size, &text);
            }
        }
    }
    for i in 0..32 {
        if let Some(text) = element(xml, &format!("add_on_unique_id{i}")) {
            #[allow(clippy::cast_possible_truncation, reason = "a 32-bit field")]
            put(&mut out, 0x338C + 4 * i, &(parse_number(&text, 16) as u32).to_be_bytes());
        }
    }
    out
}

/// A file of the running title's `meta` directory, or `None` for any other title.
fn title_meta_file(ctx: &HleContext<'_>, title: u64, name: &str) -> Option<Vec<u8>> {
    if title != ctx.os.title_id {
        return None;
    }
    ctx.iosu.fsa.vfs().read(&format!("/vol/meta/{name}")).ok()
}

/// Writes the `ACPMetaXml` of `title` to `out`: zeros when its `meta.xml` is not here.
fn write_meta_xml(ctx: &mut HleContext<'_>, title: u64, out: u32) -> Result<u32, HleError> {
    let record = match title_meta_file(ctx, title, "meta.xml") {
        Some(bytes) => encode_meta_xml(&String::from_utf8_lossy(&bytes)),
        None => {
            log::info!("nn_acp: no meta.xml for title {title:016x}");
            vec![0; META_XML_SIZE]
        }
    };
    ctx.memory.write_bytes(out, &record)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_acp", name = "ACPGetTitleMetaXml")]
fn acp_get_title_meta_xml(ctx: &mut HleContext<'_>, title: u64, out: u32) -> Result<u32, HleError> {
    write_meta_xml(ctx, title, out)
}

#[hle_export(lib = "nn_acp", name = "ACPGetTitleMetaXmlByDevice")]
fn acp_get_title_meta_xml_by_device(
    ctx: &mut HleContext<'_>,
    title: u64,
    out: u32,
    _device: u32,
) -> Result<u32, HleError> {
    write_meta_xml(ctx, title, out)
}

#[hle_export(lib = "nn_acp", name = "ACPGetLaunchMetaXml")]
fn acp_get_launch_meta_xml(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    let title = ctx.os.title_id;
    write_meta_xml(ctx, title, out)
}

/// The save's `meta.xml` (Cemu: `usr/save/…/meta/meta.xml`, a copy of the title's).
#[hle_export(lib = "nn_acp", name = "ACPGetTitleSaveMetaXml")]
fn acp_get_title_save_meta_xml(
    ctx: &mut HleContext<'_>,
    title: u64,
    out: u32,
    _device: u32,
) -> Result<u32, HleError> {
    write_meta_xml(ctx, title, out)
}

/// `ACPMetaData`: the boot movie and boot logo of the running title.
#[hle_export(lib = "nn_acp", name = "ACPGetLaunchMetaData")]
fn acp_get_launch_meta_data(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    let title = ctx.os.title_id;
    ctx.memory.fill(out, META_DATA_SIZE, 0)?;
    if let Some(movie) = title_meta_file(ctx, title, "bootMovie.h264") {
        ctx.memory.write_bytes(out, &movie[..movie.len().min(BOOT_MOVIE_SIZE)])?;
    }
    if let Some(logo) = title_meta_file(ctx, title, "bootLogoTex.tga") {
        ctx.memory.write_bytes(out + BOOT_LOGO_OFFSET, &logo[..logo.len().min(BOOT_LOGO_SIZE)])?;
    }
    Ok(SUCCESS)
}

/// The running title's `olv_accesskey` (Miiverse).
#[hle_export(lib = "nn_acp", name = "ACPGetOlvAccesskey")]
fn acp_get_olv_accesskey(ctx: &mut HleContext<'_>, out: u32) -> Result<u32, HleError> {
    let title = ctx.os.title_id;
    let key = title_meta_file(ctx, title, "meta.xml")
        .and_then(|bytes| {
            element(&String::from_utf8_lossy(&bytes), "olv_accesskey")
                .map(|text| parse_number(&text, 10))
        })
        .unwrap_or(0);
    #[allow(clippy::cast_possible_truncation, reason = "a 32-bit key")]
    ctx.memory.write_u32(out, key as u32)?;
    Ok(SUCCESS)
}

/// Titles with save data on `device`: the running title, when its save holds anything.
#[hle_export(lib = "nn_acp", name = "ACPGetSaveDataTitleIdList")]
fn acp_get_save_data_title_id_list(
    ctx: &mut HleContext<'_>,
    _device: u32,
    list: u32,
    max: u32,
    count: u32,
) -> Result<u32, HleError> {
    let has_save = ctx.iosu.fsa.vfs().read_dir("/vol/save").is_ok_and(|e| !e.is_empty());
    let found = has_save && max > 0;
    if found {
        let title = ctx.os.title_id;
        ctx.memory.write_u32(list, (title >> 32) as u32)?;
        #[allow(clippy::cast_possible_truncation, reason = "the low half of the id")]
        ctx.memory.write_u32(list + 4, title as u32)?;
    }
    ctx.memory.write_u32(count, u32::from(found))?;
    Ok(SUCCESS)
}

/// Whether `name` is eight hex digits (a persistent id directory).
fn is_persistent_id(name: &str) -> bool {
    name.len() == 8 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `ACPSaveDirInfo` records: `common` first, then one per account directory.
#[hle_export(lib = "nn_acp", name = "ACPGetTitleSaveDirEx")]
#[allow(clippy::too_many_arguments, reason = "the guest signature")]
fn acp_get_title_save_dir_ex(
    ctx: &mut HleContext<'_>,
    title: u64,
    _device: u32,
    _unknown: u32,
    out: u32,
    max: u32,
    count: u32,
) -> Result<u32, HleError> {
    let mut dirs: Vec<(u32, u64)> = Vec::new();
    if title == ctx.os.title_id
        && let Ok(entries) = ctx.iosu.fsa.vfs().read_dir("/vol/save")
    {
        if let Some(common) = entries.iter().find(|e| e.name == "common" && e.metadata.is_dir) {
            dirs.push((0, common.metadata.size));
        }
        for entry in entries.iter().filter(|e| e.metadata.is_dir && is_persistent_id(&e.name)) {
            dirs.push((u32::from_str_radix(&entry.name, 16).unwrap_or(0), 0));
        }
    }
    let (high, low) = ((title >> 32) as u32, (title & 0xFFFF_FFFF) as u32);
    let seconds = ctx.os.timebase.ticks_since_epoch() / wiiu_peripherals::timebase::FREQUENCY;
    let path = format!("/vol/storage_mlc01/usr/save/{high:08x}/{low:08x}/meta/");
    let mut written = 0;
    for (persistent, size) in dirs.into_iter().take(max as usize) {
        let entry = out + written * SAVE_DIR_INFO_SIZE;
        ctx.memory.fill(entry, SAVE_DIR_INFO_SIZE, 0)?;
        ctx.memory.write_u32(entry, high)?;
        ctx.memory.write_u32(entry + 4, low)?;
        ctx.memory.write_u32(entry + 8, persistent)?;
        ctx.memory.write_bytes(entry + 0x18, &size.to_be_bytes())?;
        ctx.memory.write_c_string(entry + 0x20, &path)?;
        ctx.memory.write_bytes(entry + 0x60, &seconds.to_be_bytes())?;
        written += 1;
    }
    ctx.memory.write_u32(count, written)?;
    Ok(SUCCESS)
}

/// Creates the account's save directory. `/vol/save` is created when the title boots, and
/// account directories when the title makes them, so there is nothing left to create.
#[hle_export(lib = "nn_acp", name = "ACPCreateSaveDirEx")]
fn acp_create_save_dir_ex(_ctx: &mut HleContext<'_>, _slot: u32, _title: u64) -> u32 {
    SUCCESS
}

pub const EXPORTS: &[HleExport] = &[
    ACP_GET_TITLE_META_XML,
    ACP_GET_TITLE_META_XML_BY_DEVICE,
    ACP_GET_LAUNCH_META_XML,
    ACP_GET_TITLE_SAVE_META_XML,
    ACP_GET_LAUNCH_META_DATA,
    ACP_GET_OLV_ACCESSKEY,
    ACP_GET_SAVE_DATA_TITLE_ID_LIST,
    ACP_GET_TITLE_SAVE_DIR_EX,
    ACP_CREATE_SAVE_DIR_EX,
];

#[cfg(test)]
mod tests {
    use super::{META_XML_SIZE, encode_meta_xml};

    /// Intent: `ACPMetaXml` holds the `meta.xml` values at Cemu's offsets, big-endian.
    /// Pass: hex, decimal, string and per-language fields land where Cemu puts them; a
    /// missing element stays zero.
    #[test]
    fn meta_xml_fields_land_at_cemu_offsets() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<menu type="complex" access="777">
  <title_id type="hexBinary" length="8">00050000101C9500</title_id>
  <version type="unsignedInt" length="4">33</version>
  <product_code type="string" length="32">WUP-P-ALZJ</product_code>
  <group_id type="hexBinary" length="4">0000101C</group_id>
  <olv_accesskey type="unsignedInt" length="4">1234</olv_accesskey>
  <longname_en type="string" length="512">Zelda &amp; Co</longname_en>
  <shortname_ja type="string" length="256">ゼルダ</shortname_ja>
  <add_on_unique_id1 type="hexBinary" length="4">0000ABCD</add_on_unique_id1>
</menu>"#;
        let record = encode_meta_xml(xml);
        assert_eq!(record.len(), META_XML_SIZE);
        let u32_at = |at: usize| u32::from_be_bytes(record[at..at + 4].try_into().unwrap());
        assert_eq!(&record[0..8], &0x0005_0000_101C_9500_u64.to_be_bytes());
        assert_eq!(u32_at(0x48), 33);
        assert_eq!(&record[0x4C..0x56], b"WUP-P-ALZJ");
        assert_eq!(u32_at(0xDC), 0x101C);
        assert_eq!(u32_at(0xEC), 1234);
        assert_eq!(&record[0x58C..0x598], b"Zelda & Co\0\0");
        assert_eq!(&record[0x1B8C..0x1B95], "ゼルダ".as_bytes());
        assert_eq!(u32_at(0x338C + 4), 0xABCD);
        assert_eq!(u32_at(0xB4), 0, "missing logo_type stays zero");
    }
}
