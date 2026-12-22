//! GX2 initialisation helpers with little or no GPU-visible effect.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲    ▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ GX2Init…           │   │ gx2/setup.rs             │   │ ready graphics     │
//! │                    │──►│ ──────────────────────── │──►│ library            │
//! │                    │   │ GX2 start-up             │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Start-up functions of the graphics library that have little visible effect. Terms such as
//! HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::hle::{HleContext, HleError};

/// GX2R resource allocator callbacks (used by GX2R buffer creation).
#[hle_export(lib = "gx2", name = "GX2RSetAllocator")]
fn gx2r_set_allocator(ctx: &mut HleContext<'_>, alloc: u32, free: u32) {
    ctx.os.gx2.gx2r_allocator = (alloc, free);
}

/// Cache invalidation: memory is always coherent here, but the GPU learns which buffers
/// the CPU wrote. Whole-memory invalidations are ignored, as Cemu does. GPU-side
/// invalidations go into the command stream as Cemu's `SURFACE_SYNC` packet.
#[hle_export(lib = "gx2", name = "GX2Invalidate")]
fn gx2_invalidate(ctx: &mut HleContext<'_>, flags: u32, address: u32, size: u32) {
    if address != 0 && size != u32::MAX {
        ctx.gpu.note_cpu_write(address, size);
    }
    emit_invalidate(&mut ctx.os.gx2, flags, address, size);
}

/// The `SURFACE_SYNC` packet of a GPU-side invalidation (none for CPU-only flags).
pub(crate) fn emit_invalidate(gx2: &mut impl super::Emit, flags: u32, address: u32, size: u32) {
    let coher = coher_cntl(flags);
    if coher == 0 {
        return;
    }
    let units = if size == u32::MAX { 0x00FF_FFFF } else { size.wrapping_add(0xFF) >> 8 };
    gx2.emit(
        wiiu_gpu::command::opcode::SURFACE_SYNC,
        &[coher | COHER_ENGINE_ME, units, super::physical(address) >> 8, 4],
    );
}

/// `GX2InvalidationFlag::GPU_SHADER`.
pub(crate) const INVALIDATE_SHADER: u32 = 1 << 3;

/// `COHER_CNTL` engine bit Cemu adds to every GPU-side invalidation.
const COHER_ENGINE_ME: u32 = 1 << 31;

/// `GX2InvalidationFlag` to `COHER_CNTL`, as Cemu's `GX2Invalidate`.
fn coher_cntl(flags: u32) -> u32 {
    const TC: u32 = 1 << 23;
    const CB: u32 = 1 << 25;
    const DB: u32 = 1 << 26;
    const SH: u32 = 1 << 27;
    const SX: u32 = 1 << 28;
    const CB_ALL_DEST: u32 = 0xFF << 6;
    const DB_DEST: u32 = 1 << 14;
    const SO_DEST: u32 = 0xF << 2;
    const DEST_BASE_0: u32 = 1;
    let mut c = 0;
    if flags & 0b11 != 0 {
        c |= TC; // attribute or texture
    }
    if flags & (1 << 2) != 0 {
        c |= TC | SH; // uniform block
    }
    if flags & (1 << 3) != 0 {
        c |= SH; // shader
    }
    if flags & (1 << 4) != 0 {
        c |= CB | CB_ALL_DEST; // color buffer
    }
    if flags & (1 << 5) != 0 {
        c |= DB | DB_DEST; // depth buffer
    }
    if flags & (1 << 7) != 0 {
        c |= SX | SO_DEST; // stream out
    }
    if flags & (1 << 8) != 0 {
        c |= SX | DB | CB | TC | DEST_BASE_0; // export buffer
    }
    c
}

/// `GX2SurfaceFormat` flag of the sRGB formats.
const FORMAT_BIT_SRGB: u32 = 0x400;

/// Scan buffers are recorded by `GX2CopyColorBufferToScanBuffer`; the TV/DRC
/// buffer memory itself is not needed, only whether its format is sRGB.
#[hle_export(lib = "gx2", name = "GX2SetTVBuffer")]
fn gx2_set_tv_buffer(
    ctx: &mut HleContext<'_>,
    _buffer: u32,
    _size: u32,
    _mode: u32,
    format: u32,
    _buffering: u32,
) {
    ctx.os.gx2.tv_srgb = format & FORMAT_BIT_SRGB != 0;
}

#[hle_export(lib = "gx2", name = "GX2SetDRCBuffer")]
fn gx2_set_drc_buffer(
    ctx: &mut HleContext<'_>,
    _buffer: u32,
    _size: u32,
    _mode: u32,
    format: u32,
    _buffering: u32,
) {
    ctx.os.gx2.drc_srgb = format & FORMAT_BIT_SRGB != 0;
}

