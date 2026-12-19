//! Port of `src/Cafe/HW/MMU/MMU.h` and `MMU.cpp`.
//!
//! The guest's 4 GiB address space is one host reservation starting at [`memory_base`];
//! a guest address is an offset into it. Ranges are committed when a title is mapped.
use crate::cafe::graphic_pack::graphic_pack2;
use crate::cemu::logging::cemu_logging::LogType;
use crate::util::mem_mapper::mem_mapper::{self, PagePermission};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};

/// `MPTR`: a guest address.
pub type MPTR = u32;
/// `PAddr`: a guest physical address.
pub type PAddr = u32;
/// `MPTR_NULL`
pub const MPTR_NULL: MPTR = 0;

/// `memory_base`: base of the reserved 4 GiB PowerPC address space.
static MEMORY_BASE: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());
/// `memory_elfCodeArena`
static MEMORY_ELF_CODE_ARENA: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());

/// `memory_base`
#[inline]
pub fn memory_base() -> *mut u8 {
    MEMORY_BASE.load(Ordering::Relaxed)
}

/// `enum class MMU_MEM_AREA_ID`
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MmuMemAreaId {
    CODE_LOW0,
    CODE_TRAMPOLINE,
    CODE_CAVE,
    CODE_MAIN,
    MEM2_DATA,
    FGBUCKET,
    TILING_APERATURE,
    OVERLAY,
    MAPABLE_SPACE,
    MEM1,
    RPLLOADER,
    SHAREDDATA,

    CPU_LC0,
    CPU_LC1,
    CPU_LC2,
    CPU_PER_CORE,

    CEMU_PRIVATE,
    IOSU_PRIVATE,
}

/// `struct MMURange`. The runtime fields are atomics so the ranges can be statics.
#[derive(Debug)]
pub struct MMURange {
    pub base_address: u32,
    /// initial size
    pub init_size: u32,
    pub name: &'static str,
    pub flags: u32,
    pub area_id: MmuMemAreaId,
    // runtime parameters
    size: AtomicU32,
    m_is_mapped: AtomicBool,
}

impl MMURange {
    /// `MFLAG::FLAG_OPTIONAL`: allocate only on explicit request
    pub const FLAG_OPTIONAL: u32 = 1_u32.wrapping_shl(0);
    /// `MFLAG::FLAG_MAP_EARLY`: map at Cemu launch, normally memory is mapped when a game is loaded
    pub const FLAG_MAP_EARLY: u32 = 1_u32.wrapping_shl(1);

    const fn new(
        base_address: u32,
        size: u32,
        area_id: MmuMemAreaId,
        name: &'static str,
        flags: u32,
    ) -> Self {
        Self {
            base_address,
            init_size: size,
            name,
            flags,
            area_id,
            size: AtomicU32::new(size),
            m_is_mapped: AtomicBool::new(false),
        }
    }

    /// `mapMem`
    pub fn map_mem(&self) {
        debug_assert!(!self.is_mapped());
        let ptr = unsafe { memory_base().add(self.base_address as usize) };
        if mem_mapper::allocate_memory(ptr, self.get_size() as usize, PagePermission::P_RW, true)
            .is_null()
        {
            // Cemu shows an error dialog and exits the process.
            panic!("Unable to allocate {} memory", self.name);
        }
        self.m_is_mapped.store(true, Ordering::Relaxed);
    }

    /// `unmapMem`
    pub fn unmap_mem(&self) {
        let ptr = unsafe { memory_base().add(self.base_address as usize) };
        mem_mapper::free_memory(ptr, self.get_size() as usize, true);
        self.m_is_mapped.store(false, Ordering::Relaxed);
    }

    /// `getPtr`
    pub fn get_ptr(&self) -> *mut u8 {
        debug_assert!(self.is_mapped());
        unsafe { memory_base().add(self.base_address as usize) }
    }

    /// `getBase`
    pub const fn get_base(&self) -> u32 {
        self.base_address
    }

    /// `resetConfig`: reset to initial parameters
    pub fn reset_config(&self) {
        self.size.store(self.init_size, Ordering::Relaxed);
    }

    /// `setEnd`
    pub fn set_end(&self, end_address: u32) {
        debug_assert!(!self.is_mapped());
        debug_assert!((end_address & 0xFFF) == 0);
        self.size.store(end_address.wrapping_sub(self.base_address), Ordering::Relaxed);
    }

