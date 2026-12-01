//! Part of [`super`]: see its documentation.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!                                   ▲▲▲▲▲  here
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "this voice at     │   │ sndcore2/mix.rs          │   │ voice volume and   │
//! │ -6 dB, panned      │──►│ ──────────────────────── │──►│ left/right gains   │
//! │ left"              │   │ snduser2 mixer (MIX)     │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! `snduser2`'s mixer, as Cemu's `snd_user.cpp`: a title gives each voice an input level, a
//! fader, a pan and aux sends in decibel tenths, and `MIXUpdateSettings` turns them into the
//! voice's volume and its TV mix. The GamePad and remote controls are kept but, as in Cemu,
//! not turned into mixes. Terms such as HLE, JIT or shader are explained in
//! `docs/guide/wiiu_term.md`.
//!
//! Two slips in Cemu's surround paths are not copied: its Dolby Pro Logic II path zeroes the
//! front left target right after computing it, and its 6-channel path writes every aux bus's
//! LFE into the main bus.

use super::*;

/// `MixSoundMode`.
const MODE_MONO: u32 = 0;
const MODE_STEREO: u32 = 1;
const MODE_SURROUND: u32 = 2;
const MODE_DPL2: u32 = 3;
const MODE_6CH: u32 = 4;
/// `AX_DEV_*`.
const DEVICE_DRC: u32 = 1;
const DEVICE_RMT: u32 = 2;
/// `AX_UPDATE_MODE_*` bits of a channel.
mod update {
    /// Input muted: the voice volume target is 0.
    pub const MUTE: u32 = 0x8;
    /// Aux buses 0..2 take the signal before the fader.
    pub const PRE_FADER: u32 = 0x7;
    pub const INPUT_LEVEL: u32 = 0x1000_0000;
    /// The voice volume ramps to its target this frame; the next update lands on it.
    pub const VE_RAMP: u32 = 0x2000_0000;
    pub const VOLUME: u32 = 0x4000_0000;
    /// The device volumes ramp to their targets this frame.
    pub const MIX_RAMP: u32 = 0x8000_0000;
}
/// `MixControl` as a title passes it to `MIXInitDeviceControl`.
mod control {
    pub const AUX: u32 = 0x0;
    pub const PAN: u32 = 0x6;
    pub const SPAN: u32 = 0x8;
    pub const FADER: u32 = 0xA;
}
/// Decibel tenths at and below which a level is silent.
const SILENT: i32 = -904;
/// Aux sends and LFE start here: off.
const AUX_OFF: i16 = -960;
const TV_CHANNELS: usize = 6;
const BUSES: usize = 4;

/// The mixer: sound mode per device and one channel per voice that was given one.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default)]
pub struct MixState {
    initialized: bool,
    /// TV, GamePad, remote.
    modes: [u32; 3],
    channels: HashMap<u32, MixChannel>,
}

/// `MixControl`: levels in decibel tenths, pans from 0 (left / front) to 127.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
struct Control {
    aux: [i16; 3],
    pan: i16,
    span: i16,
    fader: i16,
    lfe: i16,
}

impl Control {
    const RESET: Self = Self { aux: [AUX_OFF; 3], pan: 64, span: 127, fader: 0, lfe: AUX_OFF };
}

/// `MixChannel`: one voice's controls and the volumes made from them.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
struct MixChannel {
    /// `channel.voice` is set: `MIXUpdateSettings` looks after it.
    assigned: bool,
    update_mode: u32,
    input_level: i16,
    /// Voice volume: current, target.
    volume: (u16, u16),
    tv: Control,
    tv_channels: [i16; TV_CHANNELS],
    /// Per bus and channel: current, target.
    tv_volume: [[(u16, u16); TV_CHANNELS]; BUSES],
    tv_mode: u32,
    drc: [Control; 2],
    drc_mode: [u32; 2],
    rmt: [Control; 4],
    rmt_mode: [u32; 4],
}

