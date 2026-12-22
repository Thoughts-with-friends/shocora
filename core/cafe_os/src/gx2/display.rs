//! Initialisation, scan buffers, clears and surface copies.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲    ▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ setup, clears,     │   │ gx2/display.rs           │   │ TV/GamePad images  │
//! │ copies             │──►│ ──────────────────────── │──►│                    │
//! │                    │   │ display & surface copies │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Sets up the TV and GamePad screens, clears images and copies one image into another. Terms
//! such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
#![allow(clippy::too_many_arguments)]

use wiiu_gpu::{
    addrlib::{self, tile_mode},
    command::opcode,
    regs::context as reg,
    tiling::{Layout, swizzle_from_address},
};
use wiiu_hle_macros::hle_export;
use wiiu_memory::GuestPtr;

use super::{Gx2State, Gx2Surface, physical, surface::resource_flag};
use crate::hle::{HleContext, HleError};

/// `GX2TVRenderMode` → resolution.
const fn tv_size(mode: u32) -> (u32, u32) {
    match mode {
        1 => (640, 480),
        2 => (854, 480),
        5 | 6 => (1920, 1080),
        _ => (1280, 720),
    }
}

/// Bytes of the command buffer pool `GX2Init` takes from the default heap when the attribute
/// list names no pool of its own (Cemu's `GX2Init_commandBufferPool`).
const COMMAND_POOL_SIZE: u32 = 0x40_0000;

#[hle_export(lib = "gx2", name = "GX2Init")]
fn gx2_init(ctx: &mut HleContext<'_>, attributes: GuestPtr<u32>) -> Result<(), HleError> {
    if ctx.os.gx2.initialized {
        return Ok(());
    }
    // Attribute stream: id, value pairs ending with id 0. Ids 1 and 2 give the command pool's
    // base and size; 7, 8, 9 and 11 carry a value core does not use.
    let (mut pool_base, mut pool_size) = (0, 0);
    if !attributes.is_null() {
        let mut cursor = attributes.address();
        loop {
            let id = ctx.memory.read_u32(cursor)?;
            cursor = cursor.wrapping_add(4);
            match id {
                0 => break,
                1 | 2 | 7 | 8 | 9 | 11 => {
                    let value = ctx.memory.read_u32(cursor)?;
                    cursor = cursor.wrapping_add(4);
                    match id {
                        1 => pool_base = value,
                        2 => pool_size = value,
                        _ => {}
                    }
                }
                _ => log::warn!("GX2Init: unsupported init arg {id}"),
            }
        }
    }
    if pool_base == 0 {
        let size = if pool_size == 0 { COMMAND_POOL_SIZE } else { pool_size };
        if crate::coreinit::mem::exp_api::default_heap_alloc(ctx, size, 0x100) == 0 {
            log::warn!("GX2Init: failed to allocate the command buffer pool");
        }
    }
    ctx.os.gx2.initialized = true;
    ctx.os.gx2.main_core = ctx.cpu.core_id();
    Ok(())
}

#[hle_export(lib = "gx2", name = "GX2Shutdown")]
fn gx2_shutdown(ctx: &mut HleContext<'_>) -> Result<(), HleError> {
    super::flush(ctx)?;
    ctx.gpu.wait_idle();
    ctx.os.gx2.initialized = false;
    Ok(())
}

#[hle_export(lib = "gx2", name = "GX2GetMainCoreId")]
fn gx2_get_main_core_id(ctx: &mut HleContext<'_>) -> i32 {
    if ctx.os.gx2.initialized { ctx.os.gx2.main_core.cast_signed() } else { -1 }
}

#[hle_export(lib = "gx2", name = "GX2SetTVEnable")]
fn gx2_set_tv_enable(ctx: &mut HleContext<'_>, enable: bool) {
    ctx.os.gx2.tv_enabled = enable;
}

#[hle_export(lib = "gx2", name = "GX2SetDRCEnable")]
fn gx2_set_drc_enable(ctx: &mut HleContext<'_>, enable: bool) {
    ctx.os.gx2.drc_enabled = enable;
}

