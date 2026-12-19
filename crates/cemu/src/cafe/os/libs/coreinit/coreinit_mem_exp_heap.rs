//! Port of `src/Cafe/OS/libs/coreinit/coreinit_MEM_ExpHeap.h` / `coreinit_MEM_ExpHeap.cpp`.
//!
//! So far the heap itself; not yet `MEMVisitAllocatedForExpHeap`, the allocator functions, the exports and
//! the legacy `expheap_load`).
//!
//! Cemu computes with host pointers (`uintptr_t`), which never wrap below the guest base. Here the
//! addresses are guest addresses held in `i64`, so sums and differences order the same way.
use super::coreinit_mem::{
    HEAP_FILL_TYPE, MEM_HEAP_OPTION_CLEAR, MEM_HEAP_OPTION_FILL, MEM_HEAP_OPTION_NONE,
    MEMBaseDestroyHeap, MEMGetFillValForHeap, MEMHeapBase, MEMHeapHandle, MEMHeapMagic,
    MEMHeapTable_Add, MEMHeapTable_Remove, MEMInitHeapBase, MIN_ALIGNMENT_MINUS_ONE,
    MEM_HEAP_DEFAULT_ALIGNMENT, heap_base,
};
use crate::cafe::hw::mmu::mmu::{MPTR, memory_get_pointer_from_virtual_offset};
use crate::cemu::logging::cemu_logging::LogType;
use crate::common::betype::{uint16be, uint32be};
use std::mem::offset_of;

/// `MEM_EXPHEAP_ALLOC_MODE_FIRST` / `_NEAR`
pub const MEM_EXPHEAP_ALLOC_MODE_FIRST: u16 = 0;
pub const MEM_EXPHEAP_ALLOC_MODE_NEAR: u16 = 1;
/// `MEM_EXPHEAP_USE_ALIGN_MARGIN`
pub const MEM_EXPHEAP_USE_ALIGN_MARGIN: u16 = 2;

/// `MEMExpHeapAllocDirection`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MEMExpHeapAllocDirection {
    HEAD = 0,
    TAIL = 1,
}

/// `MBlockChain2_t`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct MBlockChain2_t {
    pub headMBlock: uint32be,
    pub tailMBlock: uint32be,
}
const _: () = assert!(size_of::<MBlockChain2_t>() == 8);

/// `MEMExpHeapHead40_t`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct MEMExpHeapHead40_t {
    /* +0x00 */ pub chainFreeBlocks: MBlockChain2_t,
    /* +0x08 */ pub chainUsedBlocks: MBlockChain2_t,
    /* +0x10 */ pub groupID: u16,
    /* +0x12 */ pub fields: u16, // Bit 0 -> Alloc mode, Bit 1 -> Allocate within alignment
}
const _: () = assert!(size_of::<MEMExpHeapHead40_t>() == 0x14);

/// `MEMExpHeapHead2`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct MEMExpHeapHead2 {
    pub base: MEMHeapBase,
    /* +0x34 */ pub ukn34: uint32be,
    /* +0x38 */ pub ukn38: uint32be,
    /* +0x3C */ pub ukn3C: uint32be,
    /* +0x40 */ pub expHeapHead: MEMExpHeapHead40_t,
}
const _: () = assert!(size_of::<MEMExpHeapHead2>() == 0x54);

/// `MBLOCK_TYPE_FREE` ('FR') / `MBLOCK_TYPE_USED` ('UD')
const MBLOCK_TYPE_FREE: u16 = u16::from_be_bytes(*b"FR");
const MBLOCK_TYPE_USED: u16 = u16::from_be_bytes(*b"UD");

/// `MBlock2_t`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct MBlock2_t {
    pub fields: uint32be,     // 0x00
    pub dataSize: uint32be,   // 0x04 | size of raw data (excluding size of this struct)
    pub prevBlock: uint32be,  // 0x08
    pub nextBlock: uint32be,  // 0x0C
    pub typeCode: uint16be,   // 0x10
    pub padding: uint16be,    // 0x12
}
const _: () = assert!(size_of::<MBlock2_t>() == 0x14);
const MBLOCK_SIZE: i64 = size_of::<MBlock2_t>() as i64;

/// `ExpMemBlockRegion`
#[derive(Clone, Copy, Debug, Default)]
struct ExpMemBlockRegion {
    start: i64,
    end: i64,
}

fn mptr(a: i64) -> MPTR {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let a = a as u32;
    a
}

fn mblock<'a>(block: i64) -> &'a mut MBlock2_t {
    // SAFETY: memory blocks are inside the heap, in mapped guest memory
    unsafe { &mut *memory_get_pointer_from_virtual_offset(mptr(block)).cast::<MBlock2_t>() }
}

