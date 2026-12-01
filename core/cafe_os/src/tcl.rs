//! `TCL`: the low-level GPU ring GX2 is built on. A few titles submit command buffers here
//! themselves.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ raw GPU command    │   │ tcl.rs                   │   │ commands on the    │
//! │ buffers            │──►│ ──────────────────────── │──►│ GPU, timestamps    │
//! │                    │   │ GPU ring                 │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! As in Cemu (`TCL/TCL.cpp`), every submission gets a retire timestamp the title can read or
//! wait for. Here the timestamps are the GPU's own, shared with GX2. Terms such as HLE, JIT or
//! shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::{
    gx2::{self, command::wait_for_gpu},
    hle::{HleContext, HleError, HleExport},
};

/// `TCLTimestampId::TIMESTAMP_LAST_BUFFER_RETIRED`.
const LAST_BUFFER_RETIRED: u32 = 1;

fn write_u64(ctx: &mut HleContext<'_>, address: u32, value: u64) -> Result<(), HleError> {
    ctx.memory.write_bytes(address, &value.to_be_bytes())?;
    Ok(())
}

/// `TCLSubmitToRing(cmd, cmdLen, flags, timestampOut)`: runs the command words after what GX2
/// queued so far, and writes the timestamp the GPU retires them at.
#[hle_export(lib = "TCL", name = "TCLSubmitToRing")]
fn tcl_submit_to_ring(
    ctx: &mut HleContext<'_>,
    commands: u32,
    length: u32,
    _flags: u32,
    timestamp_out: u32,
) -> Result<i32, HleError> {
    gx2::flush(ctx)?;
    let bytes = ctx.memory.slice(commands, length.saturating_mul(4))?;
    let words: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_be_bytes([word[0], word[1], word[2], word[3]]))
        .collect();
    ctx.os.gx2.timestamp += 1;
    ctx.gpu.submit(ctx.memory, &words)?;
    if timestamp_out != 0 {
        let timestamp = ctx.gpu.submitted_timestamp();
        write_u64(ctx, timestamp_out, timestamp)?;
    }
    Ok(0)
}

/// `TCLTimestamp(id, timestampOut)`: the last retired timestamp; 0 for other ids.
#[hle_export(lib = "TCL", name = "TCLTimestamp")]
fn tcl_timestamp(ctx: &mut HleContext<'_>, id: u32, timestamp_out: u32) -> Result<i32, HleError> {
    let timestamp = if id == LAST_BUFFER_RETIRED { ctx.gpu.retired_timestamp() } else { 0 };
    write_u64(ctx, timestamp_out, timestamp)?;
    Ok(0)
}

/// `TCLWaitTimestamp(id, u64 timestamp, u64 timeout)`: blocks the thread until the GPU retired
/// `timestamp` (r5:r6). Cemu ignores the timeout, and so does this.
#[hle_export(lib = "TCL", name = "TCLWaitTimestamp")]
fn tcl_wait_timestamp(ctx: &mut HleContext<'_>, id: u32) -> i32 {
    if id == LAST_BUFFER_RETIRED {
        let timestamp = (u64::from(ctx.cpu.gpr[5]) << 32) | u64::from(ctx.cpu.gpr[6]);
        wait_for_gpu(ctx, timestamp);
    }
    0
}

pub const EXPORTS: &[HleExport] = &[TCL_SUBMIT_TO_RING, TCL_TIMESTAMP, TCL_WAIT_TIMESTAMP];
