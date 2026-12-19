//! Port of `src/Cafe/OS/RPL/rpl_structs.h`.
use crate::cafe::hw::mmu::mmu::MPTR;
use crate::common::betype::{sint16be, uint16be, uint32be};
use crate::util::chunked_heap::chunked_heap::ChunkedFlatAllocator;
use std::collections::HashMap;

pub const RPL_MODULE_NAME_LENGTH: usize = 64;
pub const RPL_MODULE_PATH_LENGTH: usize = 256;

// types
pub const SHT_RPL_EXPORTS: u32 = 0x80000001;
pub const SHT_RPL_IMPORTS: u32 = 0x80000002;
pub const SHT_RPL_CRCS: u32 = 0x80000003;
pub const SHT_RPL_FILEINFO: u32 = 0x80000004;

pub const SHT_PROGBITS: u32 = 0x00000001;
pub const SHT_SYMTAB: u32 = 0x00000002;
pub const SHT_STRTAB: u32 = 0x00000003;
pub const SHT_RELA: u32 = 0x00000004;
pub const SHT_HASH: u32 = 0x00000005;
pub const SHT_DYNAMIC: u32 = 0x00000006;
pub const SHT_NOTE: u32 = 0x00000007;
/// this section contains no data
pub const SHT_NOBITS: u32 = 0x00000008;
pub const SHT_REL: u32 = 0x00000009;
pub const SHT_SHLIB: u32 = 0x0000000A;
pub const SHT_DYNSYM: u32 = 0x0000000B;

// flags
pub const SHF_EXECUTE: u32 = 0x00000004;
pub const SHF_RPL_COMPRESSED: u32 = 0x08000000;
pub const SHF_TLS: u32 = 0x04000000;

// relocs
pub const RPL_RELOC_ADDR32: u32 = 1;
pub const RPL_RELOC_LO16: u32 = 4;
pub const RPL_RELOC_HI16: u32 = 5;
pub const RPL_RELOC_HA16: u32 = 6;
pub const RPL_RELOC_REL24: u32 = 10;
pub const RPL_RELOC_REL14: u32 = 11;

pub const R_PPC_DTPMOD32: u32 = 68;
pub const R_PPC_DTPREL32: u32 = 78;

pub const R_PPC_REL16_HA: u32 = 251;
pub const R_PPC_REL16_HI: u32 = 252;
pub const R_PPC_REL16_LO: u32 = 253;