fn exp_heap<'a>(heap: MEMHeapHandle) -> &'a mut MEMExpHeapHead2 {
    // SAFETY: an ExpHeap header in mapped guest memory
    unsafe { &mut *memory_get_pointer_from_virtual_offset(heap).cast::<MEMExpHeapHead2>() }
}

/// A block chain inside an ExpHeap header, by guest address
fn chain<'a>(blockChain: i64) -> &'a mut MBlockChain2_t {
    // SAFETY: a chain inside an ExpHeap header
    unsafe { &mut *memory_get_pointer_from_virtual_offset(mptr(blockChain)).cast::<MBlockChain2_t>() }
}

const FREE_CHAIN_OFFSET: i64 = (offset_of!(MEMExpHeapHead2, expHeapHead)
    + offset_of!(MEMExpHeapHead40_t, chainFreeBlocks)) as i64;
const USED_CHAIN_OFFSET: i64 = (offset_of!(MEMExpHeapHead2, expHeapHead)
    + offset_of!(MEMExpHeapHead40_t, chainUsedBlocks)) as i64;

/// `EXP_HEAP_GET_FROM_FREE_BLOCKCHAIN`
fn EXP_HEAP_GET_FROM_FREE_BLOCKCHAIN<'a>(blockChain: i64) -> &'a mut MEMExpHeapHead2 {
    exp_heap(mptr(blockChain.wrapping_sub(FREE_CHAIN_OFFSET)))
}

/// `MBLOCK_GET_HEADER`
const fn MBLOCK_GET_HEADER(mblock: i64) -> i64 {
    mblock.wrapping_sub(MBLOCK_SIZE)
}

/// `MBLOCK_GET_MEMORY`
const fn MBLOCK_GET_MEMORY(mblock: i64) -> i64 {
    mblock.wrapping_add(MBLOCK_SIZE)
}

/// `MBLOCK_GET_END`
fn MBLOCK_GET_END(mblock: i64) -> i64 {
    mblock.wrapping_add(MBLOCK_SIZE).wrapping_add(i64::from(mblock_ref(mblock).dataSize.value()))
}

fn mblock_ref<'a>(block: i64) -> &'a MBlock2_t {
    mblock(block)
}

fn memset(start: i64, value: u32, size: i64) {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (value, size) = (value as u8, size as usize);
    // SAFETY: a range inside the heap
    unsafe { std::ptr::write_bytes(memory_get_pointer_from_virtual_offset(mptr(start)), value, size) };
}

/// `_MEMExpHeap_InitMBlock`
fn _MEMExpHeap_InitMBlock(region: &ExpMemBlockRegion, typeCode: u16) -> i64 {
    let mBlock = mblock(region.start);
    *mBlock = MBlock2_t::default();
    mBlock.typeCode.set(typeCode);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let dataSize = region.end.wrapping_sub(region.start.wrapping_add(MBLOCK_SIZE)) as u32;
    mBlock.dataSize.set(dataSize);
    region.start
}

/// `_MEMExpHeap_GetRegionOfMBlock`
fn _MEMExpHeap_GetRegionOfMBlock(region: &mut ExpMemBlockRegion, memBlock: i64) {
    let b = mblock_ref(memBlock);
    let alignment = b.fields.value().wrapping_shr(8) & 0x7F_FFFF;
    region.start = memBlock.wrapping_sub(i64::from(alignment));
    region.end = memBlock.wrapping_add(MBLOCK_SIZE).wrapping_add(i64::from(b.dataSize.value()));
}

/// `_MEMExpHeap_RemoveMBlock`: returns the previous block (0 if none)
fn _MEMExpHeap_RemoveMBlock(blockChain: i64, block: i64) -> i64 {
    let b = *mblock_ref(block);
    let prevBlock = i64::from(b.prevBlock.value());
    let nextBlock = i64::from(b.nextBlock.value());
    if prevBlock != 0 {
        mblock(prevBlock).nextBlock = b.nextBlock;
    } else {
        chain(blockChain).headMBlock = b.nextBlock;
    }
    if nextBlock != 0 {
        mblock(nextBlock).prevBlock = b.prevBlock;
    } else {
        chain(blockChain).tailMBlock = b.prevBlock;
    }
    prevBlock
}

