//! A first-fit heap over a guest address range (the `MEMExpHeap` model).
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ alloc/free         │   │ coreinit/mem/exp_heap.rs │   │ free-space         │
//! │                    │──►│ ──────────────────────── │──►│ bookkeeping        │
//! │                    │   │ expanded heap logic      │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The bookkeeping behind the general heap, following Cemu's `coreinit_MEM_ExpHeap.cpp`: every
//! block has a 0x14-byte header in front of it, so addresses match Cemu's. Terms such as HLE,
//! JIT or shader are explained in `docs/guide/wiiu_term.md`.
use std::collections::BTreeMap;

/// `sizeof(MBlock2_t)`: the header in front of every free or used block.
pub const BLOCK_HEADER: u32 = 0x14;
/// A split-off piece smaller than this stays part of the allocation.
const MIN_FREE_REGION: u32 = 0x18;

/// A live allocation.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
struct Used {
    /// Bytes after the address (Cemu's `dataSize`).
    size: u32,
    /// Bytes in front of the header given to the block (alignment it absorbed).
    padding: u32,
    group: u16,
    from_tail: bool,
    /// Position in Cemu's used chain, which only ever appends.
    order: u64,
}

/// Free blocks plus live allocations of one heap.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ExpHeap {
    start: u32,
    end: u32,
    /// Free blocks: header address → end of the block. Never adjacent, as in Cemu's chain.
    free: BTreeMap<u32, u32>,
    /// Live allocations by address.
    used: BTreeMap<u32, Used>,
    next_order: u64,
    /// Allocation mode: 0 takes the first block that fits, 1 the smallest.
    mode: u16,
    /// Group id given to new allocations.
    group: u16,
    /// Blocks carry no header and any gap is kept free (core's block heap, which reuses
    /// this bookkeeping).
    #[serde(default)]
    headerless: bool,
}

impl ExpHeap {
    /// A heap whose blocks lie in `[start, start + size)`, the space after the heap header.
    pub fn new(start: u32, size: u32) -> Self {
        let start_aligned = start.next_multiple_of(4);
        let end = start.saturating_add(size) & !3;
        let mut free = BTreeMap::new();
        if end >= start_aligned + BLOCK_HEADER {
            free.insert(start_aligned, end);
        }
        Self {
            start: start_aligned,
            end,
            free,
            used: BTreeMap::new(),
            next_order: 0,
            mode: 0,
            group: 0,
            headerless: false,
        }
    }

    /// Bookkeeping without block headers, for the block heap.
    pub fn headerless(start: u32, size: u32) -> Self {
        let mut heap = Self::new(start, size);
        heap.headerless = true;
        let (start, end) = (heap.start, heap.end);
        heap.free.clear();
        if end > start {
            heap.free.insert(start, end);
        }
        heap
    }

    /// Size of a block's header.
    const fn header(&self) -> u32 {
        if self.headerless { 0 } else { BLOCK_HEADER }
    }

    /// Smallest piece split off as a free block of its own.
    const fn min_free(&self) -> u32 {
        if self.headerless { 1 } else { MIN_FREE_REGION }
    }

    #[inline]
    pub const fn start(&self) -> u32 {
        self.start
    }

    #[inline]
    pub const fn end(&self) -> u32 {
        self.end
    }

    /// Allocates `size` bytes. A negative `align` allocates from the top of
    /// the heap, as `MEMAllocFromExpHeapEx` does. An `align` of 0 fails, as in Cemu.
    pub fn alloc(&mut self, size: u32, align: i32) -> Option<u32> {
        if align == 0 {
            return None;
        }
        let size = size.max(1).next_multiple_of(4);
        let a = u64::from(align.unsigned_abs());
        let first = self.mode & 1 == 0;
        let size64 = u64::from(size);
        let mut found: Option<(u32, u32, u32)> = None;
        let mut found_size = u64::from(u32::MAX);
        let candidates: Box<dyn Iterator<Item = (&u32, &u32)>> =
            if align < 0 { Box::new(self.free.iter().rev()) } else { Box::new(self.free.iter()) };
        for (&block, &block_end) in candidates {
            let memory = u64::from(block + self.header());
            let data_size = u64::from(block_end) - memory;
            let start = if align < 0 {
                // Cemu computes this on unsigned pointers: a block too small wraps around.
                let Some(top) = (memory + data_size).checked_sub(size64) else { continue };
                let start = top & !(a - 1);
                if start < memory {
                    continue;
                }
                start
            } else {
                let start = memory.next_multiple_of(a);
                if data_size < start - memory + size64 {
                    continue;
                }
                start
            };
            if found_size <= data_size {
                continue;
            }
            #[allow(clippy::cast_possible_truncation)] // within the block
            let start = start as u32;
            found = Some((block, block_end, start));
            found_size = data_size;
            if first || found_size == size64 {
                break;
            }
        }
        let (block, block_end, start) = found?;
        Some(self.use_free_block(block, block_end, start, size, align < 0))
    }

