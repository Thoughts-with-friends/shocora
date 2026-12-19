//! Port of `src/util/ChunkedHeap/ChunkedHeap.h`: `VGenericHeap`, `VHeap` and
//! `ChunkedFlatAllocator`. (`ChunkedHeap` itself is not used by the ported code yet.)
//!
//! `VHeap` keeps Cemu's intrusive lists of heap-allocated ranges, so the port uses raw pointers
//! (`Box::into_raw` / `Box::from_raw` for `new` / `delete`). Allocation results must match Cemu
//! address for address: the RPL loader places code and data with them.
use crate::cemu::logging::cemu_logging::LogType;
use std::collections::HashMap;
use std::ptr::null_mut;

/// `VGenericHeap`
pub trait VGenericHeap {
    fn alloc(&mut self, size: u32, alignment: u32) -> *mut u8;
    fn free(&mut self, addr: *mut u8);
}

/// `VHeap::allocRange_t`
struct AllocRange {
    next_free: *mut Self,
    prev_free: *mut Self,
    prev_ordered: *mut Self,
    next_ordered: *mut Self,
    offset: u32,
    size: u32,
    is_free: bool,
}

impl AllocRange {
    fn new(offset: u32, size: u32, is_free: bool) -> *mut Self {
        Box::into_raw(Box::new(Self {
            next_free: null_mut(),
            prev_free: null_mut(),
            prev_ordered: null_mut(),
            next_ordered: null_mut(),
            offset,
            size,
            is_free,
        }))
    }
}

/// `VHeap`
pub struct VHeap {
    bucket_free_range: [*mut AllocRange; 32],
    map_allocated_range: HashMap<u32, *mut AllocRange>,
    m_heap_base: *mut u8,
    m_heap_size: u32,
    m_stats_mem_allocated: u32,
}

// The ranges are owned by the heap; Cemu keeps its heaps behind its own locks.
unsafe impl Send for VHeap {}

static MUL_DE_BRUIJN_BIT: [u32; 32] = [
    0, 9, 1, 10, 13, 21, 2, 29, 11, 14, 16, 18, 22, 25, 3, 30, 8, 12, 20, 28, 15, 17, 24, 7, 19,
    27, 23, 6, 26, 5, 4, 31,
];

/// `VHeap::ulog2`
fn ulog2(mut v: u32) -> u32 {
    v |= v.wrapping_shr(1);
    v |= v.wrapping_shr(2);
    v |= v.wrapping_shr(4);
    v |= v.wrapping_shr(8);
    v |= v.wrapping_shr(16);
    MUL_DE_BRUIJN_BIT[v.wrapping_mul(0x07C4ACDD).wrapping_shr(27) as usize]
}

impl VHeap {
    pub fn new(heap_base: *mut u8, heap_size: u32) -> Self {
        let mut h = Self {
            bucket_free_range: [null_mut(); 32],
            map_allocated_range: HashMap::new(),
            m_heap_base: heap_base,
            m_heap_size: heap_size,
            m_stats_mem_allocated: 0,
        };
        let range = AllocRange::new(0, heap_size, true);
        h.track_free_range(range);
        h
    }

    /// `setHeapBase`
    pub fn set_heap_base(&mut self, heap_base: *mut u8) {
        // heap base can only be changed when there are no active allocations
        debug_assert!(self.map_allocated_range.is_empty());
        self.m_heap_base = heap_base;
    }

    pub const fn heap_base(&self) -> *mut u8 {
        self.m_heap_base
    }

    /// `allocOffset`
    pub fn alloc_offset(&mut self, size: u32, alignment: u32) -> Option<u32> {
        self._alloc(size, alignment)
    }

    /// `freeOffset`
    pub fn free_offset(&mut self, offset: u32) {
        self._free(offset);
    }

    /// `getAllocationSizeFromAddr`
    pub fn get_allocation_size_from_addr(&self, addr: *mut u8) -> u32 {
        let addr_offset = (addr as usize).wrapping_sub(self.m_heap_base as usize) as u32;
        let range = self.map_allocated_range[&addr_offset];
        unsafe { (*range).size }
    }

