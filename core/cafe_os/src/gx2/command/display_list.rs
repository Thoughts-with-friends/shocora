//! Part of [`super`]: see its documentation.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲    ▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ finished command   │   │ gx2/command/display_list │   │ commands sent to   │
//! │ lists              │   │ .rs                      │   │ GPU                │
//! │                    │──►│ ──────────────────────── │──►│ frame flips        │
//! │                    │   │ command submission:      │   │                    │
//! │                    │   │ display list             │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The "display list" share of command.rs (command submission), moved here so that no file is
//! longer than 500 lines. It works exactly as if it were still written in that file. Hands the
//! commands GX2 wrote to the GPU, and handles display lists, timestamps and showing finished
//! frames. Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.

use super::*;

/// Redirects a recorded `SQ_PGM_START_*` to the shader's current program.
#[hle_export(lib = "gx2", name = "GX2PatchDisplayList")]
pub(super) fn gx2_patch_display_list(
    ctx: &mut HleContext<'_>,
    list: u32,
    kind: u32,
    offset: u32,
    object: u32,
) -> Result<(), HleError> {
    let program = match kind {
        PATCH_FETCH_SHADER => ctx.memory.read_u32(object + 0x0C)?,
        PATCH_VERTEX_SHADER => match ctx.memory.read_u32(object + 0xD4)? {
            0 => ctx.memory.read_u32(object + 0x124 + 0x0C)?,
            address => address,
        },
        PATCH_PIXEL_SHADER => match ctx.memory.read_u32(object + 0xA8)? {
            0 => ctx.memory.read_u32(object + 0xD8 + 0x0C)?,
            address => address,
        },
        other => {
            log::warn!("GX2PatchDisplayList: unsupported patch type {other}");
            return Ok(());
        }
    };
    Ok(ctx.memory.write_u32(list + (offset & !3) + 8, physical(program) >> 8)?)
}

// ---- Context states --------------------------------------------------------

#[hle_export(lib = "gx2", name = "GX2SetDefaultState")]
pub(super) fn gx2_set_default_state(ctx: &mut HleContext<'_>) {
    let sdk = ctx.os.sdk_version;
    super::super::state::set_default_state(&mut ctx.os.gx2, sdk);
}

/// `GX2ContextState::enableProfling`.
const CONTEXT_PROFILING: u32 = 0x9800;
/// `sizeof(GX2ContextState)`.
const CONTEXT_STATE_SIZE: u32 = 0xA100;
/// `CONTEXT_CONTROL` words that turn register shadowing on, and off.
const SHADOWING_ON: u32 = 0x8000_0077;
const SHADOWING_OFF: u32 = 0x8000_0000;

/// One `LOAD_*` packet of Cemu's `_GX2Context_WriteCmdRestoreState`: its opcode, the offset of
/// its shadow area in the context state, the wait-for-idle word and the (register, count) runs.
struct ShadowArea {
    opcode: u8,
    offset: u32,
    wait_for_idle: u32,
    runs: &'static [(u32, u32)],
}

/// The register runs each area shadows, as Cemu's `*_loadPktEntries`. The areas lie packed in
/// `GX2HwContextState` (config 0xB00, context 0x400, ALU 0x800, loop 0x60, resource 0xD9E and
/// sampler 0xA2 registers, each rounded up to 256 bytes).
const SHADOW_AREAS: [ShadowArea; 6] = [
    ShadowArea {
        opcode: opcode::LOAD_CONFIG_REG,
        offset: 0,
        wait_for_idle: 0x8000_0000,
        runs: &[
            (0x300, 0x6),
            (0x900, 0x48),
            (0x980, 0x48),
            (0xA00, 0x48),
            (0x310, 0xC),
            (0x542, 0x1),
            (0x235, 0x1),
            (0x232, 0x2),
            (0x23A, 0x1),
            (0x256, 0x1),
            (0x60C, 0x1),
            (0x5C5, 0x1),
            (0x2C8, 0x1),
            (0x363, 0x1),
            (0x404, 0x2),
        ],
    },
    ShadowArea {
        opcode: opcode::LOAD_CONTEXT_REG,
        offset: 0x2C00,
        wait_for_idle: 0,
        runs: &[
            (0x0, 0x2),
            (0x3, 0x3),
            (0xA, 0x4),
            (0x10, 0x38),
            (0x50, 0x34),
            (0x8E, 0x4),
            (0x94, 0x40),
            (0x100, 0x9),
            (0x10C, 0x3),
            (0x10F, 0x60),
            (0x185, 0xA),
            (0x191, 0x27),
            (0x1E0, 0x9),
            (0x200, 0x1),
            (0x202, 0x7),
            (0xE0, 0x20),
            (0x210, 0x29),
            (0x250, 0x34),
            (0x290, 0x1),
            (0x292, 0x2),
            (0x2A1, 0x1),
            (0x2A5, 0x1),
            (0x2A8, 0x2),
            (0x2AC, 0x3),
            (0x2CA, 0x1),
            (0x2CC, 0x1),
            (0x2CE, 0x1),
            (0x300, 0x9),
            (0x30C, 0x1),
            (0x312, 0x1),
            (0x316, 0x2),
            (0x343, 0x2),
            (0x349, 0x3),
            (0x34C, 0x2),
            (0x351, 0x1),
            (0x37E, 0x6),
            (0x2B4, 0x3),
            (0x2B8, 0x3),
            (0x2BC, 0x3),
            (0x2C0, 0x3),
            (0x2C8, 0x1),
            (0x29B, 0x1),
            (0x8C, 0x1),
            (0xD5, 0x1),
            (0x284, 0xC),
        ],
    },
    ShadowArea {
        opcode: opcode::LOAD_ALU_CONST,
        offset: 0x3C00,
        wait_for_idle: 0,
        runs: &[(0, 0x800)],
    },
    ShadowArea {
        opcode: opcode::LOAD_LOOP_CONST,
        offset: 0x5C00,
        wait_for_idle: 0,
        runs: &[(0, 0x60)],
    },
    ShadowArea {
        opcode: opcode::LOAD_RESOURCE,
        offset: 0x5E00,
        wait_for_idle: 0,
        runs: &[
            (0, 0x70),
            (0x380, 0x70),
            (0x460, 0x70),
            (0x7E0, 0x70),
            (0x8B9, 0x7),
            (0x8C0, 0x70),
            (0x930, 0x70),
            (0xCB0, 0x70),
            (0xD89, 0x7),
        ],
    },
    ShadowArea {
        opcode: opcode::LOAD_SAMPLER,
        offset: 0x9500,
        wait_for_idle: 0,
        runs: &[(0, 0x36), (0x36, 0x36), (0x6C, 0x36)],
    },
];