/// Bytes of `buffers` scan buffers of `width` x `height` in `format`, as Cemu's
/// `GX2CalcTVSize`/`GX2CalcDRCSize` count them: a linear colour surface each, padded to its
/// alignment, except after the last one.
fn scan_buffers_size(width: u32, height: u32, format: u32, buffers: u32) -> u32 {
    let mut surface = Gx2Surface {
        dim: wiiu_gpu::addrlib::dim::D2,
        width,
        height,
        depth: 1,
        num_levels: 1,
        format,
        resource_flags: RESFLAG_TEXTURE | resource_flag::COLOR_BUFFER,
        tile_mode: wiiu_gpu::addrlib::tile_mode::TM_LINEAR_GENERAL,
        ..Gx2Surface::default()
    };
    surface.calc_size_and_alignment();
    let alignment = surface.alignment.max(1);
    let padding = (alignment - surface.image_size % alignment) % alignment;
    (surface.image_size + padding).wrapping_mul(buffers).wrapping_sub(padding)
}

/// `GX2_RESFLAG_USAGE_TEXTURE`.
const RESFLAG_TEXTURE: u32 = 1;

/// Returns 0, as Cemu's does.
#[hle_export(lib = "gx2", name = "GX2CalcTVSize")]
fn gx2_calc_tv_size(
    ctx: &mut HleContext<'_>,
    mode: u32,
    format: u32,
    buffering: u32,
    size: GuestPtr<u32>,
    scale_needed: GuestPtr<u32>,
) -> Result<u32, HleError> {
    let (width, height) = if mode == 0 { (0, 0) } else { tv_size(mode) };
    // Cemu: modes under 720p take 4 buffers, interlaced 720 twice the space.
    let buffers = if mode < 3 { 4 } else { buffering };
    let interlaced = if mode == 4 { 2 } else { 1 };
    let bytes = scan_buffers_size(width, height, format, buffers.wrapping_mul(interlaced));
    size.write(ctx.memory, bytes)?;
    if !scale_needed.is_null() {
        scale_needed.write(ctx.memory, 0)?;
    }
    Ok(0)
}

/// Returns 0, as Cemu's does.
#[hle_export(lib = "gx2", name = "GX2CalcDRCSize")]
fn gx2_calc_drc_size(
    ctx: &mut HleContext<'_>,
    mode: i32,
    format: u32,
    buffering: u32,
    size: GuestPtr<u32>,
    scale_needed: GuestPtr<u32>,
) -> Result<u32, HleError> {
    let (width, height) = if mode > 0 { (854, 480) } else { (0, 0) };
    size.write(ctx.memory, scan_buffers_size(width, height, format, buffering))?;
    if !scale_needed.is_null() {
        scale_needed.write(ctx.memory, 0)?;
    }
    Ok(0)
}

#[hle_export(lib = "gx2", name = "GX2GetSystemTVScanMode")]
fn gx2_get_system_tv_scan_mode(_ctx: &mut HleContext<'_>) -> u32 {
    // GX2_TV_SCAN_MODE_1080P, as Cemu reports.
    7
}

#[hle_export(lib = "gx2", name = "GX2GetSystemTVAspectRatio")]
fn gx2_get_system_tv_aspect_ratio(_ctx: &mut HleContext<'_>) -> u32 {
    // GX2_ASPECT_RATIO_16_9
    1
}

#[hle_export(lib = "gx2", name = "GX2IsVideoOutReady")]
fn gx2_is_video_out_ready(_ctx: &mut HleContext<'_>) -> bool {
    true
}

#[hle_export(lib = "gx2", name = "GX2GetGPUTimeout")]
fn gx2_get_gpu_timeout(_ctx: &mut HleContext<'_>) -> u32 {
    0x3E8
}

// ---- Surfaces as seen by the HLE packets ----------------------------------

/// `GX2ColorBuffer`/`GX2DepthBuffer` offsets after the surface.
mod view {
    pub const MIP: u32 = 0x74;
    pub const FIRST_SLICE: u32 = 0x78;
}

/// The descriptor of mip `level`, slice `slice`, as `HLE_*` packets carry it.
pub(super) fn descriptor(
    surface: &Gx2Surface,
    level: u32,
    slice: u32,
) -> [u32; opcode::SURFACE_WORDS] {
    let mip = surface.info(level);
    [
        physical(level_image(surface, level)),
        (surface.width >> level).max(1),
        (surface.height >> level).max(1),
        surface.depth.max(1),
        mip.pitch,
        surface.tile_mode,
        level_swizzle(surface, level),
        surface.format,
        surface.aa,
        (level << 16) | (slice & 0xFFFF),
    ]
}