    /// `getEnd`: returns offset of last byte + 1 (base + size)
    pub fn get_end(&self) -> u32 {
        self.base_address.wrapping_add(self.get_size())
    }

    /// `getSize`
    pub fn get_size(&self) -> u32 {
        self.size.load(Ordering::Relaxed)
    }

    /// `getInitSize`
    pub const fn get_init_size(&self) -> u32 {
        self.init_size
    }

    /// `getName`
    pub const fn get_name(&self) -> &'static str {
        self.name
    }

    /// `containsAddress`
    pub fn contains_address(&self, addr: u32) -> bool {
        addr >= self.get_base() && addr < self.get_end()
    }

    /// `isMapped`
    pub fn is_mapped(&self) -> bool {
        self.m_is_mapped.load(Ordering::Relaxed)
    }

    /// `isOptional`
    pub const fn is_optional(&self) -> bool {
        (self.flags & Self::FLAG_OPTIONAL) != 0
    }

    /// `isMappedEarly`
    pub const fn is_mapped_early(&self) -> bool {
        (self.flags & Self::FLAG_MAP_EARLY) != 0
    }
}

use MmuMemAreaId as Id;

/// code cave (Cemuhook)
pub static MMU_RANGE_LOW0: MMURange =
    MMURange::new(0x00010000, 0x000F0000, Id::CODE_LOW0, "CODE_LOW0", 0);
/// code area for trampolines and imports
pub static MMU_RANGE_TRAMPOLINE_AREA: MMURange =
    MMURange::new(0x00E00000, 0x00200000, Id::CODE_TRAMPOLINE, "TRAMPOLINE_AREA", 0);
/// code cave area (4MiB)
pub static MMU_RANGE_CODECAVE: MMURange =
    MMURange::new(0x01800000, 0x00400000, Id::CODE_CAVE, "CODECAVE", 0);
/// module text sections go here (0x02000000 to 0x10000000, 224MiB)
pub static MMU_RANGE_TEXT_AREA: MMURange =
    MMURange::new(0x02000000, 0x0C000000, Id::CODE_MAIN, "TEXT_AREA", 0);
/// Cemu-only, 28MiB
pub static MMU_RANGE_CEMU_AREA: MMURange =
    MMURange::new(0x0E000000, 0x01C00000, Id::CEMU_PRIVATE, "CEMU_AREA", MMURange::FLAG_MAP_EARLY);
/// Cemu-only, 4MiB
pub static MMU_RANGE_IOSU_AREA: MMURange =
    MMURange::new(0x0FC00000, 0x00400000, Id::IOSU_PRIVATE, "IOSU_AREA", MMURange::FLAG_MAP_EARLY);
/// main memory area (1GB)
pub static MMU_RANGE_MEM2: MMURange =
    MMURange::new(0x10000000, 0x40000000, Id::MEM2_DATA, "MEM2", 0);
/// has to be requested, 448MiB
pub static MMU_RANGE_OVERLAY_AREA: MMURange =
    MMURange::new(0xA0000000, 0x1C000000, Id::OVERLAY, "OVERLAY_AREA", MMURange::FLAG_OPTIONAL);
/// foreground bucket (64MiB)
pub static MMU_RANGE_FGBUCKET: MMURange =
    MMURange::new(0xE0000000, 0x04000000, Id::FGBUCKET, "FGBUCKET", 0);
/// tiling aperture
pub static MMU_RANGE_TILINGAPERTURE: MMURange =
    MMURange::new(0xE8000000, 0x02000000, Id::TILING_APERATURE, "TILINGAPERTURE", 0);
/// 32MiB
pub static MMU_RANGE_MEM1: MMURange = MMURange::new(0xF4000000, 0x02000000, Id::MEM1, "MEM1", 0);
/// shared with RPLLoader
pub static MMU_RANGE_RPLLOADER: MMURange =
    MMURange::new(0xF6000000, 0x02000000, Id::RPLLOADER, "RPLLOADER_AREA", 0);
/// 32MiB, Cemuhook accesses this memory region at boot
pub static MMU_RANGE_SHARED_AREA: MMURange =
    MMURange::new(0xF8000000, 0x02000000, Id::SHAREDDATA, "SHARED_AREA", MMURange::FLAG_MAP_EARLY);
/// locked L2 cache of core 0
pub static MMU_RANGE_CORE0_LC: MMURange =
    MMURange::new(0xFFC00000, 0x00005000, Id::CPU_LC0, "CORE0_LC", 0);
