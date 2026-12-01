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
//! │ "play this 6-      │   │ sndcore2/multivoice.rs   │   │ one voice per      │
//! │ channel stream"    │──►│ ──────────────────────── │──►│ channel, set up    │
//! │                    │   │ multi-channel voices     │   │ together           │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! A multi-voice is up to six voices, one per channel, that a title sets up with one call
//! each, as Cemu's `ax_multivoice.cpp`. Each setter passes the same value (or the channel's
//! own entry of an array) to every voice. Terms such as HLE, JIT or shader are explained in
//! `docs/guide/wiiu_term.md`.

use super::*;

/// `AXVPBMULTI`: in use, channel count, then the six voices.
const MULTI_SIZE: u32 = 0x20;
const MULTI_IS_USED: u32 = 0x00;
const MULTI_CHANNELS: u32 = 0x04;
const MULTI_VOICES: u32 = 0x08;
const MAX_CHANNELS: u32 = 6;
/// Channel count in the title's description of the stream.
const INFO_CHANNELS: u32 = 0x4A;
/// Sizes of the per-channel arrays the setters take.
const DSP_ADPCM_SIZE: u32 = 0x60;
/// `AXDSPADPCM::coef`: from here on the record matches `AXPBADPCM`.
const DSP_ADPCM_COEF: u32 = 0x1C;
const OFFSETS_SIZE: u32 = 0x14;
const ADPCM_LOOP_SIZE: u32 = 6;
/// `AX_FORMAT_*`.
const FORMAT_ADPCM: u32 = 0;
const FORMAT_PCM16: u32 = 0x0A;
const FORMAT_PCM8: u32 = 0x19;

/// The voices of `multi`, one per channel.
fn channel_voices(ctx: &HleContext<'_>, multi: u32) -> Result<Vec<u32>, HleError> {
    let channels = ctx.memory.read_u32(multi + MULTI_CHANNELS)?.min(MAX_CHANNELS);
    (0..channels).map(|i| Ok(ctx.memory.read_u32(multi + MULTI_VOICES + i * 4)?)).collect()
}

/// The guest array of multi-voices, made on first use.
fn multi_base(ctx: &mut HleContext<'_>) -> Result<u32, HleError> {
    if ctx.os.ax.multi_voice_base == 0 {
        let base = ctx.os.registry.allocate_data(MAX_VOICES * MULTI_SIZE, 64);
        ctx.os.registry.commit(ctx.memory)?;
        ctx.memory.fill(base, MAX_VOICES * MULTI_SIZE, 0)?;
        ctx.os.ax.multi_voice_base = base;
    }
    Ok(ctx.os.ax.multi_voice_base)
}

#[hle_export(lib = "sndcore2", name = "AXAcquireMultiVoice")]
pub(super) fn ax_acquire_multi_voice(
    ctx: &mut HleContext<'_>,
    priority: u32,
    callback: u32,
    user: u32,
    info: u32,
    out: u32,
) -> Result<i32, HleError> {
    let base = multi_base(ctx)?;
    for slot in 0..MAX_VOICES {
        let multi = base + slot * MULTI_SIZE;
        if ctx.memory.read_u32(multi + MULTI_IS_USED)? != 0 {
            continue;
        }
        let channels = ctx.memory.read_u16(info + INFO_CHANNELS)?.cast_signed();
        let Ok(channels @ 1..=6) = u32::try_from(channels) else { return Ok(-0x15) };
        ctx.memory.fill(multi + MULTI_VOICES, MAX_CHANNELS * 4, 0)?;
        ctx.memory.write_u32(multi + MULTI_IS_USED, 1)?;
        ctx.memory.write_u32(multi + MULTI_CHANNELS, channels)?;
        for channel in 0..channels {
            let voice = acquire(ctx, priority, callback, 0, user)?;
            if voice == 0 {
                ax_free_multi_voice(ctx, multi)?;
                return Ok(-0x16);
            }
            ctx.memory.write_u32(multi + MULTI_VOICES + channel * 4, voice)?;
        }
        ctx.memory.write_u32(out, multi)?;
        return Ok(0);
    }
    Ok(-0x14)
}

#[hle_export(lib = "sndcore2", name = "AXFreeMultiVoice")]
pub(super) fn ax_free_multi_voice(ctx: &mut HleContext<'_>, multi: u32) -> Result<(), HleError> {
    for voice in channel_voices(ctx, multi)? {
        if voice != 0 {
            ax_free_voice(ctx, voice);
        }
    }
    ctx.memory.fill(multi + MULTI_VOICES, MAX_CHANNELS * 4, 0)?;
    ctx.memory.write_u32(multi + MULTI_IS_USED, 0)?;
    Ok(())
}

#[hle_export(lib = "sndcore2", name = "AXGetMultiVoiceReformatBufferSize")]
pub(super) fn ax_get_multi_voice_reformat_buffer_size(
    ctx: &mut HleContext<'_>,
    format: u32,
    channels: u32,
    size: u32,
    out: u32,
) -> Result<i32, HleError> {
    let needed = match format {
        FORMAT_ADPCM => size.next_multiple_of(8).wrapping_mul(channels),
        FORMAT_PCM16 => size,
        FORMAT_PCM8 => size << 1,
        _ => return Ok(-23),
    };
    ctx.memory.write_u32(out, needed)?;
    Ok(0)
}