/// Cemu's `_GX2Context_WriteCmdRestoreState`: shadowing on, then every register reloaded from
/// the context's shadow areas.
fn restore_state_words(state: u32) -> Vec<u32> {
    let base = physical(state);
    let mut words = vec![type3_header(opcode::CONTEXT_CONTROL, 2), SHADOWING_ON, SHADOWING_ON];
    for area in &SHADOW_AREAS {
        words.push(type3_header(area.opcode, 2 + 2 * area.runs.len()));
        words.extend([base + area.offset, area.wait_for_idle]);
        for &run in area.runs {
            words.extend(<[u32; 2]>::from(run));
        }
    }
    words
}

/// As Cemu: the context is cleared, its shadow areas loaded (all zero) with shadowing on, the
/// default state written (and so shadowed), and the list that restores it recorded in the
/// context's own buffer.
#[hle_export(lib = "gx2", name = "GX2SetupContextStateEx")]
pub(super) fn gx2_setup_context_state_ex(
    ctx: &mut HleContext<'_>,
    state: u32,
    profiling: u32,
) -> Result<(), HleError> {
    ctx.memory.fill(state, CONTEXT_STATE_SIZE, 0)?;
    ctx.memory.write_u32(state + CONTEXT_PROFILING, profiling & 1)?;
    let mut restore = restore_state_words(state);
    for word in &restore {
        ctx.os.gx2.push_raw(*word);
    }
    ctx.os.gx2.emit(opcode::CONTEXT_CONTROL, &[SHADOWING_ON, SHADOWING_ON]);
    let sdk = ctx.os.sdk_version;
    super::super::state::set_default_state(&mut ctx.os.gx2, sdk);
    // Padded to 32 bytes, as `GX2EndDisplayList` pads.
    while !restore.len().is_multiple_of(8) {
        restore.push(super::TYPE2_FILLER);
    }
    for (i, word) in restore.iter().enumerate() {
        ctx.memory.write_u32(state + CONTEXT_LOAD_LIST + 4 * i as u32, *word)?;
    }
    ctx.memory.write_u32(state + CONTEXT_LOAD_LIST_SIZE, 4 * restore.len() as u32)?;
    Ok(())
}

/// The list titles call themselves instead of `GX2SetContextState`.
#[hle_export(lib = "gx2", name = "GX2GetContextStateDisplayList")]
pub(super) fn gx2_get_context_state_display_list(
    ctx: &mut HleContext<'_>,
    state: u32,
    list: u32,
    size: u32,
) -> Result<(), HleError> {
    ctx.memory.write_u32(list, state + CONTEXT_LOAD_LIST)?;
    let bytes = ctx.memory.read_u32(state + CONTEXT_LOAD_LIST_SIZE)?;
    Ok(ctx.memory.write_u32(size, bytes)?)
}

/// As Cemu: no context turns shadowing off; otherwise shadowing goes on and the context's
/// restore list runs.
#[hle_export(lib = "gx2", name = "GX2SetContextState")]
pub(super) fn gx2_set_context_state(ctx: &mut HleContext<'_>, state: u32) -> Result<(), HleError> {
    if state == 0 {
        ctx.os.gx2.emit(opcode::CONTEXT_CONTROL, &[SHADOWING_OFF, SHADOWING_OFF]);
        return Ok(());
    }
    ctx.os.gx2.emit(opcode::CONTEXT_CONTROL, &[SHADOWING_ON, SHADOWING_ON]);
    let size = ctx.memory.read_u32(state + CONTEXT_LOAD_LIST_SIZE)?;
    if size == 0 {
        for word in restore_state_words(state) {
            ctx.os.gx2.push_raw(word);
        }
    } else {
        ctx.os
            .gx2
            .emit(opcode::INDIRECT_BUFFER, &[physical(state + CONTEXT_LOAD_LIST), 0, size / 4]);
    }
    Ok(())
}
