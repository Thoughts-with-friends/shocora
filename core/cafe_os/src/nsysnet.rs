//! `nsysnet`: the console's BSD sockets, without a host network.
//!
//! The library's start and end, the last error, byte order, address text and NSSL contexts
//! are here. Sockets themselves are left out on purpose (Nintendo Network is offline): `socket` and
//! `getaddrinfo` fail so that games go on offline.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ game asks for      │   │ nsysnet.rs               │   │ the answers Cemu   │
//! │ network helpers    │──►│ ──────────────────────── │──►│ gives              │
//! │                    │   │ sockets library          │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Each function answers as Cemu's `src/Cafe/OS/libs/nsysnet/nsysnet.cpp` does. Terms such as
//! HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::{
    coreinit::system::{get_errno, set_errno},
    hle::{HleContext, HleError, HleExport},
};

/// `AF_INET`, the only family Cemu's address functions take.
const AF_INET: i32 = 2;
/// `SO_EAFNOSUPPORT` of the console's socket errors.
const SO_EAFNOSUPPORT: u32 = 0x21;
/// Longest address text read from the guest.
const MAX_ADDRESS_TEXT: u32 = 64;

/// `socket_lib_init()`: always ready.
#[hle_export(lib = "nsysnet", name = "socket_lib_init")]
fn socket_lib_init(ctx: &mut HleContext<'_>) -> i32 {
    ctx.os.socket_lib_ready = true;
    0
}

/// `socket_lib_finish()`.
#[hle_export(lib = "nsysnet", name = "socket_lib_finish")]
fn socket_lib_finish(ctx: &mut HleContext<'_>) -> i32 {
    ctx.os.socket_lib_ready = false;
    0
}

/// `socketlasterr()`: the thread's `errno`, where socket errors go.
#[hle_export(lib = "nsysnet", name = "socketlasterr")]
fn socketlasterr(ctx: &mut HleContext<'_>) -> Result<u32, HleError> {
    get_errno(ctx)
}

// Nintendo Network is offline, so shocora has no host sockets (see `docs/todo.md`). A
// missing function returns 0, which reads as socket 0 or a found host; these fail instead.

/// `SO_EINVAL` of the console's socket errors.
const SO_EINVAL: u32 = 0xB;
/// What Cemu's `getaddrinfo` returns for a host not found.
const SO_ECONNRESET: i32 = 8;

/// `socket(family, type, protocol)`: no network, -1 and `SO_EINVAL`.
#[hle_export(lib = "nsysnet", name = "socket")]
fn socket(ctx: &mut HleContext<'_>) -> Result<i32, HleError> {
    set_errno(ctx, SO_EINVAL)?;
    Ok(-1)
}

/// `mw_socket(family, type, protocol)`: as `socket`.
#[hle_export(lib = "nsysnet", name = "mw_socket")]
fn mw_socket(ctx: &mut HleContext<'_>) -> Result<i32, HleError> {
    set_errno(ctx, SO_EINVAL)?;
    Ok(-1)
}

/// `getaddrinfo(node, service, hints, res)`: no host is found; `*res` is cleared.
#[hle_export(lib = "nsysnet", name = "getaddrinfo")]
fn getaddrinfo(
    ctx: &mut HleContext<'_>,
    _node: u32,
    _service: u32,
    _hints: u32,
    res: u32,
) -> Result<i32, HleError> {
    if res != 0 {
        ctx.memory.write_u32(res, 0)?;
    }
    Ok(SO_ECONNRESET)
}

// The console is big-endian: network order is its own, and these return what they get.

#[hle_export(lib = "nsysnet", name = "htons")]
const fn htons(_ctx: &mut HleContext<'_>, value: u32) -> u32 {
    value
}

#[hle_export(lib = "nsysnet", name = "htonl")]
const fn htonl(_ctx: &mut HleContext<'_>, value: u32) -> u32 {
    value
}

#[hle_export(lib = "nsysnet", name = "ntohs")]
const fn ntohs(_ctx: &mut HleContext<'_>, value: u32) -> u32 {
    value
}

