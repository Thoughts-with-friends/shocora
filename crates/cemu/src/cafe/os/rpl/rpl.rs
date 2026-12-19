//! Port of `src/Cafe/OS/RPL/rpl.cpp` (in progress: header and section helpers).
use super::cos_module::{COSModule, GetCOSModules};
use super::rpl_structs::*;
use super::rpl_symbol_storage::{rplSymbolStorage_createJumpProxySymbol, rplSymbolStorage_store};
use crate::cafe::hw::espresso::recompiler::ppc_recompiler::{
    ppc_recompiler_allocate_range, ppc_recompiler_invalidate_range,
};
use crate::cafe::hw::mmu::mmu::{
    MEMORY_CODE_TRAMPOLINE_AREA_ADDR, MEMORY_CODE_TRAMPOLINE_AREA_SIZE, MEMORY_CODEAREA_ADDR,
    MEMORY_CODEAREA_SIZE, MEMORY_RPLLOADER_AREA_ADDR, MEMORY_RPLLOADER_AREA_SIZE, MPTR, MPTR_NULL,
    memory_base, memory_get_pointer_from_virtual_offset, memory_get_virtual_offset_from_pointer,
    memory_read_u32, memory_write_u8, memory_write_u32,
};
use crate::cafe::os::common::os_common::{osLib_getFunctionIndex, osLib_getPointer};
use crate::cafe::os::libs::coreinit::coreinit_init::OSAllocFromSystem;
use crate::cemu::logging::cemu_logging::LogType;
use crate::common::betype::{uint16be, uint32be};
use crate::util::chunked_heap::chunked_heap::{ChunkedFlatAllocator, VGenericHeap, VHeap};
use crate::util::crypto::crc32::crc32_calc;
use std::cell::UnsafeCell;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// A C++ global without a lock. Cemu's loader runs under its own callers' locks (or on one
/// thread); the port keeps that and does not add locking of its own.
pub struct CafeGlobal<T>(UnsafeCell<T>);

unsafe impl<T> Sync for CafeGlobal<T> {}
#[allow(clippy::non_send_fields_in_send_ty)]
unsafe impl<T> Send for CafeGlobal<T> {}

impl<T> CafeGlobal<T> {
    pub const fn new(v: T) -> Self {
        Self(UnsafeCell::new(v))
    }

    /// # Safety
    /// No other reference to the value may be alive.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn get(&self) -> &mut T {
        unsafe { &mut *self.0.get() }
    }
}

/// `class PPCCodeHeap : public VHeap`
pub struct PPCCodeHeap(pub VHeap);

impl PPCCodeHeap {
    pub fn new(heap_base: *mut u8, heap_size: u32) -> Self {
        Self(VHeap::new(heap_base, heap_size))
    }
}

impl VGenericHeap for PPCCodeHeap {
    fn alloc(&mut self, size: u32, alignment: u32) -> *mut u8 {
        self.0.alloc(size, alignment)
    }

    fn free(&mut self, addr: *mut u8) {
        let alloc_size = self.0.get_allocation_size_from_addr(addr);
        let ppc_addr = memory_get_virtual_offset_from_pointer(addr);
        ppc_recompiler_invalidate_range(ppc_addr, ppc_addr.wrapping_add(alloc_size));
        self.0.free(addr);
    }
}

/// `rplLoaderHeap_workarea`
pub static RPL_LOADER_HEAP_WORKAREA: LazyLock<CafeGlobal<VHeap>> =
    LazyLock::new(|| CafeGlobal::new(VHeap::new(std::ptr::null_mut(), MEMORY_RPLLOADER_AREA_SIZE)));
/// `rplLoaderHeap_lowerAreaCodeMem2`
pub static RPL_LOADER_HEAP_LOWER_AREA_CODE_MEM2: LazyLock<CafeGlobal<PPCCodeHeap>> =
    LazyLock::new(|| {
        CafeGlobal::new(PPCCodeHeap::new(std::ptr::null_mut(), MEMORY_CODE_TRAMPOLINE_AREA_SIZE))
    });
/// `rplLoaderHeap_codeArea2`
pub static RPL_LOADER_HEAP_CODE_AREA2: LazyLock<CafeGlobal<PPCCodeHeap>> =
    LazyLock::new(|| CafeGlobal::new(PPCCodeHeap::new(std::ptr::null_mut(), MEMORY_CODEAREA_SIZE)));
/// `g_heapTrampolineArea`
pub static G_HEAP_TRAMPOLINE_AREA: LazyLock<CafeGlobal<ChunkedFlatAllocator<{ 64 * 1024 }>>> =
    LazyLock::new(|| CafeGlobal::new(ChunkedFlatAllocator::default()));

/// `rplLoader_applicationHasMemoryControl`
pub static RPL_LOADER_APPLICATION_HAS_MEMORY_CONTROL: AtomicBool = AtomicBool::new(false);
/// `rplLoader_maxCodeAddress`: highest used code address
pub static RPL_LOADER_MAX_CODE_ADDRESS: AtomicU32 = AtomicU32::new(0);
/// `rplLoader_sdataAddr` (r13)
pub static RPL_LOADER_SDATA_ADDR: AtomicU32 = AtomicU32::new(0);
/// `rplLoader_sdata2Addr` (r2)
pub static RPL_LOADER_SDATA2_ADDR: AtomicU32 = AtomicU32::new(0);
/// `rplLoader_currentDataAllocatorAddr`
pub static RPL_LOADER_CURRENT_DATA_ALLOCATOR_ADDR: AtomicU32 = AtomicU32::new(0x10000000);

/// `RPLLoader_InitState`
pub fn RPLLoader_InitState() {
    unsafe {
        debug_assert!(!RPL_LOADER_HEAP_LOWER_AREA_CODE_MEM2.get().0.has_allocations());
        debug_assert!(!RPL_LOADER_HEAP_CODE_AREA2.get().0.has_allocations());
        debug_assert!(!RPL_LOADER_HEAP_WORKAREA.get().has_allocations());
        RPL_LOADER_HEAP_LOWER_AREA_CODE_MEM2.get().0.set_heap_base(
            memory_get_pointer_from_virtual_offset(MEMORY_CODE_TRAMPOLINE_AREA_ADDR),
        );
        RPL_LOADER_HEAP_CODE_AREA2
            .get()
            .0
            .set_heap_base(memory_get_pointer_from_virtual_offset(MEMORY_CODEAREA_ADDR));
        RPL_LOADER_HEAP_WORKAREA
            .get()
            .set_heap_base(memory_get_pointer_from_virtual_offset(MEMORY_RPLLOADER_AREA_ADDR));
        let lower: *mut PPCCodeHeap = RPL_LOADER_HEAP_LOWER_AREA_CODE_MEM2.get();
        G_HEAP_TRAMPOLINE_AREA.get().set_base_allocator(lower as *mut dyn VGenericHeap);
    }
    RPLLoader_UnloadAll();
}

/// `RPLLoader_AllocateTrampolineCodeSpace(RPLModule*, sint32)`
pub fn RPLLoader_AllocateTrampolineCodeSpaceFor(
    rpl_loader_context: Option<&mut RPLModule>,
    size: i32,
) -> *mut u8 {
    if let Some(rpl) = rpl_loader_context {
        // allocation owned by rpl
        return rpl.heapTrampolineArea.alloc(size as u32, 4);
    }
    // allocation owned by global context
    let area = unsafe { G_HEAP_TRAMPOLINE_AREA.get() };
    let result = area.alloc(size as u32, 4);
    let end = memory_get_virtual_offset_from_pointer(area.get_current_block_ptr())
        .wrapping_add(area.get_current_block_offset());
    RPL_LOADER_MAX_CODE_ADDRESS.fetch_max(end, Ordering::Relaxed);
    result
}

/// `RPLLoader_AllocateTrampolineCodeSpace(sint32)`
pub fn RPLLoader_AllocateTrampolineCodeSpace(size: i32) -> *mut u8 {
    RPLLoader_AllocateTrampolineCodeSpaceFor(None, size)
}

/// `RPLLoader_AllocateCodeSpace`
pub fn RPLLoader_AllocateCodeSpace(size: u32, alignment: u32) -> MPTR {
    // alignment must be a power of 2
    debug_assert!(alignment.is_power_of_two());
    let code_addr = memory_get_virtual_offset_from_pointer(unsafe {
        RPL_LOADER_HEAP_CODE_AREA2.get().alloc(size, alignment)
    });
    RPL_LOADER_MAX_CODE_ADDRESS.fetch_max(code_addr.wrapping_add(size), Ordering::Relaxed);
    ppc_recompiler_allocate_range(code_addr, size);
    code_addr
}

/// `RPLLoader_AllocateDataSpace` without application memory control (the `PPCCoreCallback`
/// path comes with the PPC callback port).
pub fn RPLLoader_AllocateDataSpace(_rpl: &mut RPLModule, size: u32, alignment: u32) -> u32 {
    assert!(
        !RPL_LOADER_APPLICATION_HAS_MEMORY_CONTROL.load(Ordering::Relaxed),
        "PPCCoreCallback(funcAlloc) is not ported yet"
    );
    let cur = RPL_LOADER_CURRENT_DATA_ALLOCATOR_ADDR.load(Ordering::Relaxed);
    let mem = cur.wrapping_add(alignment).wrapping_sub(1) & !alignment.wrapping_sub(1);
    RPL_LOADER_CURRENT_DATA_ALLOCATOR_ADDR.store(mem.wrapping_add(size), Ordering::Relaxed);
    mem
}

/// `RPLLoader_GetDataAllocatorAddr`
pub fn RPLLoader_GetDataAllocatorAddr() -> u32 {
    RPL_LOADER_CURRENT_DATA_ALLOCATOR_ADDR.load(Ordering::Relaxed).wrapping_add(0xFFF) & !0xFFF
}

/// `RPLLoader_GetMaxCodeOffset`
pub fn RPLLoader_GetMaxCodeOffset() -> u32 {
    RPL_LOADER_MAX_CODE_ADDRESS.load(Ordering::Relaxed)
}

/// `PPCASM_OPC_R_TEMPL_SIMM`
const fn ppcasm_opc_r_templ_simm(rD: u32, rA: u32, imm: u32) -> u32 {
    rD.wrapping_shl(21) | rA.wrapping_shl(16) | (imm & 0xFFFF)
}

/// `_generateTrampolineFarJump`: generates 32-bit jump. Modifies R11 and CTR
pub fn _generateTrampolineFarJump(rpl_loader_context: &mut RPLModule, dest_addr: MPTR) -> MPTR {
    if let Some(&t) = rpl_loader_context.trampolineMap.get(&dest_addr) {
        return t;
    }
    let trampoline_addr = memory_get_virtual_offset_from_pointer(
        RPLLoader_AllocateTrampolineCodeSpaceFor(Some(rpl_loader_context), 4 * 4),
    );
    let dest_addr_u32 = dest_addr;
    // ADDI R11, R0, ...
    let mut ppc_opcode = ppcasm_opc_r_templ_simm(11, 0, dest_addr_u32 & 0xFFFF);
    ppc_opcode |= 14_u32.wrapping_shl(26);
    memory_write_u32(trampoline_addr, ppc_opcode);
    // ADDIS R11, R11, ...<<16
    let ha = dest_addr_u32.wrapping_shr(16).wrapping_add(dest_addr_u32.wrapping_shr(15) & 1);
    ppc_opcode = ppcasm_opc_r_templ_simm(11, 11, ha & 0xFFFF);
    ppc_opcode |= 15_u32.wrapping_shl(26);
    memory_write_u32(trampoline_addr.wrapping_add(0x4), ppc_opcode);
    // MTCTR r11
    memory_write_u32(trampoline_addr.wrapping_add(0x8), 0x7D6903A6);
    // BCTR
    memory_write_u32(trampoline_addr.wrapping_add(0xC), 0x4E800420);
    // if the destination is a known symbol, create a proxy (duplicate) symbol at the jump
    rplSymbolStorage_createJumpProxySymbol(trampoline_addr, dest_addr);
    rpl_loader_context.trampolineMap.insert(dest_addr, trampoline_addr);
    trampoline_addr
}

#[inline]
fn write_u16be(addr: MPTR, v: u16) {
    let p = memory_get_pointer_from_virtual_offset(addr);
    unsafe { p.cast::<u16>().write_unaligned(v.to_be()) };
}

#[cfg(test)]
fn read_u16be(addr: MPTR) -> u16 {
    let p = memory_get_pointer_from_virtual_offset(addr);
    u16::from_be(unsafe { p.cast::<u16>().read_unaligned() })
}

