//! Port of `src/Cafe/OS/libs/coreinit/coreinit_MEM.h` / `coreinit_MEM.cpp` (so far: the system area
//! allocator, lists, the heap base and the heap table; not yet the default heaps and allocators).
//!
//! Heaps and list objects are guest addresses. Cemu's host pointers into guest memory map 1:1 to
//! them, so address comparisons give the same results.
use super::coreinit_spinlock::{
    OSInitSpinLock, OSSpinLock, OSUninterruptibleSpinLock_Acquire, OSUninterruptibleSpinLock_Release,
};
use crate::cafe::hw::mmu::mmu::{
    MEMORY_FGBUCKET_AREA_ADDR, MEMORY_FGBUCKET_AREA_SIZE, MMU_RANGE_CEMU_AREA, MMU_RANGE_MEM1,
    MPTR, memory_get_pointer_from_virtual_offset, memory_get_virtual_offset_from_pointer,
};
use crate::common::betype::{uint16be, uint32be};
use crate::common::cafe_static_var::CafeStaticVar;
use std::mem::offset_of;
use crate::cemu::logging::cemu_logging::LogType;
use crate::util::chunked_heap::chunked_heap::{VGenericHeap, VHeap};
use std::sync::Mutex;

/// Test hook: every system area allocation as (size, alignment, result), the `A` lines of Cemu's
/// `CEMU_SYSAREA` capture
#[cfg(test)]
pub static SYSAREA_LOG: Mutex<Vec<(u32, u32, MPTR)>> = Mutex::new(Vec::new());

/// `s_cosSysHeap` under `s_allocatorMtx`
static S_COS_SYS_HEAP: Mutex<Option<VHeap>> = Mutex::new(None);

/// `coreinit_allocFromSysArea`
pub fn coreinit_allocFromSysArea(size: u32, alignment: u32) -> MPTR {
    debug_assert!(MMU_RANGE_CEMU_AREA.is_mapped());
    let r = S_COS_SYS_HEAP
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get_or_insert_with(|| {
            VHeap::new(MMU_RANGE_CEMU_AREA.get_ptr(), MMU_RANGE_CEMU_AREA.get_size())
        })
        .alloc(size, alignment);
    if r.is_null() {
        cemu_log!(LogType::Force, "Ran out of system memory");
    }
    assert!(!r.is_null(), "Ran out of system memory");
    let r = memory_get_virtual_offset_from_pointer(r);
    #[cfg(test)]
    SYSAREA_LOG.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((size, alignment, r));
    r
}

/// `coreinit_freeToSysArea`
pub fn coreinit_freeToSysArea(mem: MPTR) {
    assert!(mem != 0);
    let mut heap = S_COS_SYS_HEAP.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(heap) = heap.as_mut() {
        heap.free(memory_get_pointer_from_virtual_offset(mem));
    }
}


// ---- coreinit namespace ----

/// `MEM_HEAP_OPTION_*`
pub const MEM_HEAP_OPTION_NONE: u32 = 0;
pub const MEM_HEAP_OPTION_CLEAR: u32 = 0x1;
pub const MEM_HEAP_OPTION_FILL: u32 = 0x2;
pub const MEM_HEAP_OPTION_THREADSAFE: u32 = 0x4;
/// `MEM_HEAP_DEFAULT_ALIGNMENT`
pub const MEM_HEAP_DEFAULT_ALIGNMENT: i32 = 4;
/// `MIN_ALIGNMENT` / `MIN_ALIGNMENT_MINUS_ONE`
pub const MIN_ALIGNMENT: u32 = 4;
pub const MIN_ALIGNMENT_MINUS_ONE: u32 = MIN_ALIGNMENT - 1;

/// `MEMHeapMagic`
pub mod MEMHeapMagic {
    pub const UNIT_HEAP: u32 = u32::from_be_bytes(*b"UNTH");
    pub const BLOCK_HEAP: u32 = u32::from_be_bytes(*b"BLKH");
    pub const FRAME_HEAP: u32 = u32::from_be_bytes(*b"FRMH");
    pub const EXP_HEAP: u32 = u32::from_be_bytes(*b"EXPH");
    pub const USER_HEAP: u32 = u32::from_be_bytes(*b"USRH");
}

