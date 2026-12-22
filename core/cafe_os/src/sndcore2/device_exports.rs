//! Part of [`super`]: see its documentation.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ AX device setup    │   │ sndcore2/device_exports  │   │ upsampler, mixer,  │
//! │ calls              │──►│ ──────────────────────── │──►│ remix settings,    │
//! │                    │   │ output device settings   │   │ final output       │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The device-level AX calls Cemu has (`ax_ist.cpp`, `ax_aux.cpp`, `ax_mix.cpp`): settings are
//! kept and read back as Cemu does. The mixer here always mixes stereo, so the remix matrices
//! and upsample stage do not change the sound. Terms such as HLE, JIT or shader are explained
//! in `docs/guide/wiiu_term.md`.

use super::*;

/// `AX_DEV_TV` and `AX_DEV_DRC`.
const DEV_TV: u32 = 0;
const DEV_DRC: u32 = 1;
/// Channels each device takes (`AX_TV_CHANNEL_COUNT`, `AX_DRC_CHANNEL_COUNT`).
const TV_CHANNELS: u32 = 6;
const DRC_CHANNELS: u32 = 4;
/// `AX_AUX_BUS_COUNT`.
const AUX_BUSES: u32 = 3;
/// `AX_MIXER_SELECT_PPC`, Cemu's default after `AXInit`.
const MIXER_SELECT_PPC: u32 = 2;
/// Remix matrices kept at once (Cemu: 12 entries).
const REMIX_MATRICES: usize = 12;
/// Samples per channel of one 3 ms frame at 48 kHz.
const FRAME_SAMPLES: u32 = 144;
/// AX `AXSrcType`: none, linear, then the low-pass taps.
const SRC_TYPE_NONE: u32 = 0;

#[hle_export(lib = "sndcore2", name = "AXSetDeviceUpsampleStage")]
pub(super) fn ax_set_device_upsample_stage(
    ctx: &mut HleContext<'_>,
    device: u32,
    stage: u32,
) -> i32 {
    match ctx.os.ax.upsample_stage.get_mut(device as usize) {
        Some(slot) => {
            *slot = stage;
            0
        }
        None => -1,
    }
}

#[hle_export(lib = "sndcore2", name = "AXGetDeviceUpsampleStage")]
pub(super) fn ax_get_device_upsample_stage(
    ctx: &mut HleContext<'_>,
    device: u32,
    out: u32,
) -> Result<i32, HleError> {
    let Some(&stage) = ctx.os.ax.upsample_stage.get(device as usize) else { return Ok(-1) };
    ctx.memory.write_u32(out, stage)?;
    Ok(0)
}

/// Kept for the TV only, as Cemu does; the aux buses stay dry here (see
/// `AXRegisterAuxCallback`).
#[hle_export(lib = "sndcore2", name = "AXSetAuxReturnVolume")]
pub(super) fn ax_set_aux_return_volume(
    ctx: &mut HleContext<'_>,
    device: u32,
    index: u32,
    bus: u32,
    volume: u16,
) -> i32 {
    let valid = super::ax_state::valid_device(device, index);
    if valid != 0 {
        return valid;
    }
    if bus >= AUX_BUSES {
        return -5;
    }
    if device == DEV_TV {
        ctx.os.ax.aux_return_volume[bus as usize] = volume;
    }
    0
}

#[hle_export(lib = "sndcore2", name = "AXSetDefaultMixerSelect")]
pub(super) fn ax_set_default_mixer_select(ctx: &mut HleContext<'_>, select: u32) {
    ctx.os.ax.default_mixer_select = Some(select);
}

#[hle_export(lib = "sndcore2", name = "AXGetDefaultMixerSelect")]
pub(super) fn ax_get_default_mixer_select(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.ax.default_mixer_select.unwrap_or(MIXER_SELECT_PPC)
}

/// The old name of `AXRegisterFrameCallback`.
#[hle_export(lib = "sndcore2", name = "AXRegisterCallback")]
pub(super) fn ax_register_callback(ctx: &mut HleContext<'_>, function: u32) -> u32 {
    ax_register_frame_callback(ctx, function)
}

#[hle_export(lib = "sndcore2", name = "AXSetDeviceRemixMatrix")]
pub(super) fn ax_set_device_remix_matrix(
    ctx: &mut HleContext<'_>,
    device: u32,
    inputs: u32,
    outputs: u32,
    matrix: u32,
) -> i32 {
    let (max_inputs, valid_outputs) = match device {
        DEV_TV => (TV_CHANNELS, [1, 2, 6]),
        DEV_DRC => (DRC_CHANNELS, [1, 2, 4]),
        _ => return -1,
    };
    if inputs > max_inputs {
        return -7;
    }
    if !valid_outputs.contains(&outputs) {
        return -8;
    }
    let matrices = &mut ctx.os.ax.remix_matrices;
    let key = (device, inputs, outputs);
    if let Some(entry) = matrices.iter_mut().find(|(k, _)| *k == key) {
        entry.1 = matrix;
        return 0;
    }
    if matrices.iter().filter(|((d, ..), _)| *d == device).count() >= REMIX_MATRICES {
        return -9;
    }
    matrices.push((key, matrix));
    0
}

#[hle_export(lib = "sndcore2", name = "AXGetDeviceRemixMatrix")]
pub(super) fn ax_get_device_remix_matrix(
    ctx: &mut HleContext<'_>,
    device: u32,
    inputs: u32,
    outputs: u32,
    out: u32,
) -> Result<i32, HleError> {
    if device > DEV_DRC {
        return Ok(-1);
    }
    let found = ctx.os.ax.remix_matrices.iter().find(|(k, _)| *k == (device, inputs, outputs));
    let Some(&(_, matrix)) = found else { return Ok(-10) };
    ctx.memory.write_u32(out, matrix)?;
    Ok(0)
}

/// The last frame sent to `device`'s speakers, as big-endian 16-bit samples. The mixer here
/// makes stereo for both devices.
#[hle_export(lib = "sndcore2", name = "AXGetDeviceFinalOutput")]
pub(super) fn ax_get_device_final_output(
    ctx: &mut HleContext<'_>,
    device: u32,
    buffer: u32,
    size: u32,
    info: u32,
) -> Result<i32, HleError> {
    if device > DEV_DRC {
        return Ok(-1);
    }
    let count = FRAME_SAMPLES * 2;
    if size < count * 2 {
        return Ok(-11);
    }
    let output = &ctx.os.ax.output;
    let skip = output.len().saturating_sub(count as usize);
    let mut bytes = Vec::with_capacity(count as usize * 2);
    for sample in output.iter().skip(skip).copied().chain(std::iter::repeat(0)).take(count as usize)
    {
        bytes.extend_from_slice(&sample.to_be_bytes());
    }
    ctx.memory.write_bytes(buffer, &bytes)?;
    ctx.memory.write_u32(info, 2)?;
    ctx.memory.write_u32(info + 4, 1)?;
    ctx.memory.write_u32(info + 0x10, count * 2)?;
    Ok(0)
}

/// `AX_SRC_TYPE_NONE` repeats source samples; the other types interpolate (the low-pass taps
/// of Cemu's DSP model are linear here).
#[hle_export(lib = "sndcore2", name = "AXSetVoiceSrcType")]
pub(super) fn ax_set_voice_src_type(ctx: &mut HleContext<'_>, voice: u32, src_type: u32) {
    if let Some(entry) = ctx.os.ax.voices.get_mut(&voice) {
        entry.voice.interpolate = src_type != SRC_TYPE_NONE;
    }
}