#[hle_export(lib = "nsysnet", name = "ntohl")]
const fn ntohl(_ctx: &mut HleContext<'_>, value: u32) -> u32 {
    value
}

/// Reads one `%d` as C's `sscanf` does: blanks, a sign, digits. Returns the value and the
/// rest of `text`.
fn scan_int(text: &str) -> Option<(i64, &str)> {
    let text = text.trim_start();
    let (sign, digits) = match text.as_bytes().first()? {
        b'-' => (-1, &text[1..]),
        b'+' => (1, &text[1..]),
        _ => (1, text),
    };
    let end = digits.bytes().take_while(u8::is_ascii_digit).count();
    let value: i64 = digits[..end].parse().ok()?;
    Some((sign * value, &digits[end..]))
}

/// The four parts of `"%d.%d.%d.%d"` as `sscanf` reads them (whatever follows is ignored),
/// as an address if each fits a byte.
fn parse_ipv4(text: &str) -> Option<u32> {
    let mut rest = text;
    let mut address = 0_u32;
    for part in 0..4 {
        if part > 0 {
            rest = rest.strip_prefix('.')?;
        }
        let (value, after) = scan_int(rest)?;
        rest = after;
        address = (address << 8) | u32::try_from(value).ok().filter(|v| *v <= 255)?;
    }
    Some(address)
}

/// `a.b.c.d` of an address in memory order.
fn format_ipv4(bytes: [u8; 4]) -> String {
    format!("{}.{}.{}.{}", bytes[0], bytes[1], bytes[2], bytes[3])
}

/// `inet_aton(text, addr)`: 1 with the address written, 0 if `text` is not one.
#[hle_export(lib = "nsysnet", name = "inet_aton")]
fn inet_aton(ctx: &mut HleContext<'_>, text: u32, out: u32) -> Result<i32, HleError> {
    let text = ctx.memory.read_c_string(text, MAX_ADDRESS_TEXT)?;
    let Some(address) = parse_ipv4(&text) else { return Ok(0) };
    ctx.memory.write_u32(out, address)?;
    Ok(1)
}

/// `inet_pton(af, text, addr)`: `AF_INET` only; 0 and `SO_EAFNOSUPPORT` for a bad address.
#[hle_export(lib = "nsysnet", name = "inet_pton")]
fn inet_pton(ctx: &mut HleContext<'_>, af: i32, text: u32, out: u32) -> Result<i32, HleError> {
    if af != AF_INET {
        log::warn!("inet_pton() only supports AF_INET");
        return Ok(0);
    }
    let text = ctx.memory.read_c_string(text, MAX_ADDRESS_TEXT)?;
    let Some(address) = parse_ipv4(&text) else {
        set_errno(ctx, SO_EAFNOSUPPORT)?;
        return Ok(0);
    };
    ctx.memory.write_u32(out, address)?;
    Ok(1)
}

/// `inet_ntop(af, src, dst, size)`: `dst`, or 0 and `SO_EAFNOSUPPORT` for another family or
/// a buffer too small.
#[hle_export(lib = "nsysnet", name = "inet_ntop")]
fn inet_ntop(
    ctx: &mut HleContext<'_>,
    af: i32,
    src: u32,
    dst: u32,
    size: u32,
) -> Result<u32, HleError> {
    if af != AF_INET {
        set_errno(ctx, SO_EAFNOSUPPORT)?;
        return Ok(0);
    }
    let mut bytes = [0_u8; 4];
    ctx.memory.read_bytes(src, &mut bytes)?;
    let text = format_ipv4(bytes);
    if text.len() + 1 > size as usize {
        set_errno(ctx, SO_EAFNOSUPPORT)?;
        return Ok(0);
    }
    ctx.memory.write_c_string(dst, &text)?;
    Ok(dst)
}

/// `inet_ntoa(addr)`: the text in one buffer shared by all calls, as in Cemu.
#[hle_export(lib = "nsysnet", name = "inet_ntoa")]
fn inet_ntoa(ctx: &mut HleContext<'_>, addr: u32) -> Result<u32, HleError> {
    if ctx.os.inet_ntoa_buffer == 0 {
        ctx.os.inet_ntoa_buffer = ctx.os.registry.allocate_data(64, 4);
        ctx.os.registry.commit(ctx.memory)?;
    }
    let mut bytes = [0_u8; 4];
    ctx.memory.read_bytes(addr, &mut bytes)?;
    ctx.memory.write_c_string(ctx.os.inet_ntoa_buffer, &format_ipv4(bytes))?;
    Ok(ctx.os.inet_ntoa_buffer)
}