impl MixChannel {
    /// `MIXResetChannelData`. Cemu's TV reset leaves the LFE alone, so a new channel has 0.
    fn new() -> Self {
        Self {
            assigned: false,
            update_mode: update::INPUT_LEVEL | update::VOLUME,
            input_level: 0,
            volume: (0, 0),
            tv: Control { lfe: 0, ..Control::RESET },
            tv_channels: [0; TV_CHANNELS],
            tv_volume: [[(0, 0); TV_CHANNELS]; BUSES],
            tv_mode: 0,
            drc: [Control::RESET; 2],
            drc_mode: [0; 2],
            rmt: [Control::RESET; 4],
            rmt_mode: [0; 4],
        }
    }

    /// Keeps the voice assignment and, as Cemu, the TV's LFE.
    fn reset(&mut self) {
        let (assigned, lfe) = (self.assigned, self.tv.lfe);
        *self = Self::new();
        self.assigned = assigned;
        self.tv.lfe = lfe;
    }

    /// The control and update mode of `device`'s `index`th output, if there is one.
    fn device(&mut self, device: u32, index: u32) -> Option<(&mut Control, &mut u32)> {
        let index = index as usize;
        match device {
            DEVICE_TV if index == 0 => Some((&mut self.tv, &mut self.tv_mode)),
            DEVICE_DRC => Some((self.drc.get_mut(index)?, self.drc_mode.get_mut(index)?)),
            DEVICE_RMT => Some((self.rmt.get_mut(index)?, self.rmt_mode.get_mut(index)?)),
            _ => None,
        }
    }
}

/// `__MIXTranslateVolume`: decibel tenths to a 1.15 volume (0 dB is 0x7FFF, +6 dB the most).
fn translate_volume(input: i32) -> u16 {
    match input {
        ..=SILENT => 0,
        0x3C.. => 0xFF64,
        0 => 0x7FFF,
        _ => (32768.0 * 10_f64.powf(f64::from(input) / 200.0)) as u16,
    }
}

/// Cemu's `pan_values`: the level of a side `index` steps away from it, in decibel tenths.
fn pan_value(index: i32) -> i32 {
    let index = index.clamp(0, 127);
    if index == 127 {
        return SILENT;
    }
    (100.0 * (f64::from(127 - index) / 127.0).log10()).round() as i32
}

/// Cemu's `pan_values_low` (Dolby Pro Logic II front and surround levels).
fn pan_value_low(index: i32) -> i32 {
    let index = index.clamp(0, 127);
    if index == 127 {
        return i32::from(AUX_OFF);
    }
    (200.0 * (f64::from(index) * std::f64::consts::PI / 254.0).cos().log10()) as i32
}

/// Cemu's `pan_values_high` (Dolby Pro Logic II cross levels).
fn pan_value_high(index: i32) -> i32 {
    let index = f64::from(index.clamp(0, 127));
    let angle = std::f64::consts::FRAC_PI_4 + (index - 63.5) * std::f64::consts::PI / 730.0;
    (200.0 * angle.sin().log10()) as i32
}

/// `_MIXControl_SetDevicePan` for the TV: per channel offset from the pan and surround pan.
fn tv_channels(control: &Control, mode: u32) -> [i16; TV_CHANNELS] {
    let (pan, span) = (i32::from(control.pan), i32::from(control.span));
    let (pan_diff, span_diff) = (127 - pan, 127 - span);
    let channels = match mode {
        MODE_DPL2 => [
            pan_value_low(pan),
            pan_value_low(pan_diff),
            pan_value_high(pan_diff),
            pan_value_high(pan),
            pan_value_low(span_diff),
            pan_value_low(span),
        ],
        MODE_6CH => {
            let left = (pan * 2).min(127);
            let right = if pan_diff * 2 >= 0x7E { 127 } else { pan_diff * 2 };
            let surround = ((pan - 64).abs() * 2).min(127);
            [
                pan_value(left) + pan_value(span_diff),
                pan_value(right) + pan_value(span_diff),
                pan_value(span) + pan_value(pan),
                pan_value(span) + pan_value(pan_diff),
                pan_value(surround) + pan_value(span_diff),
                0,
            ]
        }
        _ => [pan_value(pan), pan_value(pan_diff), 0, 0, pan_value(span_diff), pan_value(span)],
    };
    channels.map(|level| level as i16)
}