/// locked L2 cache of core 1
pub static MMU_RANGE_CORE1_LC: MMURange =
    MMURange::new(0xFFC40000, 0x00005000, Id::CPU_LC1, "CORE1_LC", 0);
/// locked L2 cache of core 2
pub static MMU_RANGE_CORE2_LC: MMURange =
    MMURange::new(0xFFC80000, 0x00005000, Id::CPU_LC2, "CORE2_LC", 0);
/// per-core memory. Project Zero writes a byte at 0xfffffffe, so it must be writable.
pub static MMU_RANGE_HIGHMEM: MMURange =
    MMURange::new(0xFFFFF000, 0x00001000, Id::CPU_PER_CORE, "PER-CORE", 0);

/// `g_mmuRanges`, in Cemu's construction order.
static G_MMU_RANGES: [&MMURange; 17] = [
    &MMU_RANGE_LOW0,
    &MMU_RANGE_TRAMPOLINE_AREA,
    &MMU_RANGE_CODECAVE,
    &MMU_RANGE_TEXT_AREA,
    &MMU_RANGE_CEMU_AREA,
    &MMU_RANGE_IOSU_AREA,
    &MMU_RANGE_MEM2,
    &MMU_RANGE_OVERLAY_AREA,
    &MMU_RANGE_FGBUCKET,
    &MMU_RANGE_TILINGAPERTURE,
    &MMU_RANGE_MEM1,
    &MMU_RANGE_RPLLOADER,
    &MMU_RANGE_SHARED_AREA,
    &MMU_RANGE_CORE0_LC,
    &MMU_RANGE_CORE1_LC,
    &MMU_RANGE_CORE2_LC,
    &MMU_RANGE_HIGHMEM,
];

pub const MEMORY_CODELOW0_ADDR: u32 = 0x00010000;
pub const MEMORY_CODELOW0_SIZE: u32 = 0x000F0000;
pub const MEMORY_CODE_TRAMPOLINE_AREA_ADDR: u32 = 0x00E00000;
pub const MEMORY_CODE_TRAMPOLINE_AREA_SIZE: u32 = 0x00200000;
pub const MEMORY_CODECAVEAREA_ADDR: u32 = 0x01800000;
pub const MEMORY_CODECAVEAREA_SIZE: u32 = 0x00400000;
pub const MEMORY_CODEAREA_ADDR: u32 = 0x02000000;
pub const MEMORY_CODEAREA_SIZE: u32 = 0x0E000000;
pub const MEMORY_DATA_AREA_ADDR: u32 = 0x10000000;
pub const MEMORY_DATA_AREA_SIZE: u32 = 0x40000000;
pub const MEMORY_FGBUCKET_AREA_ADDR: u32 = 0xE0000000;
pub const MEMORY_FGBUCKET_AREA_SIZE: u32 = 0x04000000;
pub const MEMORY_TILINGAPERTURE_AREA_ADDR: u32 = 0xE8000000;
pub const MEMORY_TILINGAPERTURE_AREA_SIZE: u32 = 0x02000000;
pub const MEMORY_OVERLAY_AREA_OFFSET: u32 = 0xA0000000;
pub const MEMORY_OVERLAY_AREA_SIZE: u32 = 448 * 1024 * 1024;
pub const MEMORY_MEM1_AREA_ADDR: u32 = 0xF4000000;
pub const MEMORY_MEM1_AREA_SIZE: u32 = 0x02000000;
pub const MEMORY_RPLLOADER_AREA_ADDR: u32 = 0xF6000000;
pub const MEMORY_RPLLOADER_AREA_SIZE: u32 = 0x02000000;
pub const MEMORY_SHAREDDATA_AREA_ADDR: u32 = 0xF8000000;
pub const MEMORY_SHAREDDATA_AREA_SIZE: u32 = 0x02000000;

/// `memory_getMMURanges`
pub fn memory_get_mmu_ranges() -> Vec<&'static MMURange> {
    G_MMU_RANGES.to_vec()
}

/// `memory_getMMURangeByAddress`
pub fn memory_get_mmu_range_by_address(address: MPTR) -> Option<&'static MMURange> {
    G_MMU_RANGES.iter().copied().find(|itr| address >= itr.get_base() && address < itr.get_end())
}