/// `RPLLoader_ApplySingleReloc`
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn RPLLoader_ApplySingleReloc(
    rpl_loader_context: &mut RPLModule,
    _ukn_r3: u32,
    reloc_target_section_address: *mut u8,
    reloc_type: u32,
    _is_symbol_binding2: bool,
    reloc_offset: u32,
    reloc_addend: u32,
    symbol_address: u32,
    tls_module_index: i16,
) -> bool {
    let reloc_target_section_mptr =
        memory_get_virtual_offset_from_pointer(reloc_target_section_address);
    let reloc_addr_mptr = reloc_target_section_mptr.wrapping_add(reloc_offset);
    let reloc_dest_addr = symbol_address.wrapping_add(reloc_addend);

    match reloc_type {
        RPL_RELOC_HA16 => {
            let mut p = reloc_dest_addr.wrapping_shr(16);
            p = p.wrapping_add(reloc_dest_addr.wrapping_shr(15) & 1);
            write_u16be(reloc_addr_mptr, p as u16);
        }
        RPL_RELOC_LO16 => write_u16be(reloc_addr_mptr, reloc_dest_addr as u16),
        RPL_RELOC_HI16 => write_u16be(reloc_addr_mptr, reloc_dest_addr.wrapping_shr(16) as u16),
        RPL_RELOC_REL24 => {
            // todo - effect of isSymbolBinding2?
            let mut opc = memory_read_u32(reloc_addr_mptr);
            let jump_distance = reloc_dest_addr.wrapping_sub(reloc_addr_mptr);
            if jump_distance.wrapping_shr(25) != 0 && jump_distance.wrapping_shr(25) != 0x7F {
                // can't reach with 24bit jump, use trampoline + absolute branch
                let trampoline_addr =
                    _generateTrampolineFarJump(rpl_loader_context, reloc_dest_addr);
                // make absolute branch
                debug_assert!(opc.wrapping_shr(26) == 18); // should be B/BL instruction
                opc &= !0x03fffffc;
                opc |= trampoline_addr & 0x3FFFFFC;
                // absolute jump
                opc |= 1_u32.wrapping_shl(1);
            } else {
                // within range, update jump opcode
                if (jump_distance & 3) != 0 {
                    cemu_log!(LogType::Force, "RPL-Loader: Encountered unaligned RPL_RELOC_REL24");
                }
                opc &= !0x03fffffc;
                opc |= jump_distance & 0x03fffffc;
            }
            memory_write_u32(reloc_addr_mptr, opc);
        }
        RPL_RELOC_REL14 => {
            // seen in Your Shape: Fitness Evolved
            // todo - effect of isSymbolBinding2?
            let mut opc = memory_read_u32(reloc_addr_mptr);
            let jump_distance = reloc_dest_addr.wrapping_sub(reloc_addr_mptr);
            if (jump_distance & !0x7fff) != 0xFFFF8000 && (jump_distance & !0x7fff) != 0 {
                debug_assert!(false);
            } else {
                // within range, update jump opcode
                if (jump_distance & 3) != 0 {
                    cemu_log!(LogType::Force, "RPL-Loader: Encountered unaligned RPL_RELOC_REL14");
                }
                opc &= !0xfffc;
                opc |= jump_distance & 0xfffc;
                memory_write_u32(reloc_addr_mptr, opc);
            }
        }
        RPL_RELOC_ADDR32 => memory_write_u32(reloc_addr_mptr, reloc_dest_addr),
        // patch tls_index.moduleIndex
        R_PPC_DTPMOD32 => memory_write_u32(reloc_addr_mptr, i32::from(tls_module_index) as u32),
        // patch tls_index.size
        R_PPC_DTPREL32 => memory_write_u32(reloc_addr_mptr, reloc_dest_addr),
        R_PPC_REL16_HA => {
            // used by WUT
            let rel_addr = reloc_dest_addr.wrapping_sub(reloc_addr_mptr);
            let mut p = rel_addr.wrapping_shr(16);
            p = p.wrapping_add(rel_addr.wrapping_shr(15) & 1);
            write_u16be(reloc_addr_mptr, p as u16);
        }
        R_PPC_REL16_HI => {
            // used by WUT
            let rel_addr = reloc_dest_addr.wrapping_sub(reloc_addr_mptr);
            write_u16be(reloc_addr_mptr, rel_addr.wrapping_shr(16) as u16);
        }
        R_PPC_REL16_LO => {
            // used by WUT
            let rel_addr = reloc_dest_addr.wrapping_sub(reloc_addr_mptr);
            write_u16be(reloc_addr_mptr, (rel_addr & 0xFFFF) as u16);
        }
        // SDATA reloc
        0x6D => {
            let opc = memory_read_u32(reloc_addr_mptr);
            let register_index = opc.wrapping_shr(16) & 0x1F;
            let destination = reloc_dest_addr;
            let base = match register_index {
                2 => RPL_LOADER_SDATA2_ADDR.load(Ordering::Relaxed),
                13 => RPL_LOADER_SDATA_ADDR.load(Ordering::Relaxed),
                _ => {
                    cemu_log!(
                        LogType::Force,
                        "RPLLoader: sdata reloc uses register other than r2/r13"
                    );
                    panic!("RPLLoader: sdata reloc uses register other than r2/r13");
                }
            };
            let offset = destination.wrapping_sub(base);
            let new_opc = (opc & 0xffe00000) | (offset & 0xffff) | register_index.wrapping_shl(16);
            memory_write_u32(reloc_addr_mptr, new_opc);
        }
        // Cemu also has branches for 0xFB and 0xFD ("relative offset - high / low"). They are
        // R_PPC_REL16_HA and R_PPC_REL16_LO, which the branches above already take, so Cemu
        // never reaches them.
        _ => {
            cemu_log!(LogType::Force, "RPLLoader: Unsupported reloc type 0x{:02x}", reloc_type);
            // unknown reloc type
            debug_assert!(false);
        }
    }
    true
}

/// `RPLLoader_CheckBounds`
pub fn RPLLoader_CheckBounds(rpl_loader_context: &RPLModule, offset: u32, size: u32) -> bool {
    // reject excessively large offset or size values (must be <=500MB each)
    if offset > 1024 * 1024 * 500 || size > 1024 * 1024 * 500 {
        cemu_log!(
            LogType::Force,
            "RPLLoader: Failed a bounds check. Offset = {:0x} Size = {:0x}",
            offset,
            size
        );
        return false;
    }
    // both are at most 500MB, so the sum fits
    offset.wrapping_add(size) as usize <= rpl_loader_context.RPLRawData.1
}

/// `RPLLoader_ProcessHeaders`. `rplData` stays owned by the caller, as in Cemu.
///
/// # Safety
/// `rplData` must point to `rplSize` readable bytes that outlive the returned module.
pub unsafe fn RPLLoader_ProcessHeaders(
    moduleName: &str,
    rplData: *mut u8,
    rplSize: u32,
) -> Option<Box<RPLModule>> {
    let size = rplSize as usize;
    if size < size_of::<RPLFileHeader>() {
        return None;
    }
    // SAFETY: the caller hands in rplSize readable bytes, at least one header
    let rplHeader: RPLFileHeader =
        unsafe { std::ptr::read_unaligned(rplData.cast::<RPLFileHeader>()) };
    if rplHeader.version04 != 0x01
        || rplHeader.ukn05 != 0x02
        || rplHeader.magic2_0 != 0xCA
        || rplHeader.magic2_1 != 0xFE
        || rplHeader.ukn06 > 1
        || rplHeader.ukn12.value() != 0x14
        || rplHeader.ukn14.value() != 0x01
        || rplHeader.sectionTableEntryCount.value() < 2
    {
        // RPL must end with two sections: CRCS + FILEINFO
        return None;
    }
    // setup RPL info struct
    let mut ctx = Box::<RPLModule>::default();
    ctx.RPLRawData = (rplData, size);
    unsafe {
        let lower: *mut PPCCodeHeap = RPL_LOADER_HEAP_LOWER_AREA_CODE_MEM2.get();
        ctx.heapTrampolineArea.set_base_allocator(lower as *mut dyn VGenericHeap);
    }
    // load section table
    assert_eq!(
        usize::from(rplHeader.sectionTableEntrySize.value()),
        size_of::<RPLFileSectionEntry>(),
        "unsupported entry size"
    );
    let sectionCount = usize::from(rplHeader.sectionTableEntryCount.value());
    let sectionTableSize = u32::from(rplHeader.sectionTableEntrySize.value())
        .wrapping_mul(u32::from(rplHeader.sectionTableEntryCount.value()));
    let tableOffset = rplHeader.sectionTableOffset.value();
    if !RPLLoader_CheckBounds(&ctx, tableOffset, sectionTableSize) {
        cemu_log_debug!(LogType::Force, "RPLLoader: Section table out of bounds");
        return None;
    }
    ctx.sectionTable = (0..sectionCount)
        .map(|i| {
            let off = (tableOffset as usize)
                .wrapping_add(i.wrapping_mul(size_of::<RPLFileSectionEntry>()));
            // SAFETY: bounds checked above
            unsafe { std::ptr::read_unaligned(rplData.add(off).cast::<RPLFileSectionEntry>()) }
        })
        .collect();
    // copy rpl header
    ctx.rplHeader = rplHeader;
    let last = sectionCount.wrapping_sub(1);
    let crcIndex = sectionCount.wrapping_sub(2);
    // verify that section n-1 is FILEINFO
    let fileinfoSection = ctx.sectionTable[last];
    let fiOffset = fileinfoSection.fileOffset.value();
    if fiOffset == 0 || fiOffset >= rplSize || fileinfoSection.r#type.value() != SHT_RPL_FILEINFO {
        cemu_log_debug!(LogType::Force, "RPLLoader: Last section not FILEINFO");
        return None;
    }
    // verify that section n-2 is CRCs
    let crcSection = ctx.sectionTable[crcIndex];
    let crcOffset = crcSection.fileOffset.value();
    if crcOffset == 0 || crcOffset >= rplSize || crcSection.r#type.value() != SHT_RPL_CRCS {
        cemu_log_debug!(LogType::Force, "RPLLoader: The section before FILEINFO must be CRCs");
    }
    // load FILEINFO section
    let fiSize = fileinfoSection.sectionSize.value();
    if (fiSize as usize) < size_of::<RPLFileInfoData>() {
        cemu_log!(LogType::Force, "RPLLoader: FILEINFO section size is below expected size");
        return None;
    }
    // read RPL mapping info
    if u64::from(fiOffset).wrapping_add(u64::from(fiSize)) > u64::from(rplSize) {
        cemu_log!(LogType::Force, "RPLLoader: FILEINFO section outside of RPL file bounds");
        return None;
    }
    // SAFETY: inside rplData, checked above
    ctx.sectionData_fileInfo =
        unsafe { std::slice::from_raw_parts(rplData.add(fiOffset as usize), fiSize as usize) }
            .to_vec();
    // SAFETY: the vector holds at least size_of::<RPLFileInfoData>() bytes
    let fileInfo: RPLFileInfoData = unsafe {
        std::ptr::read_unaligned(ctx.sectionData_fileInfo.as_ptr().cast::<RPLFileInfoData>())
    };
    if fileInfo.fileInfoMagic.value() != 0xCAFE0402 {
        cemu_log!(LogType::Force, "RPLLoader: Invalid FILEINFO magic");
        return None;
    }
    // process FILEINFO
    ctx.fileInfo.textRegionSize = fileInfo.textRegionSize.value();
    ctx.fileInfo.dataRegionSize = fileInfo.dataRegionSize.value();
    ctx.fileInfo.baseAlign = fileInfo.baseAlign.value();
    ctx.fileInfo.ukn14 = fileInfo.ukn14.value();
    ctx.fileInfo.trampolineAdjustment = fileInfo.trampolineAdjustment.value();
    ctx.fileInfo.ukn4C = fileInfo.ukn4C.value();
    ctx.fileInfo.tlsModuleIndex = fileInfo.tlsModuleIndex.value();
    ctx.fileInfo.sdataBase1 = fileInfo.sdataBase1.value();
    ctx.fileInfo.sdataBase2 = fileInfo.sdataBase2.value();
    ctx.fileInfo.flags = fileInfo.flags.value();

    // init section address table
    ctx.sectionAddressTable =
        (0..sectionCount).map(|_| RPLSectionAddressEntry { ptr: std::ptr::null_mut() }).collect();
    // init modulename
    ctx.moduleName = moduleName.to_owned();
    let fileName = format!("{moduleName}{}", if ctx.is_rpx() { ".rpx" } else { ".rpl" });
    // allocate modulename in PPC memory
    let nameLen = u32::try_from(fileName.len()).unwrap_or(u32::MAX).wrapping_add(1);
    ctx.ppcName = OSAllocFromSystem(nameLen, 4);
    // SAFETY: nameLen bytes were just allocated in guest memory
    unsafe {
        let dst = memory_get_pointer_from_virtual_offset(ctx.ppcName);
        std::ptr::copy_nonoverlapping(fileName.as_ptr(), dst, fileName.len());
        dst.add(fileName.len()).write(0);
    }

    // load CRC section
    let mut crcSectionSize = crcSection.sectionSize.value();
    let crcTableExpectedSize = u32::try_from(sectionCount.wrapping_mul(4)).unwrap_or(u32::MAX);
    if !RPLLoader_CheckBounds(&ctx, crcOffset, crcTableExpectedSize) {
        cemu_log!(LogType::Force, "RPLLoader: CRC section outside of RPL file bounds");
        crcSectionSize = 0;
        ctx.sectionTable[crcIndex].sectionSize.set(0);
    } else if crcSectionSize < crcTableExpectedSize {
        cemu_log!(
            LogType::Force,
            "RPLLoader: CRC section size (0x{:x}) less than required (0x{:x})",
            crcSectionSize,
            crcTableExpectedSize
        );
    } else if crcSectionSize != crcTableExpectedSize {
        cemu_log!(
            LogType::Force,
            "RPLLoader: CRC section size (0x{:x}) does not match expected size (0x{:x})",
            crcSectionSize,
            crcTableExpectedSize
        );
    }
    // how many CRCs are actually stored
    let mut storedCRCCount = (crcSectionSize / 4) as usize;
    if storedCRCCount != sectionCount {
        cemu_log!(
            LogType::Force,
            "RPL stores a different amount of section CRCs than it has sections"
        );
        storedCRCCount = storedCRCCount.min(sectionCount);
    }
    ctx.crcTable = vec![0; sectionCount];
    for (i, slot) in ctx.crcTable.iter_mut().take(storedCRCCount).enumerate() {
        let off = (crcOffset as usize).wrapping_add(i.wrapping_mul(4));
        // SAFETY: Cemu reads storedCRCCount words from the CRC section; for an out of bounds
        // section the count is 0
        let v = unsafe { std::ptr::read_unaligned(rplData.add(off).cast::<uint32be>()) };
        *slot = v.value();
    }

    // verify CRC of FILEINFO section
    let crcCalcFileinfo = crc32_calc(0, &ctx.sectionData_fileInfo);
    let crcFileinfo = ctx.get_section_crc(last);
    if crcCalcFileinfo != crcFileinfo {
        cemu_log!(
            LogType::Force,
            "RPLLoader: FILEINFO section has CRC mismatch - Calculated: {:08x} Actual: {:08x}",
            crcCalcFileinfo,
            crcFileinfo
        );
    }
    ctx.sectionAddressTable[last].ptr = ctx.sectionData_fileInfo.as_mut_ptr();
    ctx.sectionAddressTable[crcIndex].ptr = std::ptr::null_mut();
    Some(ctx)
}