/// `MEMLink`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct MEMLink {
    pub prev: uint32be,
    pub next: uint32be,
}
const _: () = assert!(size_of::<MEMLink>() == 0x8);

/// `MEMList`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct MEMList {
    /* 0x00 */ pub head: uint32be,
    /* 0x04 */ pub tail: uint32be,
    /* 0x08 */ pub numObjects: uint16be,
    /* 0x0A */ pub offset: uint16be,
}
const _: () = assert!(size_of::<MEMList>() == 0xC);

/// `MEMHeapBase`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct MEMHeapBase {
    /* +0x00 */ pub magic: uint32be,
    /* +0x04 */ pub link: MEMLink,
    /* +0x0C */ pub childList: MEMList,
    /* +0x18 */ pub heapStart: uint32be,
    /* +0x1C */ pub heapEnd: uint32be, // heap end + 1
    /* +0x20 */ pub spinlock: OSSpinLock,
    /* +0x30 */ pub _ukn: [u8; 3],
    /* +0x33 */ pub flags: u8,
}
const _: () = assert!(offset_of!(MEMHeapBase, childList) == 0xC);
const _: () = assert!(offset_of!(MEMHeapBase, spinlock) == 0x20);
const _: () = assert!(offset_of!(MEMHeapBase, flags) == 0x33);
const _: () = assert!(size_of::<MEMHeapBase>() == 0x34);

/// `MEMHeapHandle` (a guest address, 0 is `MEM_HEAP_INVALID_HANDLE`)
pub type MEMHeapHandle = MPTR;

/// The host view of a guest heap header
///
/// # Safety
/// `heap` is the address of a heap header in mapped guest memory, not otherwise borrowed.
pub unsafe fn heap_base<'a>(heap: MEMHeapHandle) -> &'a mut MEMHeapBase {
    // SAFETY: as documented
    unsafe { &mut *memory_get_pointer_from_virtual_offset(heap).cast::<MEMHeapBase>() }
}

impl MEMHeapBase {
    fn spinlock_addr(&self) -> MPTR {
        memory_get_virtual_offset_from_pointer(std::ptr::from_ref(&self.spinlock).cast())
    }

    /// `AcquireLock`
    pub fn AcquireLock(&self) {
        if u32::from(self.flags) & MEM_HEAP_OPTION_THREADSAFE != 0 {
            OSUninterruptibleSpinLock_Acquire(self.spinlock_addr());
        }
    }

    /// `ReleaseLock`
    pub fn ReleaseLock(&self) {
        if u32::from(self.flags) & MEM_HEAP_OPTION_THREADSAFE != 0 {
            OSUninterruptibleSpinLock_Release(self.spinlock_addr());
        }
    }

    /// `HasOptionClear`: if set, memset allocations to zero
    pub const fn HasOptionClear(&self) -> bool {
        (self.flags as u32 & MEM_HEAP_OPTION_CLEAR) != 0
    }

    /// `HasOptionFill`: if set, memset allocations/releases to specific fill values
    pub const fn HasOptionFill(&self) -> bool {
        (self.flags as u32 & MEM_HEAP_OPTION_FILL) != 0
    }
}

/// `MEM_MAX_HEAP_TABLE`
const MEM_MAX_HEAP_TABLE: usize = 0x20;

/// The host globals of coreinit_MEM.cpp. Cemu guards them with `gHeapGlobalLock` (a guest
/// spinlock) or not at all; here a mutex keeps Rust sound, taken only for single accesses.
struct MemGlobals {
    /// `g_heapTableCount`
    g_heapTableCount: i32,
    /// `g_heapTable`
    g_heapTable: [MEMHeapHandle; MEM_MAX_HEAP_TABLE],
    /// `g_slockInitialized`
    g_slockInitialized: bool,
    /// `g_listsInitialized`
    g_listsInitialized: bool,
    /// `g_list1` / `g_list2` / `g_list3`
    g_list1: MEMList,
    g_list2: MEMList,
    g_list3: MEMList,
    /// `gHeapFillValues`
    gHeapFillValues: [u32; 3],
    /// `sHeapBaseHandle`
    sHeapBaseHandle: [MEMHeapHandle; 9],
}