/// `_MIXUpdateTV`: lands ramps that finished and turns changed controls into new targets.
/// Whether the voice's TV mix changed.
fn update_tv(channel: &mut MixChannel, mode: u32) -> bool {
    let changed = channel.tv_mode & update::MIX_RAMP != 0;
    if changed {
        for volume in channel.tv_volume.iter_mut().flatten() {
            volume.0 = volume.1;
        }
        channel.tv_mode &= !update::MIX_RAMP;
    }
    if channel.tv_mode & update::VOLUME == 0 {
        return changed;
    }
    let c = channel.tv_channels.map(i32::from);
    let control = channel.tv;
    let fader = i32::from(control.fader);
    // Per bus: the level before the per-channel offsets (main bus, then aux 0..2).
    let tv_mode = channel.tv_mode;
    let bus_base = |bus: usize| -> i32 {
        if bus == 0 {
            return fader;
        }
        let aux = i32::from(control.aux[bus - 1]);
        if tv_mode & (1 << (bus - 1)) != 0 { aux } else { fader + aux }
    };
    let mut targets = [[None::<i32>; TV_CHANNELS]; BUSES];
    match mode {
        MODE_MONO | MODE_STEREO | MODE_SURROUND => {
            let center = c[4].max(-0x78);
            let (left, right) = if mode == MODE_MONO { (0, 0) } else { (c[0], c[1]) };
            for (bus, row) in targets.iter_mut().enumerate() {
                let base = bus_base(bus);
                row[0] = Some(base + center + left);
                row[1] = Some(base + center + right);
            }
        }
        MODE_DPL2 => {
            for (bus, row) in targets.iter_mut().enumerate().take(3) {
                let base = bus_base(bus);
                row[0] = Some(base + c[4] + c[0]);
                row[1] = Some(base + c[4] + c[1]);
                row[2] = Some(base + c[5] + if bus == 0 { 0 } else { c[2] });
                row[3] = Some(base + c[5] + c[3]);
            }
        }
        MODE_6CH => {
            let lfe = i32::from(control.lfe);
            for (bus, row) in targets.iter_mut().enumerate() {
                let base = bus_base(bus);
                for (i, slot) in row.iter_mut().enumerate().take(5) {
                    *slot = Some(base + c[i]);
                }
                row[5] = Some(base + lfe);
            }
        }
        _ => {}
    }
    if matches!(mode, MODE_MONO | MODE_STEREO | MODE_SURROUND | MODE_DPL2 | MODE_6CH) {
        for (row, volumes) in targets.iter().zip(&mut channel.tv_volume) {
            for (target, volume) in row.iter().zip(volumes) {
                volume.1 = target.map_or(0, translate_volume);
            }
        }
    }
    channel.tv_mode &= !update::VOLUME;
    channel.tv_mode |= update::MIX_RAMP;
    true
}

/// Hands the channel's current main-bus front volumes to the voice, as `AXSetVoiceDeviceMix`
/// does (only these are mixed here).
fn apply_tv(ax: &mut AxState, voice: u32) {
    let Some(channel) = ax.mix.channels.get(&voice) else { return };
    let [left, right, ..] = channel.tv_volume[0];
    if let Some(entry) = ax.voices.get_mut(&voice) {
        entry.tv_left = f32::from(left.0) / 32768.0;
        entry.tv_right = f32::from(right.0) / 32768.0;
    }
}

/// `AXSetVoiceVe` with the channel's volume ramp over a 96-sample frame.
fn apply_ve(ax: &mut AxState, voice: u32) {
    let Some(channel) = ax.mix.channels.get(&voice) else { return };
    let (current, target) = channel.volume;
    let delta = ((i32::from(target) - i32::from(current)) / 96) as i16;
    if let Some(entry) = ax.voices.get_mut(&voice) {
        entry.volume = f32::from(current) / 32768.0;
        entry.volume_delta = f32::from(delta) / 32768.0;
    }
}