/// `_MEMExpHeap_InsertMBlock`
fn _MEMExpHeap_InsertMBlock(blockChain: i64, newBlock: i64, prevBlock: i64) -> i64 {
    mblock(newBlock).prevBlock.set(mptr(prevBlock));
    let nextBlock;
    if prevBlock != 0 {
        nextBlock = mblock_ref(prevBlock).nextBlock.value();
        mblock(prevBlock).nextBlock.set(mptr(newBlock));
    } else {
        nextBlock = chain(blockChain).headMBlock.value();
        chain(blockChain).headMBlock.set(mptr(newBlock));
    }
    mblock(newBlock).nextBlock.set(nextBlock);
    if nextBlock != 0 {
        mblock(i64::from(nextBlock)).prevBlock.set(mptr(newBlock));
    } else {
        chain(blockChain).tailMBlock.set(mptr(newBlock));
    }
    newBlock
}

/// `_MEMExpHeap_RecycleRegion`
fn _MEMExpHeap_RecycleRegion(blockChain: i64, region: &ExpMemBlockRegion) -> bool {
    let mut newRegion = *region;
    let mut prev = 0_i64;
    let mut find = i64::from(chain(blockChain).headMBlock.value());
    while find != 0 {
        let findMBlock = find;
        let blockAddr = findMBlock;
        if blockAddr >= region.start {
            if blockAddr == region.end {
                newRegion.end = MBLOCK_GET_END(findMBlock);
                _MEMExpHeap_RemoveMBlock(blockChain, findMBlock);
                let heap = EXP_HEAP_GET_FROM_FREE_BLOCKCHAIN(blockChain);
                if u32::from(heap.base.flags) & MEM_HEAP_OPTION_FILL != 0 {
                    let fillVal = MEMGetFillValForHeap(HEAP_FILL_TYPE::ON_FREE);
                    memset(findMBlock, fillVal, MBLOCK_SIZE);
                }
            }
            break;
        }
        prev = find;
        find = i64::from(mblock_ref(findMBlock).nextBlock.value());
    }

    if prev != 0 {
        let prevMBlock = prev;
        if MBLOCK_GET_END(prevMBlock) == region.start {
            newRegion.start = prevMBlock;
            prev = _MEMExpHeap_RemoveMBlock(blockChain, prevMBlock);
        }
    }

    if (newRegion.end.wrapping_sub(newRegion.start) as u64) < MBLOCK_SIZE as u64 {
        return false;
    }

    let heap = EXP_HEAP_GET_FROM_FREE_BLOCKCHAIN(blockChain);
    if u32::from(heap.base.flags) & MEM_HEAP_OPTION_FILL != 0 {
        let fillVal = MEMGetFillValForHeap(HEAP_FILL_TYPE::ON_FREE);
        memset(region.start, fillVal, region.end.wrapping_sub(region.start));
    }

    let newBlock = _MEMExpHeap_InitMBlock(&newRegion, MBLOCK_TYPE_FREE);
    _MEMExpHeap_InsertMBlock(blockChain, newBlock, prev);
    true
}