static MEM_GLOBALS: crate::cafe::os::rpl::rpl::CafeGlobal<MemGlobals> =
    crate::cafe::os::rpl::rpl::CafeGlobal::new(MemGlobals {
        g_heapTableCount: 0,
        g_heapTable: [0; MEM_MAX_HEAP_TABLE],
        g_slockInitialized: false,
        g_listsInitialized: false,
        g_list1: MEMList {
            head: uint32be::from_bevalue(0),
            tail: uint32be::from_bevalue(0),
            numObjects: uint16be::from_bevalue(0),
            offset: uint16be::from_bevalue(0),
        },
        g_list2: MEMList {
            head: uint32be::from_bevalue(0),
            tail: uint32be::from_bevalue(0),
            numObjects: uint16be::from_bevalue(0),
            offset: uint16be::from_bevalue(0),
        },
        g_list3: MEMList {
            head: uint32be::from_bevalue(0),
            tail: uint32be::from_bevalue(0),
            numObjects: uint16be::from_bevalue(0),
            offset: uint16be::from_bevalue(0),
        },
        gHeapFillValues: [0xC3C3_C3C3, 0xF3F3_F3F3, 0xD3D3_D3D3],
        sHeapBaseHandle: [0; 9],
    });

fn globals() -> &'static mut MemGlobals {
    // SAFETY: guest code serializes heap creation and destruction with `gHeapGlobalLock`, as in
    // Cemu, which accesses these host globals the same way
    unsafe { MEM_GLOBALS.get() }
}

/// `gHeapGlobalLock`
pub static gHeapGlobalLock: CafeStaticVar<OSSpinLock> = CafeStaticVar::new();

/// `MEMHeapTable_Add`
pub fn MEMHeapTable_Add(heap: MEMHeapHandle) -> bool {
    let g = globals();
    let count = g.g_heapTableCount.cast_unsigned() as usize;
    if count >= MEM_MAX_HEAP_TABLE {
        return false;
    }
    g.g_heapTable[count] = heap;
    g.g_heapTableCount = g.g_heapTableCount.wrapping_add(1);
    true
}

/// `MEMHeapTable_Remove`
pub fn MEMHeapTable_Remove(heap: MEMHeapHandle) -> bool {
    let g = globals();
    if g.g_heapTableCount == 0 {
        return false;
    }
    if g.g_heapTableCount.cast_unsigned() as usize > MEM_MAX_HEAP_TABLE {
        return false;
    }
    let mut i = 0_usize;
    while i < g.g_heapTableCount.cast_unsigned() as usize {
        if g.g_heapTable[i] == heap {
            g.g_heapTable[i] = 0;
            g.g_heapTableCount = g.g_heapTableCount.wrapping_sub(1);
            let count = g.g_heapTableCount.cast_unsigned() as usize;
            if count == 0 {
                return true;
            }
            if i >= count {
                return true;
            }
            debug_assert!(i < MEM_MAX_HEAP_TABLE);
            while i < count {
                g.g_heapTable[i] = g.g_heapTable[i.wrapping_add(1)];
                i = i.wrapping_add(1);
            }
            debug_assert!(i < MEM_MAX_HEAP_TABLE);
            g.g_heapTable[i] = 0;
            return true;
        }
        i = i.wrapping_add(1);
    }
    false
}

/// `_MEMList_FindContainingHeap`
pub fn _MEMList_FindContainingHeap(list: &mut MEMList, heap: MPTR) -> MEMHeapHandle {
    let mut obj = MEMGetFirstListObject(list);
    while obj != 0 {
        // SAFETY: the list holds heap headers
        let o = unsafe { heap_base(obj) };
        if o.heapStart.value() <= heap && heap < o.heapEnd.value() {
            let containHeap = _MEMList_FindContainingHeap(&mut o.childList, heap);
            return if containHeap != 0 { containHeap } else { obj };
        }
        obj = MEMGetNextListObject(list, obj);
    }
    0
}