/// `RPLLoader_GetSection`
pub fn RPLLoader_GetSection(
    rpl_loader_context: &mut RPLModule,
    section_index: i32,
) -> Option<&mut RPLFileSectionEntry> {
    if section_index < 0 || section_index as usize >= rpl_loader_context.sectionTable.len() {
        cemu_log!(LogType::Force, "RPLLoader: Section index out of bounds");
        rpl_loader_context.hasError = true;
        return None;
    }
    Some(&mut rpl_loader_context.sectionTable[section_index as usize])
}

/// The raw RPL bytes (`RPLRawData`).
fn raw_data(rpl: &RPLModule) -> &[u8] {
    if rpl.RPLRawData.0.is_null() {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(rpl.RPLRawData.0, rpl.RPLRawData.1) }
}

/// `RPLLoader_LoadUncompressedSection`: `RPLUncompressedSection::sectionData`
pub fn RPLLoader_LoadUncompressedSection(
    rpl_loader_context: &mut RPLModule,
    section_index: i32,
) -> Option<Vec<u8>> {
    let section = *RPLLoader_GetSection(rpl_loader_context, section_index)?;

    if section.r#type.value() == 0x8 {
        return Some(vec![0; section.sectionSize.value() as usize]);
    }

    // check if raw size does not exceed bounds of rpl
    if !RPLLoader_CheckBounds(
        rpl_loader_context,
        section.fileOffset.value(),
        section.sectionSize.value(),
    ) {
        // BSS
        cemu_log!(
            LogType::Force,
            "RPLLoader: Raw data for section {} exceeds bounds of RPL file",
            section_index
        );
        rpl_loader_context.hasError = true;
        return None;
    }

    let section_flags = section.flags.value();
    let file_offset = section.fileOffset.value() as usize;
    let section_size = section.sectionSize.value() as usize;
    if (section_flags & SHF_RPL_COMPRESSED) != 0 {
        // decompress
        if !RPLLoader_CheckBounds(rpl_loader_context, section.fileOffset.value(), 4) {
            cemu_log!(
                LogType::Force,
                "RPLLoader: Uncompressed data of section {} is too large",
                section_index
            );
            rpl_loader_context.hasError = true;
            return None;
        }
        let raw = raw_data(rpl_loader_context);
        let uncompressed_size = u32::from_be_bytes(
            raw[file_offset..file_offset.wrapping_add(4)].try_into().unwrap_or([0; 4]),
        );
        // sections bigger than 1GB not allowed
        if uncompressed_size >= 1024 * 1024 * 1024 {
            cemu_log!(
                LogType::Force,
                "RPLLoader: Uncompressed data of section {} is too large",
                section_index
            );
            rpl_loader_context.hasError = true;
            return None;
        }
        // zlib: inflate(Z_FULL_FLUSH), then all input consumed and the output exactly full
        let input = raw
            .get(file_offset.wrapping_add(4)..file_offset.wrapping_add(section_size))
            .unwrap_or(&[]);
        let (section_data, ok) = inflate_exact(input, uncompressed_size);
        if !ok {
            cemu_log!(
                LogType::Force,
                "RPLLoader: Error while inflating data for section {}",
                section_index
            );
            rpl_loader_context.hasError = true;
            return None;
        }
        Some(section_data)
    } else {
        // no decompression
        let raw = raw_data(rpl_loader_context);
        Some(raw[file_offset..file_offset.wrapping_add(section_size)].to_vec())
    }
}

/// `RPLMappingRegion`
#[derive(Clone, Copy, Default, Debug)]
pub struct RPLMappingRegion {
    pub baseAddress: MPTR,
    pub endAddress: u32,
    /// used to verify endAddress
    pub calcEndAddress: u32,
}

pub const RPL_MAPPING_REGION_DATA: usize = 0;
pub const RPL_MAPPING_REGION_LOADERINFO: usize = 1;
pub const RPL_MAPPING_REGION_TEXT: usize = 2;
pub const RPL_MAPPING_REGION_TEMP: usize = 3;

/// `RPLLoader_AllocWorkarea`: returns the allocation and its size (rounded up to 32 bytes).
pub fn RPLLoader_AllocWorkarea(size: u32, alignment: u32) -> (*mut u8, u32) {
    let size = size.wrapping_add(31) & !31;
    let alloc_addr = unsafe { RPL_LOADER_HEAP_WORKAREA.get().alloc(size, alignment) };
    assert!(!alloc_addr.is_null());
    unsafe { std::ptr::write_bytes(alloc_addr, 0, size as usize) };
    (alloc_addr, size)
}

/// `RPLLoader_FreeWorkarea`
pub fn RPLLoader_FreeWorkarea(alloc_addr: *mut u8) {
    unsafe { RPL_LOADER_HEAP_WORKAREA.get().free(alloc_addr) };
}

/// `RPLLoader_LoadSingleSection`
pub fn RPLLoader_LoadSingleSection(
    rpl_loader_context: &mut RPLModule,
    section_index: i32,
    region_mapping_info: &RPLMappingRegion,
    mapped_address: MPTR,
) -> bool {
    let Some(section) = RPLLoader_GetSection(rpl_loader_context, section_index).copied() else {
        return false;
    };
    let mapping_offset =
        section.virtualAddress.value().wrapping_sub(region_mapping_info.baseAddress);
    if mapping_offset >= 0x10000000 {
        cemu_log_debug!(
            LogType::Force,
            "Suspicious section mapping offset: 0x{:08x}",
            mapping_offset
        );
    }
    let section_address = mapped_address.wrapping_add(mapping_offset);

    rpl_loader_context.sectionAddressTable[section_index as usize].ptr =
        memory_get_pointer_from_virtual_offset(section_address);
    // extract section
    let Some(uncompressed) = RPLLoader_LoadUncompressedSection(rpl_loader_context, section_index)
    else {
        rpl_loader_context.hasError = true;
        return false;
    };

    // copy to mapped address
    let vaddr = section.virtualAddress.value();
    let end = u64::from(vaddr).wrapping_add(uncompressed.len() as u64);
    if vaddr < region_mapping_info.baseAddress || end > u64::from(region_mapping_info.endAddress) {
        cemu_log!(
            LogType::Force,
            "RPLLoader: Section {} (0x{:08x} to 0x{:08x}) is not fully contained in it's bounding region (0x{:08x} to 0x{:08x})",
            section_index,
            vaddr,
            end,
            region_mapping_info.baseAddress,
            region_mapping_info.endAddress
        );
    }
    let section_address_ptr = memory_get_pointer_from_virtual_offset(section_address);
    unsafe {
        std::ptr::copy_nonoverlapping(
            uncompressed.as_ptr(),
            section_address_ptr,
            uncompressed.len(),
        );
    }

    // update size in section (todo - use separate field)
    if uncompressed.len() < section.sectionSize.value() as usize {
        cemu_log!(
            LogType::Force,
            "RPLLoader: Section {} uncompresses to {} bytes but sectionSize is {}",
            section_index,
            uncompressed.len(),
            section.sectionSize.value()
        );
    }
    rpl_loader_context.sectionTable[section_index as usize]
        .sectionSize
        .set(uncompressed.len() as u32);
    true
}

/// `RPLLoader_LoadSections`
#[allow(clippy::too_many_lines)]
pub fn RPLLoader_LoadSections(_a_proc_id: i32, rpl_loader_context: &mut RPLModule) -> bool {
    let mut region_mapping_table = [RPLMappingRegion::default(); 4];
    for r in &mut region_mapping_table {
        r.baseAddress = 0xFFFFFFFF;
    }
    for section in &rpl_loader_context.sectionTable {
        let section_type = section.r#type.value();
        let section_flags = section.flags.value();
        let section_virtual_addr = section.virtualAddress.value();
        let section_file_offset = section.fileOffset.value();
        let section_size = section.sectionSize.value();
        if section_size == 0 || section_type == SHT_RPL_CRCS || section_type == SHT_RPL_FILEINFO {
            continue;
        }
        // SHT_RPL_IMPORTS is not skipped: the official loader seems to skip these, leading to
        // incorrect boundary calculations
        if (section_flags & 2) == 0 {
            let end_file_offset = section_file_offset.wrapping_add(section_size);
            let temp = &mut region_mapping_table[RPL_MAPPING_REGION_TEMP];
            temp.baseAddress = temp.baseAddress.min(section_file_offset);
            temp.endAddress = temp.endAddress.max(end_file_offset);
            continue;
        }
        let region = if (section_flags & 4) != 0
            && section_type != SHT_RPL_EXPORTS
            && section_type != SHT_RPL_IMPORTS
        {
            RPL_MAPPING_REGION_TEXT
        } else if (section_flags & 1) != 0 {
            RPL_MAPPING_REGION_DATA
        } else {
            RPL_MAPPING_REGION_LOADERINFO
        };
        let r = &mut region_mapping_table[region];
        r.baseAddress = r.baseAddress.min(section_virtual_addr);
    }
    for r in &mut region_mapping_table {
        if r.baseAddress == 0xFFFFFFFF {
            r.baseAddress = 0;
        }
    }
    let fi = rpl_loader_context.fileInfo;
    region_mapping_table[RPL_MAPPING_REGION_TEXT].endAddress = region_mapping_table
        [RPL_MAPPING_REGION_TEXT]
        .baseAddress
        .wrapping_add(fi.textRegionSize)
        .wrapping_sub(fi.trampolineAdjustment);
    region_mapping_table[RPL_MAPPING_REGION_DATA].endAddress =
        region_mapping_table[RPL_MAPPING_REGION_DATA].baseAddress.wrapping_add(fi.dataRegionSize);
    region_mapping_table[RPL_MAPPING_REGION_LOADERINFO].endAddress = region_mapping_table
        [RPL_MAPPING_REGION_LOADERINFO]
        .baseAddress
        .wrapping_add(fi.ukn14)
        .wrapping_sub(fi.ukn4C);

    // calculate region size
    let size_of = |r: &RPLMappingRegion| r.endAddress.wrapping_sub(r.baseAddress);
    let region_data_size = size_of(&region_mapping_table[RPL_MAPPING_REGION_DATA]);
    let region_loaderinfo_size = size_of(&region_mapping_table[RPL_MAPPING_REGION_LOADERINFO]);
    let region_text_size = size_of(&region_mapping_table[RPL_MAPPING_REGION_TEXT]);

    rpl_loader_context.regionMappingBase_data =
        RPLLoader_AllocateDataSpace(rpl_loader_context, region_data_size, 0x1000);
    rpl_loader_context.regionMappingBase_loaderInfo =
        RPLLoader_AllocateDataSpace(rpl_loader_context, region_loaderinfo_size, 0x1000);
    let text_alloc = region_text_size.wrapping_add(0x1000);
    rpl_loader_context.regionMappingBase_text = memory_get_virtual_offset_from_pointer(unsafe {
        RPL_LOADER_HEAP_CODE_AREA2.get().alloc(text_alloc, 0x1000)
    });
    RPL_LOADER_MAX_CODE_ADDRESS.fetch_max(
        rpl_loader_context.regionMappingBase_text.wrapping_add(text_alloc),
        Ordering::Relaxed,
    );
    ppc_recompiler_allocate_range(rpl_loader_context.regionMappingBase_text, text_alloc);

    // workaround for DKC Tropical Freeze
    if rpl_loader_context.moduleName == "rs10_production" {
        // allocate additional 12MB of unused data to get below a size of 0x3E200000 for the main
        // ExpHeap, otherwise the game will assume it's running on a Devkit unit with 2GB of RAM
        // and subtract 1GB from available space
        RPLLoader_AllocateDataSpace(rpl_loader_context, 12 * 1024 * 1024, 0x1000);
    }
    // set region sizes
    rpl_loader_context.regionSize_data = region_data_size;
    rpl_loader_context.regionSize_loaderInfo = region_loaderinfo_size;
    rpl_loader_context.regionSize_text = region_text_size;

    // set original base addresses
    rpl_loader_context.regionOrigAddr_text =
        region_mapping_table[RPL_MAPPING_REGION_TEXT].baseAddress;
    rpl_loader_context.regionOrigAddr_data =
        region_mapping_table[RPL_MAPPING_REGION_DATA].baseAddress;

    let count = rpl_loader_context.sectionTable.len();
    let unloaded = |rpl: &RPLModule, i: usize| {
        rpl.sectionTable[i].sectionSize.value() != 0 && rpl.sectionAddressTable[i].ptr.is_null()
    };

    // load data sections
    for i in 0..count {
        let flags = rpl_loader_context.sectionTable[i].flags.value();
        if !unloaded(rpl_loader_context, i) || (flags & 2) == 0 || (flags & 1) == 0 {
            continue;
        }
        let base = rpl_loader_context.regionMappingBase_data;
        RPLLoader_LoadSingleSection(
            rpl_loader_context,
            i as i32,
            &region_mapping_table[RPL_MAPPING_REGION_DATA],
            base,
        );
    }
    // load loaderinfo sections
    for i in 0..count {
        let section_type = rpl_loader_context.sectionTable[i].r#type.value();
        let flags = rpl_loader_context.sectionTable[i].flags.value();
        if !unloaded(rpl_loader_context, i) || (flags & 2) == 0 {
            continue;
        }
        if section_type != SHT_RPL_EXPORTS && section_type != SHT_RPL_IMPORTS && (flags & 5) != 0 {
            continue;
        }
        let base = rpl_loader_context.regionMappingBase_loaderInfo;
        RPLLoader_LoadSingleSection(
            rpl_loader_context,
            i as i32,
            &region_mapping_table[RPL_MAPPING_REGION_LOADERINFO],
            base,
        );
        if section_type == SHT_RPL_EXPORTS {
            let section_address = rpl_loader_context.sectionAddressTable[i].ptr;
            let count = u32::from_be(unsafe { section_address.cast::<u32>().read_unaligned() });
            let data = unsafe { section_address.add(8) }.cast::<RPLFileExportTableEntry>();
            if (flags & 4) != 0 {
                rpl_loader_context.exportFCount = count;
                rpl_loader_context.exportFDataPtr = data;
            } else {
                rpl_loader_context.exportDCount = count;
                rpl_loader_context.exportDDataPtr = data;
            }
        }
    }
    // load text sections
    // leave some space for trampolines before the code section begins
    let text_section_mapped_base =
        rpl_loader_context.regionMappingBase_text.wrapping_add(fi.trampolineAdjustment);
    for i in 0..count {
        let section_type = rpl_loader_context.sectionTable[i].r#type.value();
        let flags = rpl_loader_context.sectionTable[i].flags.value();
        if !unloaded(rpl_loader_context, i)
            || (flags & 2) == 0
            || (flags & 4) == 0
            || section_type == SHT_RPL_EXPORTS
        {
            continue;
        }
        if section_type == SHT_NOBITS {
            cemu_log!(LogType::Force, "RPLLoader: Unsupported text section type SHT_NOBITS");
            debug_assert!(false);
        }
        RPLLoader_LoadSingleSection(
            rpl_loader_context,
            i as i32,
            &region_mapping_table[RPL_MAPPING_REGION_TEXT],
            text_section_mapped_base,
        );
    }
    // load temp region sections
    let temp = region_mapping_table[RPL_MAPPING_REGION_TEMP];
    let temp_region_size = temp.endAddress.wrapping_sub(temp.baseAddress);
    let (temp_region_ptr, temp_region_alloc_size) = RPLLoader_AllocWorkarea(temp_region_size, 0x20);
    rpl_loader_context.tempRegionPtr = temp_region_ptr;
    rpl_loader_context.tempRegionAllocSize = temp_region_alloc_size;
    let raw = raw_data(rpl_loader_context);
    let src =
        &raw[temp.baseAddress as usize..temp.baseAddress.wrapping_add(temp_region_size) as usize];
    unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), temp_region_ptr, src.len()) };
    for i in 0..count {
        let section_type = rpl_loader_context.sectionTable[i].r#type.value();
        if !unloaded(rpl_loader_context, i)
            || section_type == SHT_RPL_FILEINFO
            || section_type == SHT_RPL_CRCS
        {
            continue;
        }
        // calculate offset within temp section
        let section_file_offset = rpl_loader_context.sectionTable[i].fileOffset.value();
        let section_size = rpl_loader_context.sectionTable[i].sectionSize.value();
        debug_assert!(section_file_offset >= temp.baseAddress);
        debug_assert!(section_file_offset.wrapping_add(section_size) <= temp.endAddress);
        rpl_loader_context.sectionAddressTable[i].ptr = unsafe {
            temp_region_ptr.add(section_file_offset.wrapping_sub(temp.baseAddress) as usize)
        };
        let section_end_address = section_file_offset.wrapping_add(section_size);
        let t = &mut region_mapping_table[RPL_MAPPING_REGION_TEMP];
        t.calcEndAddress = t.calcEndAddress.max(section_end_address);
    }
    // todo: Verify calcEndAddress<=endAddress for each region
    true
}