/// Runs `set` for every channel's voice with the channel number.
fn for_each_voice(
    ctx: &mut HleContext<'_>,
    multi: u32,
    mut set: impl FnMut(&mut HleContext<'_>, u32, u32) -> Result<(), HleError>,
) -> Result<(), HleError> {
    for (channel, voice) in (0..).zip(channel_voices(ctx, multi)?) {
        set(ctx, voice, channel)?;
    }
    Ok(())
}

#[hle_export(lib = "sndcore2", name = "AXSetMultiVoiceType")]
pub(super) fn ax_set_multi_voice_type(
    ctx: &mut HleContext<'_>,
    multi: u32,
    kind: u32,
) -> Result<(), HleError> {
    for_each_voice(ctx, multi, |ctx, voice, _| {
        ax_set_voice_type(ctx, voice, kind);
        Ok(())
    })
}

/// One `AXDSPADPCM` record per channel.
#[hle_export(lib = "sndcore2", name = "AXSetMultiVoiceAdpcm")]
pub(super) fn ax_set_multi_voice_adpcm(
    ctx: &mut HleContext<'_>,
    multi: u32,
    adpcm: u32,
) -> Result<(), HleError> {
    for_each_voice(ctx, multi, |ctx, voice, channel| {
        ax_set_voice_adpcm(ctx, voice, adpcm + channel * DSP_ADPCM_SIZE + DSP_ADPCM_COEF)
    })
}

#[hle_export(lib = "sndcore2", name = "AXSetMultiVoiceSrcType")]
pub(super) fn ax_set_multi_voice_src_type(
    ctx: &mut HleContext<'_>,
    multi: u32,
    src_type: u32,
) -> Result<(), HleError> {
    for_each_voice(ctx, multi, |ctx, voice, _| {
        ax_set_voice_src_type(ctx, voice, src_type);
        Ok(())
    })
}

/// One `AXPBOFFSET` per channel.
#[hle_export(lib = "sndcore2", name = "AXSetMultiVoiceOffsets")]
pub(super) fn ax_set_multi_voice_offsets(
    ctx: &mut HleContext<'_>,
    multi: u32,
    offsets: u32,
) -> Result<(), HleError> {
    for_each_voice(ctx, multi, |ctx, voice, channel| {
        ax_set_voice_offsets(ctx, voice, offsets + channel * OFFSETS_SIZE)
    })
}

#[hle_export(lib = "sndcore2", name = "AXSetMultiVoiceVe")]
pub(super) fn ax_set_multi_voice_ve(
    ctx: &mut HleContext<'_>,
    multi: u32,
    ve: u32,
) -> Result<(), HleError> {
    for_each_voice(ctx, multi, |ctx, voice, _| ax_set_voice_ve(ctx, voice, ve))
}

#[hle_export(lib = "sndcore2", name = "AXSetMultiVoiceSrcRatio")]
pub(super) fn ax_set_multi_voice_src_ratio(
    ctx: &mut HleContext<'_>,
    multi: u32,
    ratio: f32,
) -> Result<(), HleError> {
    for_each_voice(ctx, multi, |ctx, voice, _| {
        ax_set_voice_src_ratio(ctx, voice, ratio);
        Ok(())
    })
}

#[hle_export(lib = "sndcore2", name = "AXSetMultiVoiceSrc")]
pub(super) fn ax_set_multi_voice_src(
    ctx: &mut HleContext<'_>,
    multi: u32,
    src: u32,
) -> Result<(), HleError> {
    for_each_voice(ctx, multi, |ctx, voice, _| ax_set_voice_src(ctx, voice, src))
}

#[hle_export(lib = "sndcore2", name = "AXSetMultiVoiceLoop")]
pub(super) fn ax_set_multi_voice_loop(
    ctx: &mut HleContext<'_>,
    multi: u32,
    looping: u32,
) -> Result<(), HleError> {
    for_each_voice(ctx, multi, |ctx, voice, _| {
        ax_set_voice_loop(ctx, voice, looping);
        Ok(())
    })
}

#[hle_export(lib = "sndcore2", name = "AXSetMultiVoiceState")]
pub(super) fn ax_set_multi_voice_state(
    ctx: &mut HleContext<'_>,
    multi: u32,
    state: u32,
) -> Result<(), HleError> {
    for_each_voice(ctx, multi, |ctx, voice, _| ax_set_voice_state(ctx, voice, state))
}

/// One `AXPBADPCMLOOP` per channel.
#[hle_export(lib = "sndcore2", name = "AXSetMultiVoiceAdpcmLoop")]
pub(super) fn ax_set_multi_voice_adpcm_loop(
    ctx: &mut HleContext<'_>,
    multi: u32,
    loops: u32,
) -> Result<(), HleError> {
    for_each_voice(ctx, multi, |ctx, voice, channel| {
        ax_set_voice_adpcm_loop(ctx, voice, loops + channel * ADPCM_LOOP_SIZE)
    })
}

/// Whether the first channel plays (Cemu asks only that one).
#[hle_export(lib = "sndcore2", name = "AXIsMultiVoiceRunning")]
pub(super) fn ax_is_multi_voice_running(
    ctx: &mut HleContext<'_>,
    multi: u32,
) -> Result<bool, HleError> {
    let voice = ctx.memory.read_u32(multi + MULTI_VOICES)?;
    Ok(ax_is_voice_running(ctx, voice))
}