/// `MEMList_ContainsHeap`
pub fn MEMList_ContainsHeap(list: &MEMList, heap: MEMHeapHandle) -> bool {
    let mut obj = MEMGetFirstListObject(list);
    while obj != 0 {
        if obj == heap {
            return true;
        }
        obj = MEMGetNextListObject(list, obj);
    }
    false
}

/// `OSGetMemBound(1, ...)`: MEM1 (coreinit_Memory.cpp)
fn mem1_bound() -> (u32, u32) {
    (MMU_RANGE_MEM1.get_base(), MMU_RANGE_MEM1.get_size())
}

/// `OSGetForegroundBucket` (coreinit_FG.cpp): the whole bucket area; true if in the foreground
fn foreground_bucket() -> (u32, u32) {
    (MEMORY_FGBUCKET_AREA_ADDR, MEMORY_FGBUCKET_AREA_SIZE)
}

fn outside(base: u32, size: u32, a: MPTR) -> bool {
    u64::from(base) > u64::from(a) || u64::from(a) >= u64::from(base).wrapping_add(u64::from(size))
}

/// `MEMList_FindContainingHeap`
pub fn MEMList_FindContainingHeap(head: MEMHeapHandle) -> *mut MEMList {
    let (memBound, memBoundSize) = mem1_bound();
    let (bucket, bucketSize) = foreground_bucket();
    let g = globals();
    let list = if outside(memBound, memBoundSize, head) {
        if outside(bucket, bucketSize, head) { &mut g.g_list1 } else { &mut g.g_list3 }
    } else {
        &mut g.g_list2
    };
    let containHeap = _MEMList_FindContainingHeap(list, head);
    if containHeap != 0 {
        // SAFETY: a heap header found in the list
        return &raw mut unsafe { heap_base(containHeap) }.childList;
    }
    list
}

/// `MEMInitHeapBase`
pub fn MEMInitHeapBase(heap: MEMHeapHandle, magic: u32, heapStart: MPTR, heapEnd: MPTR, createFlags: u32) {
    {
        // SAFETY: the new heap's header
        let h = unsafe { heap_base(heap) };
        *h = MEMHeapBase::default();
        h.magic.set(magic);
        h.heapStart.set(heapStart);
        h.heapEnd.set(heapEnd);
        #[allow(clippy::cast_possible_truncation)]
        let flags = createFlags as u8;
        h.flags = flags;
        MEMInitList(&mut h.childList, 4);
    }
    let g = globals();
    if !g.g_slockInitialized {
        OSInitSpinLock(gHeapGlobalLock.GetMPTR());
        g.g_slockInitialized = true;
    }
    if !g.g_listsInitialized {
        let link = offset_of!(MEMHeapBase, link) as u32;
        MEMInitList(&mut g.g_list1, link);
        MEMInitList(&mut g.g_list2, link);
        MEMInitList(&mut g.g_list3, link);
        g.g_listsInitialized = true;
    }
    // SAFETY: as above
    OSInitSpinLock(unsafe { heap_base(heap) }.spinlock_addr());

    OSUninterruptibleSpinLock_Acquire(gHeapGlobalLock.GetMPTR());
    let list = MEMList_FindContainingHeap(heap);
    // SAFETY: a global list or the child list of another heap
    MEMAppendListObject(unsafe { &mut *list }, heap);
    OSUninterruptibleSpinLock_Release(gHeapGlobalLock.GetMPTR());
}

/// `MEMBaseDestroyHeap`
pub fn MEMBaseDestroyHeap(heap: MEMHeapHandle) {
    OSUninterruptibleSpinLock_Acquire(gHeapGlobalLock.GetMPTR());
    // SAFETY: a heap header
    let h = unsafe { heap_base(heap) };
    let threadsafe = u32::from(h.flags) & MEM_HEAP_OPTION_THREADSAFE != 0;
    if threadsafe {
        OSUninterruptibleSpinLock_Acquire(h.spinlock_addr());
    }
    let containHeap = MEMList_FindContainingHeap(heap);
    // SAFETY: as in MEMInitHeapBase
    let containHeap = unsafe { &mut *containHeap };
    debug_assert!(MEMList_ContainsHeap(containHeap, heap));
    MEMRemoveListObject(containHeap, heap);
    if threadsafe {
        OSUninterruptibleSpinLock_Release(h.spinlock_addr());
    }
    OSUninterruptibleSpinLock_Release(gHeapGlobalLock.GetMPTR());
}