    /// `hasAllocations`
    pub fn has_allocations(&self) -> bool {
        !self.map_allocated_range.is_empty()
    }

    /// `getStats`: (heapSize, allocationSize, allocNum)
    pub fn get_stats(&self) -> (u32, u32, u32) {
        (self.m_heap_size, self.m_stats_mem_allocated, self.map_allocated_range.len() as u32)
    }

    fn track_free_range(&mut self, range: *mut AllocRange) {
        unsafe {
            // get index of msb
            assert!((*range).size != 0, "not allowed");
            let bucket_index = ulog2((*range).size) as usize;
            (*range).next_free = self.bucket_free_range[bucket_index];
            if !self.bucket_free_range[bucket_index].is_null() {
                (*self.bucket_free_range[bucket_index]).prev_free = range;
            }
            (*range).prev_free = null_mut();
            self.bucket_free_range[bucket_index] = range;
        }
    }

    fn forget_free_range(&mut self, range: *mut AllocRange, bucket_index: u32) {
        unsafe {
            let prev_range = (*range).prev_free;
            let next_range = (*range).next_free;
            if !prev_range.is_null() {
                (*prev_range).next_free = next_range;
                if !next_range.is_null() {
                    (*next_range).prev_free = prev_range;
                }
            } else {
                assert!(self.bucket_free_range[bucket_index as usize] == range);
                self.bucket_free_range[bucket_index as usize] = next_range;
                if !next_range.is_null() {
                    (*next_range).prev_free = null_mut();
                }
            }
        }
    }

    fn _alloc_from(
        &mut self,
        range: *mut AllocRange,
        bucket_index: u32,
        alloc_offset: u32,
        alloc_size: u32,
    ) {
        // remove the range from the chain of free ranges
        self.forget_free_range(range, bucket_index);
        unsafe {
            // split head, allocation and tail into separate ranges
            if alloc_offset > (*range).offset {
                // alignment padding -> create free range
                let head = AllocRange::new(
                    (*range).offset,
                    alloc_offset.wrapping_sub((*range).offset),
                    true,
                );
                self.track_free_range(head);
                if !(*range).prev_ordered.is_null() {
                    (*(*range).prev_ordered).next_ordered = head;
                }
                (*head).prev_ordered = (*range).prev_ordered;
                (*head).next_ordered = range;
                (*range).prev_ordered = head;
            }
            let range_end = (*range).offset.wrapping_add((*range).size);
            let alloc_end = alloc_offset.wrapping_add(alloc_size);
            // todo - create only if it's more than a couple of bytes?
            if alloc_end < range_end {
                // tail -> create free range
                let tail = AllocRange::new(alloc_end, range_end.wrapping_sub(alloc_end), true);
                self.track_free_range(tail);
                if !(*range).next_ordered.is_null() {
                    (*(*range).next_ordered).prev_ordered = tail;
                }
                (*tail).prev_ordered = range;
                (*tail).next_ordered = (*range).next_ordered;
                (*range).next_ordered = tail;
            }
            (*range).offset = alloc_offset;
            (*range).size = alloc_size;
            (*range).is_free = false;
        }
        self.m_stats_mem_allocated = self.m_stats_mem_allocated.wrapping_add(alloc_size);
    }

    fn _alloc(&mut self, mut size: u32, alignment: u32) -> Option<u32> {
        if size == 0 {
            // zero-sized allocations are not supported
            size = 1;
        }
        // find smallest bucket to scan
        let alignment_m1 = alignment.wrapping_sub(1);
        let mut bucket_index = ulog2(size);
        while bucket_index < 32 {
            let mut range = self.bucket_free_range[bucket_index as usize];
            while !range.is_null() {
                let (offset, rsize, next) =
                    unsafe { ((*range).offset, (*range).size, (*range).next_free) };
                if rsize >= size {
                    // verify if aligned allocation fits
                    let aligned_offset = offset.wrapping_add(alignment_m1) & !alignment_m1;
                    let alignment_loss = aligned_offset.wrapping_sub(offset);
                    if alignment_loss < rsize && rsize.wrapping_sub(alignment_loss) >= size {
                        self._alloc_from(range, bucket_index, aligned_offset, size);
                        self.map_allocated_range.insert(aligned_offset, range);
                        return Some(aligned_offset);
                    }
                }
                range = next;
            }
            // try higher bucket
            bucket_index = bucket_index.wrapping_add(1);
        }
        None
    }

