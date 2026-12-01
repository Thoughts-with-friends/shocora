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
//! The bookkeeping behind the general heap: first fit, merging free space. Terms such as HLE,
//! JIT or shader are explained in `docs/guide/wiiu_term.md`.
use std::collections::BTreeMap;

/// Free blocks plus live allocations of one heap.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ExpHeap {
    start: u32,
    end: u32,
    /// Free blocks, address → size, never adjacent.
    free: BTreeMap<u32, u32>,
    /// Live allocations, address → size.
    used: BTreeMap<u32, u32>,
    /// Group id and direction (true: from the top) of each live allocation.
    #[serde(default)]
    blocks: BTreeMap<u32, (u16, bool)>,
    /// Allocation mode: 0 takes the first block that fits, 1 the smallest.
    #[serde(default)]
    mode: u16,
    /// Group id given to new allocations.
    #[serde(default)]
    group: u16,
}

impl ExpHeap {
    pub fn new(start: u32, size: u32) -> Self {
        let start_aligned = start.next_multiple_of(4);
        let end = start.saturating_add(size) & !3;
        let mut free = BTreeMap::new();
        if end > start_aligned {
            free.insert(start_aligned, end - start_aligned);
        }
        Self {
            start: start_aligned,
            end,
            free,
            used: BTreeMap::new(),
            blocks: BTreeMap::new(),
            mode: 0,
            group: 0,
        }
    }

    #[inline]
    pub const fn start(&self) -> u32 {
        self.start
    }

    #[inline]
    pub const fn end(&self) -> u32 {
        self.end
    }

    fn normalise_align(align: i32) -> u32 {
        align.unsigned_abs().max(4).next_power_of_two()
    }

    /// Allocates `size` bytes. A negative `align` allocates from the top of
    /// the heap, as `MEMAllocFromExpHeapEx` does.
    pub fn alloc(&mut self, size: u32, align: i32) -> Option<u32> {
        let size = size.max(1).next_multiple_of(4);
        let a = Self::normalise_align(align);
        let fits = |(block, block_size): (&u32, &u32)| -> Option<(u32, u32, u32)> {
            let block_end = block + block_size;
            let address = if align < 0 {
                block_end.checked_sub(size)? & !(a - 1)
            } else {
                block.checked_next_multiple_of(a)?
            };
            (address >= *block && address.checked_add(size)? <= block_end).then_some((
                *block,
                *block_size,
                address,
            ))
        };
        // Mode 1 takes the smallest block that fits, as Cemu's search does.
        let smallest = |candidates: &mut dyn Iterator<Item = (u32, u32, u32)>| {
            candidates.min_by_key(|&(_, block_size, _)| block_size)
        };
        let found = match (align < 0, self.mode & 1 == 1) {
            (true, false) => self.free.iter().rev().find_map(fits),
            (false, false) => self.free.iter().find_map(fits),
            (true, true) => smallest(&mut self.free.iter().rev().filter_map(fits)),
            (false, true) => smallest(&mut self.free.iter().filter_map(fits)),
        };
        let (block, block_size, address) = found?;

        self.free.remove(&block);
        if address > block {
            self.free.insert(block, address - block);
        }
        let tail = block + block_size - (address + size);
        if tail > 0 {
            self.free.insert(address + size, tail);
        }
        self.used.insert(address, size);
        self.blocks.insert(address, (self.group, align < 0));
        Some(address)
    }

    /// Frees an allocation; returns `false` for unknown addresses.
    pub fn free(&mut self, address: u32) -> bool {
        let Some(size) = self.used.remove(&address) else { return false };
        self.blocks.remove(&address);
        self.release(address, size);
        true
    }

    /// Returns `[address, address + size)` to the free blocks, merging neighbours.
    fn release(&mut self, address: u32, mut size: u32) {
        let mut start = address;
        if let Some((&prev, &prev_size)) = self.free.range(..address).next_back() {
            if prev + prev_size == address {
                self.free.remove(&prev);
                start = prev;
                size += prev_size;
            }
        }
        if let Some(next_size) = self.free.remove(&(start + size)) {
            size += next_size;
        }
        self.free.insert(start, size);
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
        self.blocks.get(&address).copied()
    }

    /// `MEMResizeForMBlockExpHeap`: shrinks the allocation, or grows it into the free block
    /// right after it. Returns the new size, or 0 when it cannot grow.
    pub fn resize(&mut self, address: u32, size: u32) -> u32 {
        let Some(&old) = self.used.get(&address) else { return 0 };
        let size = size.max(1).next_multiple_of(4);
        if size <= old {
            if size < old {
                self.used.insert(address, size);
                self.release(address + size, old - size);
            }
            return size;
        }
        let Some(next) = self.free.get(&(address + old)).copied() else { return 0 };
        if size > old + next {
            return 0;
        }
        self.free.remove(&(address + old));
        if old + next > size {
            self.free.insert(address + size, old + next - size);
        }
        self.used.insert(address, size);
        size
    }

    /// `MEMAdjustExpHeap`: drops the free space at the top of the heap. Returns the heap's new
    /// end, or `None` when the top is in use.
    pub fn adjust(&mut self) -> Option<u32> {
        let (&last, &size) = self.free.iter().next_back()?;
        if last + size != self.end {
            return None;
        }
        self.free.remove(&last);
        self.end = last;
        Some(last)
    }

    /// Live allocations, lowest first.
    pub fn allocations(&self) -> impl Iterator<Item = u32> + '_ {
        self.used.keys().copied()
    }

    /// Size of the largest allocation possible with `align`.
    pub fn allocatable_size(&self, align: i32) -> u32 {
        let a = Self::normalise_align(align);
        self.free
            .iter()
            .filter_map(|(&block, &size)| {
                let aligned = block.checked_next_multiple_of(a)?;
                (block + size).checked_sub(aligned)
            })
            .max()
            .unwrap_or(0)
            & !3
    }

    #[inline]
    pub fn total_free(&self) -> u32 {
        self.free.values().sum()
    }

    #[inline]
    pub fn allocation_size(&self, address: u32) -> Option<u32> {
        self.used.get(&address).copied()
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
        assert_eq!(a, 0x1000);
        assert_eq!(b, 0x1100);
        let top = heap.alloc(0x10, -0x20).unwrap();
        assert_eq!(top, 0x1FE0);
        assert!(heap.free(a));
        assert!(!heap.free(a));
        assert!(heap.free(b));
        assert!(heap.free(top));
        assert_eq!(heap.total_free(), 0x1000);
        assert_eq!(heap.allocatable_size(4), 0x1000);
    }

    #[test]
    fn exhaustion() {
        let mut heap = ExpHeap::new(0x1000, 0x100);
        assert!(heap.alloc(0x100, 4).is_some());
        assert!(heap.alloc(4, 4).is_none());
        assert_eq!(heap.allocatable_size(4), 0);
    }
}
