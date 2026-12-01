//! `coreinit` code generation area: memory where a title writes its own machine code (a
//! script engine's JIT), as Cemu's `coreinit_CodeGen.cpp`.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ title writes code  │   │ coreinit/codegen.rs      │   │ code area, stale   │
//! │ it made itself     │──►│ ──────────────────────── │──►│ translations gone  │
//! │                    │   │ self-made code           │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The area is the top 16 MiB of the code region, far above any title's own code (which the
//! loader places from the bottom). Code copied there drops the CPU's translations of it.
//! Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::hle::{HleContext, HleError, HleExport};

/// Size of the area (Cemu: 16 MiB; the console reads it from `cos.xml`).
const CODEGEN_SIZE: u32 = 0x0100_0000;
/// Start of the area: the end of the code region, less its size.
const CODEGEN_START: u32 = wiiu_mem_addr::CODE.start + wiiu_mem_addr::CODE.size - CODEGEN_SIZE;

/// Whether `[address, address + size)` lies in the area.
const fn in_area(address: u32, size: u32) -> bool {
    address >= CODEGEN_START
        && (address as u64 + size as u64) <= CODEGEN_START as u64 + CODEGEN_SIZE as u64
}

#[hle_export(lib = "coreinit", name = "OSGetCodegenVirtAddrRange")]
fn os_get_codegen_virt_addr_range(
    ctx: &mut HleContext<'_>,
    start: u32,
    size: u32,
) -> Result<(), HleError> {
    ctx.memory.write_u32(start, CODEGEN_START)?;
    ctx.memory.write_u32(size, CODEGEN_SIZE)?;
    Ok(())
}

/// Copies code into the area and drops translations of the old code there.
#[hle_export(lib = "coreinit", name = "OSCodegenCopy")]
fn os_codegen_copy(
    ctx: &mut HleContext<'_>,
    dest: u32,
    src: u32,
    size: u32,
) -> Result<bool, HleError> {
    if !in_area(dest, size) {
        log::warn!("OSCodegenCopy: {dest:#010x}+{size:#x} is outside the codegen area");
        return Ok(false);
    }
    let mut bytes = vec![0; size as usize];
    ctx.memory.read_bytes(src, &mut bytes)?;
    ctx.memory.write_bytes(dest, &bytes)?;
    ctx.os.code_invalidations.push((dest, size));
    Ok(true)
}

/// Titles call this before writing to the area directly; nothing changes here, where the
/// area is always writable and every copy drops stale translations.
#[hle_export(lib = "coreinit", name = "OSSwitchSecCodeGenMode")]
fn os_switch_sec_code_gen_mode(_ctx: &mut HleContext<'_>, _rx_only: bool) -> bool {
    true
}

pub const EXPORTS: &[HleExport] =
    &[OS_GET_CODEGEN_VIRT_ADDR_RANGE, OS_CODEGEN_COPY, OS_SWITCH_SEC_CODE_GEN_MODE];

#[cfg(test)]
mod tests {
    use super::{CODEGEN_SIZE, CODEGEN_START, in_area};

    /// Intent: the codegen area ends where the code region ends and holds 16 MiB.
    /// Pass: its start is 16 MiB below the region's end; copies past either end are refused.
    #[test]
    fn area_is_the_top_of_the_code_region() {
        let end = wiiu_mem_addr::CODE.end();
        assert_eq!(u64::from(CODEGEN_START) + u64::from(CODEGEN_SIZE), end);
        assert!(in_area(CODEGEN_START, CODEGEN_SIZE));
        assert!(!in_area(CODEGEN_START - 4, 8));
        assert!(!in_area(CODEGEN_START + CODEGEN_SIZE - 4, 8));
    }
}