/// Runs `_MIXUpdateTV` for `voice` and hands a changed mix to it.
fn refresh_tv(ax: &mut AxState, voice: u32) {
    let mode = ax.mix.modes[0];
    let Some(channel) = ax.mix.channels.get_mut(&voice) else { return };
    if update_tv(channel, mode) {
        apply_tv(ax, voice);
    }
}

fn channel(ax: &mut AxState, voice: u32) -> &mut MixChannel {
    ax.mix.channels.entry(voice).or_insert_with(MixChannel::new)
}

#[hle_export(lib = "snduser2", name = "MIXInit")]
pub(super) fn mix_init(ctx: &mut HleContext<'_>) {
    let mix = &mut ctx.os.ax.mix;
    if mix.initialized {
        return;
    }
    mix.channels.values_mut().for_each(MixChannel::reset);
    mix.initialized = true;
    mix.modes = [MODE_STEREO, MODE_STEREO, MODE_MONO];
}

/// Surround is mixed as stereo; anything unknown too.
#[hle_export(lib = "snduser2", name = "MIXSetSoundMode")]
pub(super) fn mix_set_sound_mode(ctx: &mut HleContext<'_>, mode: u32) {
    ctx.os.ax.mix.modes[0] = if mode == MODE_MONO { MODE_MONO } else { MODE_STEREO };
}

#[hle_export(lib = "snduser2", name = "MIXGetSoundMode")]
pub(super) fn mix_get_sound_mode(ctx: &mut HleContext<'_>) -> u32 {
    ctx.os.ax.mix.modes[0]
}

#[hle_export(lib = "snduser2", name = "MIXSetDeviceSoundMode")]
pub(super) fn mix_set_device_sound_mode(ctx: &mut HleContext<'_>, device: u32, mode: u32) {
    let allowed = match device {
        DEVICE_TV => mode <= MODE_6CH,
        DEVICE_DRC => mode <= MODE_SURROUND,
        DEVICE_RMT => mode == MODE_MONO,
        _ => return,
    };
    let fallback = if device == DEVICE_RMT { MODE_MONO } else { MODE_STEREO };
    let mode = if allowed { mode } else { fallback };
    let ax = &mut ctx.os.ax;
    ax.mix.modes[device as usize] = mode;
    for channel in ax.mix.channels.values_mut().filter(|channel| channel.assigned) {
        match device {
            DEVICE_TV => {
                channel.tv_mode |= update::VOLUME;
                channel.tv_channels = tv_channels(&channel.tv, mode);
            }
            DEVICE_DRC => channel.drc_mode.iter_mut().for_each(|m| *m |= update::VOLUME),
            _ => {}
        }
    }
}

#[hle_export(lib = "snduser2", name = "MIXAssignChannel")]
pub(super) fn mix_assign_channel(ctx: &mut HleContext<'_>, voice: u32) {
    let channel = channel(&mut ctx.os.ax, voice);
    channel.reset();
    channel.assigned = true;
}

#[hle_export(lib = "snduser2", name = "MIXReleaseChannel")]
pub(super) fn mix_release_channel(ctx: &mut HleContext<'_>, voice: u32) {
    channel(&mut ctx.os.ax, voice).assigned = false;
}

#[hle_export(lib = "snduser2", name = "MIXInitInputControl")]
pub(super) fn mix_init_input_control(ctx: &mut HleContext<'_>, voice: u32, input: i16, mode: u32) {
    let channel = channel(&mut ctx.os.ax, voice);
    channel.update_mode = (mode & update::MUTE) | update::INPUT_LEVEL;
    channel.input_level = input;
}

