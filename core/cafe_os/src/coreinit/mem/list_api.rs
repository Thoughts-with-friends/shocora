//! `MEMList`: the intrusive doubly linked list coreinit keeps heaps in, which titles use for
//! their own objects too.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ list and object    │   │ coreinit/mem/list_api.rs │   │ links in guest     │
//! │                    │──►│ ──────────────────────── │──►│ memory             │
//! │                    │   │ linked lists             │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The list and the links live in guest memory, as in Cemu (`coreinit_MEM.cpp`): the list is
//! `head`, `tail`, a 16-bit count and the 16-bit offset of each object's `{prev, next}` link.
//! Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::hle::{HleContext, HleError};

/// Offsets inside `MEMList`.
const HEAD: u32 = 0;
const TAIL: u32 = 4;
const COUNT: u32 = 8;
const OFFSET: u32 = 0xA;
/// Offsets inside `MEMLink`.
const PREV: u32 = 0;
const NEXT: u32 = 4;

/// Where `object`'s link is.
fn link(ctx: &HleContext<'_>, list: u32, object: u32) -> Result<u32, HleError> {
    Ok(object + u32::from(ctx.memory.read_u16(list + OFFSET)?))
}

fn add_to_count(ctx: &mut HleContext<'_>, list: u32, delta: i16) -> Result<(), HleError> {
    let count = ctx.memory.read_u16(list + COUNT)?.wrapping_add_signed(delta);
    ctx.memory.write_u16(list + COUNT, count)?;
    Ok(())
}

/// The first object of an empty list.
fn set_single(ctx: &mut HleContext<'_>, list: u32, object: u32) -> Result<(), HleError> {
    let at = link(ctx, list, object)?;
    ctx.memory.write_u32(at + PREV, 0)?;
    ctx.memory.write_u32(at + NEXT, 0)?;
    ctx.memory.write_u32(list + HEAD, object)?;
    ctx.memory.write_u32(list + TAIL, object)?;
    ctx.memory.write_u16(list + COUNT, 1)?;
    Ok(())
}

/// `MEMInitList(list, offset)`: clears head and tail, as Cemu does (the count stays).
#[hle_export(lib = "coreinit", name = "MEMInitList")]
pub(crate) fn mem_init_list(
    ctx: &mut HleContext<'_>,
    list: u32,
    offset: u32,
) -> Result<(), HleError> {
    ctx.memory.write_u32(list + HEAD, 0)?;
    ctx.memory.write_u32(list + TAIL, 0)?;
    #[allow(clippy::cast_possible_truncation, reason = "Cemu asserts offsets below 0x10000")]
    ctx.memory.write_u16(list + OFFSET, offset as u16)?;
    Ok(())
}

#[hle_export(lib = "coreinit", name = "MEMAppendListObject")]
fn mem_append_list_object(
    ctx: &mut HleContext<'_>,
    list: u32,
    object: u32,
) -> Result<(), HleError> {
    let tail = ctx.memory.read_u32(list + TAIL)?;
    if ctx.memory.read_u32(list + HEAD)? == 0 {
        return set_single(ctx, list, object);
    }
    add_to_count(ctx, list, 1)?;
    let at = link(ctx, list, object)?;
    ctx.memory.write_u32(at + PREV, tail)?;
    ctx.memory.write_u32(at + NEXT, 0)?;
    let tail_link = link(ctx, list, tail)?;
    ctx.memory.write_u32(tail_link + NEXT, object)?;
    ctx.memory.write_u32(list + TAIL, object)?;
    Ok(())
}

#[hle_export(lib = "coreinit", name = "MEMPrependListObject")]
fn mem_prepend_list_object(
    ctx: &mut HleContext<'_>,
    list: u32,
    object: u32,
) -> Result<(), HleError> {
    let head = ctx.memory.read_u32(list + HEAD)?;
    if head == 0 {
        return set_single(ctx, list, object);
    }
    add_to_count(ctx, list, 1)?;
    let at = link(ctx, list, object)?;
    ctx.memory.write_u32(at + PREV, 0)?;
    ctx.memory.write_u32(at + NEXT, head)?;
    let head_link = link(ctx, list, head)?;
    ctx.memory.write_u32(head_link + PREV, object)?;
    ctx.memory.write_u32(list + HEAD, object)?;
    Ok(())
}