/// `memory_init`: reserve a continuous range of 4GB
pub fn memory_init() {
    if memory_base().is_null() {
        let base =
            mem_mapper::reserve_memory(std::ptr::null_mut(), 0x1_0000_0000, PagePermission::P_RW);
        // Cemu shows an error dialog and exits.
        assert!(!base.is_null(), "memory_init(): Unable to reserve 4GB of memory");
        MEMORY_BASE.store(base, Ordering::Relaxed);
    }
    for itr in G_MMU_RANGES {
        if itr.is_mapped_early() && !itr.is_mapped() {
            itr.map_mem();
        }
    }
}

/// `memory_mapForCurrentTitle`
pub fn memory_map_for_current_title() {
    for itr in G_MMU_RANGES {
        if !itr.is_mapped() {
            itr.reset_config();
        }
    }
    // expand ranges
    for mapping in graphic_pack2::get_active_ram_mappings() {
        let Some(mmu_range) = G_MMU_RANGES.iter().copied().find(|itr| itr.get_base() == mapping.0)
        else {
            cemu_log!(
                LogType::Force,
                "Graphic pack error: Unable to apply modified RAM mapping {:08x}-{:08x}. Start address must match one of the existing MMU ranges:",
                mapping.0,
                mapping.1
            );
            for itr in G_MMU_RANGES {
                if itr.is_mapped() {
                    continue;
                }
                cemu_log!(
                    LogType::Force,
                    "{:08x}-{:08x} ({})",
                    itr.get_base(),
                    itr.get_end(),
                    itr.get_name()
                );
            }
            continue;
        };
        // make sure the new range isn't overlapping with anything
        let mut is_overlapping = false;
        for itr in G_MMU_RANGES {
            if std::ptr::eq(itr, mmu_range) {
                continue;
            }
            if mapping.0 < itr.get_end() && mapping.1 > itr.get_base() {
                cemu_log!(
                    LogType::Force,
                    "Graphic pack error: Unable to apply modified memory range {:08x}-{:08x} since it is overlapping with {:08x}-{:08x} ({})",
                    mapping.0,
                    mapping.1,
                    itr.get_base(),
                    itr.get_end(),
                    itr.get_name()
                );
                is_overlapping = true;
            }
        }
        if is_overlapping {
            continue;
        }
        mmu_range.set_end(mapping.1);
    }

    for itr in G_MMU_RANGES {
        if !itr.is_optional() && !itr.is_mapped_early() {
            itr.map_mem();
        }
    }
}

/// `memory_unmapForCurrentTitle`
pub fn memory_unmap_for_current_title() {
    for itr in G_MMU_RANGES {
        if itr.is_mapped() && !itr.is_mapped_early() {
            itr.unmap_mem();
        }
    }
}

/// `memory_enableOverlayArena`
pub fn memory_enable_overlay_arena() {
    if MMU_RANGE_OVERLAY_AREA.is_mapped() {
        return;
    }
    MMU_RANGE_OVERLAY_AREA.map_mem();
}

/// `memory_enableHBLELFCodeArea`
pub fn memory_enable_hbl_elf_code_area() {
    if !MEMORY_ELF_CODE_ARENA.load(Ordering::Relaxed).is_null() {
        return;
    }
    let arena = mem_mapper::allocate_memory(
        unsafe { memory_base().add(0x0080_0000) },
        0x0080_0000,
        PagePermission::P_RW,
        true,
    );
    if arena.is_null() {
        cemu_log!(
            LogType::Force,
            "memory_enableHBLELFCodeArea(): Unable to allocate memory for ELF arena"
        );
    }
    MEMORY_ELF_CODE_ARENA.store(arena, Ordering::Relaxed);
}

/// `memory_isAddressRangeAccessible`
pub fn memory_is_address_range_accessible(virtual_address: MPTR, size: u32) -> bool {
    for itr in G_MMU_RANGES {
        if !itr.is_mapped() {
            continue;
        }
        if virtual_address >= itr.get_base() && virtual_address < itr.get_end() {
            let remaining_size = itr.get_end().wrapping_sub(virtual_address);
            return size <= remaining_size && itr.is_mapped();
        }
    }
    false
}

/// `memory_virtualToPhysical`: currently we map virtual to physical space 1:1
pub const fn memory_virtual_to_physical(virtual_offset: u32) -> u32 {
    virtual_offset
}

/// `memory_physicalToVirtual`: currently we map virtual to physical space 1:1
pub const fn memory_physical_to_virtual(physical_offset: u32) -> u32 {
    physical_offset
}

/// `memory_getPointerFromPhysicalOffset`
pub fn memory_get_pointer_from_physical_offset(physical_offset: u32) -> *mut u8 {
    unsafe { memory_base().add(physical_offset as usize) }
}

