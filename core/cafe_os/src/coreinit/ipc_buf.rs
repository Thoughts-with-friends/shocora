//! `IPCBufPool*`: fixed-size buffers handed out from a title's memory, as Cemu's
//! `coreinit_IPCBuf.cpp`.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "split this memory │   │ coreinit/ipc_buf.rs      │   │ 64-byte aligned    │
//! │ into IPC buffers"  │──►│ ──────────────────────── │──►│ entries, in order  │
//! │                    │   │ IPC buffer pools         │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The pool header (`IPCBufPool_t`, 0x6C bytes) and a ring of entry pointers live at the start
//! of the title's area, laid out exactly as Cemu does, so a title that looks inside sees the
//! same thing. HLE calls run one at a time, so the header's mutex is not taken. Terms such as
//! HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;
use wiiu_memory::Memory;

use crate::hle::{HleContext, HleError, HleExport};

const MAGIC: u32 = 0x0BAD_F00D;
const HEADER_SIZE: u32 = 0x6C;
/// `IPCBufPool_t` fields.
mod pool {
    pub const MAGIC: u32 = 0x00;
    pub const BUFFER: u32 = 0x04;
    pub const BUFFER_SIZE: u32 = 0x08;
    pub const UNKNOWN_R7: u32 = 0x0C;
    pub const ENTRY_SIZE_1: u32 = 0x14;
    pub const ENTRY_SIZE_2: u32 = 0x18;
    pub const ENTRY_COUNT: u32 = 0x1C;
    pub const ENTRY_START: u32 = 0x20;
    pub const ENTRY_COUNT_MUL4: u32 = 0x24;
    pub const FIFO: u32 = 0x28;
}
/// `IPCFifo_t` fields.
mod fifo {
    pub const WRITE: u32 = 0x00;
    pub const READ: u32 = 0x04;
    pub const AVAILABLE: u32 = 0x08;
    pub const COUNT: u32 = 0x0C;
    pub const ARRAY: u32 = 0x10;
}

/// `FIFOPush`; false when full.
fn push(memory: &mut Memory, ring: u32, entry: u32) -> Result<bool, HleError> {
    let (write, read) = (memory.read_u32(ring + fifo::WRITE)?, memory.read_u32(ring + fifo::READ)?);
    if read == write {
        return Ok(false);
    }
    let array = memory.read_u32(ring + fifo::ARRAY)?;
    memory.write_u32(array + write * 4, entry)?;
    if read.cast_signed() < 0 {
        memory.write_u32(ring + fifo::READ, write)?;
    }
    let available = memory.read_u32(ring + fifo::AVAILABLE)?;
    memory.write_u32(ring + fifo::AVAILABLE, available + 1)?;
    let count = memory.read_u32(ring + fifo::COUNT)?.max(1);
    memory.write_u32(ring + fifo::WRITE, (write + 1) % count)?;
    Ok(true)
}

/// `FIFOPop`; 0 when empty.
fn pop(memory: &mut Memory, ring: u32) -> Result<u32, HleError> {
    let read = memory.read_u32(ring + fifo::READ)?;
    if read.cast_signed() < 0 {
        return Ok(0);
    }
    let available = memory.read_u32(ring + fifo::AVAILABLE)?.saturating_sub(1);
    memory.write_u32(ring + fifo::AVAILABLE, available)?;
    let array = memory.read_u32(ring + fifo::ARRAY)?;
    let entry = memory.read_u32(array + read * 4)?;
    let count = memory.read_u32(ring + fifo::COUNT)?.max(1);
    let next = if available == 0 { u32::MAX } else { (read + 1) % count };
    memory.write_u32(ring + fifo::READ, next)?;
    Ok(entry)
}