/// `RPLFileSymtabEntry`
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct RPLFileSymtabEntry {
    /* +0x0 */ pub ukn00: uint32be,
    /* +0x4 */ pub symbolAddress: uint32be,
    /* +0x8 */ pub ukn08: uint32be,
    /* +0xC */ pub info: u8,
    /* +0xD */ pub ukn0D: u8,
    /* +0xE */ pub sectionIndex: uint16be,
}

const _: () = assert!(std::mem::size_of::<RPLFileSymtabEntry>() == 0x10);

/// zlib `inflate(Z_FULL_FLUSH)` into a buffer of `out_size` bytes. Returns the buffer and
/// whether zlib finished cleanly with all input used and the output exactly full.
fn inflate_exact(input: &[u8], out_size: u32) -> (Vec<u8>, bool) {
    let mut out = vec![0_u8; out_size as usize];
    let mut strm = flate2::Decompress::new(true);
    let ret = strm.decompress(input, &mut out, flate2::FlushDecompress::Sync);
    let avail_in = (input.len() as u64).wrapping_sub(strm.total_in());
    let avail_out = u64::from(out_size).wrapping_sub(strm.total_out());
    (out, ret.is_ok() && avail_in == 0 && avail_out == 0)
}

/// `RPLLoader_ApplyRelocs`
pub fn RPLLoader_ApplyRelocs(
    rpl_loader_context: &mut RPLModule,
    rela_section_index: i32,
    section: RPLFileSectionEntry,
    link_mode: u32,
) -> bool {
    let section_count = rpl_loader_context.sectionTable.len();
    let reloc_target_section_index = section.relocTargetSectionIndex.value() as usize;
    assert!(reloc_target_section_index < section_count);
    let symtab_section_index = section.symtabSectionIndex.value() as usize;
    assert!(symtab_section_index < section_count);
    let reloc_target_section_address =
        rpl_loader_context.sectionAddressTable[reloc_target_section_index].ptr;
    assert!(!reloc_target_section_address.is_null());
    // get symtab info
    let symtab_section = rpl_loader_context.sectionTable[symtab_section_index];
    let symtab_section_size = symtab_section.sectionSize.value();
    let mut symbol_entry_size = symtab_section.symbolEntrySize.value();
    if symbol_entry_size == 0 {
        symbol_entry_size = 0x10;
    }
    assert!(symbol_entry_size == 0x10);
    assert!(symtab_section_size.is_multiple_of(symbol_entry_size));
    let symbol_count = symtab_section_size.checked_div(symbol_entry_size).unwrap_or(0);
    assert!(symbol_count >= 2);
    let symtab_data = rpl_loader_context.sectionAddressTable[symtab_section_index].ptr;
    // decompress reloc section if needed
    let reloc_raw = rpl_loader_context.sectionAddressTable[rela_section_index as usize].ptr;
    let reloc_data: Vec<u8> = if (section.flags.value() & SHF_RPL_COMPRESSED) != 0 {
        let reloc_uncompressed_size =
            u32::from_be(unsafe { reloc_raw.cast::<u32>().read_unaligned() });
        let input = unsafe {
            std::slice::from_raw_parts(
                reloc_raw.add(4),
                section.sectionSize.value().wrapping_sub(4) as usize,
            )
        };
        let (out, ok) = inflate_exact(input, reloc_uncompressed_size);
        debug_assert!(ok);
        out
    } else {
        unsafe { std::slice::from_raw_parts(reloc_raw, section.sectionSize.value() as usize) }
            .to_vec()
    };
    // check CRC
    let calc_crc = crc32_calc(0, &reloc_data);
    let crc = rpl_loader_context.get_section_crc(rela_section_index as usize);
    if calc_crc != crc {
        cemu_log!(
            LogType::Force,
            "RPLLoader {} - Relocation section {} has CRC mismatch - Calc: {:08x} Actual: {:08x}",
            rpl_loader_context.moduleName,
            rela_section_index,
            calc_crc,
            crc
        );
    }
    // process relocations
    let reloc_target_vaddr =
        rpl_loader_context.sectionTable[reloc_target_section_index].virtualAddress.value();
    let (relocs, _) = reloc_data.as_chunks::<12>();
    for chunk in relocs {
        let word = |i: usize| {
            let b: [u8; 4] = chunk[i..].first_chunk().copied().unwrap_or_default();
            u32::from_be_bytes(b)
        };
        let (reloc_offset_raw, symbol_index_and_type, reloc_addend) = (word(0), word(4), word(8));
        let reloc_type = symbol_index_and_type & 0xFF;
        let reloc_symbol_index = symbol_index_and_type.wrapping_shr(8);
        if reloc_type == 0 {
            continue;
        }
        if reloc_symbol_index >= symbol_count {
            cemu_log_debug!(
                LogType::Force,
                "reloc with symbol index out of range 0x{:04x}",
                reloc_symbol_index
            );
            continue;
        }
        // get symbol
        let sym = unsafe {
            symtab_data
                .add(symbol_entry_size.wrapping_mul(reloc_symbol_index) as usize)
                .cast::<RPLFileSymtabEntry>()
                .read_unaligned()
        };
        let sym_section_index = usize::from(sym.sectionIndex.value());
        if sym_section_index >= section_count {
            cemu_log_debug!(
                LogType::Force,
                "reloc with sectionIndex out of range 0x{:04x}",
                sym_section_index
            );
            continue;
        }
        // exclude symbols that arent ready yet
        if link_mode == 0
            && rpl_loader_context.sectionTable[sym_section_index].r#type.value() == SHT_RPL_IMPORTS
        {
            continue;
        }
        let symbol_address = sym.symbolAddress.value();
        let symbol_type = sym.info & 0xF;
        let symbol_binding = sym.info.wrapping_shr(4) & 0xF;
        if (symbol_address & 0xFF000000) == 0xCD000000 {
            // cemu_assert_unimplemented
            continue;
        }
        let tls_module_index: i16 = if reloc_type == R_PPC_DTPMOD32 || reloc_type == R_PPC_DTPREL32
        {
            // TLS-relocation
            // not a TLS symbol
            assert!(symbol_type == 6, "not a TLS symbol");
            if rpl_loader_context.fileInfo.tlsModuleIndex == -1 {
                cemu_log!(LogType::Force, "RPLLoader: TLS relocs applied to non-TLS module");
                // module not a TLS-module
                debug_assert!(false);
            }
            rpl_loader_context.fileInfo.tlsModuleIndex
        } else {
            -1
        };
        let reloc_offset = reloc_offset_raw.wrapping_sub(reloc_target_vaddr);
        RPLLoader_ApplySingleReloc(
            rpl_loader_context,
            0,
            reloc_target_section_address,
            reloc_type,
            symbol_binding == 2,
            reloc_offset,
            reloc_addend,
            symbol_address,
            tls_module_index,
        );
    }
    true
}

/// `s_rplDependencyList`
pub static S_RPL_DEPENDENCY_LIST: LazyLock<CafeGlobal<Vec<Box<RPLDependency>>>> =
    LazyLock::new(|| CafeGlobal::new(Vec::new()));
/// `s_rplModuleList`
pub static S_RPL_MODULE_LIST: LazyLock<CafeGlobal<Vec<*mut RPLModule>>> =
    LazyLock::new(|| CafeGlobal::new(Vec::new()));
/// `rplLoader_currentHandleCounter`
pub static RPL_LOADER_CURRENT_HANDLE_COUNTER: AtomicU32 = AtomicU32::new(0x0000_1000);
/// `rplLoader_currentTlsModuleIndex`
pub static RPL_LOADER_CURRENT_TLS_MODULE_INDEX: std::sync::atomic::AtomicI16 =
    std::sync::atomic::AtomicI16::new(0x0001);

pub const RPL_MODULE_NAME_LENGTH: usize = 64;
pub const RPL_MODULE_PATH_LENGTH: usize = 256;

