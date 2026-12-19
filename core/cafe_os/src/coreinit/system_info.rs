//! Small questions about the running process and system: its title id, process ids, how the
//! console booted, environment variables, physical addresses.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "who am I, how did │   │ coreinit/system_info.rs  │   │ the answers Cemu   │
//! │ the console boot?" │──►│ ──────────────────────── │──►│ gives              │
//! │                    │   │ process and system info  │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Each answers as Cemu does (`coreinit.cpp`, `coreinit_Misc.cpp`, `coreinit_Memory.cpp`).
//! Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::hle::{HleContext, HleError, HleExport};

/// The process id of a game (Cemu hardcodes it).
const GAME_PFID: u32 = 15;

#[hle_export(lib = "coreinit", name = "OSGetTitleID")]
fn os_get_title_id(ctx: &mut HleContext<'_>) -> u64 {
    ctx.os.title_id
}

#[hle_export(lib = "coreinit", name = "OSGetPFID")]
fn os_get_pfid(_ctx: &mut HleContext<'_>) -> u32 {
    GAME_PFID
}

#[hle_export(lib = "coreinit", name = "OSGetUPID")]
fn os_get_upid(_ctx: &mut HleContext<'_>) -> u32 {
    GAME_PFID
}

/// Booted from power off.
#[hle_export(lib = "coreinit", name = "OSIsOffBoot")]
fn os_is_off_boot(_ctx: &mut HleContext<'_>) -> bool {
    true
}

#[hle_export(lib = "coreinit", name = "OSGetBootPMFlags")]
fn os_get_boot_pm_flags(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

/// 0: with 2, Barista locks up shortly after boot (Cemu's note).
#[hle_export(lib = "coreinit", name = "OSGetSystemMode")]
fn os_get_system_mode(_ctx: &mut HleContext<'_>) -> u32 {
    0
}

/// `ENVGetEnvironmentVariable(name, out, size)`: no variables; writes an empty string and
/// returns 1 (not found), as Cemu does.
#[hle_export(lib = "coreinit", name = "ENVGetEnvironmentVariable")]
fn env_get_environment_variable(
    ctx: &mut HleContext<'_>,
    _name: u32,
    out: u32,
    size: i32,
) -> Result<u32, HleError> {
    if size > 0 {
        ctx.memory.write_u8(out, 0)?;
    }
    Ok(1)
}

#[hle_export(lib = "coreinit", name = "OSEffectiveToPhysical")]
fn os_effective_to_physical(_ctx: &mut HleContext<'_>, address: u32) -> u32 {
    wiiu_mem_addr::effective_to_physical(address).unwrap_or(0)
}

/// Nothing runs in the background here to hand the foreground to.
#[hle_export(lib = "coreinit", name = "OSReleaseForeground")]
fn os_release_foreground(_ctx: &mut HleContext<'_>) {}

/// Size of the system heap (Cemu's guess: the real size is unknown).
const SYS_HEAP_SIZE: u32 = 8 * 1024 * 1024;

/// `OSAllocFromSystem(size, align)`: from a heap of the system's own, as Cemu's
/// `coreinit_SysHeap.cpp`, so titles' heaps lose nothing.
#[hle_export(lib = "coreinit", name = "OSAllocFromSystem")]
fn os_alloc_from_system(ctx: &mut HleContext<'_>, size: u32, align: i32) -> u32 {
    alloc_from_system(ctx.os, size, align).unwrap_or_else(|| {
        log::warn!("OSAllocFromSystem: cannot allocate {size:#x} bytes (align {align})");
        0
    })
}

/// Allocates from the system heap in the OS area, out of the title's sight (Cemu's
/// system-area allocations).
pub fn alloc_from_system(os: &mut crate::CafeOs, size: u32, align: i32) -> Option<u32> {
    let coreinit = &mut os.coreinit;
    if coreinit.sys_heap == 0 {
        let start = os.registry.allocate_data(SYS_HEAP_SIZE, 0x1000);
        coreinit.sys_heap = coreinit.heaps.create_expanded(start, SYS_HEAP_SIZE).unwrap_or(0);
    }
    let heap = coreinit.sys_heap;
    coreinit.heaps.expanded_mut(heap).and_then(|h| h.alloc(size, align))
}

/// Returns a block of [`alloc_from_system`]; `false` if it is not one.
pub fn free_to_system(os: &mut crate::CafeOs, address: u32) -> bool {
    let heap = os.coreinit.sys_heap;
    os.coreinit.heaps.expanded_mut(heap).is_some_and(|h| h.free(address))
}

#[hle_export(lib = "coreinit", name = "OSFreeToSystem")]
fn os_free_to_system(ctx: &mut HleContext<'_>, address: u32) {
    if address != 0 && !free_to_system(ctx.os, address) {
        log::warn!("OSFreeToSystem: unknown block {address:#010x}");
    }
}

pub const EXPORTS: &[HleExport] = &[
    OS_ALLOC_FROM_SYSTEM,
    OS_FREE_TO_SYSTEM,
    OS_GET_TITLE_ID,
    OS_GET_PFID,
    OS_GET_UPID,
    OS_IS_OFF_BOOT,
    OS_GET_BOOT_PM_FLAGS,
    OS_GET_SYSTEM_MODE,
    ENV_GET_ENVIRONMENT_VARIABLE,
    OS_EFFECTIVE_TO_PHYSICAL,
    OS_RELEASE_FOREGROUND,
];