    fn _free(&mut self, addr_offset: u32) {
        let Some(range) = self.map_allocated_range.remove(&addr_offset) else {
            cemu_log!(LogType::Force, "VHeap internal error");
            panic!("VHeap internal error");
        };
        unsafe {
            self.m_stats_mem_allocated = self.m_stats_mem_allocated.wrapping_sub((*range).size);
            // try merge left or right
            let prev_range = (*range).prev_ordered;
            let next_range = (*range).next_ordered;
            if !prev_range.is_null() && (*prev_range).is_free {
                if !next_range.is_null() && (*next_range).is_free {
                    self.forget_free_range(next_range, ulog2((*next_range).size));
                    let new_size = (*next_range)
                        .offset
                        .wrapping_add((*next_range).size)
                        .wrapping_sub((*prev_range).offset);
                    (*prev_range).next_ordered = (*next_range).next_ordered;
                    if !(*next_range).next_ordered.is_null() {
                        (*(*next_range).next_ordered).prev_ordered = prev_range;
                    }
                    self.forget_free_range(prev_range, ulog2((*prev_range).size));
                    (*prev_range).size = new_size;
                    self.track_free_range(prev_range);
                    drop(Box::from_raw(range));
                    drop(Box::from_raw(next_range));
                } else {
                    let new_size = (*range)
                        .offset
                        .wrapping_add((*range).size)
                        .wrapping_sub((*prev_range).offset);
                    (*prev_range).next_ordered = next_range;
                    if !next_range.is_null() {
                        (*next_range).prev_ordered = prev_range;
                    }
                    self.forget_free_range(prev_range, ulog2((*prev_range).size));
                    (*prev_range).size = new_size;
                    self.track_free_range(prev_range);
                    drop(Box::from_raw(range));
                }
            } else if !next_range.is_null() && (*next_range).is_free {
                let new_offset = (*range).offset;
                let new_size =
                    (*next_range).offset.wrapping_add((*next_range).size).wrapping_sub(new_offset);
                self.forget_free_range(next_range, ulog2((*next_range).size));
                (*next_range).offset = new_offset;
                (*next_range).size = new_size;
                if !(*range).prev_ordered.is_null() {
                    (*(*range).prev_ordered).next_ordered = next_range;
                }
                (*next_range).prev_ordered = (*range).prev_ordered;
                self.track_free_range(next_range);
                drop(Box::from_raw(range));
            } else {
                (*range).is_free = true;
                self.track_free_range(range);
            }
        }
    }
}

impl VGenericHeap for VHeap {
    fn alloc(&mut self, size: u32, alignment: u32) -> *mut u8 {
        // if this is null, we cant use alloc() == nullptr to determine if an allocation failed
        debug_assert!(!self.m_heap_base.is_null());
        match self._alloc(size, alignment) {
            Some(alloc_offset) => unsafe { self.m_heap_base.add(alloc_offset as usize) },
            None => null_mut(),
        }
    }

    fn free(&mut self, addr: *mut u8) {
        let offset = (addr as usize).wrapping_sub(self.m_heap_base as usize) as u32;
        self._free(offset);
    }
}

impl Drop for VHeap {
    /// Cemu deletes only the free ranges here.
    fn drop(&mut self) {
        for &first in &self.bucket_free_range {
            let mut free_range = first;
            while !free_range.is_null() {
                let temp = free_range;
                free_range = unsafe { (*free_range).next_free };
                drop(unsafe { Box::from_raw(temp) });
            }
        }
    }
}

/// `ChunkedFlatAllocator<TChunkSize>`
pub struct ChunkedFlatAllocator<const T_CHUNK_SIZE: u32> {
    m_current_base_allocator: *mut dyn VGenericHeap,
    m_current_block_ptr: *mut u8,
    m_current_block_offset: u32,
    m_allocated_blocks: Vec<*mut u8>,
}