/// `MEMGetBaseHeapHandle`
pub fn MEMGetBaseHeapHandle(index: u32) -> MEMHeapHandle {
    globals().sHeapBaseHandle.get(index as usize).copied().unwrap_or(0)
}

/// `MEMSetBaseHeapHandle`
pub fn MEMSetBaseHeapHandle(index: u32, heapBase: MEMHeapHandle) -> MEMHeapHandle {
    let Some(slot) = globals().sHeapBaseHandle.get_mut(index as usize) else { return 0 };
    if *slot != 0 {
        cemu_log!(LogType::Force, "MEMSetBaseHeapHandle(): Trying to assign heap to non-empty slot");
        return *slot;
    }
    *slot = heapBase;
    0
}

/// `HEAP_FILL_TYPE`
pub mod HEAP_FILL_TYPE {
    pub const ON_HEAP_CREATE: u32 = 0;
    pub const ON_ALLOC: u32 = 1;
    pub const ON_FREE: u32 = 2;
}

/// `MEMSetFillValForHeap`
pub fn MEMSetFillValForHeap(r#type: u32, value: u32) -> u32 {
    let idx = r#type as usize;
    assert!(idx < 3);
    OSUninterruptibleSpinLock_Acquire(gHeapGlobalLock.GetMPTR());
    let oldValue = std::mem::replace(&mut globals().gHeapFillValues[idx], value);
    OSUninterruptibleSpinLock_Release(gHeapGlobalLock.GetMPTR());
    oldValue
}

/// `MEMGetFillValForHeap`
pub fn MEMGetFillValForHeap(r#type: u32) -> u32 {
    let idx = r#type as usize;
    assert!(idx < 3);
    OSUninterruptibleSpinLock_Acquire(gHeapGlobalLock.GetMPTR());
    let value = globals().gHeapFillValues[idx];
    OSUninterruptibleSpinLock_Release(gHeapGlobalLock.GetMPTR());
    value
}

/// `MEMFindContainHeap`
pub fn MEMFindContainHeap(memBlock: MPTR) -> MEMHeapHandle {
    let (memBound, memBoundSize) = mem1_bound();
    let (bucket, bucketSize) = foreground_bucket();
    OSUninterruptibleSpinLock_Acquire(gHeapGlobalLock.GetMPTR());
    let g = globals();
    // (OSGetForegroundBucket always reports the foreground, so Cemu's unimplemented branches
    // for the background are not reachable)
    let result = if outside(memBound, memBoundSize, memBlock) {
        if outside(bucket, bucketSize, memBlock) {
            _MEMList_FindContainingHeap(&mut g.g_list1, memBlock)
        } else {
            _MEMList_FindContainingHeap(&mut g.g_list3, memBlock)
        }
    } else {
        _MEMList_FindContainingHeap(&mut g.g_list2, memBlock)
    };
    OSUninterruptibleSpinLock_Release(gHeapGlobalLock.GetMPTR());
    result
}

/// `MEMCreateUserHeapHandle`
pub fn MEMCreateUserHeapHandle(heapAddress: MPTR, heapSize: u32) -> MPTR {
    MEMInitHeapBase(
        heapAddress,
        MEMHeapMagic::USER_HEAP,
        heapAddress.wrapping_add(0x40),
        heapAddress.wrapping_add(heapSize),
        0,
    );
    heapAddress
}

// ---- MEM heap list ----

/// `GET_MEM_LINK`
fn GET_MEM_LINK<'a>(object: MPTR, offset: uint16be) -> &'a mut MEMLink {
    // SAFETY: list objects are guest structures with a MEMLink at the list's offset
    unsafe {
        &mut *memory_get_pointer_from_virtual_offset(object.wrapping_add(u32::from(offset.value())))
            .cast::<MEMLink>()
    }
}

/// `MEMGetFirstListObject`
pub fn MEMGetFirstListObject(list: &MEMList) -> MPTR {
    MEMGetNextListObject(list, 0)
}