/// Where mip `level` of `surface` starts (effective address).
fn level_image(surface: &Gx2Surface, level: u32) -> u32 {
    match level {
        0 => surface.image,
        1 => surface.mip_ptr,
        n => surface.mip_ptr.wrapping_add(surface.mip_offset[(n as usize - 1).min(12)]),
    }
}

/// The pipe and bank swizzle of mip `level`: macro-tiled levels before the stop level only.
fn level_swizzle(surface: &Gx2Surface, level: u32) -> u32 {
    let macro_swizzle =
        tile_mode::is_macro_tiled(surface.tile_mode) && level < ((surface.swizzle >> 16) & 0xFF);
    if macro_swizzle { surface.swizzle & 0xFFFF } else { 0 }
}

/// Copies from a `LINEAR_SPECIAL` surface on the CPU, straight into memory, as GX2 and
/// Cemu (`LatteSurfaceCopy_CopyInRAM`) do. BotW builds its wind texture this way.
///
/// Returns `false` when the surfaces do not fit together or lie outside memory.
fn copy_in_memory(
    ctx: &mut HleContext<'_>,
    (source, src_mip, src_slice): (&Gx2Surface, u32, u32),
    (target, dst_mip, dst_slice): (&Gx2Surface, u32, u32),
) -> bool {
    let (src_info, dst_info) = (source.info(src_mip), target.info(dst_mip));
    if src_info.bpp != dst_info.bpp || dst_info.bpp < 8 {
        log::debug!("GX2CopySurface: bpp {} to {}", src_info.bpp, dst_info.bpp);
        return false;
    }
    let layout = |surface: &Gx2Surface, info: &addrlib::SurfaceInfo, level: u32| {
        let (pipe_swizzle, bank_swizzle) = swizzle_from_address(level_swizzle(surface, level));
        Layout {
            tile_mode: info.hw_tile_mode,
            bpp: info.bpp,
            pitch: info.pitch,
            height: info.height,
            samples: 1 << surface.aa,
            is_depth: false,
            pipe_swizzle,
            bank_swizzle,
        }
    };
    let base = |surface: &Gx2Surface, info: &addrlib::SurfaceInfo, level: u32| {
        let image = level_image(surface, level);
        if tile_mode::is_macro_tiled(info.hw_tile_mode) { image & !0x7FF } else { image }
    };
    let (from, to) = (layout(source, &src_info, src_mip), layout(target, &dst_info, dst_mip));
    let size = |info: &addrlib::SurfaceInfo| (info.surf_size as u32).max(1);
    let Ok(input) = ctx.memory.slice(base(source, &src_info, src_mip), size(&src_info)) else {
        return false;
    };
    let input = input.to_vec();
    let target_base = base(target, &dst_info, dst_mip);
    let Ok(output) = ctx.memory.slice_mut(target_base, size(&dst_info)) else { return false };
    // Like a texture, a compressed surface is copied in blocks.
    let blocks =
        |n: u32| if addrlib::is_compressed(target.format & 0x3F) { n.div_ceil(4) } else { n };
    let width = blocks((target.width >> dst_mip).max(1));
    let height = blocks((target.height >> dst_mip).max(1));
    let bytes = (dst_info.bpp / 8) as usize;
    to.for_each_pixel(width, height, dst_slice, |x, y, offset| {
        let at = from.address(x, y, src_slice) as usize;
        let offset = offset as usize;
        if let (Some(pixel), Some(out)) =
            (input.get(at..at + bytes), output.get_mut(offset..offset + bytes))
        {
            out.copy_from_slice(pixel);
        }
    });
    ctx.gpu.note_cpu_write(target_base, size(&dst_info));
    true
}

fn view_descriptor(
    ctx: &HleContext<'_>,
    buffer: u32,
) -> Result<[u32; opcode::SURFACE_WORDS], HleError> {
    let surface = Gx2Surface::read(ctx.memory, buffer)?;
    let level = ctx.memory.read_u32(buffer + view::MIP)?;
    let slice = ctx.memory.read_u32(buffer + view::FIRST_SLICE)?;
    Ok(descriptor(&surface, level, slice))
}

/// `GX2ClearFlags`.
mod clear_flag {
    pub const DEPTH: u32 = 1;
    pub const STENCIL: u32 = 2;
    pub const SET_DEPTH_REG: u32 = 4;
    pub const SET_STENCIL_REG: u32 = 8;
}