#[hle_export(lib = "snduser2", name = "MIXInitChannel")]
#[allow(clippy::too_many_arguments, reason = "the guest call's parameters")]
pub(super) fn mix_init_channel(
    ctx: &mut HleContext<'_>,
    voice: u32,
    flags: u32,
    input: i16,
    aux1: i16,
    aux2: i16,
    aux3: i16,
    pan: i16,
    span: i16,
    fader: i16,
) {
    mix_assign_channel(ctx, voice);
    mix_init_input_control(ctx, voice, input, flags);
    let mode = ctx.os.ax.mix.modes[0];
    let channel = channel(&mut ctx.os.ax, voice);
    channel.tv = Control { aux: [aux1, aux2, aux3], pan, span, fader, ..channel.tv };
    channel.tv_mode = (flags & (update::VOLUME | update::PRE_FADER)) | update::VOLUME;
    channel.tv_channels = tv_channels(&channel.tv, mode);
    refresh_tv(&mut ctx.os.ax, voice);
}

#[hle_export(lib = "snduser2", name = "MIXDRCInitChannel")]
pub(super) fn mix_drc_init_channel(
    ctx: &mut HleContext<'_>,
    voice: u32,
    flags: u32,
    aux: i16,
    pan: i16,
    fader: i16,
) {
    let channel = channel(&mut ctx.os.ax, voice);
    let control = Control { pan, fader, ..Control::RESET };
    channel.drc[0] = Control { aux: [aux, AUX_OFF, AUX_OFF], ..control };
    channel.drc_mode[0] = (flags & (update::VOLUME | update::PRE_FADER)) | update::VOLUME;
}

#[hle_export(lib = "snduser2", name = "MIXSetInput")]
pub(super) fn mix_set_input(ctx: &mut HleContext<'_>, voice: u32, input: i16) {
    let channel = channel(&mut ctx.os.ax, voice);
    channel.input_level = input;
    channel.update_mode |= update::INPUT_LEVEL;
}

/// Turns every assigned channel's changes into its voice's volume and TV mix.
#[hle_export(lib = "snduser2", name = "MIXUpdateSettings")]
pub(super) fn mix_update_settings(ctx: &mut HleContext<'_>) {
    let ax = &mut ctx.os.ax;
    if !ax.mix.initialized {
        return;
    }
    let voices: Vec<u32> =
        ax.mix.channels.iter().filter(|(_, c)| c.assigned).map(|(&voice, _)| voice).collect();
    for voice in voices {
        let Some(channel) = ax.mix.channels.get_mut(&voice) else { continue };
        let ramped = channel.update_mode & update::VE_RAMP != 0;
        if ramped {
            channel.volume.0 = channel.volume.1;
            channel.update_mode &= !update::VE_RAMP;
        }
        let input_changed = channel.update_mode & update::INPUT_LEVEL != 0;
        if input_changed {
            channel.volume.1 = if channel.update_mode & update::MUTE == 0 {
                translate_volume(i32::from(channel.input_level))
            } else {
                0
            };
            channel.update_mode &= !update::INPUT_LEVEL;
            channel.update_mode |= update::VE_RAMP;
        }
        if ramped || input_changed {
            apply_ve(ax, voice);
        }
        refresh_tv(ax, voice);
    }
}

/// `MIXInitDeviceControl`: one device output's controls from the title's `MixControl`.
#[hle_export(lib = "snduser2", name = "MIXInitDeviceControl")]
pub(super) fn mix_init_device_control(
    ctx: &mut HleContext<'_>,
    voice: u32,
    device: u32,
    index: u32,
    control: u32,
    mode: u32,
) -> Result<(), HleError> {
    let read = |offset: u32| -> Result<i16, HleError> {
        Ok(ctx.memory.read_u16(control + offset)?.cast_signed())
    };
    let aux = [read(control::AUX)?, read(control::AUX + 2)?, read(control::AUX + 4)?];
    let (pan, span, fader) = (read(control::PAN)?, read(control::SPAN)?, read(control::FADER)?);
    let tv_mode = ctx.os.ax.mix.modes[0];
    let channel = channel(&mut ctx.os.ax, voice);
    channel.assigned = true;
    let Some((slot, slot_mode)) = channel.device(device, index) else { return Ok(()) };
    let lfe = if device == DEVICE_TV { slot.lfe } else { AUX_OFF };
    *slot = Control { aux, pan, span, fader, lfe };
    *slot_mode = mode & 0xF;
    if device != DEVICE_RMT {
        *slot_mode |= update::VOLUME;
    }
    if device == DEVICE_TV {
        channel.tv_volume = [[(0, 0); TV_CHANNELS]; BUSES];
        channel.tv_channels = tv_channels(&channel.tv, tv_mode);
        refresh_tv(&mut ctx.os.ax, voice);
    }
    Ok(())
}

