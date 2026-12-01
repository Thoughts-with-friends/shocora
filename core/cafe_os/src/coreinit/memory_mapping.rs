//! `coreinit` virtual memory mapping: address ranges a title reserves and then backs with
//! memory itself, as Cemu's `coreinit_MemoryMapping.cpp`.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "reserve me an     │   │ coreinit/memory_mapping  │   │ address range,     │
//! │ address range"     │──►│ ──────────────────────── │──►│ memory behind it   │
//! │                    │   │ virtual memory           │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! As in Cemu, mapping gives the range fresh memory rather than the physical pages named:
//! no title is known to read the same physical memory through two addresses. Unmapping
//! leaves the memory in place, so a later map of the same range finds it again.
//! Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;
use wiiu_mem_addr::Region;

use crate::hle::{HleContext, HleError, HleExport};

/// Where virtual ranges are handed out (Cemu: process specific, overlapping the overlay arena).
const VIRT_RANGE: Region = Region::new("MAPPED", 0xA000_0000, 0x4000_0000);
/// Physical memory a title may map (Cemu's `PHYS_RANGE_*`).
const PHYS_RANGE_START: u32 = 0x1000_0000;
const PHYS_RANGE_SIZE: u32 = 0x4000_0000;
/// Mapping granularity (the Espresso's 128 KiB pages, as Cemu uses on Windows hosts too).
const PAGE_SIZE: u32 = 0x2_0000;

/// Ranges handed out by `OSAllocVirtAddr`, as (start, size).
#[derive(serde::Serialize, serde::Deserialize, Debug, Default)]
pub struct VirtualRanges {
    allocated: Vec<(u32, u32)>,
}

impl VirtualRanges {
    /// First free range of `size` bytes at `align` (Cemu's `_OSAllocVirtAddr`), or 0.
    fn allocate(&mut self, size: u32, align: u32) -> u32 {
        let align = align.max(1);
        let end = u64::from(VIRT_RANGE.start) + u64::from(VIRT_RANGE.size);
        let mut address = u64::from(VIRT_RANGE.start);
        loop {
            address = address.next_multiple_of(u64::from(align)).next_multiple_of(PAGE_SIZE.into());
            let range_end = (address + u64::from(size)).next_multiple_of(PAGE_SIZE.into());
            if range_end > end {
                return 0;
            }
            let overlap = self.allocated.iter().find(|&&(start, len)| {
                address < u64::from(start) + u64::from(len) && range_end > u64::from(start)
            });
            match overlap {
                Some(&(start, len)) => address = u64::from(start) + u64::from(len),
                None => {
                    #[allow(clippy::cast_possible_truncation, reason = "below 4 GiB")]
                    let (start, len) = (address as u32, (range_end - address) as u32);
                    self.allocated.push((start, len));
                    return start;
                }
            }
        }
    }

    fn free(&mut self, address: u32) -> bool {
        let before = self.allocated.len();
        self.allocated.retain(|&(start, _)| start != address);
        self.allocated.len() != before
    }
}

#[hle_export(lib = "coreinit", name = "OSGetAvailPhysAddrRange")]
fn os_get_avail_phys_addr_range(
    ctx: &mut HleContext<'_>,
    start: u32,
    size: u32,
) -> Result<(), HleError> {
    ctx.memory.write_u32(start, PHYS_RANGE_START)?;
    ctx.memory.write_u32(size, PHYS_RANGE_SIZE)?;
    Ok(())
}

/// Reserves `size` bytes of address space; a fixed `address` is not supported (nor in Cemu).
#[hle_export(lib = "coreinit", name = "OSAllocVirtAddr")]
fn os_alloc_virt_addr(ctx: &mut HleContext<'_>, address: u32, size: u32, align: u32) -> u32 {
    if address != 0 {
        log::warn!("OSAllocVirtAddr: fixed address {address:#010x} is not supported");
    }
    ctx.os.coreinit.virtual_ranges.allocate(size, align)
}

#[hle_export(lib = "coreinit", name = "OSFreeVirtAddr")]
fn os_free_virt_addr(ctx: &mut HleContext<'_>, address: u32) -> u32 {
    u32::from(ctx.os.coreinit.virtual_ranges.free(address))
}

/// Backs `[virtual_address, +size)` with memory. Returns 1 on success.
#[hle_export(lib = "coreinit", name = "OSMapMemory")]
fn os_map_memory(
    ctx: &mut HleContext<'_>,
    virtual_address: u32,
    _physical_address: u32,
    size: u32,
    _mode: u32,
) -> Result<u32, HleError> {
    if !VIRT_RANGE.contains(virtual_address) {
        return Ok(0);
    }
    // Mapped before (or part of the overlay arena): the memory is there already.
    if ctx.memory.is_mapped(virtual_address, size) {
        return Ok(1);
    }
    let region = Region::new("MAPPED", virtual_address, size.next_multiple_of(PAGE_SIZE));
    Ok(u32::from(ctx.memory.map(region).is_ok()))
}

#[hle_export(lib = "coreinit", name = "OSUnmapMemory")]
fn os_unmap_memory(_ctx: &mut HleContext<'_>, _virtual_address: u32, _size: u32) -> u32 {
    1
}

pub const EXPORTS: &[HleExport] = &[
    OS_GET_AVAIL_PHYS_ADDR_RANGE,
    OS_ALLOC_VIRT_ADDR,
    OS_FREE_VIRT_ADDR,
    OS_MAP_MEMORY,
    OS_UNMAP_MEMORY,
];

#[cfg(test)]
mod tests {
    use super::{PAGE_SIZE, VirtualRanges};

    /// Intent: virtual ranges are handed out page-aligned, without overlap, and reused once
    /// freed, as Cemu's first-fit search does.
    /// Pass: two ranges follow each other; freeing the first lets a third take its place.
    #[test]
    fn virtual_ranges_are_first_fit() {
        let mut ranges = VirtualRanges::default();
        let a = ranges.allocate(0x1000, 1);
        let b = ranges.allocate(0x1000, 1);
        assert_eq!(a, 0xA000_0000);
        assert_eq!(b, a + PAGE_SIZE);
        assert!(ranges.free(a));
        assert!(!ranges.free(a));
        assert_eq!(ranges.allocate(0x100, 1), a);
    }
}
