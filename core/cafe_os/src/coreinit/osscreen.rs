//! `OSScreen`: the plain frame buffers titles (mostly homebrew and system tools) draw text and
//! pixels into without GX2, as Cemu's `coreinit_OSScreen.cpp`.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "print this line", │   │ coreinit/osscreen.rs     │   │ pixels in the      │
//! │ "flip the screen"  │──►│ ──────────────────────── │──►│ buffer, shown on   │
//! │                    │   │ text console screen      │   │ TV / GamePad       │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Each screen has two buffers one after the other; drawing goes to the one not shown.
//! A flip shows the buffer just drawn by copying it to the scan buffer, the way
//! `GX2CopyColorBufferToScanBuffer` does, then swaps.
//! Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_gpu::command::opcode;
use wiiu_hle_macros::hle_export;

use crate::{
    gx2::physical,
    hle::{HleContext, HleError, HleExport},
};

/// Width, height and pitch (pixels) of the TV and GamePad screens (Cemu's table).
const SCREENS: [(u32, u32, u32); 2] = [(1280, 720, 1280), (896, 480, 896)];
/// The 'More Perfect DOS VGA' glyphs Cemu uses: 14 x 25 pixels, 2 bytes a row.
const FONT: &[u8; 4700] = include_bytes!("osscreen_font.bin");
/// Characters of [`FONT`], in order.
const CHARSET: &[u8] =
    b"!\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~";
/// `GX2_SURFACE_FORMAT_UNORM_R8_G8_B8_A8` and `GX2_TILE_MODE_LINEAR_ALIGNED`.
const FORMAT_RGBA8: u32 = 0x1A;
const TILE_LINEAR_ALIGNED: u32 = 1;

/// Per screen: buffer, enabled, flips.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default)]
pub struct OsScreen {
    buffers: [u32; 2],
    enabled: [bool; 2],
    flips: [u32; 2],
}

/// Bytes of one buffer of `screen`.
const fn frame_size(screen: usize) -> u32 {
    SCREENS[screen].2 * SCREENS[screen].1 * 4
}

/// The buffer of `screen` being drawn now: the second after an odd number of flips.
fn draw_buffer(ctx: &HleContext<'_>, screen: usize) -> u32 {
    let state = &ctx.os.coreinit.osscreen;
    state.buffers[screen] + (state.flips[screen] & 1) * frame_size(screen)
}