/// Changes one control of a device output and marks its volumes for the next update.
fn set_control(
    ctx: &mut HleContext<'_>,
    voice: u32,
    device: u32,
    index: u32,
    set: impl FnOnce(&mut Control),
) {
    let tv_mode = ctx.os.ax.mix.modes[0];
    let channel = channel(&mut ctx.os.ax, voice);
    let Some((control, mode)) = channel.device(device, index) else { return };
    let before = *control;
    set(control);
    if *control == before {
        return;
    }
    *mode |= update::VOLUME;
    if device == DEVICE_TV {
        channel.tv_channels = tv_channels(&channel.tv, tv_mode);
    }
}

#[hle_export(lib = "snduser2", name = "MIXSetDeviceFader")]
pub(super) fn mix_set_device_fader(
    ctx: &mut HleContext<'_>,
    voice: u32,
    device: u32,
    index: u32,
    fader: i16,
) {
    set_control(ctx, voice, device, index, |c| c.fader = fader);
}

#[hle_export(lib = "snduser2", name = "MIXSetDevicePan")]
pub(super) fn mix_set_device_pan(
    ctx: &mut HleContext<'_>,
    voice: u32,
    device: u32,
    index: u32,
    pan: i16,
) {
    set_control(ctx, voice, device, index, |c| c.pan = pan);
}

#[hle_export(lib = "snduser2", name = "MIXSetDeviceSPan")]
pub(super) fn mix_set_device_span(
    ctx: &mut HleContext<'_>,
    voice: u32,
    device: u32,
    index: u32,
    span: i16,
) {
    set_control(ctx, voice, device, index, |c| c.span = span);
}

/// Only the TV has an LFE channel.
#[hle_export(lib = "snduser2", name = "MIXSetDeviceLFE")]
pub(super) fn mix_set_device_lfe(
    ctx: &mut HleContext<'_>,
    voice: u32,
    device: u32,
    index: u32,
    lfe: i16,
) {
    if device == DEVICE_TV {
        set_control(ctx, voice, device, index, |c| c.lfe = lfe);
    }
}

#[hle_export(lib = "snduser2", name = "MIXSetDeviceAux")]
pub(super) fn mix_set_device_aux(
    ctx: &mut HleContext<'_>,
    voice: u32,
    device: u32,
    index: u32,
    aux: u32,
    level: i16,
) {
    if aux < 3 {
        set_control(ctx, voice, device, index, |c| c.aux[aux as usize] = level);
    }
}

// ---- SP sound tables ----------------------------------------------------------

/// `SPSoundEntry`: type, sample rate, loop start and end, end and current offset, ADPCM.
mod sp {
    pub const COUNT: u32 = 0x0;
    pub const ENTRIES: u32 = 0x4;
    pub const ENTRY_SIZE: u32 = 0x1C;
    pub const TYPE: u32 = 0x00;
    pub const LOOP_ADDRESS: u32 = 0x08;
    pub const LOOP_END_ADDRESS: u32 = 0x0C;
    pub const END_OFFSET: u32 = 0x10;
    pub const CURRENT_OFFSET: u32 = 0x14;
}