/// `memory_getVirtualOffsetFromPointer`
pub fn memory_get_virtual_offset_from_pointer(ptr: *const u8) -> u32 {
    if ptr.is_null() {
        return MPTR_NULL;
    }
    (ptr as usize).wrapping_sub(memory_base() as usize) as u32
}

/// `memory_getPointerFromVirtualOffset`
#[inline]
pub fn memory_get_pointer_from_virtual_offset(virtual_offset: u32) -> *mut u8 {
    unsafe { memory_base().add(virtual_offset as usize) }
}

/// `memory_getPointerFromVirtualOffsetAllowNull`
pub fn memory_get_pointer_from_virtual_offset_allow_null(virtual_offset: u32) -> *mut u8 {
    if virtual_offset == MPTR_NULL {
        return std::ptr::null_mut();
    }
    memory_get_pointer_from_virtual_offset(virtual_offset)
}

// write access

/// `memory_writeDouble`
pub fn memory_write_double(address: u32, vf: f64) {
    memory_write_u64(address, vf.to_bits());
}

/// `memory_writeFloat`
pub fn memory_write_float(address: u32, vf: f32) {
    memory_write_u32(address, vf.to_bits());
}

/// `memory_writeU32`
#[inline]
pub fn memory_write_u32(address: u32, v: u32) {
    unsafe {
        memory_get_pointer_from_virtual_offset(address).cast::<u32>().write_unaligned(v.to_be());
    }
}

/// `memory_writeU64`
#[inline]
pub fn memory_write_u64(address: u32, v: u64) {
    unsafe {
        memory_get_pointer_from_virtual_offset(address).cast::<u64>().write_unaligned(v.to_be());
    }
}

/// `memory_writeU16`
#[inline]
pub fn memory_write_u16(address: u32, v: u16) {
    unsafe {
        memory_get_pointer_from_virtual_offset(address).cast::<u16>().write_unaligned(v.to_be());
    }
}

/// `memory_writeU8`
#[inline]
pub fn memory_write_u8(address: u32, v: u8) {
    unsafe { memory_get_pointer_from_virtual_offset(address).write(v) }
}

// read access

/// `memory_readDouble`
pub fn memory_read_double(address: u32) -> f64 {
    f64::from_bits(memory_read_u64(address))
}

/// `memory_readFloat`
pub fn memory_read_float(address: u32) -> f32 {
    f32::from_bits(memory_read_u32(address))
}

/// `memory_readU64`
#[inline]
pub fn memory_read_u64(address: u32) -> u64 {
    u64::from_be(unsafe {
        memory_get_pointer_from_virtual_offset(address).cast::<u64>().read_unaligned()
    })
}

/// `memory_readU32`
#[inline]
pub fn memory_read_u32(address: u32) -> u32 {
    u32::from_be(unsafe {
        memory_get_pointer_from_virtual_offset(address).cast::<u32>().read_unaligned()
    })
}

/// `memory_readU16`
#[inline]
pub fn memory_read_u16(address: u32) -> u16 {
    u16::from_be(unsafe {
        memory_get_pointer_from_virtual_offset(address).cast::<u16>().read_unaligned()
    })
}

/// `memory_readU8`
#[inline]
pub fn memory_read_u8(address: u32) -> u8 {
    unsafe { memory_get_pointer_from_virtual_offset(address).read() }
}

/// `MMU::MMIOInterface`
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MMIOInterface {
    INTERFACE_0C000000,
    INTERFACE_0D000000,
}

/// `MMU::MMIOFuncWrite32`
pub type MMIOFuncWrite32 = fn(PAddr, u32);
/// `MMU::MMIOFuncWrite16`
pub type MMIOFuncWrite16 = fn(PAddr, u16);
/// `MMU::MMIOFuncRead32`
pub type MMIOFuncRead32 = fn(PAddr) -> u32;
/// `MMU::MMIOFuncRead16`
pub type MMIOFuncRead16 = fn(PAddr) -> u16;

/// `MMU::g_mmioHandler*`: MMIO access handlers, located in address region 0x0C000000 - 0x0E000000.
#[derive(Default)]
struct MmioHandlers {
    w32: HashMap<PAddr, MMIOFuncWrite32>,
    w16: HashMap<PAddr, MMIOFuncWrite16>,
    r32: HashMap<PAddr, MMIOFuncRead32>,
    r16: HashMap<PAddr, MMIOFuncRead16>,
}