#[hle_export(lib = "coreinit", name = "OSScreenInit")]
fn os_screen_init(_ctx: &mut HleContext<'_>) {}

/// Two buffers' worth of 32-bit pixels.
#[hle_export(lib = "coreinit", name = "OSScreenGetBufferSizeEx")]
fn os_screen_get_buffer_size_ex(_ctx: &mut HleContext<'_>, screen: u32) -> u32 {
    SCREENS.get(screen as usize).map_or(0, |&(_, height, pitch)| pitch * height * 4 * 2)
}

#[hle_export(lib = "coreinit", name = "OSScreenSetBufferEx")]
fn os_screen_set_buffer_ex(ctx: &mut HleContext<'_>, screen: u32, buffer: u32) {
    if let Some(slot) = ctx.os.coreinit.osscreen.buffers.get_mut(screen as usize) {
        *slot = buffer;
    }
}

#[hle_export(lib = "coreinit", name = "OSScreenEnableEx")]
fn os_screen_enable_ex(ctx: &mut HleContext<'_>, screen: u32, enabled: u32) {
    if let Some(slot) = ctx.os.coreinit.osscreen.enabled.get_mut(screen as usize) {
        *slot = enabled != 0;
    }
}

#[hle_export(lib = "coreinit", name = "OSScreenClearBufferEx")]
fn os_screen_clear_buffer_ex(
    ctx: &mut HleContext<'_>,
    screen: u32,
    color: u32,
) -> Result<(), HleError> {
    let screen = screen as usize;
    if screen >= SCREENS.len() || ctx.os.coreinit.osscreen.buffers[screen] == 0 {
        return Ok(());
    }
    let start = draw_buffer(ctx, screen);
    let pixels = color.to_be_bytes().repeat((frame_size(screen) / 4) as usize);
    ctx.memory.write_bytes(start, &pixels)?;
    Ok(())
}

/// Shows the buffer just drawn and draws into the other one from now on.
#[hle_export(lib = "coreinit", name = "OSScreenFlipBuffersEx")]
fn os_screen_flip_buffers_ex(ctx: &mut HleContext<'_>, screen: u32) {
    let index = screen as usize;
    if index >= SCREENS.len() {
        return;
    }
    let shown = draw_buffer(ctx, index);
    ctx.os.coreinit.osscreen.flips[index] += 1;
    let state = &ctx.os.coreinit.osscreen;
    if !state.enabled[index] || state.buffers[index] == 0 {
        return;
    }
    ctx.gpu.note_cpu_write(shown, frame_size(index));
    let (width, height, pitch) = SCREENS[index];
    let target = if index == 0 { opcode::scan_target::TV } else { opcode::scan_target::DRC };
    let body = [
        physical(shown),
        width,
        height,
        1,
        pitch,
        TILE_LINEAR_ALIGNED,
        0,
        FORMAT_RGBA8,
        0,
        0,
        target,
    ];
    ctx.os.gx2.emit(opcode::HLE_COPY_COLOR_BUFFER_TO_SCAN_BUFFER, &body);
    ctx.os.gx2.flip_requests += 1;
    ctx.os.gx2.emit(opcode::HLE_SWAP_SCAN_BUFFERS, &[]);
}

#[hle_export(lib = "coreinit", name = "OSScreenPutPixelEx")]
fn os_screen_put_pixel_ex(
    ctx: &mut HleContext<'_>,
    screen: u32,
    x: i32,
    y: i32,
    color: u32,
) -> Result<(), HleError> {
    let screen = screen as usize;
    let Some(&(width, height, pitch)) = SCREENS.get(screen) else { return Ok(()) };
    let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else { return Ok(()) };
    if x < width && y < height && ctx.os.coreinit.osscreen.buffers[screen] != 0 {
        let address = draw_buffer(ctx, screen) + (x + y * pitch) * 4;
        ctx.memory.write_u32(address, color)?;
    }
    Ok(())
}

/// Writes `text` in white at character cell (`x`, `y`): 16 pixels across, 24 down.
#[hle_export(lib = "coreinit", name = "OSScreenPutFontEx")]
fn os_screen_put_font_ex(
    ctx: &mut HleContext<'_>,
    screen: u32,
    x: i32,
    y: i32,
    text: u32,
) -> Result<(), HleError> {
    let screen = screen as usize;
    let Some(&(width, height, pitch)) = SCREENS.get(screen) else { return Ok(()) };
    if y < 0 || ctx.os.coreinit.osscreen.buffers[screen] == 0 {
        return Ok(());
    }
    let base = draw_buffer(ctx, screen);
    let text = ctx.memory.read_c_string(text, 0x1000)?;
    let (start_x, mut px, mut py) = (x * 16, x * 16, y * 24);
    for byte in text.bytes() {
        if byte == b'\n' {
            (px, py) = (start_x, py + 24);
            continue;
        }
        if let Some(index) = CHARSET.iter().position(|&c| c == byte) {
            let glyph = &FONT[index * 50..index * 50 + 50];
            for fy in 0..25 {
                for fx in 0..14 {
                    if (glyph[fx / 8 + fy * 2] >> (7 - (fx & 7))) & 1 == 0 {
                        continue;
                    }
                    // Cemu writes off-screen glyph pixels too; they are dropped here.
                    let (Ok(cx), Ok(cy)) =
                        (u32::try_from(px + fx as i32), u32::try_from(py + fy as i32))
                    else {
                        continue;
                    };
                    if cx < width && cy < height {
                        ctx.memory.write_u32(base + (cx + cy * pitch) * 4, 0xFFFF_FFFF)?;
                    }
                }
            }
        }
        px += 16;
    }
    Ok(())
}

pub const EXPORTS: &[HleExport] = &[
    OS_SCREEN_INIT,
    OS_SCREEN_GET_BUFFER_SIZE_EX,
    OS_SCREEN_SET_BUFFER_EX,
    OS_SCREEN_ENABLE_EX,
    OS_SCREEN_CLEAR_BUFFER_EX,
    OS_SCREEN_FLIP_BUFFERS_EX,
    OS_SCREEN_PUT_PIXEL_EX,
    OS_SCREEN_PUT_FONT_EX,
];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    /// Intent: OSScreen draws into the buffer not shown, flips between the two halves and
    /// draws text with Cemu's font.
    /// Pass: a clear fills the first half, a pixel lands at its pitch offset, a flip moves
    /// drawing to the second half, and '!' sets white pixels in its glyph cell.
    #[test]
    fn draws_into_the_hidden_half_and_flips() {
        let mut env = TestEnv::new();
        let size = env.call("coreinit", "OSScreenGetBufferSizeEx", &[1]);
        assert_eq!(size, 896 * 480 * 4 * 2);
        env.call("coreinit", "OSScreenSetBufferEx", &[1, SCRATCH]);
        env.call("coreinit", "OSScreenClearBufferEx", &[1, 0x1122_3344]);
        assert_eq!(env.memory.read_u32(SCRATCH + 4 * 100).unwrap(), 0x1122_3344);
        env.call("coreinit", "OSScreenPutPixelEx", &[1, 3, 2, 0xAABB_CCDD]);
        assert_eq!(env.memory.read_u32(SCRATCH + (3 + 2 * 896) * 4).unwrap(), 0xAABB_CCDD);
        env.call("coreinit", "OSScreenFlipBuffersEx", &[1]);
        env.call("coreinit", "OSScreenPutPixelEx", &[1, 0, 0, 7]);
        assert_eq!(env.memory.read_u32(SCRATCH + size / 2).unwrap(), 7);
        // '!' has its stem at columns 5..8 of row 3 of its 14 x 25 cell.
        let text = SCRATCH + size + 0x100;
        env.memory.write_c_string(text, "!").unwrap();
        env.call("coreinit", "OSScreenPutFontEx", &[1, 0, 0, text]);
        let second = SCRATCH + size / 2;
        assert_eq!(env.memory.read_u32(second + (6 + 3 * 896) * 4).unwrap(), 0xFFFF_FFFF);
    }
}