/// `SPInitSoundTable`: one-shot entries (even types) loop at their start, and `end_out`
/// receives the largest end in bytes (ADPCM nibbles halved, 16-bit samples doubled).
#[hle_export(lib = "snduser2", name = "SPInitSoundTable")]
pub(super) fn sp_init_sound_table(
    ctx: &mut HleContext<'_>,
    table: u32,
    samples: u32,
    end_out: u32,
) -> Result<(), HleError> {
    if table == 0 || samples == 0 {
        return Ok(());
    }
    let mut end = 0;
    for i in 0..ctx.memory.read_u32(table + sp::COUNT)? {
        let entry = table + sp::ENTRIES + i * sp::ENTRY_SIZE;
        let kind = ctx.memory.read_u32(entry + sp::TYPE)?;
        if kind > 5 {
            continue;
        }
        if kind % 2 == 0 {
            let current = ctx.memory.read_u32(entry + sp::CURRENT_OFFSET)?;
            ctx.memory.write_u32(entry + sp::LOOP_ADDRESS, current)?;
            ctx.memory.write_u32(entry + sp::LOOP_END_ADDRESS, 0)?;
        }
        let entry_end = ctx.memory.read_u32(entry + sp::END_OFFSET)?;
        end = end.max(match kind {
            0 | 1 => entry_end >> 1,
            2 | 3 => entry_end << 1,
            _ => entry_end,
        });
    }
    if end_out != 0 {
        ctx.memory.write_u32(end_out, end)?;
    }
    Ok(())
}

#[hle_export(lib = "snduser2", name = "SPGetSoundEntry")]
pub(super) fn sp_get_sound_entry(
    ctx: &mut HleContext<'_>,
    table: u32,
    index: u32,
) -> Result<u32, HleError> {
    if table == 0 || index >= ctx.memory.read_u32(table + sp::COUNT)? {
        return Ok(0);
    }
    Ok(table + sp::ENTRIES + index * sp::ENTRY_SIZE)
}

// ---- AXFX effects that leave the signal dry -------------------------------------

/// Clears the first `channels` channel buffers of an `AUXCBSAMPLEDATA`: the effect's return
/// is silent rather than a copy of what was sent (Cemu does the same).
fn silence_aux(
    ctx: &mut HleContext<'_>,
    samples: u32,
    channels: u32,
    count: u32,
) -> Result<(), HleError> {
    for channel in 0..channels.min(6) {
        let buffer = ctx.memory.read_u32(samples + channel * 4)?;
        if buffer != 0 {
            ctx.memory.fill(buffer, count * 4, 0)?;
        }
    }
    Ok(())
}

macro_rules! no_op_fx {
    ($($fn_name:ident = $name:literal ($($arg:ident),*);)*) => {$(
        #[hle_export(lib = "snduser2", name = $name)]
        pub(super) fn $fn_name(_ctx: &mut HleContext<'_>, $($arg: u32),*) {
            $(let _ = $arg;)*
        }
    )*};
}

no_op_fx! {
    axfx_reverb_hi_init = "AXFXReverbHiInit" (params);
    axfx_reverb_hi_settings = "AXFXReverbHiSettings" (params);
    axfx_reverb_hi_shutdown = "AXFXReverbHiShutdown" (params);
    axfx_multi_ch_reverb_init = "AXFXMultiChReverbInit" (params, mode, rate);
    axfx_multi_ch_reverb_settings_update = "AXFXMultiChReverbSettingsUpdate" (params);
    axfx_multi_ch_reverb_shutdown = "AXFXMultiChReverbShutdown" (params);
    axfx_reverb_std_exp_shutdown = "AXFXReverbStdExpShutdown" (params);
}

#[hle_export(lib = "snduser2", name = "AXFXReverbHiCallback")]
pub(super) fn axfx_reverb_hi_callback(
    ctx: &mut HleContext<'_>,
    samples: u32,
    _params: u32,
) -> Result<(), HleError> {
    let count = ctx.os.ax.samples_per_frame();
    silence_aux(ctx, samples, 3, count)
}

#[hle_export(lib = "snduser2", name = "AXFXReverbStdExpCallback")]
pub(super) fn axfx_reverb_std_exp_callback(
    ctx: &mut HleContext<'_>,
    samples: u32,
    _params: u32,
) -> Result<(), HleError> {
    let count = ctx.os.ax.samples_per_frame();
    silence_aux(ctx, samples, 3, count)
}