/// `_RPLLoader_ExtractModuleNameFromPath`
pub fn _RPLLoader_ExtractModuleNameFromPath(input: &str) -> String {
    let b = input.as_bytes();
    assert!(!b.is_empty());
    // scan to last '/'
    let mut startIndex = b.len().wrapping_sub(1);
    while startIndex > 0 {
        if b[startIndex] == b'/' {
            startIndex = startIndex.wrapping_add(1);
            break;
        }
        startIndex = startIndex.wrapping_sub(1);
    }
    // cut off after '.'
    let mut endIndex = startIndex;
    while endIndex < b.len() && b[endIndex] != b'.' {
        endIndex = endIndex.wrapping_add(1);
    }
    let nameLen = endIndex.wrapping_sub(startIndex);
    assert!(nameLen != 0);
    let nameLen = nameLen.min(RPL_MODULE_NAME_LENGTH.wrapping_sub(1));
    // convert to lower case (_ansiToLower: A-Z only)
    let bytes: Vec<u8> = b[startIndex..startIndex.wrapping_add(nameLen)].to_ascii_lowercase();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `RPLLoader_IsKnownCafeOSModule`
pub fn RPLLoader_IsKnownCafeOSModule(name: &str) -> bool {
    const S_SYSTEM_MODULES_556: &[&str] = &[
        "avm", "camera", "coreinit", "dc", "dmae", "drmapp", "erreula", "gx2", "h264", "lzma920",
        "mic", "nfc", "nio_prof", "nlibcurl", "nlibnss", "nlibnss2", "nn_ac", "nn_acp", "nn_act",
        "nn_aoc", "nn_boss", "nn_ccr", "nn_cmpt", "nn_dlp", "nn_ec", "nn_fp", "nn_hai", "nn_hpad",
        "nn_idbe", "nn_ndm", "nn_nets2", "nn_nfp", "nn_nim", "nn_olv", "nn_pdm", "nn_save",
        "nn_sl", "nn_spm", "nn_temp", "nn_uds", "nn_vctl", "nsysccr", "nsyshid", "nsyskbd",
        "nsysnet", "nsysuhs", "nsysuvd", "ntag", "padscore", "proc_ui", "sndcore2", "snduser2",
        "snd_core", "snd_user", "swkbd", "sysapp", "tcl", "tve", "uac", "uac_rpl", "usb_mic",
        "uvc", "uvd", "vpad", "vpadbase", "zlib125",
    ];
    let nameLower = name.to_ascii_lowercase();
    S_SYSTEM_MODULES_556.contains(&nameLower.as_str())
}

/// `RPLLoader_AddDependency`. Loading from `cafeLibs/` is not ported (Cemu does it only when
/// the shared-library option is on), so every known HLE module is used.
pub fn RPLLoader_AddDependency(name: &str, isMainExecutable: bool) {
    assert!(!name.is_empty());
    let moduleName = _RPLLoader_ExtractModuleNameFromPath(name);
    // SAFETY: loader globals are used from the loader thread only, as in Cemu
    let list = unsafe { S_RPL_DEPENDENCY_LIST.get() };
    // check if dependency already exists
    if let Some(dep) = list.iter_mut().find(|d| d.moduleName == moduleName) {
        dep.referenceCount = dep.referenceCount.wrapping_add(1);
        return;
    }
    let tls = RPL_LOADER_CURRENT_TLS_MODULE_INDEX.fetch_add(1, Ordering::Relaxed);
    let handle = RPL_LOADER_CURRENT_HANDLE_COUNTER.fetch_add(1, Ordering::Relaxed);
    if tls.wrapping_add(1) == 0x7FFF {
        cemu_log!(LogType::Force, "RPLLoader: Exhausted TLS module indices pool");
    }
    if moduleName.len() >= RPL_MODULE_PATH_LENGTH {
        cemu_log!(
            LogType::Force,
            "RPLLoader_AddDependency(): RPL module name too long \"{}\"",
            moduleName
        );
    }
    let rplHLEModule = RPLLoader_GetHLECafeOSModule(&moduleName);
    list.push(Box::new(RPLDependency {
        isCafeOSModule: RPLLoader_IsKnownCafeOSModule(&moduleName),
        moduleName,
        isMainExecutable,
        loadAttempted: false,
        hleEntrypointCalled: false,
        rplLoaderContext: std::ptr::null_mut(),
        rplHLEModule,
        referenceCount: 1,
        coreinitHandle: handle,
        tlsModuleIndex: tls,
    }));
}

/// `RPLLoader_RemoveDependency(std::string_view)`: decrement reference counter by module path
pub fn RPLLoader_RemoveDependency(name: &str) {
    if name.is_empty() {
        return;
    }
    let moduleName = _RPLLoader_ExtractModuleNameFromPath(name);
    // SAFETY: loader thread only
    if let Some(dep) =
        unsafe { S_RPL_DEPENDENCY_LIST.get() }.iter_mut().find(|d| d.moduleName == moduleName)
    {
        dep.referenceCount = dep.referenceCount.wrapping_sub(1);
    }
}

/// `RPLLoader_HasDependency`
pub fn RPLLoader_HasDependency(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let moduleName = _RPLLoader_ExtractModuleNameFromPath(name);
    // SAFETY: loader thread only
    unsafe { S_RPL_DEPENDENCY_LIST.get() }.iter().any(|d| d.moduleName == moduleName)
}

/// `RPLLoader_BeginCemuhookCRC`
pub fn RPLLoader_BeginCemuhookCRC(rpl: &mut RPLModule) {
    // calculate some values required for CRC
    let mut sectionSymTableIndex: i32 = -1;
    let mut sectionStrTableIndex: i32 = -1;
    let nameSectionIndex = usize::from(rpl.rplHeader.nameSectionIndex.value());
    for (i, sect) in rpl.sectionTable.iter().enumerate() {
        let t = sect.r#type.value();
        if t == SHT_SYMTAB {
            sectionSymTableIndex = i32::try_from(i).unwrap_or(-1);
        }
        if t == SHT_STRTAB && i != nameSectionIndex && sectionStrTableIndex == -1 {
            sectionStrTableIndex = i32::try_from(i).unwrap_or(-1);
        }
    }
    // init patches CRC
    let mut crc = crc32_calc(0, &[0x7F, b'R', b'P', b'X']);
    let sectionCount = i32::try_from(rpl.sectionTable.len()).unwrap_or(i32::MAX);
    crc = crc32_calc(crc, &sectionCount.to_le_bytes());
    crc = crc32_calc(crc, &sectionSymTableIndex.to_le_bytes());
    crc = crc32_calc(crc, &sectionStrTableIndex.to_le_bytes());
    crc = crc32_calc(crc, &i32::from(rpl.rplHeader.nameSectionIndex.value()).to_le_bytes());
    let raw = raw_data(rpl);
    for (i, sect) in rpl.sectionTable.iter().enumerate() {
        let nameOffset = sect.nameOffset.value();
        let shType = sect.r#type.value();
        let flags = sect.flags.value();
        let virtualAddress = sect.virtualAddress.value();
        let alignment = sect.alignment.value();
        let sectionFileOffset = sect.fileOffset.value() as usize;
        let sectionCompressedSize = sect.sectionSize.value();
        let rawSize;
        let mut decompressed = Vec::new();
        let data: Option<&[u8]>;
        if shType == SHT_NOBITS {
            rawSize = sectionCompressedSize;
            data = None;
        } else if flags & SHF_RPL_COMPRESSED != 0 {
            let head = raw.get(sectionFileOffset..sectionFileOffset.wrapping_add(4));
            let decompressedSize = head.map_or(0, |h| u32::from_be_bytes([h[0], h[1], h[2], h[3]]));
            rawSize = decompressedSize;
            if rawSize >= 1024 * 1024 * 1024 {
                cemu_log_debug!(
                    LogType::Force,
                    "RPLLoader-CRC: Cannot load section {} which is too large ({} bytes)",
                    i,
                    decompressedSize
                );
                continue;
            }
            let start = sectionFileOffset.wrapping_add(4);
            let end = sectionFileOffset.wrapping_add(sectionCompressedSize as usize);
            let (out, ok) = inflate_exact(raw.get(start..end).unwrap_or(&[]), decompressedSize);
            if !ok {
                cemu_log_debug!(
                    LogType::Force,
                    "RPLLoader-CRC: Unable to decompress section {}",
                    i
                );
                continue;
            }
            decompressed = out;
            data = Some(&decompressed);
        } else {
            rawSize = sectionCompressedSize;
            data = raw.get(sectionFileOffset..sectionFileOffset.wrapping_add(rawSize as usize));
        }
        for v in [nameOffset, shType, flags, virtualAddress, rawSize, alignment] {
            crc = crc32_calc(crc, &v.to_le_bytes());
        }
        if let Some(d) = data
            && rawSize > 0
        {
            crc = crc32_calc(crc, d);
        }
        drop(decompressed);
    }
    rpl.patchCRC = crc;
}

/// `RPLLoader_InitModuleAllocator`
pub fn RPLLoader_InitModuleAllocator(rpl: &mut RPLModule) {
    if !RPL_LOADER_APPLICATION_HAS_MEMORY_CONTROL.load(Ordering::Relaxed) {
        rpl.funcAlloc = 0.into();
        rpl.funcFree = 0.into();
        return;
    }
    // coreinit::OSDynLoad_GetAllocator comes with coreinit_DynLoad.cpp
    unimplemented!("RPLLoader_InitModuleAllocator: OSDynLoad_GetAllocator is not ported");
}

/// `RPLLoader_incrementModuleDependencyRefs`
pub fn RPLLoader_incrementModuleDependencyRefs(rpl: &RPLModule) {
    for (i, section) in rpl.sectionTable.iter().enumerate() {
        if section.r#type.value() != SHT_RPL_IMPORTS {
            continue;
        }
        // SAFETY: the imports section was loaded; its name follows an 8 byte header
        let libName =
            unsafe { std::ffi::CStr::from_ptr(rpl.sectionAddressTable[i].ptr.add(8).cast()) };
        RPLLoader_AddDependency(&libName.to_string_lossy(), false);
    }
}

/// `RPLLoader_decrementModuleDependencyRefs`
pub fn RPLLoader_decrementModuleDependencyRefs(rpl: &RPLModule) {
    for (i, section) in rpl.sectionTable.iter().enumerate() {
        if section.r#type.value() != SHT_RPL_IMPORTS {
            continue;
        }
        // SAFETY: as above
        let libName =
            unsafe { std::ffi::CStr::from_ptr(rpl.sectionAddressTable[i].ptr.add(8).cast()) };
        RPLLoader_RemoveDependency(&libName.to_string_lossy());
    }
}

/// `RPLLoader_LoadFromMemory`: map rpl into memory, but do not resolve relocs and imports yet.
///
/// # Safety
/// `rplData` must point to `size` readable bytes that outlive the module.
pub unsafe fn RPLLoader_LoadFromMemory(rplData: *mut u8, size: u32, name: &str) -> *mut RPLModule {
    let moduleName = _RPLLoader_ExtractModuleNameFromPath(name);
    // SAFETY: forwarded from the caller
    let Some(mut rpl) = (unsafe { RPLLoader_ProcessHeaders(&moduleName, rplData, size) }) else {
        return std::ptr::null_mut();
    };
    RPLLoader_InitModuleAllocator(&mut rpl);
    RPLLoader_BeginCemuhookCRC(&mut rpl);
    if !RPLLoader_LoadSections(0, &mut rpl) {
        return std::ptr::null_mut();
    }
    cemu_log_debug!(
        LogType::Force,
        "Load {} Code-Offset: -0x{:x}",
        name,
        rpl.regionMappingBase_text.wrapping_sub(0x0200_0000)
    );
    // sdata (r2/r13)
    let sdataBaseAddress = rpl.fileInfo.sdataBase1; // base + 0x8000
    let sdataBaseAddress2 = rpl.fileInfo.sdataBase2; // base + 0x8000
    for (i, section) in rpl.sectionTable.iter().enumerate() {
        let sectionSize = section.sectionSize.value();
        if sectionSize == 0 {
            continue;
        }
        if section.flags.value() & 4 != 0 {
            continue;
        }
        if sdataBaseAddress == 0x0000_8000 && sdataBaseAddress2 == 0x0000_8000 {
            continue; // sdata not used (this workaround is needed for Wii U Party to boot)
        }
        let va = section.virtualAddress.value();
        let ptr = memory_get_virtual_offset_from_pointer(rpl.sectionAddressTable[i].ptr);
        let s1 = sdataBaseAddress.wrapping_sub(0x8000);
        if s1 >= va && s1 <= va.wrapping_add(sectionSize) {
            RPL_LOADER_SDATA_ADDR
                .store(ptr.wrapping_add(sdataBaseAddress.wrapping_sub(va)), Ordering::Relaxed);
        }
        let s2 = sdataBaseAddress2.wrapping_sub(0x8000);
        if s2 >= va && s2 <= va.wrapping_add(sectionSize) {
            RPL_LOADER_SDATA2_ADDR
                .store(ptr.wrapping_add(sdataBaseAddress2.wrapping_sub(va)), Ordering::Relaxed);
        }
    }
    // cancel if error
    if rpl.hasError {
        cemu_log!(LogType::Force, "RPLLoader: Unable to load RPL due to errors");
        return std::ptr::null_mut();
    }
    // find TLS section
    let mut tlsStartAddress = 0xFFFF_FFFF_u32;
    let mut tlsEndAddress = 0_u32;
    for section in &rpl.sectionTable {
        if section.flags.value() & SHF_TLS == 0 {
            continue;
        }
        let va = section.virtualAddress.value();
        tlsStartAddress = tlsStartAddress.min(va);
        tlsEndAddress = tlsEndAddress.max(va.wrapping_add(section.sectionSize.value()));
    }
    if tlsStartAddress == 0xFFFF_FFFF {
        tlsStartAddress = 0;
        tlsEndAddress = 0;
    }
    rpl.tlsStartAddress = tlsStartAddress;
    rpl.tlsEndAddress = tlsEndAddress;

    // add to module list
    let rpl = Box::into_raw(rpl);
    // SAFETY: loader thread only; the module lives until RPLLoader_UnloadModule
    unsafe { S_RPL_MODULE_LIST.get() }.push(rpl);
    // SAFETY: just created
    let rpl_ref = unsafe { &mut *rpl };
    // track dependencies
    RPLLoader_incrementModuleDependencyRefs(rpl_ref);

    // calculate relocated entrypoint
    let virtualEntrypoint = rpl_ref.rplHeader.entrypoint.value();
    let mut entrypoint = 0xFFFF_FFFF_u32;
    for (i, section) in rpl_ref.sectionTable.iter().enumerate() {
        let start = section.virtualAddress.value();
        let end = start.wrapping_add(section.sectionSize.value());
        if virtualEntrypoint >= start && virtualEntrypoint < end {
            debug_assert_eq!(entrypoint, 0xFFFF_FFFF);
            entrypoint = virtualEntrypoint.wrapping_sub(start).wrapping_add(
                memory_get_virtual_offset_from_pointer(rpl_ref.sectionAddressTable[i].ptr),
            );
        }
    }
    assert!(entrypoint != 0xFFFF_FFFF);
    rpl_ref.entrypoint = entrypoint;
    rpl
}