#[hle_export(lib = "coreinit", name = "MEMRemoveListObject")]
fn mem_remove_list_object(
    ctx: &mut HleContext<'_>,
    list: u32,
    object: u32,
) -> Result<(), HleError> {
    let at = link(ctx, list, object)?;
    let prev = ctx.memory.read_u32(at + PREV)?;
    let next = ctx.memory.read_u32(at + NEXT)?;
    if prev == 0 {
        ctx.memory.write_u32(list + HEAD, next)?;
    } else {
        let prev_link = link(ctx, list, prev)?;
        ctx.memory.write_u32(prev_link + NEXT, next)?;
    }
    if next == 0 {
        ctx.memory.write_u32(list + TAIL, prev)?;
    } else {
        let next_link = link(ctx, list, next)?;
        ctx.memory.write_u32(next_link + PREV, prev)?;
    }
    ctx.memory.write_u32(at + PREV, 0)?;
    ctx.memory.write_u32(at + NEXT, 0)?;
    add_to_count(ctx, list, -1)
}

/// The object after `object`, or the head when `object` is null.
fn next_of(ctx: &HleContext<'_>, list: u32, object: u32) -> Result<u32, HleError> {
    if object == 0 {
        return Ok(ctx.memory.read_u32(list + HEAD)?);
    }
    Ok(ctx.memory.read_u32(link(ctx, list, object)? + NEXT)?)
}

#[hle_export(lib = "coreinit", name = "MEMGetNextListObject")]
fn mem_get_next_list_object(
    ctx: &mut HleContext<'_>,
    list: u32,
    object: u32,
) -> Result<u32, HleError> {
    next_of(ctx, list, object)
}

#[hle_export(lib = "coreinit", name = "MEMGetPrevListObject")]
fn mem_get_prev_list_object(
    ctx: &mut HleContext<'_>,
    list: u32,
    object: u32,
) -> Result<u32, HleError> {
    if object == 0 {
        return Ok(ctx.memory.read_u32(list + TAIL)?);
    }
    Ok(ctx.memory.read_u32(link(ctx, list, object)? + PREV)?)
}

#[hle_export(lib = "coreinit", name = "MEMGetNthListObject")]
fn mem_get_nth_list_object(
    ctx: &mut HleContext<'_>,
    list: u32,
    index: u32,
) -> Result<u32, HleError> {
    let mut object = next_of(ctx, list, 0)?;
    for _ in 0..index {
        if object == 0 {
            break;
        }
        object = next_of(ctx, list, object)?;
    }
    Ok(object)
}

pub const EXPORTS: &[crate::hle::HleExport] = &[
    MEM_INIT_LIST,
    MEM_APPEND_LIST_OBJECT,
    MEM_PREPEND_LIST_OBJECT,
    MEM_REMOVE_LIST_OBJECT,
    MEM_GET_NEXT_LIST_OBJECT,
    MEM_GET_PREV_LIST_OBJECT,
    MEM_GET_NTH_LIST_OBJECT,
];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    /// Intent: objects link up through the offset the list was made with, as in Cemu.
    /// Pass: append and prepend order the objects, the nth and the previous object follow the
    /// links, and removing the middle one joins its neighbours.
    #[test]
    fn links_objects_both_ways() {
        let mut env = TestEnv::new();
        let list = SCRATCH;
        let [a, b, c] = [SCRATCH + 0x100, SCRATCH + 0x200, SCRATCH + 0x300];
        env.call("coreinit", "MEMInitList", &[list, 8]);
        env.call("coreinit", "MEMAppendListObject", &[list, b]);
        env.call("coreinit", "MEMAppendListObject", &[list, c]);
        env.call("coreinit", "MEMPrependListObject", &[list, a]);
        assert_eq!(env.memory.read_u16(list + 8).unwrap(), 3);
        assert_eq!(env.call("coreinit", "MEMGetNthListObject", &[list, 1]), b);
        assert_eq!(env.call("coreinit", "MEMGetPrevListObject", &[list, c]), b);
        assert_eq!(env.call("coreinit", "MEMGetNextListObject", &[list, 0]), a);
        env.call("coreinit", "MEMRemoveListObject", &[list, b]);
        assert_eq!(env.call("coreinit", "MEMGetNextListObject", &[list, a]), c);
        assert_eq!(env.call("coreinit", "MEMGetPrevListObject", &[list, 0]), c);
        assert_eq!(env.memory.read_u16(list + 8).unwrap(), 2);
    }
}