/// `_MEMExpHeap_AllocUsedBlockFromFreeBlock`
fn _MEMExpHeap_AllocUsedBlockFromFreeBlock(
    blockChain: i64,
    freeBlock: i64,
    blockMemStart: i64,
    size: u32,
    direction: MEMExpHeapAllocDirection,
) -> MPTR {
    let heap = EXP_HEAP_GET_FROM_FREE_BLOCKCHAIN(blockChain);
    let heapAddr = blockChain.wrapping_sub(FREE_CHAIN_OFFSET);

    let mut freeRegion = ExpMemBlockRegion::default();
    _MEMExpHeap_GetRegionOfMBlock(&mut freeRegion, freeBlock);

    let mut newRegion =
        ExpMemBlockRegion { start: blockMemStart.wrapping_add(i64::from(size)), end: freeRegion.end };
    freeRegion.end = blockMemStart.wrapping_sub(MBLOCK_SIZE);

    let mut prevBlock = _MEMExpHeap_RemoveMBlock(blockChain, freeBlock);

    let align_margin = heap.expHeapHead.fields & MEM_EXPHEAP_USE_ALIGN_MARGIN != 0;
    if (freeRegion.end.wrapping_sub(freeRegion.start) as u64) >= 0x18
        && (direction != MEMExpHeapAllocDirection::HEAD || align_margin)
    {
        let newBlock = _MEMExpHeap_InitMBlock(&freeRegion, MBLOCK_TYPE_FREE);
        prevBlock = _MEMExpHeap_InsertMBlock(blockChain, newBlock, prevBlock);
    } else {
        freeRegion.end = freeRegion.start;
    }

    if (newRegion.end.wrapping_sub(newRegion.start) as u64) >= 0x18
        && (direction != MEMExpHeapAllocDirection::TAIL || align_margin)
    {
        let newBlock = _MEMExpHeap_InitMBlock(&newRegion, MBLOCK_TYPE_FREE);
        _MEMExpHeap_InsertMBlock(blockChain, newBlock, prevBlock);
    } else {
        newRegion.start = newRegion.end;
    }

    let options = u32::from(heap.base.flags);
    if options & MEM_HEAP_OPTION_CLEAR != 0 {
        memset(freeRegion.end, 0, newRegion.start.wrapping_sub(freeRegion.end));
    } else if options & MEM_HEAP_OPTION_FILL != 0 {
        let fillValue = MEMGetFillValForHeap(HEAP_FILL_TYPE::ON_ALLOC);
        memset(freeRegion.end, fillValue, newRegion.start.wrapping_sub(freeRegion.end));
    }

    let allocRegion =
        ExpMemBlockRegion { start: blockMemStart.wrapping_sub(MBLOCK_SIZE), end: newRegion.start };
    let newBlock = _MEMExpHeap_InitMBlock(&allocRegion, MBLOCK_TYPE_USED);

    let mut fields = mblock_ref(newBlock).fields.value();
    if direction == MEMExpHeapAllocDirection::TAIL {
        fields |= 0x8000_0000;
    } else {
        fields &= !0x8000_0000;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let alignmentPadding = newBlock.wrapping_sub(freeRegion.end) as u32;
    fields |= (alignmentPadding & 0x7F_FFFF).wrapping_shl(8);
    fields |= u32::from(heap.expHeapHead.groupID) & 0xFF;
    mblock(newBlock).fields.set(fields);

    let tailBlock = i64::from(heap.expHeapHead.chainUsedBlocks.tailMBlock.value());
    _MEMExpHeap_InsertMBlock(heapAddr.wrapping_add(USED_CHAIN_OFFSET), newBlock, tailBlock);

    mptr(blockMemStart)
}

/// `_MEMExpHeap_AllocFromTail`
fn _MEMExpHeap_AllocFromTail(heap: MEMHeapHandle, size: u32, alignment: i32) -> MPTR {
    let expHeap = exp_heap(heap);
    let searchForFirstEntry = (expHeap.expHeapHead.fields & 1) == MEM_EXPHEAP_ALLOC_MODE_FIRST;
    let alignmentMinusOne = i64::from(alignment.wrapping_sub(1));

    let mut freeBlock = 0_i64;
    let mut blockMemStart = 0_i64;
    let mut foundSize = u32::MAX;

    let mut findBlock = i64::from(expHeap.expHeapHead.chainFreeBlocks.tailMBlock.value());
    while findBlock != 0 {
        let blockMemory = MBLOCK_GET_MEMORY(findBlock);
        let dataSize = mblock_ref(findBlock).dataSize.value();
        let alignedEndBlockMemory = blockMemory
            .wrapping_add(i64::from(dataSize))
            .wrapping_sub(i64::from(size))
            & !alignmentMinusOne;
        let prev = i64::from(mblock_ref(findBlock).prevBlock.value());
        if alignedEndBlockMemory < blockMemory || foundSize <= dataSize {
            findBlock = prev;
            continue;
        }
        freeBlock = findBlock;
        blockMemStart = alignedEndBlockMemory;
        foundSize = dataSize;
        if searchForFirstEntry || foundSize == size {
            break;
        }
        findBlock = prev;
    }

    if freeBlock == 0 {
        return 0;
    }
    _MEMExpHeap_AllocUsedBlockFromFreeBlock(
        i64::from(heap).wrapping_add(FREE_CHAIN_OFFSET),
        freeBlock,
        blockMemStart,
        size,
        MEMExpHeapAllocDirection::TAIL,
    )
}

/// `_MEMExpHeap_AllocFromHead`
fn _MEMExpHeap_AllocFromHead(heap: MEMHeapHandle, size: u32, alignment: i32) -> MPTR {
    let expHeap = exp_heap(heap);
    let searchForFirstEntry = (expHeap.expHeapHead.fields & 1) == MEM_EXPHEAP_ALLOC_MODE_FIRST;
    let alignmentMinusOne = i64::from(alignment.wrapping_sub(1));

    let mut freeBlock = 0_i64;
    let mut blockMemStart = 0_i64;
    let mut foundSize = u32::MAX;

    let mut findBlock = i64::from(expHeap.expHeapHead.chainFreeBlocks.headMBlock.value());
    while findBlock != 0 {
        let blockMemory = MBLOCK_GET_MEMORY(findBlock);
        let alignedBlockMemory = blockMemory.wrapping_add(alignmentMinusOne) & !alignmentMinusOne;
        let dataSize = mblock_ref(findBlock).dataSize.value();
        let next = i64::from(mblock_ref(findBlock).nextBlock.value());
        // `dataSize < alignedBlockMemory - blockMemory + size` compares as uintptr_t
        let needed = alignedBlockMemory.wrapping_sub(blockMemory).wrapping_add(i64::from(size)) as u64;
        if u64::from(dataSize) < needed || foundSize <= dataSize {
            findBlock = next;
            continue;
        }
        freeBlock = findBlock;
        blockMemStart = alignedBlockMemory;
        foundSize = dataSize;
        if searchForFirstEntry || foundSize == size {
            break;
        }
        findBlock = next;
    }

    if freeBlock == 0 {
        return 0;
    }
    _MEMExpHeap_AllocUsedBlockFromFreeBlock(
        i64::from(heap).wrapping_add(FREE_CHAIN_OFFSET),
        freeBlock,
        blockMemStart,
        size,
        MEMExpHeapAllocDirection::HEAD,
    )
}

/// `_MEMExpHeap_InitHeap`
fn _MEMExpHeap_InitHeap(startAddress: MPTR, endAddress: MPTR, createFlags: u32) -> MEMHeapHandle {
    let header = startAddress;
    let heapStart = startAddress.wrapping_add(size_of::<MEMExpHeapHead2>() as u32);

    MEMInitHeapBase(header, MEMHeapMagic::EXP_HEAP, heapStart, endAddress, createFlags);

    let h = exp_heap(header);
    let region = ExpMemBlockRegion {
        start: i64::from(h.base.heapStart.value()),
        end: i64::from(h.base.heapEnd.value()),
    };
    let mBlock = mptr(_MEMExpHeap_InitMBlock(&region, MBLOCK_TYPE_FREE));

    h.expHeapHead.chainFreeBlocks.headMBlock.set(mBlock);
    h.expHeapHead.chainFreeBlocks.tailMBlock.set(mBlock);
    h.expHeapHead.chainUsedBlocks.headMBlock.set(0);
    h.expHeapHead.chainUsedBlocks.tailMBlock.set(0);
    h.expHeapHead.groupID = 0;
    h.expHeapHead.fields = 0;
    header
}

/// `MEMCreateExpHeap`
pub fn MEMCreateExpHeap(startAddress: MPTR, size: u32) -> MEMHeapHandle {
    MEMCreateExpHeapEx(startAddress, size, MEM_HEAP_OPTION_NONE)
}

/// `MEMAllocFromExpHeap`
pub fn MEMAllocFromExpHeap(heap: MEMHeapHandle, size: u32) -> MPTR {
    MEMAllocFromExpHeapEx(heap, size, MEM_HEAP_DEFAULT_ALIGNMENT)
}

/// `MEMGetAllocatableSizeForExpHeap`
pub fn MEMGetAllocatableSizeForExpHeap(heap: MEMHeapHandle) -> u32 {
    MEMGetAllocatableSizeForExpHeapEx(heap, MEM_HEAP_DEFAULT_ALIGNMENT)
}

/// `IsValidExpHeapHandle_`
fn IsValidExpHeapHandle_(heap: MEMHeapHandle) {
    debug_assert!(heap != 0);
    // SAFETY: a heap header
    debug_assert!(unsafe { heap_base(heap) }.magic.value() == MEMHeapMagic::EXP_HEAP);
}

fn base<'a>(heap: MEMHeapHandle) -> &'a MEMHeapBase {
    &exp_heap(heap).base
}

/// `MEMCreateExpHeapEx`
pub fn MEMCreateExpHeapEx(startAddress: MPTR, size: u32, createFlags: u32) -> MEMHeapHandle {
    if startAddress == 0 {
        return 0;
    }
    let alignedStart =
        u64::from(startAddress).wrapping_add(u64::from(MIN_ALIGNMENT_MINUS_ONE)) & !u64::from(MIN_ALIGNMENT_MINUS_ONE);
    let alignedEnd = u64::from(startAddress).wrapping_add(u64::from(size)) & !u64::from(MIN_ALIGNMENT_MINUS_ONE);
    if alignedStart > alignedEnd {
        return 0;
    }
    if alignedEnd.wrapping_sub(alignedStart) < 0x6C {
        return 0;
    }
    #[allow(clippy::cast_possible_truncation)]
    let result = _MEMExpHeap_InitHeap(alignedStart as u32, alignedEnd as u32, createFlags);
    if result != 0 {
        MEMHeapTable_Add(result);
    }
    result
}

/// `MEMDestroyExpHeap`
pub fn MEMDestroyExpHeap(heap: MEMHeapHandle) -> MPTR {
    IsValidExpHeapHandle_(heap);
    MEMBaseDestroyHeap(heap);
    MEMHeapTable_Remove(heap);
    heap
}

/// `MEMAllocFromExpHeapEx`
pub fn MEMAllocFromExpHeapEx(heap: MEMHeapHandle, mut size: u32, alignment: i32) -> MPTR {
    IsValidExpHeapHandle_(heap);
    if alignment == 0 {
        // this is a guaranteed crash on the actual console
        cemu_log!(LogType::Force, "MEMAllocFromExpHeapEx(): Alignment 0 not allowed");
        return 0;
    }
    if size == 0 {
        size = 1;
    }
    size = size.wrapping_add(MIN_ALIGNMENT_MINUS_ONE) & !MIN_ALIGNMENT_MINUS_ONE;

    base(heap).AcquireLock();
    let mem = if alignment < 0 {
        _MEMExpHeap_AllocFromTail(heap, size, alignment.wrapping_neg())
    } else {
        _MEMExpHeap_AllocFromHead(heap, size, alignment)
    };
    base(heap).ReleaseLock();
    mem
}

/// `MEMFreeToExpHeap`
pub fn MEMFreeToExpHeap(heap: MEMHeapHandle, mem: MPTR) {
    IsValidExpHeapHandle_(heap);
    if mem == 0 {
        return;
    }
    base(heap).AcquireLock();
    debug_assert!(base(heap).heapStart.value() <= mem && mem < base(heap).heapEnd.value());

    let mut region = ExpMemBlockRegion::default();
    let mBlock = MBLOCK_GET_HEADER(i64::from(mem));
    _MEMExpHeap_GetRegionOfMBlock(&mut region, mBlock);

    _MEMExpHeap_RemoveMBlock(i64::from(heap).wrapping_add(USED_CHAIN_OFFSET), mBlock);
    _MEMExpHeap_RecycleRegion(i64::from(heap).wrapping_add(FREE_CHAIN_OFFSET), &region);

    base(heap).ReleaseLock();
}

/// `MEMSetAllocModeForExpHeap`
pub fn MEMSetAllocModeForExpHeap(heap: MEMHeapHandle, mode: u16) -> u16 {
    IsValidExpHeapHandle_(heap);
    base(heap).AcquireLock();
    let expHeap = exp_heap(heap);
    let oldMode = expHeap.expHeapHead.fields & 0x1;
    expHeap.expHeapHead.fields |= mode & 0x1;
    base(heap).ReleaseLock();
    oldMode
}

/// `MEMGetAllocModeForExpHeap`
pub fn MEMGetAllocModeForExpHeap(heap: MEMHeapHandle) -> u16 {
    IsValidExpHeapHandle_(heap);
    base(heap).AcquireLock();
    let mode = exp_heap(heap).expHeapHead.fields & 0x1;
    base(heap).ReleaseLock();
    mode
}

/// `MEMAdjustExpHeap`
pub fn MEMAdjustExpHeap(heap: MEMHeapHandle) -> u32 {
    let mut newSize = 0_u32;
    IsValidExpHeapHandle_(heap);
    base(heap).AcquireLock();
    let expHeap = exp_heap(heap);
    let tail = i64::from(expHeap.expHeapHead.chainFreeBlocks.tailMBlock.value());
    if tail != 0 {
        let blockMemEnd = MBLOCK_GET_END(tail);
        let heapEnd = i64::from(expHeap.base.heapEnd.value());
        if blockMemEnd == heapEnd {
            _MEMExpHeap_RemoveMBlock(i64::from(heap).wrapping_add(FREE_CHAIN_OFFSET), tail);
            let removedBlockSize = (MBLOCK_SIZE as u32).wrapping_add(mblock_ref(tail).dataSize.value());
            let newHeapEnd = heapEnd.wrapping_sub(i64::from(removedBlockSize));
            expHeap.base.heapEnd.set(mptr(newHeapEnd));
            newSize = mptr(newHeapEnd.wrapping_sub(i64::from(heap)));
        }
    }
    base(heap).ReleaseLock();
    newSize
}

/// `MEMResizeForMBlockExpHeap`
pub fn MEMResizeForMBlockExpHeap(heap: MEMHeapHandle, memBlock: MPTR, size: u32) -> u32 {
    let mut newSize = 0_u32;
    IsValidExpHeapHandle_(heap);
    debug_assert!(memBlock != 0);
    base(heap).AcquireLock();

    let memBlock = i64::from(memBlock);
    let mBlock = MBLOCK_GET_HEADER(memBlock);
    let dataSize = mblock_ref(mBlock).dataSize.value();
    let freeChain = i64::from(heap).wrapping_add(FREE_CHAIN_OFFSET);
    if dataSize != size {
        if size <= dataSize {
            let region = ExpMemBlockRegion {
                start: memBlock.wrapping_add(i64::from(size)),
                end: MBLOCK_GET_END(mBlock),
            };
            mblock(mBlock).dataSize.set(size);
            if !_MEMExpHeap_RecycleRegion(freeChain, &region) {
                mblock(mBlock).dataSize.set(dataSize);
            }
            newSize = mblock_ref(mBlock).dataSize.value();
        } else {
            let mut free = i64::from(chain(freeChain).headMBlock.value());
            let blockEndAddr = MBLOCK_GET_END(mBlock);
            while free != 0 {
                let freeBlock = free;
                if freeBlock == blockEndAddr {
                    let freeDataSize = mblock_ref(freeBlock).dataSize.value();
                    if u64::from(size)
                        > u64::from(dataSize)
                            .wrapping_add(u64::from(freeDataSize))
                            .wrapping_add(MBLOCK_SIZE as u64)
                    {
                        newSize = 0;
                        break;
                    }
                    let mut region = ExpMemBlockRegion::default();
                    _MEMExpHeap_GetRegionOfMBlock(&mut region, freeBlock);
                    let prevBlock = _MEMExpHeap_RemoveMBlock(freeChain, freeBlock);

                    let oldStart = region.start;
                    region.start = memBlock.wrapping_add(i64::from(size));
                    if (region.end.wrapping_sub(region.start) as u64) < MBLOCK_SIZE as u64 {
                        region.start = region.end;
                    }
                    mblock(mBlock).dataSize.set(mptr(region.start.wrapping_sub(memBlock)));
                    if (region.end.wrapping_sub(region.start) as u64) >= MBLOCK_SIZE as u64 {
                        let newBlock = _MEMExpHeap_InitMBlock(&region, MBLOCK_TYPE_FREE);
                        _MEMExpHeap_InsertMBlock(freeChain, newBlock, prevBlock);
                    }
                    let flags = u32::from(base(heap).flags);
                    if flags & MEM_HEAP_OPTION_CLEAR != 0 {
                        memset(oldStart, 0, region.start.wrapping_sub(oldStart));
                    } else if flags & MEM_HEAP_OPTION_FILL != 0 {
                        let fillValue = MEMGetFillValForHeap(HEAP_FILL_TYPE::ON_ALLOC);
                        memset(oldStart, fillValue, region.start.wrapping_sub(oldStart));
                    }
                    newSize = mblock_ref(mBlock).dataSize.value();
                    break;
                }
                free = i64::from(mblock_ref(freeBlock).nextBlock.value());
            }
            if free == 0 {
                newSize = 0;
            }
        }
    } else {
        newSize = dataSize;
    }

    base(heap).ReleaseLock();
    newSize
}

/// `MEMGetTotalFreeSizeForExpHeap`
pub fn MEMGetTotalFreeSizeForExpHeap(heap: MEMHeapHandle) -> u32 {
    let mut freeSize = 0_u32;
    IsValidExpHeapHandle_(heap);
    base(heap).AcquireLock();
    let mut block = i64::from(exp_heap(heap).expHeapHead.chainFreeBlocks.headMBlock.value());
    while block != 0 {
        freeSize = freeSize.wrapping_add(mblock_ref(block).dataSize.value());
        block = i64::from(mblock_ref(block).nextBlock.value());
    }
    base(heap).ReleaseLock();
    freeSize
}

/// `MEMGetAllocatableSizeForExpHeapEx`
pub fn MEMGetAllocatableSizeForExpHeapEx(heap: MEMHeapHandle, alignment: i32) -> u32 {
    let mut result = 0_u32;
    IsValidExpHeapHandle_(heap);
    debug_assert!((alignment & 3) == 0);
    let alignment = alignment.wrapping_abs();

    base(heap).AcquireLock();
    let alignment_minus_one = i64::from(alignment.wrapping_sub(1));
    let mut smallest_alignment_space = u32::MAX;
    let mut free_block = i64::from(exp_heap(heap).expHeapHead.chainFreeBlocks.headMBlock.value());
    while free_block != 0 {
        let block = free_block;
        free_block = i64::from(mblock_ref(block).nextBlock.value());
        let block_memory = MBLOCK_GET_MEMORY(block);
        let block_end = MBLOCK_GET_END(block);
        let aligned_memory = block_memory.wrapping_add(alignment_minus_one) & !alignment_minus_one;
        if aligned_memory >= block_end {
            continue;
        }
        let size = mptr(block_end.wrapping_sub(aligned_memory));
        let alignment_space = mptr(aligned_memory.wrapping_sub(block_memory));
        if size < result {
            continue;
        }
        if size == result && smallest_alignment_space <= alignment_space {
            continue;
        }
        smallest_alignment_space = alignment_space;
        result = size;
    }
    base(heap).ReleaseLock();
    result
}

/// `MEMSetGroupIDForExpHeap`
pub fn MEMSetGroupIDForExpHeap(heap: MEMHeapHandle, groupId: u16) -> u16 {
    IsValidExpHeapHandle_(heap);
    base(heap).AcquireLock();
    let oldGroupId = std::mem::replace(&mut exp_heap(heap).expHeapHead.groupID, groupId);
    base(heap).ReleaseLock();
    oldGroupId
}

/// `MEMGetGroupIDForExpHeap`
pub fn MEMGetGroupIDForExpHeap(heap: MEMHeapHandle) -> u16 {
    IsValidExpHeapHandle_(heap);
    base(heap).AcquireLock();
    let groupId = exp_heap(heap).expHeapHead.groupID;
    base(heap).ReleaseLock();
    groupId
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::hw::mmu::mmu::{memory_init, memory_map_for_current_title};

    /// A heap without `MEM_HEAP_OPTION_THREADSAFE` does not need a guest thread.
    #[test]
    fn alloc_free_round_trip() {
        let _lock = crate::cafe::os::rpl::rpl::LOADER_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        memory_init();
        crate::cafe::hw::mmu::mmu::memory_unmap_for_current_title();
        memory_map_for_current_title();
        crate::cafe::os::libs::coreinit::coreinit_thread::with_test_thread(round_trip);
    }

    fn round_trip() {
        let start = 0x1100_0000_u32;
        let heap = MEMCreateExpHeapEx(start, 0x1_0000, MEM_HEAP_OPTION_CLEAR);
        assert_eq!(heap, start);
        let total = MEMGetTotalFreeSizeForExpHeap(heap);
        assert_eq!(total, 0x1_0000 - 0x54 - 0x14);
        let a = MEMAllocFromExpHeapEx(heap, 0x10, 4);
        assert_eq!(a, start.wrapping_add(0x54 + 0x14));
        let b = MEMAllocFromExpHeapEx(heap, 0x20, 0x40);
        assert_eq!(b & 0x3F, 0);
        let t = MEMAllocFromExpHeapEx(heap, 0x30, -0x20);
        assert_eq!(t, start.wrapping_add(0x1_0000 - 0x30) & !0x1F);
        MEMFreeToExpHeap(heap, a);
        MEMFreeToExpHeap(heap, b);
        MEMFreeToExpHeap(heap, t);
        assert_eq!(MEMGetTotalFreeSizeForExpHeap(heap), total);
        MEMDestroyExpHeap(heap);
    }
    /// Replays Cemu's `CEMU_EXPHEAP` capture: every created heap and returned block is at the
    /// address Cemu returned.
    #[test]
    fn replay_matches_cemu() {
        let Some(path) = cemu_ref::expheap::captures().into_iter().next() else {
            eprintln!("no cemu_ref/*/expheap.txt; skipped");
            return;
        };
        let calls = cemu_ref::expheap::read(&path).unwrap();
        let _lock = crate::cafe::os::rpl::rpl::LOADER_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        memory_init();
        crate::cafe::hw::mmu::mmu::memory_unmap_for_current_title();
        memory_map_for_current_title();
        crate::cafe::os::libs::coreinit::coreinit_thread::with_test_thread(|| {
            for (i, c) in calls.iter().enumerate() {
                let a = &c.args;
                match c.op {
                    'C' => assert_eq!(MEMCreateExpHeapEx(a[0], a[1], a[2]), a[3], "#{i} {c:?}"),
                    'D' => {
                        MEMDestroyExpHeap(a[0]);
                    }
                    'A' => assert_eq!(
                        MEMAllocFromExpHeapEx(a[0], a[1], a[2].cast_signed()),
                        a[3],
                        "#{i} {c:?}"
                    ),
                    'F' => MEMFreeToExpHeap(a[0], a[1]),
                    'M' => {
                        #[allow(clippy::cast_possible_truncation)]
                        MEMSetAllocModeForExpHeap(a[0], a[1] as u16);
                    }
                    'J' => assert_eq!(MEMAdjustExpHeap(a[0]), a[1], "#{i} {c:?}"),
                    'R' => assert_eq!(MEMResizeForMBlockExpHeap(a[0], a[1], a[2]), a[3], "#{i} {c:?}"),
                    'G' => {
                        #[allow(clippy::cast_possible_truncation)]
                        MEMSetGroupIDForExpHeap(a[0], a[1] as u16);
                    }
                    _ => unreachable!(),
                }
            }
        });
        eprintln!("{} ExpHeap calls match Cemu", calls.len());
    }

}
