//! Expanded-heap and base-heap exports.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ MEMExpHeap calls   │   │ coreinit/mem/exp_api.rs  │   │ allocations        │
//! │                    │──►│ ──────────────────────── │──►│                    │
//! │                    │   │ expanded heap API        │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The general-purpose heap functions most games allocate from. Terms such as HLE, JIT or
//! shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;
use wiiu_memory::GuestPtr;

use super::exp_heap::ExpHeap;
use crate::hle::{HleContext, HleError};

fn alloc(ctx: &mut HleContext<'_>, handle: Option<u32>, size: u32, align: i32) -> GuestPtr<u8> {
    let heaps = &mut ctx.os.coreinit.heaps;
    let heap = match handle {
        Some(handle) => heaps.expanded_mut(handle),
        None => heaps.default_heap_mut(),
    };
    let address = heap.and_then(|heap| heap.alloc(size, align)).unwrap_or(0);
    if address == 0 {
        log::warn!("expanded heap {handle:x?}: cannot allocate {size:#x} bytes (align {align})");
    }
    GuestPtr::new(address)
}

fn free(ctx: &mut HleContext<'_>, handle: Option<u32>, ptr: GuestPtr<u8>) {
    if ptr.is_null() {
        return;
    }
    let heaps = &mut ctx.os.coreinit.heaps;
    let heap = match handle {
        Some(handle) => heaps.expanded_mut(handle),
        None => heaps.default_heap_mut(),
    };
    if !heap.is_some_and(|heap| heap.free(ptr.address())) {
        log::warn!("expanded heap {handle:x?}: freeing unknown block {:#010x}", ptr.address());
    }
}

/// Allocates from the default heap for an HLE library, as Cemu's `_weak_MEMAllocFromDefaultHeapEx`
/// does with the default allocator. Returns 0 when the heap is full.
pub(crate) fn default_heap_alloc(ctx: &mut HleContext<'_>, size: u32, align: i32) -> u32 {
    alloc(ctx, None, size, align).address()
}

/// Gives back what [`default_heap_alloc`] gave.
pub(crate) fn default_heap_free(ctx: &mut HleContext<'_>, address: u32) {
    free(ctx, None, GuestPtr::new(address));
}

/// Target of the `MEMAllocFromDefaultHeapEx` function pointer.
#[hle_export(lib = "coreinit", name = "__shocora_DefaultHeapAllocEx")]
fn default_alloc_ex(ctx: &mut HleContext<'_>, size: u32, align: i32) -> GuestPtr<u8> {
    alloc(ctx, None, size, align)
}

/// Target of the `MEMAllocFromDefaultHeap` function pointer.
#[hle_export(lib = "coreinit", name = "__shocora_DefaultHeapAlloc")]
fn default_alloc(ctx: &mut HleContext<'_>, size: u32) -> GuestPtr<u8> {
    alloc(ctx, None, size, 0x40)
}

/// Target of the `MEMFreeToDefaultHeap` function pointer.
#[hle_export(lib = "coreinit", name = "__shocora_DefaultHeapFree")]
fn default_free(ctx: &mut HleContext<'_>, ptr: GuestPtr<u8>) {
    free(ctx, None, ptr);
}

#[hle_export(lib = "coreinit", name = "MEMGetBaseHeapHandle")]
fn mem_get_base_heap_handle(ctx: &mut HleContext<'_>, arena: u32) -> u32 {
    ctx.os.coreinit.heaps.base(arena)
}

#[hle_export(lib = "coreinit", name = "MEMSetBaseHeapHandle")]
fn mem_set_base_heap_handle(ctx: &mut HleContext<'_>, arena: u32, heap: u32) -> u32 {
    ctx.os.coreinit.heaps.set_base(arena, heap)
}

#[hle_export(lib = "coreinit", name = "MEMFindContainHeap")]
fn mem_find_contain_heap(ctx: &mut HleContext<'_>, block: GuestPtr<u8>) -> u32 {
    ctx.os.coreinit.heaps.find_containing(block.address()).unwrap_or(0)
}

#[hle_export(lib = "coreinit", name = "MEMCreateExpHeapEx")]
fn mem_create_exp_heap_ex(
    ctx: &mut HleContext<'_>,
    start: GuestPtr<u8>,
    size: u32,
    _flags: u16,
) -> Result<u32, HleError> {
    if start.is_null() {
        return Ok(0);
    }
    let Some(handle) = ctx.os.coreinit.heaps.create_expanded(start.address(), size) else {
        return Ok(0);
    };
    super::write_header(
        ctx.memory,
        handle,
        super::magic::EXPANDED,
        super::EXP_HEAP_HEADER,
        (handle + size) & !3,
    )?;
    Ok(handle)
}