/// `HLE_MODULE_PTR`
pub const HLE_MODULE_PTR: *mut RPLModule = usize::MAX as *mut RPLModule;

/// `RPLSharedImportTracking`
#[derive(Clone, Copy)]
pub struct RPLSharedImportTracking {
    /// rpl loader context of module with exports
    pub rplLoaderContext: *mut RPLModule,
    /// export section
    pub exportSection: *mut RPLFileSectionEntry,
    pub modulename: [u8; RPL_MODULE_NAME_LENGTH],
}

impl Default for RPLSharedImportTracking {
    fn default() -> Self {
        Self {
            rplLoaderContext: std::ptr::null_mut(),
            exportSection: std::ptr::null_mut(),
            modulename: [0; RPL_MODULE_NAME_LENGTH],
        }
    }
}

/// `mappedFunctionImport_t`
struct mappedFunctionImport_t {
    hash1: u64,
    hash2: u64,
    address: u32,
}

/// `list_mappedFunctionImports`
static LIST_MAPPED_FUNCTION_IMPORTS: std::sync::Mutex<Vec<mappedFunctionImport_t>> =
    std::sync::Mutex::new(Vec::new());

/// `_calculateMappedImportNameHash` (`(uint64)*name` sign-extends, MSVC `char` is signed)
pub fn _calculateMappedImportNameHash(rplName: &[u8], funcName: &[u8]) -> (u64, u64) {
    let mut h1: u64 = 0;
    let mut h2: u64 = 0;
    for &b in rplName.iter().chain(funcName) {
        #[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
        let v = i64::from(b as i8) as u64;
        h1 = h1.wrapping_add(v);
        h2 ^= v;
        h1 = h1.rotate_left(3);
        h2 = h2.rotate_left(7);
    }
    (h1, h2)
}

fn cstr_bytes(p: *const u8) -> &'static [u8] {
    // SAFETY: NUL-terminated strings in guest memory or a loaded section
    unsafe { std::ffi::CStr::from_ptr(p.cast()) }.to_bytes()
}

/// `rpl_mapHLEImport`
#[allow(clippy::significant_drop_tightening)]
pub fn rpl_mapHLEImport(rplName: &[u8], funcName: &[u8], functionMustExist: bool) -> MPTR {
    // calculate import name hash
    let (h1, h2) = _calculateMappedImportNameHash(rplName, funcName);
    // held for the whole lookup + insert, as one loader step
    let mut list =
        LIST_MAPPED_FUNCTION_IMPORTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // find already mapped name
    if let Some(it) = list.iter().find(|it| it.hash1 == h1 && it.hash2 == h2) {
        return it.address;
    }
    // copy lib file name and cut off .rpl from libName if present (strcpy_s into char[512])
    let libName = &rplName[..rplName.iter().position(|&c| c == b'.').unwrap_or(rplName.len())];
    let libNameStr = String::from_utf8_lossy(libName);
    let funcNameStr = String::from_utf8_lossy(funcName);
    // find import in list of known exports
    let functionIndex = osLib_getFunctionIndex(&libNameStr, &funcNameStr);
    if functionIndex >= 0 {
        let codeAddr =
            memory_get_virtual_offset_from_pointer(RPLLoader_AllocateTrampolineCodeSpace(4));
        let opcode = 1_u32.checked_shl(26).unwrap_or(0) | functionIndex.cast_unsigned();
        memory_write_u32(codeAddr, opcode);
        // register mapped import
        list.push(mappedFunctionImport_t { hash1: h1, hash2: h2, address: codeAddr });
        // remember in symbol storage for debugger
        rplSymbolStorage_store(&libNameStr, &funcNameStr, codeAddr);
        return codeAddr;
    }
    if !functionMustExist {
        return MPTR_NULL;
    }
    // create code for unsupported import
    let codeStart =
        memory_get_virtual_offset_from_pointer(RPLLoader_AllocateTrampolineCodeSpace(256));
    let mut currentAddress = codeStart;
    // opcode for HLE: Unsupported import
    let opcode = 1_u32.checked_shl(26).unwrap_or(0) | 0xFFD0;
    memory_write_u32(codeStart, opcode);
    memory_write_u32(codeStart.wrapping_add(4), 0x4E80_0020);
    currentAddress = currentAddress.wrapping_add(8);
    // write name of lib/function
    let libNameLength = libName.len().min(128);
    let funcNameLength = funcName.len().min(128);
    for &c in libName.iter().take(libNameLength) {
        memory_write_u8(currentAddress, c);
        currentAddress = currentAddress.wrapping_add(1);
    }
    memory_write_u8(currentAddress, b'.');
    currentAddress = currentAddress.wrapping_add(1);
    for &c in funcName.iter().take(funcNameLength) {
        memory_write_u8(currentAddress, c);
        currentAddress = currentAddress.wrapping_add(1);
    }
    memory_write_u8(currentAddress, 0);
    // register mapped import
    list.push(mappedFunctionImport_t { hash1: h1, hash2: h2, address: codeStart });
    // remember in symbol storage for debugger
    rplSymbolStorage_store(&libNameStr, &funcNameStr, codeStart);
    codeStart
}

/// Looks `name` up in an export table (`exportFDataPtr` / `exportDDataPtr`); the names start
/// 8 bytes before the table.
fn find_export(table: *mut RPLFileExportTableEntry, count: u32, name: &[u8]) -> Option<u32> {
    if table.is_null() {
        return None;
    }
    let exportNameData = table.cast::<u8>().wrapping_sub(8);
    (0..count as usize).find_map(|f| {
        // SAFETY: count entries were loaded with the export section
        let e = unsafe { table.add(f).read_unaligned() };
        let n = cstr_bytes(exportNameData.wrapping_add(e.nameOffset.value() as usize));
        (n == name).then(|| e.virtualOffset.value())
    })
}

/// `RPLLoader_FindRPLExport`
pub fn RPLLoader_FindRPLExport(rpl: &RPLModule, symbolName: &[u8], isData: bool) -> MPTR {
    // isData: todo in Cemu - look in DDataPtr
    debug_assert!(!isData);
    find_export(rpl.exportFDataPtr, rpl.exportFCount, symbolName).unwrap_or(MPTR_NULL)
}

/// `_findHLEExport`
fn _findHLEExport(rpl: &RPLModule, libname: &[u8], symbolName: &[u8], isData: bool) -> MPTR {
    if isData {
        // data export
        let weakExportAddr = osLib_getPointer(
            &String::from_utf8_lossy(libname),
            &String::from_utf8_lossy(symbolName),
        );
        if weakExportAddr != 0xFFFF_FFFF {
            return weakExportAddr;
        }
        cemu_log_debug!(
            LogType::Force,
            "Unsupported data export ({}): {}.{}",
            rpl.moduleName,
            String::from_utf8_lossy(libname),
            String::from_utf8_lossy(symbolName)
        );
        return MPTR_NULL;
    }
    // try to find HLE/placeholder export
    let mappedFunctionAddr = rpl_mapHLEImport(libname, symbolName, true);
    debug_assert!(mappedFunctionAddr != MPTR_NULL);
    mappedFunctionAddr
}

/// `RPLLoader_FindModuleExport`
pub fn RPLLoader_FindModuleExport(rpl: &RPLModule, isData: bool, exportName: &[u8]) -> u32 {
    if isData {
        find_export(rpl.exportDDataPtr, rpl.exportDCount, exportName).unwrap_or(0)
    } else {
        find_export(rpl.exportFDataPtr, rpl.exportFCount, exportName).unwrap_or(0)
    }
}

/// `RPLLoader_FixImportSymbols`
pub fn RPLLoader_FixImportSymbols(
    rpl: &mut RPLModule,
    symtabSectionIndex: usize,
    symTabSection: &RPLFileSectionEntry,
    sharedImportTracking: &[RPLSharedImportTracking],
    linkMode: u32,
) -> bool {
    let sectionSize = symTabSection.sectionSize.value();
    let mut symbolEntrySize = symTabSection.symbolEntrySize.value();
    if symbolEntrySize == 0 {
        symbolEntrySize = 0x10;
    }
    assert_eq!(symbolEntrySize, 0x10);
    assert_eq!(sectionSize.checked_rem(symbolEntrySize), Some(0));
    let symbolCount = sectionSize.checked_div(symbolEntrySize).unwrap_or(0);
    assert!(symbolCount >= 2);

    let symtabData = rpl.sectionAddressTable[symtabSectionIndex].ptr;
    let strtabSectionIndex = symTabSection.symtabSectionIndex.value() as usize;
    let strtabData = rpl.sectionAddressTable[strtabSectionIndex].ptr;
    let strtabSize = rpl.sectionTable[strtabSectionIndex].sectionSize.value();
    let base = memory_base() as usize;

    for i in 0..symbolCount {
        let symPtr = symtabData
            .wrapping_add((i as usize).wrapping_mul(symbolEntrySize as usize))
            .cast::<RPLFileSymtabEntry>();
        // SAFETY: the symbol table section is loaded
        let mut sym = unsafe { symPtr.read_unaligned() };
        let symSectionIndex = usize::from(sym.sectionIndex.value());
        if symSectionIndex == 0 || symSectionIndex >= rpl.sectionTable.len() {
            continue;
        }
        let symbolSectionAddress = rpl.sectionAddressTable[symSectionIndex].ptr;
        if symbolSectionAddress.is_null() {
            sym.symbolAddress.set(0xCD00_0000 | i);
            // SAFETY: as above
            unsafe { symPtr.write_unaligned(sym) };
            continue;
        }
        let symbolSection = rpl.sectionTable[symSectionIndex];
        let symbolOffset =
            sym.symbolAddress.value().wrapping_sub(symbolSection.virtualAddress.value());
        let in_guest =
            |p: *mut u8| (p as usize) >= base && (p as usize) <= base.wrapping_add(0x1_0000_0000);

        if symSectionIndex >= sharedImportTracking.len() {
            cemu_log!(LogType::Force, "RPL-Loader: Symbol {} references invalid section", i);
        } else if !sharedImportTracking[symSectionIndex].rplLoaderContext.is_null() {
            let tracking = sharedImportTracking[symSectionIndex];
            if linkMode == 0 {
                continue; // ?
            }
            if symbolOffset < 8 {
                assert!(in_guest(symbolSectionAddress));
                let symbolSectionMPTR =
                    memory_get_virtual_offset_from_pointer(symbolSectionAddress);
                sym.symbolAddress.set(symbolSectionMPTR.wrapping_add(symbolOffset));
                // SAFETY: as above
                unsafe { symPtr.write_unaligned(sym) };
                continue; // ?
            }
            let nameOffset = sym.ukn00.value();
            if tracking.rplLoaderContext == HLE_MODULE_PTR {
                if nameOffset >= strtabSize {
                    cemu_log!(
                        LogType::Force,
                        "RPLLoader: Symbol {} in section {} has out-of-bounds name offset",
                        i,
                        symSectionIndex
                    );
                    continue;
                }
                let symbolName = cstr_bytes(strtabData.wrapping_add(nameOffset as usize));
                let exportAddress = if nameOffset == 0 {
                    debug_assert!(symbolName.is_empty());
                    0
                } else {
                    let isDataExport = symbolSection.flags.value() & 0x4 == 0;
                    let modulename = cstr_bytes(tracking.modulename.as_ptr());
                    _findHLEExport(rpl, modulename, symbolName, isDataExport)
                };
                sym.symbolAddress.set(exportAddress);
            } else {
                // SAFETY: modules in the tracking list are loaded
                let ctxExportModule = unsafe { &*tracking.rplLoaderContext };
                let symbolName = cstr_bytes(strtabData.wrapping_add(nameOffset as usize));
                let found = if symbolSection.flags.value() & 0x4 != 0 {
                    // find function export
                    find_export(
                        ctxExportModule.exportFDataPtr,
                        ctxExportModule.exportFCount,
                        symbolName,
                    )
                } else {
                    // find data export
                    find_export(
                        ctxExportModule.exportDDataPtr,
                        ctxExportModule.exportDCount,
                        symbolName,
                    )
                };
                // (Cemu's CEMU_DEBUG_ASSERT build retries data symbols in the function exports)
                let Some(exportAddress) = found else { continue };
                sym.symbolAddress.set(exportAddress);
            }
        } else {
            let symbolType = u32::from(sym.info & 0xF);
            if symbolType == 6 {
                continue;
            }
            let t = symbolSection.r#type.value();
            if (t != SHT_RPL_IMPORTS && linkMode != 2)
                || (t == SHT_RPL_IMPORTS && linkMode != 1 && linkMode != 2)
            {
                // update virtual address to match actual mapped address
                assert!(in_guest(symbolSectionAddress));
                let symbolSectionMPTR =
                    memory_get_virtual_offset_from_pointer(symbolSectionAddress);
                sym.symbolAddress.set(symbolSectionMPTR.wrapping_add(symbolOffset));
            } else {
                continue;
            }
        }
        // SAFETY: as above
        unsafe { symPtr.write_unaligned(sym) };
    }
    true
}