/// `HLE_MODULE_PTR`
pub const HLE_MODULE_PTR: *mut RPLModule = usize::MAX as *mut RPLModule;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct RPLFileRelocEntry {
    /* +0x00 */ pub relocOffset: uint32be,
    /* +0x04 */ pub symbolIndexAndType: uint32be,
    /* +0x08 */ pub relocAddend: uint32be,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct RPLFileSectionEntry {
    /* +0x00 */ pub nameOffset: uint32be,
    /* +0x04 */ pub r#type: uint32be,
    /* +0x08 */ pub flags: uint32be,
    /* +0x0C */ pub virtualAddress: uint32be,
    /* +0x10 */ pub fileOffset: uint32be,
    /* +0x14 */ pub sectionSize: uint32be,
    /* +0x18 */ pub symtabSectionIndex: uint32be,
    /* +0x1C */ pub relocTargetSectionIndex: uint32be,
    /* +0x20 */ pub alignment: uint32be,
    /// for symtab: Size of each symbol entry
    /* +0x24 */
    pub symbolEntrySize: uint32be,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct RPLFileHeader {
    /* +0x00 */ pub magic1: uint32be,
    /// probably version?
    /* +0x04 */
    pub version04: u8,
    /// probably version?
    /* +0x05 */
    pub ukn05: u8,
    /// probably version?
    /* +0x06 */
    pub ukn06: u8,
    /// part of second magic
    /* +0x07 */
    pub magic2_0: u8,
    /// part of second magic
    /* +0x08 */
    pub magic2_1: u8,
    /* +0x09 */ pub ukn09: u8,
    /* +0x0A */ pub ukn0A: u8,
    /* +0x0B */ pub ukn0B: u8,
    /* +0x0C */ pub dataRegionSize: uint32be,
    /* +0x10 */ pub ukn10: u8,
    /* +0x11 */ pub ukn11: u8,
    /* +0x12 */ pub ukn12: uint16be,
    /* +0x14 */ pub ukn14: uint32be,
    /* +0x18 */ pub entrypoint: uint32be,
    /* +0x1C */ pub ukn1C: uint32be,
    /* +0x20 */ pub sectionTableOffset: uint32be,
    /* +0x24 */ pub ukn24: uint32be,
    /* +0x28 */ pub ukn28: uint16be,
    /* +0x2A */ pub programHeaderTableEntrySize: uint16be,
    /* +0x2C */ pub programHeaderTableEntryCount: uint16be,
    /* +0x2E */ pub sectionTableEntrySize: uint16be,
    /* +0x30 */ pub sectionTableEntryCount: uint16be,
    /* +0x32 */ pub nameSectionIndex: uint16be,
}

const _: () = assert!(std::mem::offset_of!(RPLFileHeader, dataRegionSize) == 0xC);
const _: () = assert!(std::mem::offset_of!(RPLFileHeader, programHeaderTableEntrySize) == 0x2A);
const _: () = assert!(std::mem::size_of::<RPLFileSectionEntry>() == 0x28);

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct RPLFileInfoData {
    /// always 0xCAFE0402
    /* +0x00 */
    pub fileInfoMagic: uint32be,
    /// text region size
    /* +0x04 */
    pub textRegionSize: uint32be,
    /// base align text
    /* +0x08 */
    pub ukn08: uint32be,
    /// size of data sections
    /* +0x0C */
    pub dataRegionSize: uint32be,
    /// base align data?
    /* +0x10 */
    pub baseAlign: uint32be,
    /* +0x14 */ pub ukn14: uint32be,
    /* +0x18 */ pub ukn18: uint32be,
    /* +0x1C */ pub ukn1C: uint32be,
    /* +0x20 */ pub trampolineAdjustment: uint32be,
    /* +0x24 */ pub sdataBase1: uint32be,
    /* +0x28 */ pub sdataBase2: uint32be,
    /* +0x2C */ pub ukn2C: uint32be,
    /* +0x30 */ pub ukn30: uint32be,
    /* +0x34 */ pub flags: uint32be,
    /* +0x38 */ pub ukn38: uint32be,
    /* +0x3C */ pub ukn3C: uint32be,
    /* +0x40 */ pub minimumToolkitVersion: uint32be,
    /* +0x44 */ pub ukn44: uint32be,
    /* +0x48 */ pub ukn48: uint32be,
    /* +0x4C */ pub ukn4C: uint32be,
    /* +0x50 */ pub ukn50: uint32be,
    /* +0x54 */ pub ukn54: uint32be,
    /* +0x58 */ pub tlsModuleIndex: sint16be,
}

const _: () = assert!(std::mem::offset_of!(RPLFileInfoData, tlsModuleIndex) == 0x58);

#[derive(Clone, Copy, Debug)]
pub struct RPLSectionAddressEntry {
    pub ptr: *mut u8,
}

impl Default for RPLSectionAddressEntry {
    fn default() -> Self {
        Self { ptr: std::ptr::null_mut() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct RPLFileExportTableEntry {
    pub virtualOffset: uint32be,
    pub nameOffset: uint32be,
}

/// `RPLModule::fileInfo`, the parsed FILEINFO
#[derive(Clone, Copy, Default, Debug)]
pub struct RPLModuleFileInfo {
    /// size of region containing all text sections
    pub textRegionSize: u32,
    /// size of region containing all data sections
    pub dataRegionSize: u32,
    pub baseAlign: u32,
    pub ukn14: u32,
    pub trampolineAdjustment: u32,
    pub ukn4C: u32,
    pub tlsModuleIndex: i16,
    pub sdataBase1: u32,
    pub sdataBase2: u32,
    pub flags: u32,
}

/// `struct RPLModule`
pub struct RPLModule {
    pub rplHeader: RPLFileHeader,
    pub sectionTable: Vec<RPLFileSectionEntry>,
    pub entrypoint: u32,

    /// base destination address for text region (`MEMPTR<void>`)
    pub regionMappingBase_text: MPTR,
    /// base destination address for data region
    pub regionMappingBase_data: MPTR,
    /// base destination address for loaderInfo region
    pub regionMappingBase_loaderInfo: MPTR,
    /// name of the module in PPC memory (`MEMPTR<char>`)
    pub ppcName: MPTR,
    pub tempRegionPtr: *mut u8,
    pub tempRegionAllocSize: u32,

    pub exportDCount: u32,
    pub exportDDataPtr: *mut RPLFileExportTableEntry,
    pub exportFCount: u32,
    pub exportFDataPtr: *mut RPLFileExportTableEntry,

    pub moduleName: String,

    pub sectionAddressTable: Vec<RPLSectionAddressEntry>,

    pub tlsStartAddress: u32,
    pub tlsEndAddress: u32,
    pub regionSize_text: u32,
    pub regionOrigAddr_text: u32,
    pub regionSize_data: u32,
    pub regionOrigAddr_data: u32,
    pub regionSize_loaderInfo: u32,

    /// Cemuhook style module crc for patches.txt
    pub patchCRC: u32,

    // trampoline management
    pub heapTrampolineArea: ChunkedFlatAllocator<{ 16 * 1024 }>,
    pub trampolineMap: HashMap<MPTR, MPTR>,

    // section data
    pub sectionData_fileInfo: Vec<u8>,
    pub sectionData_crc: Vec<u8>,

    pub fileInfo: RPLModuleFileInfo,
    /// parsed CRC
    pub crcTable: Vec<u32>,

    // state
    /// set to true if _linkModule was called on this module
    pub isLinked: bool,
    /// set if entrypoint was called
    pub entrypointCalled: bool,

    // allocator
    pub funcAlloc: uint32be,
    pub funcFree: uint32be,

    /// replaces rplData ptr (`std::span<uint8>`)
    pub RPLRawData: (*mut u8, usize),

    pub hasError: bool,
}

impl Default for RPLModule {
    fn default() -> Self {
        Self {
            rplHeader: RPLFileHeader::default(),
            sectionTable: Vec::new(),
            entrypoint: 0,
            regionMappingBase_text: 0,
            regionMappingBase_data: 0,
            regionMappingBase_loaderInfo: 0,
            ppcName: 0,
            tempRegionPtr: std::ptr::null_mut(),
            tempRegionAllocSize: 0,
            exportDCount: 0,
            exportDDataPtr: std::ptr::null_mut(),
            exportFCount: 0,
            exportFDataPtr: std::ptr::null_mut(),
            moduleName: String::new(),
            sectionAddressTable: Vec::new(),
            tlsStartAddress: 0,
            tlsEndAddress: 0,
            regionSize_text: 0,
            regionOrigAddr_text: 0,
            regionSize_data: 0,
            regionOrigAddr_data: 0,
            regionSize_loaderInfo: 0,
            patchCRC: 0,
            heapTrampolineArea: ChunkedFlatAllocator::default(),
            trampolineMap: HashMap::new(),
            sectionData_fileInfo: Vec::new(),
            sectionData_crc: Vec::new(),
            fileInfo: RPLModuleFileInfo::default(),
            crcTable: Vec::new(),
            isLinked: false,
            entrypointCalled: false,
            funcAlloc: uint32be::default(),
            funcFree: uint32be::default(),
            RPLRawData: (std::ptr::null_mut(), 0),
            hasError: false,
        }
    }
}

impl RPLModule {
    /// `GetSectionCRC`
    pub fn get_section_crc(&self, section_index: usize) -> u32 {
        self.crcTable.get(section_index).copied().unwrap_or(0)
    }

    /// `IsRPX`
    pub const fn is_rpx(&self) -> bool {
        (self.fileInfo.flags & 2) != 0
    }
}

/// `struct RPLDependency`
pub struct RPLDependency {
    pub moduleName: String,
    pub isMainExecutable: bool,
    pub loadAttempted: bool,
    pub hleEntrypointCalled: bool,
    /// name is a known Cafe OS system RPL
    pub isCafeOSModule: bool,
    /// context of loaded module, can be nullptr for HLE COS modules
    pub rplLoaderContext: *mut RPLModule,
    /// set if this is a HLE module
    pub rplHLEModule: Option<&'static dyn super::cos_module::COSModule>,
    pub referenceCount: i32,
    /// fake handle for coreinit
    pub coreinitHandle: u32,
    /// tls module index assigned to this dependency
    pub tlsModuleIndex: i16,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_cemu() {
        assert_eq!(std::mem::size_of::<RPLFileHeader>(), 0x34);
        assert_eq!(std::mem::size_of::<RPLFileRelocEntry>(), 0xC);
        assert_eq!(std::mem::size_of::<RPLFileExportTableEntry>(), 8);
        let mut m = RPLModule::default();
        m.fileInfo.flags = 2;
        m.crcTable = vec![7];
        assert!(m.is_rpx());
        assert_eq!((m.get_section_crc(0), m.get_section_crc(1)), (7, 0));
    }
}