#[hle_export(lib = "coreinit", name = "MEMSetAllocModeForExpHeap")]
fn mem_set_alloc_mode_for_exp_heap(ctx: &mut HleContext<'_>, heap: u32, mode: u16) -> u16 {
    ctx.os.coreinit.heaps.expanded_mut(heap).map_or(0, |h| h.set_mode(mode))
}

#[hle_export(lib = "coreinit", name = "MEMGetAllocModeForExpHeap")]
fn mem_get_alloc_mode_for_exp_heap(ctx: &mut HleContext<'_>, heap: u32) -> u16 {
    ctx.os.coreinit.heaps.expanded_mut(heap).map_or(0, |h| h.mode())
}

#[hle_export(lib = "coreinit", name = "MEMSetGroupIDForExpHeap")]
fn mem_set_group_id_for_exp_heap(ctx: &mut HleContext<'_>, heap: u32, group: u16) -> u16 {
    ctx.os.coreinit.heaps.expanded_mut(heap).map_or(0, |h| h.set_group(group))
}

#[hle_export(lib = "coreinit", name = "MEMGetGroupIDForExpHeap")]
fn mem_get_group_id_for_exp_heap(ctx: &mut HleContext<'_>, heap: u32) -> u16 {
    ctx.os.coreinit.heaps.expanded_mut(heap).map_or(0, |h| h.group())
}

/// Group id and direction of the allocation at `block`, in whichever heap holds it.
fn block_info(ctx: &mut HleContext<'_>, block: u32) -> Option<(u16, bool)> {
    let heaps = &mut ctx.os.coreinit.heaps;
    let handle = heaps.find_containing(block)?;
    heaps.expanded_mut(handle)?.block_info(block)
}

/// Cemu keeps the low byte of the group id in the block.
#[hle_export(lib = "coreinit", name = "MEMGetGroupIDForMBlockExpHeap")]
fn mem_get_group_id_for_m_block_exp_heap(ctx: &mut HleContext<'_>, block: u32) -> u16 {
    block_info(ctx, block).map_or(0, |(group, _)| group & 0xFF)
}

/// 0: allocated from the bottom, 1: from the top.
#[hle_export(lib = "coreinit", name = "MEMGetAllocDirForMBlockExpHeap")]
fn mem_get_alloc_dir_for_m_block_exp_heap(ctx: &mut HleContext<'_>, block: u32) -> u16 {
    block_info(ctx, block).map_or(0, |(_, top)| u16::from(top))
}

#[hle_export(lib = "coreinit", name = "MEMResizeForMBlockExpHeap")]
fn mem_resize_for_m_block_exp_heap(
    ctx: &mut HleContext<'_>,
    heap: u32,
    block: u32,
    size: u32,
) -> u32 {
    ctx.os.coreinit.heaps.expanded_mut(heap).map_or(0, |h| h.resize(block, size))
}

/// Drops the free space at the top of the heap; returns the heap's new size from its handle,
/// or 0 when the top is in use.
#[hle_export(lib = "coreinit", name = "MEMAdjustExpHeap")]
fn mem_adjust_exp_heap(ctx: &mut HleContext<'_>, heap: u32) -> Result<u32, HleError> {
    let Some(end) = ctx.os.coreinit.heaps.expanded_mut(heap).and_then(ExpHeap::adjust) else {
        return Ok(0);
    };
    ctx.memory.write_u32(heap + 0x1C, end)?;
    Ok(end - heap)
}

#[hle_export(lib = "coreinit", name = "MEMCheckExpHeap")]
fn mem_check_exp_heap(ctx: &mut HleContext<'_>, heap: u32, _options: u32) -> bool {
    ctx.os.coreinit.heaps.expanded_mut(heap).is_some()
}

#[hle_export(lib = "coreinit", name = "MEMCheckForMBlockExpHeap")]
fn mem_check_for_m_block_exp_heap(_ctx: &mut HleContext<'_>, _block: u32, _heap: u32) -> bool {
    true
}

/// `MEMSetFillValForHeap(type, value)`: returns the old value.
#[hle_export(lib = "coreinit", name = "MEMSetFillValForHeap")]
fn mem_set_fill_val_for_heap(ctx: &mut HleContext<'_>, kind: u32, value: u32) -> u32 {
    ctx.os
        .coreinit
        .heap_fill
        .get_mut(kind as usize)
        .map_or(0, |slot| std::mem::replace(slot, value))
}

#[hle_export(lib = "coreinit", name = "MEMGetFillValForHeap")]
fn mem_get_fill_val_for_heap(ctx: &mut HleContext<'_>, kind: u32) -> u32 {
    ctx.os.coreinit.heap_fill.get(kind as usize).copied().unwrap_or(0)
}

/// A heap header for memory the title manages itself: its area starts 0x40 in.
#[hle_export(lib = "coreinit", name = "MEMCreateUserHeapHandle")]
fn mem_create_user_heap_handle(
    ctx: &mut HleContext<'_>,
    start: u32,
    size: u32,
) -> Result<u32, HleError> {
    super::write_header(ctx.memory, start, super::magic::USER, 0x40, start + size)?;
    Ok(start)
}