/// Lays the pool out in `area`; the pool, or 0 if `area` holds fewer than two entries.
#[hle_export(lib = "coreinit", name = "IPCBufPoolCreate")]
fn ipc_buf_pool_create(
    ctx: &mut HleContext<'_>,
    area: u32,
    size: u32,
    entry_size: u32,
    count_out: u32,
    unknown: u32,
) -> Result<u32, HleError> {
    let memory = &mut *ctx.memory;
    memory.fill(area, size, 0)?;
    memory.write_u32(count_out, 0)?;
    let header = area.next_multiple_of(4);
    let data = header + HEADER_SIZE;
    let padded = entry_size.next_multiple_of(0x40);
    let Some(remaining) = (area + size).checked_sub(data) else { return Ok(0) };
    let count = remaining / padded;
    if count <= 1 || count * 4 >= padded {
        return Ok(0);
    }
    // One entry's room holds the ring of entry pointers.
    let count = count - 1;
    let start = data + (count + 1) * 4;
    memory.write_u32(header + pool::MAGIC, MAGIC)?;
    memory.write_u32(header + pool::BUFFER, area)?;
    memory.write_u32(header + pool::BUFFER_SIZE, size)?;
    memory.write_u32(header + pool::UNKNOWN_R7, unknown)?;
    memory.write_u32(header + pool::ENTRY_SIZE_1, padded)?;
    memory.write_u32(header + pool::ENTRY_SIZE_2, padded)?;
    memory.write_u32(header + pool::ENTRY_COUNT, count)?;
    memory.write_u32(header + pool::ENTRY_START, start)?;
    memory.write_u32(header + pool::ENTRY_COUNT_MUL4, (count + 1) * 4)?;
    let ring = header + pool::FIFO;
    memory.write_u32(ring + fifo::WRITE, 0)?;
    memory.write_u32(ring + fifo::READ, u32::MAX)?;
    memory.write_u32(ring + fifo::AVAILABLE, 0)?;
    memory.write_u32(ring + fifo::COUNT, count)?;
    memory.write_u32(ring + fifo::ARRAY, data)?;
    for i in 0..count {
        if !push(memory, ring, start + i * padded)? {
            return Ok(0);
        }
    }
    memory.write_u32(count_out, count)?;
    Ok(header)
}

#[hle_export(lib = "coreinit", name = "IPCBufPoolAllocate")]
fn ipc_buf_pool_allocate(
    ctx: &mut HleContext<'_>,
    header: u32,
    size: u32,
) -> Result<u32, HleError> {
    let memory = &mut *ctx.memory;
    if memory.read_u32(header + pool::MAGIC)? != MAGIC
        || size > memory.read_u32(header + pool::ENTRY_SIZE_1)?
    {
        return Ok(0);
    }
    pop(memory, header + pool::FIFO)
}

#[hle_export(lib = "coreinit", name = "IPCBufPoolFree")]
fn ipc_buf_pool_free(ctx: &mut HleContext<'_>, header: u32, entry: u32) -> Result<i32, HleError> {
    let memory = &mut *ctx.memory;
    if memory.read_u32(header + pool::MAGIC)? != MAGIC {
        return Ok(-4);
    }
    push(memory, header + pool::FIFO, entry)?;
    Ok(0)
}

pub const EXPORTS: &[HleExport] = &[IPC_BUF_POOL_CREATE, IPC_BUF_POOL_ALLOCATE, IPC_BUF_POOL_FREE];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    /// Intent: pools hand out distinct 64-byte padded entries until empty and take them back.
    /// Pass: a 0x1000-byte area with 0x3F0-byte entries gives Cemu's count (two: three fit,
    /// one holds the pointer ring); all entries differ;
    /// one more allocation is 0; after a free it succeeds again.
    #[test]
    fn hands_out_and_takes_back_entries() {
        let mut env = TestEnv::new();
        let (area, count_out) = (SCRATCH + 0x100, SCRATCH);
        let pool = env.call("coreinit", "IPCBufPoolCreate", &[area, 0x1000, 0x3F0, count_out, 0]);
        assert_eq!(pool, area);
        let count = env.memory.read_u32(count_out).unwrap();
        assert_eq!(count, (0x1000 - 0x6C) / 0x400 - 1);
        let entries: Vec<u32> = (0..count)
            .map(|_| env.call("coreinit", "IPCBufPoolAllocate", &[pool, 0x3F0]))
            .collect();
        assert!(entries.iter().all(|&e| e != 0 && e % 4 == 0));
        assert_eq!(env.call("coreinit", "IPCBufPoolAllocate", &[pool, 0x3F0]), 0);
        env.call("coreinit", "IPCBufPoolFree", &[pool, entries[1]]);
        assert_eq!(env.call("coreinit", "IPCBufPoolAllocate", &[pool, 0x3F0]), entries[1]);
    }
}