// NSSL: SSL contexts. Cemu keeps what is asked of them for its own HTTPS; so does this.

const NSSL_OK: i32 = 0;
#[allow(clippy::cast_possible_wrap, reason = "the code as the console has it")]
const NSSL_INVALID_CTX: i32 = 0xFFD7_FFFF_u32 as i32;
const NSSL_INVALID_SIZE: i32 = -0x28_0017;

/// One `NSSLCreateContext`, as Cemu's `NSSLInternalState_t`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default, Clone)]
pub struct NsslContext {
    pub version: u32,
    pub client_pki: u32,
    pub server_pkis: std::collections::BTreeSet<u32>,
    pub server_custom_pkis: Vec<Vec<u8>>,
    pub destroyed: bool,
}

/// The live context `handle`, as Cemu's checks find it.
fn nssl_context<'a>(ctx: &'a mut HleContext<'_>, handle: u32) -> Option<&'a mut NsslContext> {
    ctx.os.nssl_contexts.get_mut(handle as usize).filter(|context| !context.destroyed)
}

/// `NSSLCreateContext(version)`: the new context's handle, counting from 0.
#[hle_export(lib = "nsysnet", name = "NSSLCreateContext")]
fn nssl_create_context(ctx: &mut HleContext<'_>, version: u32) -> u32 {
    ctx.os.nssl_contexts.push(NsslContext { version, ..NsslContext::default() });
    u32::try_from(ctx.os.nssl_contexts.len() - 1).unwrap_or(u32::MAX)
}

#[hle_export(lib = "nsysnet", name = "NSSLSetClientPKI")]
fn nssl_set_client_pki(ctx: &mut HleContext<'_>, handle: u32, client_pki: u32) -> i32 {
    let Some(context) = nssl_context(ctx, handle) else { return NSSL_INVALID_CTX };
    context.client_pki = client_pki;
    NSSL_OK
}

#[hle_export(lib = "nsysnet", name = "NSSLAddServerPKI")]
fn nssl_add_server_pki(ctx: &mut HleContext<'_>, handle: u32, server_pki: u32) -> i32 {
    let Some(context) = nssl_context(ctx, handle) else { return NSSL_INVALID_CTX };
    context.server_pkis.insert(server_pki);
    NSSL_OK
}

/// `NSSLAddServerPKIExternal(handle, data, length, type)`: a certificate of the title's own.
#[hle_export(lib = "nsysnet", name = "NSSLAddServerPKIExternal")]
fn nssl_add_server_pki_external(
    ctx: &mut HleContext<'_>,
    handle: u32,
    data: u32,
    length: i32,
    _cert_type: i32,
) -> Result<i32, HleError> {
    if nssl_context(ctx, handle).is_none() {
        return Ok(NSSL_INVALID_CTX);
    }
    let Ok(length) = u32::try_from(length) else { return Ok(NSSL_INVALID_SIZE) };
    if length == 0 || u64::from(data) + u64::from(length) > 1 << 32 {
        return Ok(NSSL_INVALID_SIZE);
    }
    let mut certificate = vec![0_u8; length as usize];
    ctx.memory.read_bytes(data, &mut certificate)?;
    if let Some(context) = nssl_context(ctx, handle) {
        context.server_custom_pkis.push(certificate);
    }
    Ok(NSSL_OK)
}