#[hle_export(lib = "coreinit", name = "MEMDestroyExpHeap")]
fn mem_destroy_exp_heap(ctx: &mut HleContext<'_>, heap: u32) -> u32 {
    ctx.os.coreinit.heaps.destroy(heap).map_or(0, |_| heap)
}

#[hle_export(lib = "coreinit", name = "MEMAllocFromExpHeapEx")]
fn mem_alloc_from_exp_heap_ex(
    ctx: &mut HleContext<'_>,
    heap: u32,
    size: u32,
    align: i32,
) -> GuestPtr<u8> {
    alloc(ctx, Some(heap), size, align)
}

#[hle_export(lib = "coreinit", name = "MEMFreeToExpHeap")]
fn mem_free_to_exp_heap(ctx: &mut HleContext<'_>, heap: u32, ptr: GuestPtr<u8>) {
    free(ctx, Some(heap), ptr);
}

#[hle_export(lib = "coreinit", name = "MEMGetAllocatableSizeForExpHeapEx")]
fn mem_get_allocatable_size_for_exp_heap_ex(
    ctx: &mut HleContext<'_>,
    heap: u32,
    align: i32,
) -> u32 {
    ctx.os.coreinit.heaps.expanded_mut(heap).map_or(0, |h| h.allocatable_size(align))
}

#[hle_export(lib = "coreinit", name = "MEMGetTotalFreeSizeForExpHeap")]
fn mem_get_total_free_size_for_exp_heap(ctx: &mut HleContext<'_>, heap: u32) -> u32 {
    ctx.os.coreinit.heaps.expanded_mut(heap).map_or(0, |h| h.total_free())
}

#[hle_export(lib = "coreinit", name = "MEMGetSizeForMBlockExpHeap")]
fn mem_get_size_for_mblock_exp_heap(ctx: &mut HleContext<'_>, block: GuestPtr<u8>) -> u32 {
    let heaps = &mut ctx.os.coreinit.heaps;
    heaps
        .find_containing(block.address())
        .and_then(|handle| heaps.expanded_mut(handle))
        .and_then(|heap| heap.allocation_size(block.address()))
        .unwrap_or(0)
}

/// Calls `visitor(block, heap, user)` for every allocated block, in address order. Cemu
/// calls the visitor inline; here the calls are queued and run as soon as this returns,
/// before the caller's next instruction, which the caller cannot tell apart.
#[hle_export(lib = "coreinit", name = "MEMVisitAllocatedForExpHeap")]
fn mem_visit_allocated_for_exp_heap(ctx: &mut HleContext<'_>, heap: u32, visitor: u32, user: u32) {
    if visitor == 0 {
        return;
    }
    let Some(blocks) =
        ctx.os.coreinit.heaps.expanded_mut(heap).map(|h| h.allocations().collect::<Vec<_>>())
    else {
        return;
    };
    for block in blocks {
        ctx.os.callbacks.push(crate::hle::callback::GuestCall {
            function: visitor,
            args: vec![block, heap, user],
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        coreinit::mem::EXP_HEAP_HEADER,
        hle::test_env::{HEAP_START, SCRATCH, TestEnv},
    };

    #[test]
    fn default_heap_and_created_heaps() {
        let mut env = TestEnv::new();
        let base = env.call("coreinit", "MEMGetBaseHeapHandle", &[1]);
        assert_eq!(base, HEAP_START);
        let a = env.call("coreinit", "__shocora_DefaultHeapAllocEx", &[0x100, 0x40]);
        assert_eq!(a % 0x40, 0);
        assert_eq!(env.call("coreinit", "MEMGetSizeForMBlockExpHeap", &[a]), 0x100);
        let b =
            env.call("coreinit", "MEMAllocFromExpHeapEx", &[base, 0x10, (-4_i32).cast_unsigned()]);
        assert!(b > a);
        env.call("coreinit", "__shocora_DefaultHeapFree", &[a]);

        let heap = env.call("coreinit", "MEMCreateExpHeapEx", &[SCRATCH, 0x1000, 0]);
        let c = env.call("coreinit", "MEMAllocFromExpHeapEx", &[heap, 0x20, 4]);
        // Each block, free or used, has a header in front (Cemu's MBlock2_t).
        let header = crate::coreinit::mem::exp_heap::BLOCK_HEADER;
        assert_eq!(c, SCRATCH + EXP_HEAP_HEADER + header);
        assert_eq!(
            env.call("coreinit", "MEMGetAllocatableSizeForExpHeapEx", &[heap, 4]),
            0x1000 - EXP_HEAP_HEADER - 0x20 - 2 * header
        );
        assert_eq!(env.call("coreinit", "MEMFindContainHeap", &[c]), heap);
    }
}