/// `RPLLoader_HandleRelocs`
pub fn RPLLoader_HandleRelocs(
    rpl: &mut RPLModule,
    sharedImportTracking: &[RPLSharedImportTracking],
    linkMode: u32,
) -> bool {
    // resolve relocs
    for i in 0..rpl.sectionTable.len() {
        let section = rpl.sectionTable[i];
        if section.r#type.value() != SHT_SYMTAB {
            continue;
        }
        RPLLoader_FixImportSymbols(rpl, i, &section, sharedImportTracking, linkMode);
    }
    // apply relocs again after we have fixed the import section
    for i in 0..rpl.sectionTable.len() {
        let section = rpl.sectionTable[i];
        if section.r#type.value() != SHT_RELA {
            continue;
        }
        RPLLoader_ApplyRelocs(rpl, i32::try_from(i).unwrap_or(i32::MAX), section, linkMode);
    }
    true
}

/// `RPLLoader_FlushMemory`: invalidate recompiler cache (the trampoline blocks too; with the
/// interpreter-only recompiler stub both are no-ops)
pub fn RPLLoader_FlushMemory(rpl: &RPLModule) {
    ppc_recompiler_invalidate_range(
        rpl.regionMappingBase_text,
        rpl.regionMappingBase_text.wrapping_add(rpl.regionSize_text),
    );
}

/// `RPLLoader_LinkSingleModule`: resolve relocs and imports of a module, or resolve exports
pub fn RPLLoader_LinkSingleModule(rpl: &mut RPLModule, resolveOnlyExports: bool) {
    // setup shared import tracking
    let mut sharedImportTracking =
        vec![RPLSharedImportTracking::default(); rpl.sectionTable.len().saturating_sub(2)];
    for i in 0..rpl.sectionTable.len() {
        let section = rpl.sectionTable[i];
        if section.r#type.value() != SHT_RPL_IMPORTS {
            continue;
        }
        assert!(section.sectionSize.value() >= 9);
        let libName = cstr_bytes(rpl.sectionAddressTable[i].ptr.wrapping_add(8));
        // make module name
        let importModuleName =
            _RPLLoader_ExtractModuleNameFromPath(&String::from_utf8_lossy(libName));
        let Some(slot) = sharedImportTracking.get_mut(i) else {
            panic!("RPLLoader: import section {i} past the tracking table");
        };
        // SAFETY: loader thread only
        let found = unsafe { S_RPL_MODULE_LIST.get() }
            .iter()
            .copied()
            // SAFETY: listed modules are alive
            .find(|&m| unsafe { (*m).moduleName == importModuleName });
        let name: &[u8] = if let Some(module) = found {
            slot.rplLoaderContext = module;
            importModuleName.as_bytes()
        } else {
            // if not found, we assume it's a HLE lib
            slot.rplLoaderContext = HLE_MODULE_PTR;
            slot.exportSection = std::ptr::null_mut();
            libName
        };
        // strcpy_s into char[64]
        slot.modulename = [0; RPL_MODULE_NAME_LENGTH];
        let n = name.len().min(RPL_MODULE_NAME_LENGTH.wrapping_sub(1));
        slot.modulename[..n].copy_from_slice(&name[..n]);
    }
    RPLLoader_HandleRelocs(rpl, &sharedImportTracking, if resolveOnlyExports { 2 } else { 0 });
    RPLLoader_FlushMemory(rpl);
}

/// `RPLLoader_FixModuleTLSIndex`
pub fn RPLLoader_FixModuleTLSIndex(rpl: &mut RPLModule) {
    // SAFETY: loader thread only
    let tlsModuleIndex = unsafe { S_RPL_DEPENDENCY_LIST.get() }
        .iter()
        .find(|d| d.moduleName == rpl.moduleName)
        .map_or(-1, |d| d.tlsModuleIndex);
    assert!(tlsModuleIndex != -1);
    rpl.fileInfo.tlsModuleIndex = tlsModuleIndex;
}

/// `RPLLoader_Link`. Not ported: `RPLLoader_LoadDebugSymbols` (debugger symbol storage),
/// `GraphicPack2::NotifyModuleLoaded` (graphic pack patches), the debugger notification.
pub fn RPLLoader_Link() {
    // SAFETY: loader thread only; module pointers stay valid while listed
    let modules: Vec<*mut RPLModule> = unsafe { S_RPL_MODULE_LIST.get() }.clone();
    // calculate TLS index
    for &m in &modules {
        let m = unsafe { &mut *m };
        if !m.isLinked {
            RPLLoader_FixModuleTLSIndex(m);
        }
    }
    // resolve relocs
    for &m in &modules {
        let m = unsafe { &mut *m };
        if !m.isLinked {
            RPLLoader_LinkSingleModule(m, false);
        }
    }
    // resolve imports
    for &m in &modules {
        let m = unsafe { &mut *m };
        if !m.isLinked {
            RPLLoader_LinkSingleModule(m, true);
            m.isLinked = true; // mark as linked
        }
    }
}

/// `RPLLoader_GetModuleEntrypoint`
pub const fn RPLLoader_GetModuleEntrypoint(rpl: &RPLModule) -> u32 {
    rpl.entrypoint
}

/// `RPLLoader_GetDependencyByRPLModule`
pub fn RPLLoader_GetDependencyByRPLModule(rpl: *mut RPLModule) -> *mut RPLDependency {
    // SAFETY: loader thread only
    let list = unsafe { S_RPL_DEPENDENCY_LIST.get() };
    match list.iter_mut().find(|d| d.rplLoaderContext == rpl) {
        Some(d) => &raw mut **d,
        None => {
            // should never happen: modules get loaded via dependency tracking
            debug_assert!(false, "RPLLoader_GetDependencyByRPLModule: no dependency");
            std::ptr::null_mut()
        }
    }
}

/// `RPLLoader_UnloadModule`. Only `skipPPCCalls = true` (shutdown) is ported: calling the
/// module's entry point and freeing its data need the PPC core callback.
///
/// # Safety
/// `rpl` must be a module of `S_RPL_MODULE_LIST`; it is freed.
pub unsafe fn RPLLoader_UnloadModule(rpl: *mut RPLModule, skipPPCCalls: bool) {
    assert!(skipPPCCalls, "RPLLoader_UnloadModule: unloading with PPC calls is not ported");
    // SAFETY: listed modules are alive and were made by Box::into_raw
    let m = unsafe { &mut *rpl };
    // decrease reference counters of all dependencies
    RPLLoader_decrementModuleDependencyRefs(m);
    // release memory
    unsafe {
        RPL_LOADER_HEAP_CODE_AREA2
            .get()
            .free(memory_get_pointer_from_virtual_offset(m.regionMappingBase_text));
    }
    m.regionMappingBase_text = MPTR_NULL;
    // (Cemu frees data and loaderInfo only when !skipPPCCalls: freeing them crashes MP10 on boot)
    m.heapTrampolineArea.release_all();
    // unload temp region
    if !m.tempRegionPtr.is_null() {
        RPLLoader_FreeWorkarea(m.tempRegionPtr);
        m.tempRegionPtr = std::ptr::null_mut();
    }
    // remove from rpl module list
    unsafe { S_RPL_MODULE_LIST.get() }.retain(|&p| p != rpl);
    // SAFETY: made by Box::into_raw in RPLLoader_LoadFromMemory
    drop(unsafe { Box::from_raw(rpl) });
}

/// `RPLLoader_UnloadAll`. HLE module notifications (`rpl_entry`, `RPLUnmapped`) come with
/// COSModule.
pub fn RPLLoader_UnloadAll() {
    // unload all RPL modules
    // SAFETY: loader thread only
    while let Some(&first) = unsafe { S_RPL_MODULE_LIST.get() }.first() {
        let dep = RPLLoader_GetDependencyByRPLModule(first);
        debug_assert!(!dep.is_null());
        // SAFETY: listed
        unsafe { RPLLoader_UnloadModule(first, true) };
    }
    RPLLoader_RemoveDependency("coreinit"); // undo manual ref count from RPLLoader_LoadCoreinit()
    // notify every remaining HLE module, in reverse order so that coreinit comes last
    for dependency in unsafe { S_RPL_DEPENDENCY_LIST.get() }.iter().rev() {
        debug_assert!(dependency.referenceCount >= 0);
        let Some(hle) = dependency.rplHLEModule else { continue };
        if dependency.hleEntrypointCalled {
            hle.rpl_entry(dependency.coreinitHandle, RplEntryReason_Unloaded);
        }
        hle.RPLUnmapped();
    }
    unsafe { S_RPL_DEPENDENCY_LIST.get() }.clear();
    // free all code imports
    unsafe { G_HEAP_TRAMPOLINE_AREA.get() }.release_all();
    LIST_MAPPED_FUNCTION_IMPORTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    RPL_LOADER_APPLICATION_HAS_MEMORY_CONTROL.store(false, Ordering::Relaxed);
    RPL_LOADER_MAX_CODE_ADDRESS.store(0, Ordering::Relaxed);
    RPL_LOADER_CURRENT_DATA_ALLOCATOR_ADDR.store(0x1000_0000, Ordering::Relaxed);
    // (rplLoader_currentTLSModuleIndex = 1 in Cemu is an unused variable; the handle counter
    // and rplLoader_currentTlsModuleIndex keep counting across titles)
    RPL_LOADER_SDATA_ADDR.store(MPTR_NULL, Ordering::Relaxed);
    RPL_LOADER_SDATA2_ADDR.store(MPTR_NULL, Ordering::Relaxed);
    RPL_LOADER_MAIN_MODULE.store(std::ptr::null_mut(), Ordering::Relaxed);
}

/// `RPLLoader_GetHLECafeOSModule`
pub fn RPLLoader_GetHLECafeOSModule(moduleName: &str) -> Option<&'static dyn COSModule> {
    GetCOSModules().into_iter().find(|m| m.GetName() == moduleName)
}

/// `/internal/current_title/code/` on the host: set by `CafeSystem` when a title is mounted
/// (Cemu reads it through fsc).
pub static CURRENT_TITLE_CODE_DIR: std::sync::Mutex<Option<std::path::PathBuf>> =
    std::sync::Mutex::new(None);

/// `fsc_extractFile` for `/internal/current_title/code/<file>`
fn extract_title_code_file(filePath: &str) -> Option<Vec<u8>> {
    let name = filePath.strip_prefix("/internal/current_title/code/")?;
    let dir =
        CURRENT_TITLE_CODE_DIR.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()?;
    // fsc matches names case-insensitively
    let entry = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))?;
    std::fs::read(entry.path()).ok()
}

/// `RPLLoader_LoadFromVirtualPath`
pub fn RPLLoader_LoadFromVirtualPath(dependency: &mut RPLDependency, filePath: &str) -> bool {
    let Some(mut rplData) = extract_title_code_file(filePath) else { return false };
    cemu_log_debug!(LogType::Force, "Loading: {}", filePath);
    let size = u32::try_from(rplData.len()).unwrap_or(u32::MAX);
    // SAFETY: rplData outlives the call (Cemu frees it right after too)
    dependency.rplLoaderContext =
        unsafe { RPLLoader_LoadFromMemory(rplData.as_mut_ptr(), size, filePath) };
    true
}

/// `RPLLoader_LoadDependency`
///
/// # Safety
/// `dependency` must be an entry of `S_RPL_DEPENDENCY_LIST`.
pub unsafe fn RPLLoader_LoadDependency(dependency: *mut RPLDependency) {
    // SAFETY: entries of S_RPL_DEPENDENCY_LIST are boxed; adding entries does not move them
    let dep = unsafe { &mut *dependency };
    // if its a HLE module then notify that it has been mapped
    if let Some(hle) = dep.rplHLEModule {
        hle.RPLMapped();
        // load chained dependencies (e.g. HLE GX2.rpl uses TCL.rpl functions)
        for d in hle.GetDependencies() {
            RPLLoader_AddDependency(d, false);
        }
        return;
    }
    // check if module is already loaded
    // SAFETY: loader thread only
    if let Some(&m) = unsafe { S_RPL_MODULE_LIST.get() }
        .iter()
        // SAFETY: listed modules are alive
        .find(|&&m| unsafe { (*m).moduleName == dep.moduleName })
    {
        dep.rplLoaderContext = m;
        return;
    }
    // (loading from Cemu's /cafeLibs/ is not ported)
    let rplFilename =
        format!("{}{}", dep.moduleName, if dep.isMainExecutable { ".rpx" } else { ".rpl" });
    // attempt to load rpl from code directory of current title
    let rplPath = format!("/internal/current_title/code/{rplFilename}");
    if RPLLoader_LoadFromVirtualPath(dep, &rplPath) {
        return;
    }
    cemu_log_debug!(LogType::Force, "Failed to load dependency {}", rplFilename);
}