/// `NSSLAddServerPKIGroups(handle, mask, validOut, invalidOut)`: Nintendo's (bit 0) and the
/// commercial (bit 1) certificate ids, as Cemu lists them.
#[hle_export(lib = "nsysnet", name = "NSSLAddServerPKIGroups")]
fn nssl_add_server_pki_groups(
    ctx: &mut HleContext<'_>,
    handle: u32,
    mask: u32,
    valid_out: u32,
    invalid_out: u32,
) -> Result<i32, HleError> {
    let Some(context) = nssl_context(ctx, handle) else { return Ok(NSSL_INVALID_CTX) };
    if mask & 1 != 0 {
        context.server_pkis.extend(100..=105);
    }
    if mask & 2 != 0 {
        context.server_pkis.extend(1001..=1033);
    }
    let valid = u32::try_from(context.server_pkis.len()).unwrap_or(u32::MAX);
    if valid_out != 0 {
        ctx.memory.write_u32(valid_out, valid)?;
    }
    if invalid_out != 0 {
        ctx.memory.write_u32(invalid_out, 0)?;
    }
    Ok(NSSL_OK)
}

#[hle_export(lib = "nsysnet", name = "NSSLDestroyContext")]
fn nssl_destroy_context(ctx: &mut HleContext<'_>, handle: u32) -> i32 {
    let Some(context) = nssl_context(ctx, handle) else { return NSSL_INVALID_CTX };
    context.destroyed = true;
    NSSL_OK
}

/// The console's built-in certificates come from its own key store, which is not here
/// (Cemu reads them from the user's dump): an empty one is given.
#[hle_export(lib = "nsysnet", name = "NSSLExportInternalServerCertificate")]
fn nssl_export_internal_server_certificate(
    ctx: &mut HleContext<'_>,
    id: u32,
    _output: u32,
    size_out: u32,
    type_out: u32,
) -> Result<i32, HleError> {
    log::warn!("NSSLExportInternalServerCertificate({id}): no console certificates");
    ctx.memory.write_u32(size_out, 0)?;
    ctx.memory.write_u32(type_out, 0)?;
    Ok(NSSL_OK)
}

/// As [`nssl_export_internal_server_certificate`], with its private key.
#[hle_export(lib = "nsysnet", name = "NSSLExportInternalClientCertificate")]
#[allow(clippy::too_many_arguments, reason = "the guest function's parameters")]
fn nssl_export_internal_client_certificate(
    ctx: &mut HleContext<'_>,
    id: u32,
    _output: u32,
    size_out: u32,
    type_out: u32,
    _key_output: u32,
    key_size_out: u32,
    key_type_out: u32,
) -> Result<i32, HleError> {
    log::warn!("NSSLExportInternalClientCertificate({id}): no console certificates");
    for out in [size_out, type_out, key_size_out, key_type_out] {
        ctx.memory.write_u32(out, 0)?;
    }
    Ok(NSSL_OK)
}

pub const EXPORTS: &[HleExport] = &[
    SOCKET_LIB_INIT,
    SOCKET_LIB_FINISH,
    SOCKETLASTERR,
    SOCKET,
    MW_SOCKET,
    GETADDRINFO,
    HTONS,
    HTONL,
    NTOHS,
    NTOHL,
    INET_ATON,
    INET_PTON,
    INET_NTOP,
    INET_NTOA,
    NSSL_CREATE_CONTEXT,
    NSSL_SET_CLIENT_PKI,
    NSSL_ADD_SERVER_PKI,
    NSSL_ADD_SERVER_PKI_EXTERNAL,
    NSSL_ADD_SERVER_PKI_GROUPS,
    NSSL_DESTROY_CONTEXT,
    NSSL_EXPORT_INTERNAL_SERVER_CERTIFICATE,
    NSSL_EXPORT_INTERNAL_CLIENT_CERTIFICATE,
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Intent: addresses are read as Cemu's `sscanf("%d.%d.%d.%d")` reads them.
    #[test]
    fn parses_like_sscanf() {
        assert_eq!(parse_ipv4("192.168.0.1"), Some(0xC0A8_0001));
        assert_eq!(parse_ipv4(" 10. 0.0.255 trailing"), Some(0x0A00_00FF));
        assert_eq!(parse_ipv4("256.0.0.1"), None);
        assert_eq!(parse_ipv4("1.2.3"), None);
        assert_eq!(parse_ipv4("-1.2.3.4"), None);
        assert_eq!(format_ipv4([127, 0, 0, 1]), "127.0.0.1");
    }
}