static G_MMIO_HANDLERS: Mutex<Option<MmioHandlers>> = Mutex::new(None);

fn with_handlers<R>(f: impl FnOnce(&mut MmioHandlers) -> R) -> R {
    let mut guard = G_MMIO_HANDLERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(guard.get_or_insert_with(MmioHandlers::default))
}

/// `MMU::_MakeMMIOAddress`
const fn make_mmio_address(interface_location: MMIOInterface, relative_address: u32) -> PAddr {
    let addr = match interface_location {
        MMIOInterface::INTERFACE_0C000000 => 0x0C00_0000_u32,
        MMIOInterface::INTERFACE_0D000000 => 0x0D00_0000_u32,
    };
    addr.wrapping_add(relative_address)
}

/// `MMU::RegisterMMIO_W32`
pub fn register_mmio_w32(
    interface_location: MMIOInterface,
    relative_address: u32,
    ptr: MMIOFuncWrite32,
) {
    with_handlers(|h| {
        h.w32.entry(make_mmio_address(interface_location, relative_address)).or_insert(ptr);
    });
}

/// `MMU::RegisterMMIO_W16`
pub fn register_mmio_w16(
    interface_location: MMIOInterface,
    relative_address: u32,
    ptr: MMIOFuncWrite16,
) {
    with_handlers(|h| {
        h.w16.entry(make_mmio_address(interface_location, relative_address)).or_insert(ptr);
    });
}

/// `MMU::RegisterMMIO_R32`
pub fn register_mmio_r32(
    interface_location: MMIOInterface,
    relative_address: u32,
    ptr: MMIOFuncRead32,
) {
    with_handlers(|h| {
        h.r32.entry(make_mmio_address(interface_location, relative_address)).or_insert(ptr);
    });
}

/// `MMU::RegisterMMIO_R16`
pub fn register_mmio_r16(
    interface_location: MMIOInterface,
    relative_address: u32,
    ptr: MMIOFuncRead16,
) {
    with_handlers(|h| {
        h.r16.entry(make_mmio_address(interface_location, relative_address)).or_insert(ptr);
    });
}

/// `MMU::WriteMMIO_32`
pub fn write_mmio_32(address: PAddr, value: u32) {
    debug_assert!((address & 0x3) == 0);
    if let Some(f) = with_handlers(|h| h.w32.get(&address).copied()) {
        f(address, value);
    }
}

/// `MMU::WriteMMIO_16`
pub fn write_mmio_16(address: PAddr, value: u16) {
    debug_assert!((address & 0x1) == 0);
    if let Some(f) = with_handlers(|h| h.w16.get(&address).copied()) {
        f(address, value);
    }
}

/// `MMU::ReadMMIO_32`
pub fn read_mmio_32(address: PAddr) -> u32 {
    debug_assert!((address & 0x3) == 0);
    with_handlers(|h| h.r32.get(&address).copied()).map_or(0, |f| f(address))
}

/// `MMU::ReadMMIO_16`
pub fn read_mmio_16(address: PAddr) -> u16 {
    debug_assert!((address & 0x1) == 0);
    with_handlers(|h| h.r16.get(&address).copied()).map_or(0, |f| f(address))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_title_then_big_endian_access() {
        memory_init();
        memory_map_for_current_title();
        assert!(memory_is_address_range_accessible(0x1000_0000, 0x100));
        assert!(!memory_is_address_range_accessible(0xA000_0000, 4));
        memory_write_u32(0x1000_0000, 0x1234_5678);
        assert_eq!(memory_read_u8(0x1000_0000), 0x12);
        assert_eq!(memory_read_u16(0x1000_0002), 0x5678);
        memory_write_double(0x1000_0010, 1.5);
        assert_eq!(memory_read_u32(0x1000_0010), 0x3FF8_0000);
        assert_eq!(memory_read_double(0x1000_0010), 1.5);
        let ptr = memory_get_pointer_from_virtual_offset(0x1000_0000);
        assert_eq!(memory_get_virtual_offset_from_pointer(ptr), 0x1000_0000);
        assert_eq!(memory_get_mmu_range_by_address(0xF400_0000).map(|r| r.name), Some("MEM1"));
    }

    #[test]
    fn unregistered_mmio_reads_zero() {
        assert_eq!(read_mmio_32(0x0D00_0000), 0);
        register_mmio_r32(MMIOInterface::INTERFACE_0D000000, 0x10, |_| 7);
        assert_eq!(read_mmio_32(0x0D00_0010), 7);
    }
}