/// `AXAUXCBCHANNELINFO::numSamples` gives the length.
#[hle_export(lib = "snduser2", name = "AXFXMultiChReverbCallback")]
pub(super) fn axfx_multi_ch_reverb_callback(
    ctx: &mut HleContext<'_>,
    samples: u32,
    _params: u32,
    info: u32,
) -> Result<(), HleError> {
    let count = ctx.memory.read_u32(info + 4)?;
    silence_aux(ctx, samples, 6, count)
}

pub(super) const EXPORTS: &[HleExport] = &[
    MIX_INIT,
    MIX_SET_SOUND_MODE,
    MIX_GET_SOUND_MODE,
    MIX_SET_DEVICE_SOUND_MODE,
    MIX_ASSIGN_CHANNEL,
    MIX_RELEASE_CHANNEL,
    MIX_INIT_INPUT_CONTROL,
    MIX_INIT_CHANNEL,
    MIX_DRC_INIT_CHANNEL,
    MIX_SET_INPUT,
    MIX_UPDATE_SETTINGS,
    MIX_INIT_DEVICE_CONTROL,
    MIX_SET_DEVICE_FADER,
    MIX_SET_DEVICE_PAN,
    MIX_SET_DEVICE_SPAN,
    MIX_SET_DEVICE_LFE,
    MIX_SET_DEVICE_AUX,
    SP_INIT_SOUND_TABLE,
    SP_GET_SOUND_ENTRY,
    AXFX_REVERB_HI_INIT,
    AXFX_REVERB_HI_SETTINGS,
    AXFX_REVERB_HI_SHUTDOWN,
    AXFX_REVERB_HI_CALLBACK,
    AXFX_MULTI_CH_REVERB_INIT,
    AXFX_MULTI_CH_REVERB_SETTINGS_UPDATE,
    AXFX_MULTI_CH_REVERB_SHUTDOWN,
    AXFX_MULTI_CH_REVERB_CALLBACK,
    AXFX_REVERB_STD_EXP_SHUTDOWN,
    AXFX_REVERB_STD_EXP_CALLBACK,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hle::test_env::TestEnv;

    /// Intent: the decibel tables match the ones Cemu ships.
    /// Pass: spot values of `volume`, `pan_values`, `pan_values_low` and `pan_values_high`.
    #[test]
    fn tables_match_cemu() {
        assert_eq!(translate_volume(0), 0x7FFF);
        assert_eq!(translate_volume(-904), 0);
        assert_eq!(translate_volume(-60), 16422);
        assert_eq!(translate_volume(59), 64632);
        assert_eq!(pan_value(0), 0);
        assert_eq!(pan_value(64), -30);
        assert_eq!(pan_value(127), -904);
        assert_eq!(pan_value_low(127), -960);
        assert_eq!(pan_value_high(0), -61);
    }

    /// Intent: `MIXInitChannel` + `MIXUpdateSettings` turn decibels into the voice's volume
    /// and a centred stereo mix, ramping over one update as Cemu does.
    /// Pass: after two updates the voice volume is 0 dB and both sides are at -3 dB.
    #[test]
    fn mix_channel_sets_voice_volume_and_pan() {
        let mut env = TestEnv::new();
        env.call("snduser2", "MIXInit", &[]);
        let voice = env.call("sndcore2", "AXAcquireVoice", &[1, 0, 0]);
        assert_ne!(voice, 0);
        let off = 0xFFFF_FC40; // -960
        env.call("snduser2", "MIXInitChannel", &[voice, 0, 0, off, off, off, 64, 127, 0]);
        env.call("snduser2", "MIXUpdateSettings", &[]);
        env.call("snduser2", "MIXUpdateSettings", &[]);
        let entry = &env.os.ax.voices[&voice];
        assert!((entry.volume - 0x7FFF as f32 / 32768.0).abs() < 1e-6);
        let side = f32::from(translate_volume(pan_value(64))) / 32768.0;
        assert!((entry.tv_left - side).abs() < 1e-6 && (entry.tv_right - side).abs() < 1e-6);
        assert!(entry.tv_left > 0.6 && entry.tv_left < 0.8);
    }
}