    /// Cemu's `_MEMExpHeap_AllocUsedBlockFromFreeBlock`.
    fn use_free_block(
        &mut self,
        block: u32,
        block_end: u32,
        start: u32,
        size: u32,
        tail: bool,
    ) -> u32 {
        self.free.remove(&block);
        let header = start - self.header();
        // The space in front: a free block of its own when taking from the tail.
        let front_end = if header - block >= self.min_free() && (tail || self.headerless) {
            self.free.insert(block, header);
            header
        } else {
            block
        };
        // The space behind: a free block of its own when taking from the head.
        let back = start + size;
        let back_start = if block_end - back >= self.min_free() && (!tail || self.headerless) {
            self.free.insert(back, block_end);
            back
        } else {
            block_end
        };
        let order = self.next_order;
        self.next_order += 1;
        self.used.insert(
            start,
            Used {
                size: back_start - start,
                padding: header - front_end,
                group: self.group & 0xFF,
                from_tail: tail,
                order,
            },
        );
        start
    }

    /// Cemu's `_MEMExpHeap_RecycleRegion`: returns `[start, end)` to the free blocks, merged
    /// with its neighbours. A region too small for a header is lost, as in Cemu.
    fn recycle(&mut self, start: u32, end: u32) -> bool {
        let (mut new_start, mut new_end) = (start, end);
        if let Some((&next, &next_end)) = self.free.range(start..).next() {
            if next == end {
                new_end = next_end;
                self.free.remove(&next);
            }
        }
        if let Some((&prev, &prev_end)) = self.free.range(..start).next_back() {
            if prev_end == start {
                new_start = prev;
                self.free.remove(&prev);
            }
        }
        if new_end - new_start < self.header().max(1) {
            return false;
        }
        self.free.insert(new_start, new_end);
        true
    }

    /// Frees an allocation; returns `false` for unknown addresses.
    pub fn free(&mut self, address: u32) -> bool {
        let Some(used) = self.used.remove(&address) else { return false };
        self.recycle(address - self.header() - used.padding, address + used.size);
        true
    }

    /// `MEMSetAllocModeForExpHeap`: sets bit 0 (Cemu only ever sets it) and returns the old mode.
    pub fn set_mode(&mut self, mode: u16) -> u16 {
        let old = self.mode & 1;
        self.mode |= mode & 1;
        old
    }

    pub const fn mode(&self) -> u16 {
        self.mode & 1
    }

    /// Sets the group id of new allocations; returns the old one.
    pub fn set_group(&mut self, group: u16) -> u16 {
        std::mem::replace(&mut self.group, group)
    }

    pub const fn group(&self) -> u16 {
        self.group
    }

    /// Group id and direction of the allocation at `address`.
    pub fn block_info(&self, address: u32) -> Option<(u16, bool)> {
        self.used.get(&address).map(|u| (u.group, u.from_tail))
    }

    /// `MEMResizeForMBlockExpHeap`: shrinks the allocation, or grows it into the free block
    /// right after it. Returns the new size, or 0 when it cannot grow.
    pub fn resize(&mut self, address: u32, size: u32) -> u32 {
        let Some(&used) = self.used.get(&address) else { return 0 };
        let old = used.size;
        if size == old {
            return old;
        }
        let end = address + old;
        let new_size = if size < old {
            if self.recycle(address + size, end) { size } else { old }
        } else {
            let Some(&next_end) = self.free.get(&end) else { return 0 };
            let header = self.header();
            let free_size = next_end - end - header;
            if u64::from(size) > u64::from(old) + u64::from(free_size) + u64::from(header) {
                return 0;
            }
            self.free.remove(&end);
            let mut rest = address + size;
            if next_end - rest < header {
                rest = next_end;
            }
            if next_end - rest >= header.max(1) {
                self.free.insert(rest, next_end);
            }
            rest - address
        };
        if let Some(entry) = self.used.get_mut(&address) {
            entry.size = new_size;
        }
        new_size
    }