fn update_clear_regs(gx2: &Gx2State, depth: f32, stencil: u32, flags: u32) {
    if flags & clear_flag::SET_DEPTH_REG != 0 {
        gx2.set_context(reg::DB_DEPTH_CLEAR, &[depth.to_bits()]);
    }
    if flags & clear_flag::SET_STENCIL_REG != 0 {
        gx2.set_context(reg::DB_STENCIL_CLEAR, &[stencil & 0xFF]);
    }
}

fn submit_clear(
    gx2: &Gx2State,
    color: Option<([u32; opcode::SURFACE_WORDS], [f32; 4])>,
    depth: Option<([u32; opcode::SURFACE_WORDS], f32, u32, u32)>,
) {
    let mut body = Vec::with_capacity(2 * opcode::CLEAR_SURFACE_WORDS + 7);
    let mut flags = 0;
    let (color_words, rgba) = match color {
        Some((words, rgba)) => {
            flags |= opcode::clear::COLOR;
            (words, rgba)
        }
        None => ([0; opcode::SURFACE_WORDS], [0.0; 4]),
    };
    let (depth_words, depth_value, stencil_value) = match depth {
        Some((words, value, stencil, clear_flags)) => {
            if clear_flags & clear_flag::DEPTH != 0 {
                flags |= opcode::clear::DEPTH;
            }
            if clear_flags & clear_flag::STENCIL != 0 {
                flags |= opcode::clear::STENCIL;
            }
            (words, value, stencil)
        }
        None => ([0; opcode::SURFACE_WORDS], 0.0, 0),
    };
    let compact = |words: [u32; opcode::SURFACE_WORDS]| {
        wiiu_gpu::latte::SurfaceWords::parse(&words)
            .map_or([0; opcode::CLEAR_SURFACE_WORDS], |s| s.to_clear_words())
    };
    body.push(flags);
    body.extend(compact(color_words));
    body.extend(compact(depth_words));
    body.extend(rgba.map(f32::to_bits));
    body.push(depth_value.to_bits());
    body.push(stencil_value & 0xFF);
    gx2.emit(opcode::HLE_CLEAR, &body);
}

#[hle_export(lib = "gx2", name = "GX2ClearColor")]
fn gx2_clear_color(
    ctx: &mut HleContext<'_>,
    buffer: u32,
    red: f32,
    green: f32,
    blue: f32,
    alpha: f32,
) -> Result<(), HleError> {
    let surface = Gx2Surface::read(ctx.memory, buffer)?;
    if surface.resource_flags & resource_flag::COLOR_BUFFER == 0 {
        log::warn!("GX2ClearColor: surface is not a color buffer");
    }
    let words = view_descriptor(ctx, buffer)?;
    submit_clear(&ctx.os.gx2, Some((words, [red, green, blue, alpha])), None);
    Ok(())
}

#[hle_export(lib = "gx2", name = "GX2ClearBuffersEx")]
fn gx2_clear_buffers_ex(
    ctx: &mut HleContext<'_>,
    color: u32,
    depth: u32,
    red: f32,
    green: f32,
    blue: f32,
    alpha: f32,
    depth_value: f32,
    stencil: u32,
    flags: u32,
) -> Result<(), HleError> {
    update_clear_regs(&ctx.os.gx2, depth_value, stencil, flags);
    let color_words = view_descriptor(ctx, color)?;
    let depth_words = view_descriptor(ctx, depth)?;
    submit_clear(
        &ctx.os.gx2,
        Some((color_words, [red, green, blue, alpha])),
        Some((depth_words, depth_value, stencil, flags)),
    );
    Ok(())
}

#[hle_export(lib = "gx2", name = "GX2ClearDepthStencilEx")]
fn gx2_clear_depth_stencil_ex(
    ctx: &mut HleContext<'_>,
    depth: u32,
    value: f32,
    stencil: u32,
    flags: u32,
) -> Result<(), HleError> {
    update_clear_regs(&ctx.os.gx2, value, stencil, flags);
    let words = view_descriptor(ctx, depth)?;
    submit_clear(&ctx.os.gx2, None, Some((words, value, stencil, flags)));
    Ok(())
}

/// `GX2DepthBuffer::clearDepth`.
const CLEAR_DEPTH: u32 = 0x88;
/// `GX2DepthBuffer::clearStencil`.
const CLEAR_STENCIL: u32 = 0x8C;