/// `RPLLoader_UpdateDependencies`: loads and unloads modules based on the dependency list
pub fn RPLLoader_UpdateDependencies() {
    let mut repeat = true;
    while repeat {
        repeat = false;
        let mut idx = 0_usize;
        loop {
            // SAFETY: loader thread only
            let list = unsafe { S_RPL_DEPENDENCY_LIST.get() };
            let Some(dependency) = list.get_mut(idx) else { break };
            if dependency.referenceCount == 0 {
                // unload RPLs
                if !dependency.rplLoaderContext.is_null() {
                    // (Cemu unloads with PPC calls here; not ported)
                    // SAFETY: the dependency's module is listed
                    unsafe { RPLLoader_UnloadModule(dependency.rplLoaderContext, true) };
                    dependency.rplLoaderContext = std::ptr::null_mut();
                } else if let Some(hle) = dependency.rplHLEModule {
                    hle.rpl_entry(dependency.coreinitHandle, RplEntryReason_Unloaded);
                    hle.RPLUnmapped();
                    // untrack chained dependencies
                    for d in hle.GetDependencies() {
                        RPLLoader_RemoveDependency(d);
                    }
                }
                // remove from dependency list
                // SAFETY: as above
                unsafe { S_RPL_DEPENDENCY_LIST.get() }.remove(idx);
                repeat = true; // unload can effect reference count of other dependencies
                break;
            } else if !dependency.loadAttempted {
                // load
                dependency.loadAttempted = true;
                let p: *mut RPLDependency = &raw mut **dependency;
                // SAFETY: an entry of the list
                unsafe { RPLLoader_LoadDependency(p) };
                repeat = true;
                break;
            }
            idx = idx.wrapping_add(1);
        }
    }
    RPLLoader_Link();
}

/// `coreinit::RplEntryReason::Unloaded`
const RplEntryReason_Unloaded: u32 = 2;

/// `RPLLoader_LoadCoreinit`
pub fn RPLLoader_LoadCoreinit() {
    RPLLoader_AddDependency("coreinit", false);
    // SAFETY: loader thread only
    let list = unsafe { S_RPL_DEPENDENCY_LIST.get() };
    if let Some(dep) = list.iter_mut().find(|d| d.moduleName == "coreinit") {
        dep.loadAttempted = true;
        let p: *mut RPLDependency = &raw mut **dep;
        // SAFETY: an entry of the list
        unsafe { RPLLoader_LoadDependency(p) };
        return;
    }
    debug_assert!(false, "RPLLoader_LoadCoreinit: no coreinit dependency");
}

/// `rplLoader_mainModule`
pub static RPL_LOADER_MAIN_MODULE: std::sync::atomic::AtomicPtr<RPLModule> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

/// `RPLLoader_SetMainModule`
///
/// # Safety
/// `rpl` must be a loaded module.
pub unsafe fn RPLLoader_SetMainModule(rpl: *mut RPLModule) {
    // SAFETY: a loaded module
    unsafe { (*rpl).entrypointCalled = true };
    RPL_LOADER_MAIN_MODULE.store(rpl, Ordering::Relaxed);
}

/// `RPLLoader_GetMainModuleHandle`
pub fn RPLLoader_GetMainModuleHandle() -> u32 {
    let main = RPL_LOADER_MAIN_MODULE.load(Ordering::Relaxed);
    // SAFETY: loader thread only
    if let Some(d) =
        unsafe { S_RPL_DEPENDENCY_LIST.get() }.iter().find(|d| d.rplLoaderContext == main)
    {
        return d.coreinitHandle;
    }
    debug_assert!(false, "RPLLoader_GetMainModuleHandle: no main module");
    0
}

/// Serializes tests that use the loader's global heaps and lists.
#[cfg(test)]
pub(crate) static LOADER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn module_with(raw: &mut Vec<u8>, sections: Vec<RPLFileSectionEntry>) -> RPLModule {
        RPLModule {
            sectionTable: sections,
            RPLRawData: (raw.as_mut_ptr(), raw.len()),
            ..RPLModule::default()
        }
    }

    #[test]
    fn relocations_and_far_jump() {
        use crate::cafe::hw::mmu::mmu::{MMU_RANGE_CEMU_AREA, memory_init};
        memory_init();
        let base = MMU_RANGE_CEMU_AREA.get_base().wrapping_add(0x12_0000);
        let ptr = memory_get_pointer_from_virtual_offset(base);
        let mut m = RPLModule::default();
        // HA16 / LO16 of 0x1234_8000: ha = 0x1235
        RPLLoader_ApplySingleReloc(
            &mut m,
            0,
            ptr,
            RPL_RELOC_HA16,
            false,
            2,
            0x8000,
            0x1234_0000,
            0,
        );
        RPLLoader_ApplySingleReloc(
            &mut m,
            0,
            ptr,
            RPL_RELOC_LO16,
            false,
            6,
            0x8000,
            0x1234_0000,
            0,
        );
        assert_eq!(read_u16be(base.wrapping_add(2)), 0x1235);
        assert_eq!(read_u16be(base.wrapping_add(6)), 0x8000);
        // REL24 in range: bl +0x100
        memory_write_u32(base.wrapping_add(8), 0x4800_0001);
        RPLLoader_ApplySingleReloc(
            &mut m,
            0,
            ptr,
            RPL_RELOC_REL24,
            false,
            8,
            0,
            base.wrapping_add(0x108),
            0,
        );
        assert_eq!(memory_read_u32(base.wrapping_add(8)), 0x4800_0101);
        // ADDR32
        RPLLoader_ApplySingleReloc(&mut m, 0, ptr, RPL_RELOC_ADDR32, false, 12, 4, 0xDEAD_0000, 0);
        assert_eq!(memory_read_u32(base.wrapping_add(12)), 0xDEAD_0004);
        assert_eq!(ppcasm_opc_r_templ_simm(11, 0, 0x1_2345), 0x0160_2345);
    }

    #[test]
    fn compressed_plain_and_bss_sections() {
        let payload: Vec<u8> = (0..200_u8).collect();
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&payload).unwrap();
        let compressed = z.finish().unwrap();
        let mut raw = vec![0_u8; 16];
        raw.extend(200_u32.to_be_bytes());
        raw.extend(&compressed);
        let comp_size = (4 + compressed.len()) as u32;
        raw.extend(&payload[..8]);
        let plain_offset = 16 + comp_size;
        let sections = vec![
            RPLFileSectionEntry {
                fileOffset: uint32be::new(16),
                sectionSize: uint32be::new(comp_size),
                flags: uint32be::new(SHF_RPL_COMPRESSED),
                ..Default::default()
            },
            RPLFileSectionEntry {
                fileOffset: uint32be::new(plain_offset),
                sectionSize: uint32be::new(8),
                ..Default::default()
            },
            RPLFileSectionEntry {
                r#type: uint32be::new(SHT_NOBITS),
                sectionSize: uint32be::new(0x20),
                ..Default::default()
            },
        ];
        let mut m = module_with(&mut raw, sections);
        assert_eq!(RPLLoader_LoadUncompressedSection(&mut m, 0).unwrap(), payload);
        assert_eq!(RPLLoader_LoadUncompressedSection(&mut m, 1).unwrap(), &payload[..8]);
        assert_eq!(RPLLoader_LoadUncompressedSection(&mut m, 2).unwrap(), vec![0; 0x20]);
        assert!(!m.hasError);
        assert!(RPLLoader_LoadUncompressedSection(&mut m, 3).is_none());
        assert!(m.hasError);
    }

    /// Headers of every RPX of the developer's titles (shocora.toml) parse, and the module name
    /// lands in the system area.
    #[test]
    fn process_headers_of_real_rpx() {
        let titles = cemu_ref::titles();
        if titles.is_empty() {
            eprintln!("no titles in shocora.toml; skipped");
            return;
        }
        crate::cafe::hw::mmu::mmu::memory_init();
        for title in titles {
            let Ok(rpx) = crate::cafe::cafe_system::find_rpx(&title) else { continue };
            let mut data = std::fs::read(&rpx).unwrap();
            let name = rpx.file_stem().unwrap().to_str().unwrap().to_owned();
            let size = u32::try_from(data.len()).unwrap();
            let m = unsafe { RPLLoader_ProcessHeaders(&name, data.as_mut_ptr(), size) }
                .unwrap_or_else(|| panic!("{}", rpx.display()));
            assert!(m.is_rpx(), "{}", rpx.display());
            assert_eq!(
                m.sectionTable.len(),
                usize::from(m.rplHeader.sectionTableEntryCount.value())
            );
            assert_eq!(m.crcTable.len(), m.sectionTable.len());
            // the stored FILEINFO CRC matches
            assert_eq!(
                crc32_calc(0, &m.sectionData_fileInfo),
                m.get_section_crc(m.sectionTable.len() - 1)
            );
            let p = memory_get_pointer_from_virtual_offset(m.ppcName);
            let stored = unsafe { std::ffi::CStr::from_ptr(p.cast()) };
            assert_eq!(stored.to_str().unwrap(), format!("{name}.rpx"));
            eprintln!(
                "{}: {} sections, ppcName {:08x}",
                rpx.display(),
                m.sectionTable.len(),
                m.ppcName
            );
        }
    }

    /// The whole RPX of the first title (or of `CEMU_REF_TITLE`, e.g. an update directory) maps
    /// into guest memory (`RPLLoader_LoadFromMemory`). Its `patchCRC` is what Cemu logs as
    /// "Loaded module '...' with checksum".
    #[test]
    fn load_real_rpx_from_memory() {
        let title = std::env::var_os("CEMU_REF_TITLE")
            .map(std::path::PathBuf::from)
            .or_else(|| cemu_ref::titles().into_iter().next());
        let Some(title) = title else {
            eprintln!("no titles in shocora.toml; skipped");
            return;
        };
        let _lock = LOADER_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let rpx = crate::cafe::cafe_system::find_rpx(&title).unwrap();
        let mut data = std::fs::read(&rpx).unwrap();
        RPLLoader_UnloadAll();
        crate::cafe::hw::mmu::mmu::memory_unmap_for_current_title();
        crate::cafe::hw::mmu::mmu::memory_init();
        crate::cafe::hw::mmu::mmu::memory_map_for_current_title();
        RPLLoader_InitState();
        let size = u32::try_from(data.len()).unwrap();
        let name = rpx.to_string_lossy().replace('\\', "/");
        // CafeSystem: RPLLoader_LoadCoreinit adds coreinit first (handle 0x1000, TLS index 1),
        // then LoadMainExecutable adds the RPX (0x1001, 2)
        RPLLoader_LoadCoreinit();
        RPLLoader_AddDependency(&name, true);
        let rpl = unsafe { RPLLoader_LoadFromMemory(data.as_mut_ptr(), size, &name) };
        assert!(!rpl.is_null());
        let rpl = unsafe { &*rpl };
        let deps: Vec<String> =
            unsafe { S_RPL_DEPENDENCY_LIST.get() }.iter().map(|d| d.moduleName.clone()).collect();
        eprintln!(
            "{}: text {:08x} data {:08x} entry {:08x} sdata {:08x}/{:08x} patchCRC {:08x} deps {deps:?}",
            rpl.moduleName,
            rpl.regionMappingBase_text,
            rpl.regionMappingBase_data,
            rpl.entrypoint,
            RPL_LOADER_SDATA_ADDR.load(Ordering::Relaxed),
            RPL_LOADER_SDATA2_ADDR.load(Ordering::Relaxed),
            rpl.patchCRC,
        );
        assert!(rpl.entrypoint >= rpl.regionMappingBase_text);
        // compare with Cemu's memory at the same point (cemu_ref/*/snapshot.bin of this RPX)
        for path in cemu_ref::snapshot::snapshots() {
            let snap = cemu_ref::snapshot::read(&path).unwrap();
            if snap.patch_crc != rpl.patchCRC {
                eprintln!("{}: other RPX ({:08x}); skipped", path.display(), snap.patch_crc);
                continue;
            }
            assert_eq!(snap.entrypoint, rpl.entrypoint, "entrypoint");
            assert_eq!(snap.sda1, RPL_LOADER_SDATA_ADDR.load(Ordering::Relaxed), "r13");
            assert_eq!(snap.sda2, RPL_LOADER_SDATA2_ADDR.load(Ordering::Relaxed), "r2");
            let ours = [
                (rpl.regionMappingBase_text, rpl.regionSize_text),
                (rpl.regionMappingBase_data, rpl.regionSize_data),
                (rpl.regionMappingBase_loaderInfo, rpl.regionSize_loaderInfo),
            ];
            for (region, (addr, size)) in snap.regions.iter().zip(ours) {
                assert_eq!(region.addr, addr, "region base");
                assert_eq!(region.data.len(), size as usize, "region {addr:08x} size");
                let mem = unsafe {
                    std::slice::from_raw_parts(
                        memory_get_pointer_from_virtual_offset(addr),
                        size as usize,
                    )
                };
                let diffs: Vec<usize> =
                    (0..mem.len()).filter(|&i| mem[i] != region.data[i]).collect();
                assert!(
                    diffs.is_empty(),
                    "region {addr:08x}: {} bytes differ, first at {:08x} (ours {:02x}, Cemu {:02x})",
                    diffs.len(),
                    addr.wrapping_add(diffs[0] as u32),
                    mem[diffs[0]],
                    region.data[diffs[0]]
                );
                eprintln!("region {addr:08x} ({size:#x} bytes) matches Cemu");
            }
        }
        // every dependency is HLE here (no ported COS modules), so imports become HLE stubs
        unsafe { RPLLoader_SetMainModule(std::ptr::from_ref(rpl).cast_mut()) };
        RPLLoader_UpdateDependencies();
        assert!(rpl.isLinked);
        // the counters keep running across titles (as in Cemu): the RPX comes right after coreinit
        let coreinit = unsafe { S_RPL_DEPENDENCY_LIST.get() }
            .iter()
            .find(|d| d.moduleName == "coreinit")
            .unwrap();
        let (coreinit_handle, coreinit_tls) = (coreinit.coreinitHandle, coreinit.tlsModuleIndex);
        assert_eq!(RPLLoader_GetMainModuleHandle(), coreinit_handle + 1);
        assert_eq!(rpl.fileInfo.tlsModuleIndex, coreinit_tls + 1);
    }
}