    /// `MEMAdjustExpHeap`: drops the free block at the top of the heap. Returns the heap's new
    /// end, or `None` when the top is in use.
    pub fn adjust(&mut self) -> Option<u32> {
        let (&last, &last_end) = self.free.iter().next_back()?;
        if last_end != self.end {
            return None;
        }
        self.free.remove(&last);
        self.end = last;
        Some(last)
    }

    /// Live allocations in the order they were made (Cemu's used chain).
    pub fn allocations(&self) -> impl Iterator<Item = u32> + '_ {
        let mut list: Vec<(u64, u32)> = self.used.iter().map(|(&a, u)| (u.order, a)).collect();
        list.sort_unstable();
        list.into_iter().map(|(_, a)| a)
    }

    /// `MEMGetAllocatableSizeForExpHeapEx`: the largest allocation possible with `align`.
    pub fn allocatable_size(&self, align: i32) -> u32 {
        let a = align.unsigned_abs().max(1);
        let mut result = 0;
        let mut smallest_gap = u32::MAX;
        for (&block, &end) in &self.free {
            let memory = block + self.header();
            let Some(aligned) = memory.checked_next_multiple_of(a) else { continue };
            if aligned >= end {
                continue;
            }
            let size = end - aligned;
            let gap = aligned - memory;
            if size < result || (size == result && smallest_gap <= gap) {
                continue;
            }
            smallest_gap = gap;
            result = size;
        }
        result
    }

    /// `MEMGetTotalFreeSizeForExpHeap`: the free blocks' sizes, headers excluded.
    #[inline]
    pub fn total_free(&self) -> u32 {
        self.free.iter().map(|(&block, &end)| end - block - self.header()).sum()
    }

    #[inline]
    pub fn allocation_size(&self, address: u32) -> Option<u32> {
        self.used.get(&address).map(|u| u.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alloc_align_and_coalesce() {
        let mut heap = ExpHeap::new(0x1000, 0x1000);
        let a = heap.alloc(10, 4).unwrap();
        let b = heap.alloc(0x100, 0x100).unwrap();
        assert_eq!(a, 0x1000 + BLOCK_HEADER);
        // The header before b, and the alignment gap in front of it, belong to b.
        assert_eq!(b, 0x1100);
        let top = heap.alloc(0x10, -0x20).unwrap();
        assert_eq!(top, 0x1FE0);
        assert!(heap.free(a));
        assert!(!heap.free(a));
        assert!(heap.free(b));
        assert!(heap.free(top));
        assert_eq!(heap.total_free(), 0x1000 - BLOCK_HEADER);
        assert_eq!(heap.allocatable_size(4), 0x1000 - BLOCK_HEADER);
    }

    /// Intent: the heap places blocks where Cemu does.
    /// Pass: replaying `cemu_ref/expheap_botw/expheap.txt` (written by the Cemu trace build
    /// with `CEMU_EXPHEAP`: `C start size flags handle`, `A heap size align result`,
    /// `F heap address`) gives every address Cemu returned. Skipped without the capture.
    #[test]
    fn replays_cemu_expheap_capture() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../cemu_ref/expheap_botw/expheap.txt");
        let Ok(text) = std::fs::read_to_string(&path) else {
            eprintln!("no {}; skipped", path.display());
            return;
        };
        let mut heaps: BTreeMap<u32, ExpHeap> = BTreeMap::new();
        let mut checked = 0;
        for line in text.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let hex = |i: usize| u32::from_str_radix(fields[i], 16).unwrap();
            match fields.first().copied() {
                Some("C") => {
                    let header = crate::coreinit::mem::EXP_HEAP_HEADER;
                    let (start, size) = (hex(1), hex(2));
                    heaps.insert(start, ExpHeap::new(start + header, size - header));
                    assert_eq!(start, hex(4), "{line}");
                }
                Some("A") => {
                    let heap = heaps.get_mut(&hex(1)).unwrap();
                    let got = heap.alloc(hex(2), hex(3).cast_signed()).unwrap_or(0);
                    assert_eq!(got, hex(4), "{line}");
                }
                Some("F") => assert!(heaps.get_mut(&hex(1)).unwrap().free(hex(2)), "{line}"),
                Some(other) => panic!("unknown record {other}: {line}"),
                None => continue,
            }
            checked += 1;
        }
        eprintln!("{checked} Cemu heap calls replayed");
    }

    #[test]
    fn exhaustion() {
        let mut heap = ExpHeap::new(0x1000, 0x100);
        assert!(heap.alloc(0x100 - BLOCK_HEADER, 4).is_some());
        assert!(heap.alloc(4, 4).is_none());
        assert_eq!(heap.allocatable_size(4), 0);
    }
}