#[hle_export(lib = "gx2", name = "GX2SetTVScale")]
fn gx2_set_tv_scale(_ctx: &mut HleContext<'_>, _width: u32, _height: u32) {}

#[hle_export(lib = "gx2", name = "GX2SetDRCScale")]
fn gx2_set_drc_scale(_ctx: &mut HleContext<'_>, _width: u32, _height: u32) {}

/// `SQ_PGM_RESOURCES_*` is the first register of every GX2 shader structure.
fn resources(ctx: &HleContext<'_>, shader: u32) -> Result<u32, HleError> {
    Ok(ctx.memory.read_u32(shader)?)
}

#[hle_export(lib = "gx2", name = "GX2GetVertexShaderGPRs")]
fn gx2_get_vertex_shader_gprs(ctx: &mut HleContext<'_>, shader: u32) -> Result<u32, HleError> {
    Ok(resources(ctx, shader)? & 0xFF)
}

#[hle_export(lib = "gx2", name = "GX2GetVertexShaderStackEntries")]
fn gx2_get_vertex_shader_stack_entries(
    ctx: &mut HleContext<'_>,
    shader: u32,
) -> Result<u32, HleError> {
    Ok((resources(ctx, shader)? >> 8) & 0xFF)
}

#[hle_export(lib = "gx2", name = "GX2GetPixelShaderGPRs")]
fn gx2_get_pixel_shader_gprs(ctx: &mut HleContext<'_>, shader: u32) -> Result<u32, HleError> {
    Ok(resources(ctx, shader)? & 0xFF)
}

/// Always 0, as Cemu's version returns: it shifts the big-endian word before
/// swapping it, which leaves nothing in the low byte.
#[hle_export(lib = "gx2", name = "GX2GetPixelShaderStackEntries")]
const fn gx2_get_pixel_shader_stack_entries(_ctx: &mut HleContext<'_>, _shader: u32) -> u32 {
    0
}

#[hle_export(lib = "gx2", name = "GX2GetGeometryShaderGPRs")]
fn gx2_get_geometry_shader_gprs(ctx: &mut HleContext<'_>, shader: u32) -> Result<u32, HleError> {
    Ok(resources(ctx, shader)? & 0xFF)
}

#[hle_export(lib = "gx2", name = "GX2CalcGeometryShaderInputRingBufferSize")]
const fn gx2_calc_geometry_shader_input_ring_buffer_size(
    _ctx: &mut HleContext<'_>,
    item_size: u32,
) -> u32 {
    item_size.wrapping_mul(4).wrapping_mul(0x1000)
}

#[hle_export(lib = "gx2", name = "GX2CalcGeometryShaderOutputRingBufferSize")]
const fn gx2_calc_geometry_shader_output_ring_buffer_size(
    _ctx: &mut HleContext<'_>,
    item_size: u32,
) -> u32 {
    item_size.wrapping_mul(4).wrapping_mul(0x1000)
}

#[hle_export(lib = "gx2", name = "GX2GetGeometryShaderStackEntries")]
fn gx2_get_geometry_shader_stack_entries(
    ctx: &mut HleContext<'_>,
    shader: u32,
) -> Result<u32, HleError> {
    Ok((resources(ctx, shader)? >> 8) & 0xFF)
}

#[hle_export(lib = "gx2", name = "GX2PerfInit")]
fn gx2_perf_init(_ctx: &mut HleContext<'_>, _perf: u32, _max_tags: u32, _allocator: u32) {}

#[hle_export(lib = "gx2", name = "GX2PerfSetCollectionMethod")]
fn gx2_perf_set_collection_method(_ctx: &mut HleContext<'_>, _perf: u32, _method: u32) {}

#[hle_export(lib = "gx2", name = "GX2PerfMetricsClear")]
fn gx2_perf_metrics_clear(_ctx: &mut HleContext<'_>, _perf: u32) {}

#[hle_export(lib = "gx2", name = "GX2PerfTagEnable")]
fn gx2_perf_tag_enable(_ctx: &mut HleContext<'_>, _perf: u32, _tag: u32, _enable: bool) {}

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    /// Intent: a shader's resource word (`SQ_PGM_RESOURCES_*`, the first word of
    /// `GX2VertexShader`) holds the GPRs it needs in bits 0-7 and its stack size in 8-15;
    /// titles read them to size their register budget.
    /// Pass: 0x0000_0A21 gives 0x21 GPRs and 0x0A stack entries.
    #[test]
    fn shader_resources_split_into_gprs_and_stack() {
        let mut env = TestEnv::new();
        env.memory.write_u32(SCRATCH, 0x0000_0A21).unwrap();
        assert_eq!(env.call("gx2", "GX2GetVertexShaderGPRs", &[SCRATCH]), 0x21);
        assert_eq!(env.call("gx2", "GX2GetVertexShaderStackEntries", &[SCRATCH]), 0x0A);
        assert_eq!(env.call("gx2", "GX2GetPixelShaderGPRs", &[SCRATCH]), 0x21);
    }
}