#[hle_export(lib = "gx2", name = "GX2SetClearDepth")]
fn gx2_set_clear_depth(ctx: &mut HleContext<'_>, buffer: u32, value: f32) -> Result<(), HleError> {
    ctx.memory.write_f32(buffer + CLEAR_DEPTH, value)?;
    ctx.os.gx2.set_context(reg::DB_DEPTH_CLEAR, &[value.to_bits()]);
    Ok(())
}

#[hle_export(lib = "gx2", name = "GX2SetClearStencil")]
fn gx2_set_clear_stencil(
    ctx: &mut HleContext<'_>,
    buffer: u32,
    value: u32,
) -> Result<(), HleError> {
    ctx.memory.write_u32(buffer + CLEAR_STENCIL, value & 0xFF)?;
    ctx.os.gx2.set_context(reg::DB_STENCIL_CLEAR, &[value & 0xFF]);
    Ok(())
}

#[hle_export(lib = "gx2", name = "GX2CopyColorBufferToScanBuffer")]
fn gx2_copy_color_buffer_to_scan_buffer(
    ctx: &mut HleContext<'_>,
    buffer: u32,
    target: u32,
) -> Result<(), HleError> {
    let mut body = view_descriptor(ctx, buffer)?.to_vec();
    let mut target = target & (opcode::scan_target::TV | opcode::scan_target::DRC);
    if ctx.os.gx2.tv_srgb {
        target |= opcode::scan_target::TV_SRGB;
    }
    if ctx.os.gx2.drc_srgb {
        target |= opcode::scan_target::DRC_SRGB;
    }
    body.push(target);
    ctx.os.gx2.emit(opcode::HLE_COPY_COLOR_BUFFER_TO_SCAN_BUFFER, &body);
    Ok(())
}

fn submit_copy(
    ctx: &HleContext<'_>,
    src: [u32; opcode::SURFACE_WORDS],
    dst: [u32; opcode::SURFACE_WORDS],
) {
    let mut body = src.to_vec();
    body.extend(dst);
    ctx.os.gx2.emit(opcode::HLE_COPY_SURFACE, &body);
}

#[hle_export(lib = "gx2", name = "GX2CopySurface")]
pub(super) fn gx2_copy_surface(
    ctx: &mut HleContext<'_>,
    src: u32,
    src_mip: u32,
    src_slice: u32,
    dst: u32,
    dst_mip: u32,
    dst_slice: u32,
) -> Result<(), HleError> {
    let source = Gx2Surface::read(ctx.memory, src)?;
    let target = Gx2Surface::read(ctx.memory, dst)?;
    if source.tile_mode == tile_mode::TM_LINEAR_SPECIAL
        && copy_in_memory(ctx, (&source, src_mip, src_slice), (&target, dst_mip, dst_slice))
    {
        return Ok(());
    }
    submit_copy(
        ctx,
        descriptor(&source, src_mip, src_slice),
        descriptor(&target, dst_mip, dst_slice),
    );
    Ok(())
}

/// Multisampling is resolved at render time, leaving a plain copy.
#[hle_export(lib = "gx2", name = "GX2ResolveAAColorBuffer")]
fn gx2_resolve_aa_color_buffer(
    ctx: &mut HleContext<'_>,
    buffer: u32,
    dst: u32,
    dst_mip: u32,
    dst_slice: u32,
) -> Result<(), HleError> {
    let target = Gx2Surface::read(ctx.memory, dst)?;
    let source = view_descriptor(ctx, buffer)?;
    submit_copy(ctx, source, descriptor(&target, dst_mip, dst_slice));
    Ok(())
}

#[hle_export(lib = "gx2", name = "GX2ConvertDepthBufferToTextureSurface")]
fn gx2_convert_depth_buffer_to_texture_surface(
    ctx: &mut HleContext<'_>,
    buffer: u32,
    dst: u32,
    dst_mip: u32,
    dst_slice: u32,
) -> Result<(), HleError> {
    let target = Gx2Surface::read(ctx.memory, dst)?;
    let source = view_descriptor(ctx, buffer)?;
    submit_copy(ctx, source, descriptor(&target, dst_mip, dst_slice));
    Ok(())
}

#[cfg(test)]
#[path = "display_tests.rs"]
mod tests;