impl<const T_CHUNK_SIZE: u32> Default for ChunkedFlatAllocator<T_CHUNK_SIZE> {
    fn default() -> Self {
        Self {
            m_current_base_allocator: null_mut::<VHeap>() as *mut dyn VGenericHeap,
            m_current_block_ptr: null_mut(),
            m_current_block_offset: 0,
            m_allocated_blocks: Vec::new(),
        }
    }
}

impl<const T_CHUNK_SIZE: u32> ChunkedFlatAllocator<T_CHUNK_SIZE> {
    /// `setBaseAllocator`
    pub fn set_base_allocator(&mut self, base_heap: *mut dyn VGenericHeap) {
        self.m_current_base_allocator = base_heap;
    }

    pub fn alloc(&mut self, size: u32, alignment: u32) -> *mut u8 {
        if !self.m_current_block_ptr.is_null() {
            self.m_current_block_offset =
                self.m_current_block_offset.wrapping_add(alignment).wrapping_sub(1)
                    & !alignment.wrapping_sub(1);
            if self.m_current_block_offset.wrapping_add(size) <= T_CHUNK_SIZE {
                let alloc_ptr =
                    unsafe { self.m_current_block_ptr.add(self.m_current_block_offset as usize) };
                self.m_current_block_offset = self.m_current_block_offset.wrapping_add(size);
                return alloc_ptr;
            }
        }
        self.allocate_additional_chunk();
        self.alloc(size, alignment)
    }

    /// `releaseAll`
    pub fn release_all(&mut self) {
        for &it in &self.m_allocated_blocks {
            unsafe { (*self.m_current_base_allocator).free(it) };
        }
        self.m_allocated_blocks.clear();
        self.m_current_block_ptr = null_mut();
        self.m_current_block_offset = 0;
    }

    /// `forEachBlock`
    pub fn for_each_block(&self, func_cb: impl Fn(*mut u8, u32)) {
        for &it in &self.m_allocated_blocks {
            func_cb(it, T_CHUNK_SIZE);
        }
    }

    pub const fn get_current_block_offset(&self) -> u32 {
        self.m_current_block_offset
    }

    pub const fn get_current_block_ptr(&self) -> *mut u8 {
        self.m_current_block_ptr
    }

    fn allocate_additional_chunk(&mut self) {
        self.m_current_block_ptr =
            unsafe { (*self.m_current_base_allocator).alloc(T_CHUNK_SIZE, 256) };
        self.m_current_block_offset = 0;
        self.m_allocated_blocks.push(self.m_current_block_ptr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alloc_free_merge() {
        let mut h = VHeap::new(0x1000_0000_usize as *mut u8, 0x10000);
        let a = h.alloc_offset(0x100, 0x20).unwrap();
        let b = h.alloc_offset(0x10, 0x100).unwrap();
        assert_eq!((a, b), (0, 0x100));
        let c = h.alloc_offset(0x30, 4).unwrap();
        assert_eq!(c, 0x110);
        h.free_offset(b);
        h.free_offset(a);
        h.free_offset(c);
        assert!(!h.has_allocations());
        // everything merged back into one range
        assert_eq!(h.alloc_offset(0x10000, 4), Some(0));
        assert_eq!(ulog2(1), 0);
        assert_eq!(ulog2(0x8000_0000), 31);
    }

    #[test]
    fn flat_allocator_chunks() {
        let mut base = VHeap::new(0x2000_0000_usize as *mut u8, 0x10000);
        let mut f = ChunkedFlatAllocator::<0x100>::default();
        f.set_base_allocator(&mut base as *mut VHeap as *mut dyn VGenericHeap);
        let p1 = f.alloc(0x80, 4) as usize;
        let p2 = f.alloc(0x90, 16) as usize;
        assert_eq!(p1, 0x2000_0000);
        assert_eq!(p2, 0x2000_0100);
        f.release_all();
        assert!(!base.has_allocations());
    }
}