/// `MEMList_SetSingleObject`
fn MEMList_SetSingleObject(list: &mut MEMList, object: MPTR) {
    debug_assert!(object != 0);
    let link = GET_MEM_LINK(object, list.offset);
    link.prev.set(0);
    link.next.set(0);
    list.numObjects.set(list.numObjects.value().wrapping_add(1));
    list.head.set(object);
    list.tail.set(object);
}

/// `MEMInitList`. Cemu clears only `sizeof(MEMLink)` bytes (head and tail, not numObjects).
pub fn MEMInitList(list: &mut MEMList, offset: u32) {
    assert!(offset <= 0xFFFF);
    list.head.set(0);
    list.tail.set(0);
    #[allow(clippy::cast_possible_truncation)]
    list.offset.set(offset as u16);
}

/// `MEMAppendListObject`
pub fn MEMAppendListObject(list: &mut MEMList, object: MPTR) {
    debug_assert!(object != 0);
    if list.head.value() != 0 {
        list.numObjects.set(list.numObjects.value().wrapping_add(1));
        let link = GET_MEM_LINK(object, list.offset);
        link.prev = list.tail;
        link.next.set(0);
        let tailLink = GET_MEM_LINK(list.tail.value(), list.offset);
        tailLink.next.set(object);
        list.tail.set(object);
    } else {
        MEMList_SetSingleObject(list, object);
    }
}

/// `MEMPrependListObject`
pub fn MEMPrependListObject(list: &mut MEMList, object: MPTR) {
    debug_assert!(object != 0);
    let headObject = list.head.value();
    if headObject != 0 {
        list.numObjects.set(list.numObjects.value().wrapping_add(1));
        let link = GET_MEM_LINK(object, list.offset);
        link.prev.set(0);
        link.next.set(headObject);
        let headLink = GET_MEM_LINK(headObject, list.offset);
        headLink.prev.set(object);
        list.head.set(object);
    } else {
        MEMList_SetSingleObject(list, object);
    }
}

/// `MEMRemoveListObject`
pub fn MEMRemoveListObject(list: &mut MEMList, object: MPTR) {
    debug_assert!(object != 0);
    let link = GET_MEM_LINK(object, list.offset);
    let prevObject = link.prev.value();
    if prevObject != 0 {
        let prevLink = GET_MEM_LINK(prevObject, list.offset);
        prevLink.next = link.next;
    } else {
        list.head = link.next;
    }
    let nextObject = link.next.value();
    if nextObject != 0 {
        let nextLink = GET_MEM_LINK(nextObject, list.offset);
        nextLink.prev.set(prevObject);
    } else {
        list.tail.set(prevObject);
    }
    link.prev.set(0);
    link.next.set(0);
    list.numObjects.set(list.numObjects.value().wrapping_sub(1));
}

/// `MEMGetNextListObject`
pub fn MEMGetNextListObject(list: &MEMList, object: MPTR) -> MPTR {
    if object == 0 {
        return list.head.value();
    }
    GET_MEM_LINK(object, list.offset).next.value()
}

/// `MEMGetPrevListObject`
pub fn MEMGetPrevListObject(list: &MEMList, object: MPTR) -> MPTR {
    if object == 0 {
        return list.tail.value();
    }
    GET_MEM_LINK(object, list.offset).prev.value()
}

/// `MEMGetNthListObject`
pub fn MEMGetNthListObject(list: &MEMList, index: u32) -> MPTR {
    let mut result = MEMGetNextListObject(list, 0);
    let mut i = 0_u32;
    while i != index {
        result = MEMGetNextListObject(list, result);
        i = i.wrapping_add(1);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::hw::mmu::mmu::memory_init;

    #[test]
    fn sys_area_alloc_is_in_cemu_area() {
        memory_init();
        let a = coreinit_allocFromSysArea(0x40, 0x20);
        let base = MMU_RANGE_CEMU_AREA.get_base();
        assert!(a >= base && a < base.wrapping_add(MMU_RANGE_CEMU_AREA.get_size()));
        assert_eq!(a & 0x1F, 0);
        coreinit_freeToSysArea(a);
    }
}
