//! Boots a title without a window and reports what happened.
//!
//! ```text
//! cargo run --release -p shocora_tests --example headless -- <TITLE_DIR | FILE.rpx> [FRAMES]
//! ```
//!
//! Environment:
//! * `SHOCORA_INTERP`: use the interpreter (precise faults) instead of the JIT.
//! * `SHOCORA_DISASM="addr,count;addr,count"`: extra code listings at the end.
//! * `SHOCORA_SHOTS="dir,every"`: render on the GPU and save the TV/GamePad image
//!   every `every` flips. Files stay outside the repository unless you say otherwise.
//! * `SHOCORA_PRESS="frame,button,frames;..."`: scripted GamePad input.
//! * `SHOCORA_STICK="frame,x,y,frames;..."`: tilts the left stick (`x`, `y` in -1..1).
//! * `SHOCORA_UNPACED`: do not wait for real time between frames.
//! * `SHOCORA_PROFILE`: flips per second and where the host time goes. `SHOCORA_PROFILE=flips`
//!   leaves out the timers around every HLE call, which cost time themselves.
//! * `SHOCORA_SAMPLE="from,to,file"`: samples where core 1 spends its time from frame `from`
//!   to `to` (with `SHOCORA_JIT_MAP=file` to name guest code) and writes a report.
//!   `SHOCORA_SAMPLE_THREAD=render` samples the render thread (with `SHOCORA_RENDER_THREAD`).
//! * `SHOCORA_JIT_EXIT_STATS`: with `SHOCORA_PROFILE`, counts how often translated code leaves its region.
//! * `SHOCORA_JIT_INLINE=0`: calls of small leaf functions leave the region, as before they were translated into their callers (for comparisons).
//! * `SHOCORA_XBRZ=factor`: upscale the screens (with `SHOCORA_SHOTS`).
//! * `SHOCORA_RENDER_THREAD`: render on a thread of its own, as the GUI does.
//! * `SHOCORA_SWAP_INTERVAL=n`: vertical blanks per flip, whatever the title asks for.
//! * `SHOCORA_BACKEND=auto|vulkan|dx12|gl`: host API; `auto` chooses like the GUI (default `vulkan`).
//! * `SHOCORA_WAV=file`: saves what the TV plays. Stays outside the repository unless you say otherwise.
//!   `file.times` gets one line per frame: milliseconds since the start and the stereo frames
//!   that came in, to replay how the host's audio queue would have filled.
//! * `SHOCORA_PLAY`: plays the sound through the GUI's audio output (instead of `SHOCORA_WAV`).
//! * `SHOCORA_CAPTURE="flip,dir,min_pixels"` (with `SHOCORA_SHOTS`): one frame draw by draw, then exit.
//! * `SHOCORA_CAPTURE_PROBE="x,y;x,y"` (with `SHOCORA_CAPTURE`): logs the draws writing these pixels.
//! * `SHOCORA_CAPTURE_MIN_DRAWS=n` (with `SHOCORA_CAPTURE`): only a batch this large is captured.
//! * `SHOCORA_CAPTURE_MAX_DRAWS=n` (with `SHOCORA_CAPTURE`): nor a larger one (the 2D layer).
//! * `SHOCORA_CAPTURE_POISON="hex,hex"` (with `SHOCORA_CAPTURE`): these targets start magenta.
//! * `SHOCORA_CAPTURE_SKY="x,y"` (with `SHOCORA_CAPTURE`): captures once this TV pixel turns as
//!   bright as the sky (red above 100): for catching a glitch that comes and goes.
//!   `SHOCORA_CAPTURE_SKY_MIN=n` changes the 100 (240 waits for white);
//!   `SHOCORA_CAPTURE_SKY_EVERY=n` looks only every `n` flips.
//! * `SHOCORA_STATE_TEST="save_frame,load_frame,slot[,repeat]"`: saves a state, later goes back
//!   to it, and again every `repeat` frames.
//! * `SHOCORA_STATES_DIR=dir`: where states go instead of `states/`.
//! * `SHOCORA_TRACE_UBO="first_flip,last_flip,file"`: uniform blocks of every draw, then exit.
//!   `SHOCORA_TRACE_UBO_COUNT=n` keeps only draws of `n` indices; `SHOCORA_TRACE_UBO_AT=n` adds
//!   the four floats at vec4 `n` of each block.
//! * `SHOCORA_FRAMEGEN`: generates frames; with `SHOCORA_SHOTS`, also saves them as `Gen*`.
//! * `SHOCORA_RESET_AT=frame`: reboots the title at that frame, like the GUI's Reset.
//! * `SHOCORA_TOUCH="frame,x,y,frames"`: touches the GamePad's screen (854 x 480 pixels).
//! * `SHOCORA_MIN_SWAP_INTERVAL=n`: at least `n` vertical blanks per flip (2 caps at 30 fps).
//! * `SHOCORA_SPEED=0.5|2|3|4|8`: how fast the title runs.
//! * `SHOCORA_NORMAL_SPEED_AT=frame`: back to normal speed at that frame (after `SHOCORA_SPEED`).
//! * `SHOCORA_RES=n`: draws the title's pictures `n` times larger, up to 10240 wide.
//! * `SHOCORA_BACKGROUND_SHADERS`: compiles shaders in the background, as the GUI does.
//! * `SHOCORA_SYNC_GPU`: runs the GPU's command processor when the title flushes, instead of
//!   on a thread of its own.
//! * `SHOCORA_SINGLE_CORE`: the three cores take turns on one host thread instead of running
//!   side by side.
//! * `SHOCORA_NO_PATCHES`: leaves titles' code as it is (no busy-loop patches).
//! * `SHOCORA_NET_HOST="ip[/prefix],port[,password]"`: lets a second player join (with
//!   `SHOCORA_SHOTS`); see `netclient`.
#[path = "headless/sampler.rs"]
mod sampler;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use shocora_render::{
    LatteRenderer, RenderBackend, RenderCommand, Screen, UpscaleConfig, UpscaleMethod,
    request_device, wgpu,
};
use wiiu_emu::{Config, Emulator, GamePadState, GameSpeed, Status};

/// The host's side of a second player, for a loop that polls.
struct NetEvents {
    input: std::sync::Arc<std::sync::Mutex<Option<shocora_netplay::GuestInput>>>,
    status: std::sync::Arc<std::sync::Mutex<shocora_netplay::HostStatus>>,
    tv: shocora_render::StreamTap,
    gamepad: shocora_render::StreamTap,
}

impl shocora_netplay::HostEvents for NetEvents {
    fn input(&self, input: Option<shocora_netplay::GuestInput>) {
        *self.input.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = input;
    }

    fn streaming(&self, wanted: bool) {
        self.tv.set_enabled(wanted);
        self.gamepad.set_enabled(wanted);
    }

    fn take_frames(&self) -> Vec<shocora_netplay::Picture> {
        [
            (shocora_netplay::Display::Tv, &self.tv),
            (shocora_netplay::Display::GamePad, &self.gamepad),
        ]
        .into_iter()
        .filter_map(|(display, tap)| {
            let frame = tap.take()?;
            Some(shocora_netplay::Picture {
                display,
                width: frame.width,
                height: frame.height,
                pixels: if frame.nv12 {
                    shocora_netplay::Pixels::Nv12(frame.data)
                } else {
                    shocora_netplay::Pixels::Rgba(frame.data)
                },
            })
        })
        .collect()
    }

    fn status(&self) -> shocora_netplay::HostStatus {
        self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

/// One scripted button press.
#[derive(Debug, Clone, Copy)]
struct Press {
    frame: u64,
    button: u32,
    frames: u64,
}

fn parse_presses(text: &str) -> Vec<Press> {
    text.split(';')
        .filter_map(|item| {
            let mut parts = item.split(',');

            let frame = parts.next()?.trim().parse().ok()?;
            let button =
                u32::from_str_radix(parts.next()?.trim().trim_start_matches("0x"), 16).ok()?;
            let frames = parts.next()?.trim().parse().ok()?;

            Some(Press { frame, button, frames })
        })
        .collect()
}

fn create_renderer() -> Result<LatteRenderer, Box<dyn std::error::Error>> {
    let backends = match std::env::var("SHOCORA_BACKEND").as_deref() {
        Ok("auto") => wgpu::Backends::PRIMARY | wgpu::Backends::GL,
        Ok("dx12") => wgpu::Backends::DX12,
        Ok("gl") => wgpu::Backends::GL,
        _ => wgpu::Backends::VULKAN,
    };

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });

    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        ..Default::default()
    }))?;
    println!("adapter: {} ({:?})", adapter.get_info().name, adapter.get_info().backend);

    let (device, queue) = pollster::block_on(request_device(&adapter))?;
    let mut renderer = LatteRenderer::new(device, queue);

    renderer.use_pipeline_cache(Path::new("shader_cache"), &adapter.get_info());
    renderer.pipeline_setting().set(std::env::var_os("SHOCORA_BACKGROUND_SHADERS").is_some());
    renderer.frame_gen_setting().set(std::env::var_os("SHOCORA_FRAMEGEN").is_some());

    Ok(renderer)
}

fn save_png(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::fs::File::create(path)?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);

    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);

    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;

    Ok(())
}

/// Writes interleaved stereo samples as a 16-bit WAV file.
/// An RGBA8 texture read back on the render thread's device (screenshots in render-thread
/// mode).
fn read_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Option<Vec<u8>> {
    let row = width * 4;
    let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("headless screenshot"),
        size: u64::from(padded) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
    let data = buffer.slice(..).get_mapped_range().ok()?;
    let mut out = Vec::with_capacity((row * height) as usize);
    for line in data.chunks_exact(padded as usize) {
        out.extend_from_slice(&line[..row as usize]);
    }
    Some(out)
}

fn save_wav(path: &Path, samples: &[i16]) -> Result<(), Box<dyn std::error::Error>> {
    let data = u32::try_from(samples.len() * 2)?;
    let mut bytes = Vec::with_capacity(44 + samples.len() * 2);

    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());

    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&48_000_u32.to_le_bytes());
    bytes.extend_from_slice(&192_000_u32.to_le_bytes());
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes());

    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    bytes.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));

    std::fs::write(path, bytes)?;

    Ok(())
}

/// Runs one frame draw by draw: logs each draw and how many pixels of its first color target it
/// changed, saves the target after draws changing at least `min_pixels`, and writes the shaders.
fn capture_frame(
    renderer: &mut LatteRenderer,
    commands: &[RenderCommand],
    dir: &Path,
    min_pixels: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::{collections::HashMap, fmt::Write as _};

    std::fs::create_dir_all(dir)?;

    let mut last: HashMap<_, Vec<u8>> = HashMap::new();
    let mut dumped = std::collections::HashSet::new();
    let mut seen_textures = std::collections::HashSet::new();
    let mut log = String::new();

    let probes: Vec<(u32, u32)> = std::env::var("SHOCORA_CAPTURE_PROBE")
        .unwrap_or_default()
        .split(';')
        .filter_map(|point| {
            let (x, y) = point.split_once(',')?;
            Some((x.parse().ok()?, y.parse().ok()?))
        })
        .collect();
    let mut probed = HashMap::new();
    let mut probed_depth = HashMap::new();

    let poison: Vec<u32> = std::env::var("SHOCORA_CAPTURE_POISON")
        .unwrap_or_default()
        .split(',')
        .filter_map(|address| u32::from_str_radix(address.trim(), 16).ok())
        .collect();
    let mut poisoned = std::collections::HashSet::new();

    for (index, command) in commands.iter().enumerate() {
        // A surface as the frame's first reader sees it: once, or a capture takes gigabytes.
        if let RenderCommand::Draw(draw) = command {
            for texture in &draw.textures {
                // Full-screen passes read the finished G-buffer: mid-pass dumps would mislead.
                if !seen_textures.insert((texture.key, draw.count <= 4)) {
                    continue;
                }

                if let Some((width, height, rgba)) = renderer.read_surface(texture.key) {
                    let name = format!(
                        "tex{index:05}_{:08x}_{width}x{height}_{:?}.png",
                        texture.key.address, texture.key.format
                    );
                    save_png(&dir.join(name), width, height, &rgba)?;
                }
            }
        }
        // 16-bit single-channel arrays (height maps): every slice, once.
        if let RenderCommand::Draw(draw) = command {
            for texture in &draw.textures {
                let key = texture.key;

                if !matches!(key.format, wiiu_gpu::render::HostFormat::R16Unorm)
                    || key.layers < 2
                    || !dumped.insert(key)
                {
                    continue;
                }

                for slice in 0..key.layers {
                    if let Some((width, height, raw)) = renderer.read_surface_slice(key, slice) {
                        let rgba: Vec<u8> = raw
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .flat_map(|p| [p[1], p[1], p[0], 255])
                            .collect();

                        let name = format!("h_{:08x}_s{slice}.png", key.address);
                        save_png(&dir.join(name), width, height, &rgba)?;
                    }
                }
            }
        }

        // SHOCORA_CAPTURE_POISON="hex,hex": targets start magenta, so what the frame leaves
        // alone shows, and a draw writing the value already there counts as a change.
        if let RenderCommand::Draw(draw) = command {
            for (key, slice) in draw.color_targets.iter().flatten() {
                if poison.contains(&key.address) && poisoned.insert(*key) {
                    renderer.execute(&[RenderCommand::Clear {
                        color: Some((*key, *slice, [1.0, 0.0, 1.0, 1.0])),
                        depth: None,
                    }]);
                }
            }
        }

        // What a target holds before the frame's first draw to it.
        if let RenderCommand::Draw(draw) = command {
            if let Some((key, _)) = draw.color_targets.iter().flatten().next() {
                if !last.contains_key(key) {
                    if let Some((_, _, rgba)) = renderer.read_surface(*key) {
                        last.insert(*key, rgba);
                    }
                }
            }
        }

        renderer.execute(std::slice::from_ref(command));
        let RenderCommand::Draw(draw) = command else {
            if !matches!(command, RenderCommand::ArenaWrite { .. } | RenderCommand::Upload(_)) {
                writeln!(log, "{index}: {command:?}")?;
            }
            continue;
        };

        for module in [&draw.vertex, &draw.pixel] {
            std::fs::write(dir.join(format!("shader_{}.wgsl", module.id)), &module.wgsl)?;
        }

        // SHOCORA_CAPTURE_PROBE="x,y;x,y": which draws write these pixels of any target.
        for &(x, y) in &probes {
            for (key, _) in draw.color_targets.iter().flatten() {
                let Some((width, _, rgba)) = renderer.read_surface(*key) else { continue };
                let at = (y * width + x) as usize * 4;
                let Some(pixel) = rgba.get(at..at + 4) else { continue };
                let pixel: [u8; 4] = pixel.try_into()?;

                if probed.insert((x, y, key.address), pixel) != Some(pixel) {
                    writeln!(log, "probe {index} ({x},{y}) {:x}: {pixel:?}", key.address)?;
                    // Float targets: the values the clamped picture hides.
                    if key.format == wiiu_gpu::render::HostFormat::Rg11b10Float
                        && let Some((width, _, raw)) = renderer.read_surface_bytes(*key)
                        && let Some(bytes) = raw.get(((y * width + x) * 4) as usize..)
                        && let Some(word) = bytes.first_chunk::<4>()
                    {
                        let word = u32::from_le_bytes(*word);
                        let small = |bits: u32, mantissa: u32| {
                            let exponent = bits >> mantissa;
                            let fraction =
                                (bits & ((1 << mantissa) - 1)) as f32 / (1 << mantissa) as f32;
                            if exponent == 0 {
                                fraction * 2_f32.powi(-14)
                            } else {
                                (1.0 + fraction) * 2_f32.powi(exponent as i32 - 15)
                            }
                        };
                        let rgb = [
                            small(word & 0x7FF, 6),
                            small((word >> 11) & 0x7FF, 6),
                            small(word >> 22, 5),
                        ];
                        writeln!(log, "probe {index} ({x},{y}) {:x} float: {rgb:?}", key.address)?;
                    }
                }
            }
        }

        // The depth at the probed pixels, where the host keeps it as 32-bit floats.
        if let Some((key, _)) = draw.depth_target {
            for &(x, y) in &probes {
                let Some((width, _, depth)) = renderer.read_depth(key) else { break };
                let Some(&value) = depth.get((y * width + x) as usize) else { continue };
                if probed_depth.insert((x, y), value.to_bits()) != Some(value.to_bits()) {
                    writeln!(log, "depth {index} ({x},{y}) {:x}: {value}", key.address)?;
                }
            }
        }

        let target = draw.color_targets.iter().flatten().next().map(|(key, _)| *key);
        let mut changed = None;

        if let Some((key, (width, height, rgba))) =
            target.and_then(|key| renderer.read_surface(key).map(|image| (key, image)))
        {
            let before = last.get(&key);
            let count = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(pixel, value)| {
                    before.is_none_or(|b| b[pixel * 4..pixel * 4 + 4] != **value)
                })
                .count() as u32;

            changed = Some(count);
            if count >= min_pixels {
                let name = format!("d{index:05}_{:08x}.png", key.address);
                save_png(&dir.join(name), width, height, &rgba)?;
            }
            last.insert(key, rgba);
        }

        writeln!(
            log,
            "{index}: draw vs{} ps{} n{} i{} {:?} changed {changed:?} target {target:?} all {:x?} depth {:?} \
             masks {:?} blend {:?} test {} write {} cmp {} cull {}/{} cw {} vp {:?} sc {:?} stencil {} {:?} ref {} rm {:x} wm {:x}\n  tex {:?}",
            draw.vertex.id,
            draw.pixel.id,
            draw.count,
            draw.instances,
            draw.state.topology,
            draw.color_targets
                .iter()
                .flatten()
                .map(|(key, _)| (key.address, key.format))
                .collect::<Vec<_>>(),
            draw.depth_target,
            &draw.state.color_masks[..4],
            draw.state.blend[0],
            draw.state.depth_test,
            draw.state.depth_write,
            draw.state.depth_compare,
            draw.state.cull_front,
            draw.state.cull_back,
            draw.state.front_face_cw,
            draw.viewport,
            draw.scissor,
            draw.state.stencil_test,
            draw.state.stencil_front,
            draw.stencil_reference,
            draw.state.stencil_read_mask,
            draw.state.stencil_write_mask,
            draw.textures
                .iter()
                .map(|t| (t.binding, t.key, t.base_level, t.level_count, t.sampler))
                .collect::<Vec<_>>(),
        )?;
    }

    std::fs::write(dir.join("draws.txt"), log)?;
    renderer.submit();

    for screen in Screen::ALL {
        if let Some((width, height, rgba)) = renderer.read_screen(screen) {
            save_png(&dir.join(format!("{screen:?}.png")), width, height, &rgba)?;
        }
    }

    Ok(())
}

/// `SHOCORA_GRAPHIC_PACKS="Game/Graphics/rules.txt|Resolution=2560x1440 (2K);..."`: packs
/// to enable (paths inside `SHOCORA_GRAPHIC_PACK_DIR`), each with `category=preset` choices.
fn graphic_packs_from_env() -> wiiu_graphic_pack::PackSettings {
    let text = std::env::var("SHOCORA_GRAPHIC_PACKS").unwrap_or_default();
    text.split(';')
        .filter(|entry| !entry.trim().is_empty())
        .map(|entry| {
            let mut parts = entry.split('|');
            let key = parts.next().unwrap_or_default().trim().to_owned();
            let presets = parts
                .map(|choice| match choice.split_once('=') {
                    Some((category, name)) => (category.to_owned(), name.to_owned()),
                    None => (String::new(), choice.to_owned()),
                })
                .collect();
            (key, wiiu_graphic_pack::PackSetting { enabled: true, presets })
        })
        .collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let mut args = std::env::args_os().skip(1);
    let path = PathBuf::from(args.next().ok_or("usage: headless <TITLE_DIR | FILE.rpx> [FRAMES]")?);
    let frames: u64 = args.next().and_then(|f| f.to_str()?.parse().ok()).unwrap_or(60);

    let config = Config {
        jit: std::env::var_os("SHOCORA_INTERP").is_none(),
        paced: std::env::var_os("SHOCORA_UNPACED").is_none(),
        swap_interval: std::env::var("SHOCORA_SWAP_INTERVAL").ok().and_then(|n| n.parse().ok()),
        resolution_factor: std::env::var("SHOCORA_RES")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(1),
        min_swap_interval: std::env::var("SHOCORA_MIN_SWAP_INTERVAL")
            .ok()
            .and_then(|n| n.parse().ok()),
        profile: std::env::var("SHOCORA_PROFILE").is_ok_and(|value| value != "flips"),
        states_dir: std::env::var_os("SHOCORA_STATES_DIR")
            .map_or_else(|| PathBuf::from("states"), PathBuf::from),
        gpu_thread: std::env::var_os("SHOCORA_SYNC_GPU").is_none(),
        multi_core: std::env::var_os("SHOCORA_SINGLE_CORE").is_none(),
        graphic_pack_dir: std::env::var_os("SHOCORA_GRAPHIC_PACK_DIR")
            .map_or_else(|| PathBuf::from("graphicPacks"), PathBuf::from),
        graphic_packs: graphic_packs_from_env(),
        ..Config::default()
    };
    // `SHOCORA_UPDATE_DIRS="D:\Updates;..."`: update folders besides the default ones, as
    // the GUI's `update_dirs`.
    let mut config = config;
    if let Ok(dirs) = std::env::var("SHOCORA_UPDATE_DIRS") {
        config.update_dirs.extend(dirs.split(';').filter(|d| !d.is_empty()).map(PathBuf::from));
    }

    let mut emu = Emulator::new(config)?;
    let sample_request = sampler::Request::from_env();
    let mut sampler: Option<sampler::Sampler> = None;

    emu.set_speed(match std::env::var("SHOCORA_SPEED").as_deref() {
        Ok("0.5") => GameSpeed::Half,
        Ok("2") => GameSpeed::Double,
        Ok("3") => GameSpeed::Triple,
        Ok("4") => GameSpeed::Quadruple,
        Ok("8") => GameSpeed::Octuple,
        _ => GameSpeed::Normal,
    });

    emu.load_title(&path)?;

    if let Some(title) = emu.title() {
        println!("title: {} ({:016x?})", title.display_name(), title.meta.title_id);
        println!("rpx:   {}", title.rpx_path.display());
    }

    let shots = std::env::var("SHOCORA_SHOTS").ok();
    let (shot_dir, shot_every) = shots
        .as_deref()
        .and_then(|s| s.split_once(','))
        .map_or((None, 60), |(dir, every)| (Some(PathBuf::from(dir)), every.parse().unwrap_or(60)));

    let mut renderer = shot_dir.as_ref().map(|_| create_renderer()).transpose()?;

    if let (Some(renderer), Some(factor)) = (&renderer, std::env::var("SHOCORA_XBRZ").ok()) {
        let factor = factor.parse().unwrap_or(2);
        renderer.upscale_setting().set(UpscaleConfig { method: UpscaleMethod::Xbrz, factor });
    }

    if let Some(dir) = &shot_dir {
        std::fs::create_dir_all(dir)?;
    }

    let mut rt_device = None;
    let (render_thread, upscale) = match std::env::var_os("SHOCORA_RENDER_THREAD") {
        Some(_) => {
            let renderer = create_renderer()?;
            rt_device = Some(renderer.device_queue());
            let upscale = renderer.upscale_setting();
            if let Some(factor) = std::env::var("SHOCORA_XBRZ").ok().and_then(|f| f.parse().ok()) {
                upscale.set(UpscaleConfig { method: UpscaleMethod::Xbrz, factor });
            }
            (Some(shocora_render::RenderThread::spawn(renderer)?), Some(upscale))
        }
        None => (None, None),
    };

    let render_sender = render_thread.as_ref().and_then(|thread| thread.sender());
    // As the GUI: `GX2DrawDone` hands commands to the render thread from the GPU thread.
    emu.set_render_sink(render_sender.clone());
    let mut gpu_flips = emu.stats().gpu.flips;
    let presses = parse_presses(&std::env::var("SHOCORA_PRESS").unwrap_or_default());
    let sticks: Vec<(u64, f32, f32, u64)> = std::env::var("SHOCORA_STICK")
        .unwrap_or_default()
        .split(';')
        .filter_map(|item| {
            let parts: Vec<&str> = item.split(',').map(str::trim).collect();
            let [at, x, y, length] = parts[..] else { return None };
            Some((at.parse().ok()?, x.parse().ok()?, y.parse().ok()?, length.parse().ok()?))
        })
        .collect();

    // SHOCORA_CAPTURE="flip,dir,min_pixels": see `capture_frame`.
    let capture = std::env::var("SHOCORA_CAPTURE").ok().and_then(|text| {
        let mut parts = text.split(',');
        let flip = parts.next()?.parse::<u64>().ok()?;
        let dir = PathBuf::from(parts.next()?);
        Some((flip, dir, parts.next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(64)))
    });

    let capture_sky = std::env::var("SHOCORA_CAPTURE_SKY").ok().and_then(|text| {
        let (x, y) = text.split_once(',')?;
        Some((x.parse::<u32>().ok()?, y.parse::<u32>().ok()?))
    });
    let mut sky_seen = false;
    // SHOCORA_CAPTURE_SKY_MIN: how bright the red channel must be (default 100).
    let sky_min: u8 =
        std::env::var("SHOCORA_CAPTURE_SKY_MIN").ok().and_then(|v| v.parse().ok()).unwrap_or(100);
    // SHOCORA_CAPTURE_SKY_EVERY: looks at the pixel every this many flips (default 1).
    let sky_every: u64 = std::env::var("SHOCORA_CAPTURE_SKY_EVERY")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or(1);

    let ubo_trace = std::env::var("SHOCORA_TRACE_UBO").ok().and_then(|text| {
        let mut parts = text.split(',');
        Some((
            parts.next()?.parse::<u64>().ok()?,
            parts.next()?.parse::<u64>().ok()?,
            PathBuf::from(parts.next()?),
        ))
    });

    let mut ubo_arena = std::collections::HashMap::new();
    let mut ubo_log = String::new();
    let memory_watch = renderer.as_ref().map(LatteRenderer::memory_watch);

    let mut resolution_factor = emu.config.resolution_factor;
    let second_player = std::sync::Arc::new(std::sync::Mutex::new(None));
    let net_status = std::sync::Arc::new(std::sync::Mutex::new(shocora_netplay::HostStatus {
        state: shocora_netplay::HostState::Running,
        speed: "1x".to_owned(),
        title: emu.title().map(wiiu_emu::TitleInfo::display_name).unwrap_or_default(),
        ..shocora_netplay::HostStatus::default()
    }));

    let net_host = match (std::env::var("SHOCORA_NET_HOST").ok(), &renderer) {
        (Some(text), Some(renderer)) => {
            let mut parts = text.splitn(3, ',');
            let address = parts.next().unwrap_or_default();
            let port = parts.next().ok_or("SHOCORA_NET_HOST: expected ip,port")?.parse()?;
            let config =
                shocora_netplay::HostConfig::new(address, port, parts.next().unwrap_or_default())?;
            let events = NetEvents {
                input: std::sync::Arc::clone(&second_player),
                status: std::sync::Arc::clone(&net_status),
                tv: renderer.stream_tap(Screen::Tv),
                gamepad: renderer.stream_tap(Screen::Drc),
            };
            let host = shocora_netplay::Host::start(config, events)?;
            println!("netplay: listening on port {}", host.port());

            Some(host)
        }
        _ => None,
    };

    let state_test = std::env::var("SHOCORA_STATE_TEST").ok().and_then(|text| {
        let parts: Vec<u64> = text.split(',').filter_map(|n| n.parse().ok()).collect();
        let [save_at, load_at, slot, ..] = parts[..] else { return None };
        Some((save_at, load_at, slot as u8))
    });

    let state_repeat = std::env::var("SHOCORA_STATE_TEST")
        .ok()
        .and_then(|text| text.split(',').nth(3)?.parse().ok())
        .unwrap_or(u64::MAX);

    let start = Instant::now();
    let mut flips = 0_u64;
    let mut last_report = Instant::now();
    let mut last_stats = emu.stats();
    let mut last_exits = [0_u64; 4];
    let mut arena = std::collections::HashMap::new();
    let profile = std::env::var_os("SHOCORA_PROFILE").is_some();
    let (mut run_time, mut render_time) = (Duration::ZERO, Duration::ZERO);
    let (mut second_start, mut second_flips) = (Instant::now(), 0_u64);
    let mut flip_rates = Vec::new();
    // Host time between flips, with what the frame before each one was doing.
    let mut flip_gaps: Vec<(Duration, u64, Duration, Duration)> = Vec::new();
    let mut last_flip = Instant::now();
    let mut upscaled_rates = Vec::new();
    let mut upscaled_before = 0;
    let wav = std::env::var_os("SHOCORA_WAV").map(PathBuf::from);
    let mut sound = Vec::new();
    let mut sound_times = String::new();
    // SHOCORA_PLAY: plays the sound through the GUI's audio output.
    let player = std::env::var_os("SHOCORA_PLAY").map(|_| {
        shocora_gui_common::audio::AudioOutput::open(
            wiiu_cafe_os::sndcore2::OUTPUT_RATE,
            shocora_gui_common::audio::Volume::new(1.0),
        )
    });
    let started = Instant::now();

    for frame in 0..frames {
        let held = presses
            .iter()
            .filter(|p| frame >= p.frame && frame < p.frame + p.frames)
            .fold(0, |bits, p| bits | p.button);
        let guest = *second_player.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut pad = GamePadState::from_button_bits(held);
        if let Some(&(_, x, y, _)) =
            sticks.iter().find(|&&(at, _, _, length)| frame >= at && frame < at + length)
        {
            pad.left_stick = wiiu_emu::Stick { x, y };
        }

        // SHOCORA_TOUCH="frame,x,y,frames": a finger on the GamePad's screen.
        pad.touch = std::env::var("SHOCORA_TOUCH").ok().and_then(|text| {
            let parts: Vec<u64> = text.split(',').filter_map(|n| n.parse().ok()).collect();
            let [at, x, y, length] = parts[..] else { return None };
            (frame >= at && frame < at + length).then_some((x as u16, y as u16))
        });

        // The guest's touches reach the GamePad, its buttons the Pro Controller.
        let guest_touch = guest.and_then(|guest: shocora_netplay::GuestInput| guest.pad.touch);
        pad.touch = pad.touch.or(guest_touch);
        emu.set_gamepad(pad);

        // Like the GUI: what does not fit into video memory gets smaller.
        if let Some(factor) = memory_watch.as_ref().and_then(shocora_render::MemoryWatch::take) {
            let lower = shocora_render::ResolutionScale::lower_factor(factor);
            if lower < resolution_factor {
                println!("video memory ran out at {factor}x: going on at {lower}x");
                resolution_factor = lower;
                emu.set_resolution_factor(lower);
            }
        }

        if net_host.is_some() {
            emu.set_pro_controller(0, guest.map(|guest| guest.pad));
            let mut status = net_status.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            status.instructions = emu.stats().instructions;
            status.fps = flip_rates.last().map_or(0.0, |rate| *rate as f32);
        }

        // SHOCORA_NORMAL_SPEED_AT=frame: back to normal speed, after a quick start.
        if std::env::var("SHOCORA_NORMAL_SPEED_AT").ok().and_then(|at| at.parse().ok())
            == Some(frame)
        {
            emu.set_speed(GameSpeed::Normal);
            println!("normal speed at frame {frame}");
        }

        // SHOCORA_RESET_AT=frame: the reset the GUI offers.
        if std::env::var("SHOCORA_RESET_AT").ok().and_then(|at| at.parse().ok()) == Some(frame) {
            emu.reset()?;
            println!("reset at frame {frame}");
        }

        if let Some((save_at, load_at, slot)) = state_test {
            let timer = Instant::now();
            if frame == save_at {
                let answer = emu.request_surfaces();
                if let Some(renderer) = &mut renderer {
                    renderer.execute(&emu.take_render_commands());
                } else if let Some(sender) = &render_sender {
                    emu.with_render_commands(|commands| sender.send(commands))?;
                }

                let path = emu.save_state(slot, answer.recv().unwrap_or_default())?;
                let size = std::fs::metadata(&path)?.len() / 1_000_000;
                println!("state saved at frame {frame}: {size} MB in {:.2?}", timer.elapsed());
            } else if frame >= load_at && (frame - load_at).is_multiple_of(state_repeat) {
                emu.load_state(slot)?;
                println!("state loaded at frame {frame} in {:.2?}", timer.elapsed());
            }
        }

        if let Some(request) = &sample_request {
            if frame == request.from {
                let render = std::env::var("SHOCORA_SAMPLE_THREAD").is_ok_and(|t| t == "render");
                let thread = render_thread.as_ref().filter(|_| render).and_then(|t| t.thread());
                sampler = sampler::Sampler::start(thread);
            } else if frame == request.to
                && let Some(running) = sampler.take()
            {
                running.finish(&request.report)?;
                println!("samples written to {}", request.report.display());
            }
        }

        let frame_start = Instant::now();
        emu.run_frame();
        run_time += frame_start.elapsed();

        let run_elapsed = frame_start.elapsed();

        if let Some(player) = &player {
            player.push(&emu.take_audio());
        } else if wav.is_some() {
            let samples = emu.take_audio();
            if !samples.is_empty() {
                use std::fmt::Write as _;
                let _ = writeln!(
                    sound_times,
                    "{} {}",
                    started.elapsed().as_millis(),
                    samples.len() / 2
                );
            }
            sound.extend(samples);
        } else if let Some(host) = &net_host {
            let _ = host.audio_sink().try_send(emu.take_audio());
        }

        let mut send_elapsed = Duration::ZERO;
        let (commands, new_flips) = match &render_sender {
            Some(sender) => {
                let wait = Instant::now();
                emu.with_render_commands(|commands| sender.send(commands))?;
                send_elapsed = wait.elapsed();
                render_time += send_elapsed;
                // Some batches go to the render thread from the GPU thread: count its flips.
                let now = emu.stats().gpu.flips;
                let new_flips = now.saturating_sub(gpu_flips);
                gpu_flips = now;
                (Vec::new(), new_flips)
            }
            None => {
                let commands = emu.take_render_commands();
                let new_flips =
                    commands.iter().filter(|c| matches!(c, RenderCommand::Flip)).count() as u64;
                (commands, new_flips)
            }
        };

        if std::env::var_os("SHOCORA_TRACE_DRAWS").is_some() {
            for command in &commands {
                if let RenderCommand::ArenaWrite { offset, bytes } = command {
                    arena.insert(*offset, std::sync::Arc::clone(bytes));
                }
            }
        }

        // SHOCORA_TRACE_DRAWS="first_frame,count": prints draws and their shaders.
        if let Some((first, count)) = std::env::var("SHOCORA_TRACE_DRAWS").ok().and_then(|s| {
            let (a, b) = s.split_once(',')?;
            Some((a.parse::<u64>().ok()?, b.parse::<usize>().ok()?))
        }) {
            if frame >= first {
                let interesting: Vec<_> = commands
                    .iter()
                    .filter(|c| {
                        matches!(
                            c,
                            RenderCommand::Draw(_)
                                | RenderCommand::Clear { .. }
                                | RenderCommand::CopyToScanBuffer { .. }
                                | RenderCommand::CopySurface { .. }
                        )
                    })
                    .collect();

                for command in interesting.iter().skip(interesting.len().saturating_sub(count)) {
                    match command {
                        RenderCommand::Draw(draw) => {
                            if let Some(params) = arena.get(&draw.params_offset) {
                                let word = |i: usize| {
                                    u32::from_le_bytes([
                                        params[i * 4],
                                        params[i * 4 + 1],
                                        params[i * 4 + 2],
                                        params[i * 4 + 3],
                                    ])
                                };

                                println!(
                                    "  params {:08x?} attr {:08x?} stride {:?}",
                                    (0..8).map(word).collect::<Vec<_>>(),
                                    (40..44).map(word).collect::<Vec<_>>(),
                                    (56..60).map(word).collect::<Vec<_>>()
                                );

                                for (name, base) in [("vs", 8), ("ps", 24)] {
                                    for block in 0..16 {
                                        let offset = word(base + block);
                                        if offset != 0 {
                                            if let Some(data) = arena.get(&offset) {
                                                let floats: Vec<f32> = data
                                                    .as_chunks::<4>()
                                                    .0
                                                    .iter()
                                                    .take(16)
                                                    .map(|b| {
                                                        f32::from_le_bytes([b[0], b[1], b[2], b[3]])
                                                    })
                                                    .collect();

                                                println!(
                                                    "  {name} ubo{block} ({} bytes): {floats:?}",
                                                    data.len()
                                                );
                                            }
                                        }
                                    }
                                }

                                for (name, offset) in [("vs", word(0)), ("ps", word(1))] {
                                    if let Some(data) = arena.get(&offset) {
                                        let floats: Vec<f32> = data
                                            .as_chunks::<4>()
                                            .0
                                            .iter()
                                            .take(32)
                                            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                                            .collect();
                                        println!("  {name} alu: {floats:?}");
                                    }
                                }

                                let attribute = word(40);
                                if let Some(data) = arena.get(&attribute) {
                                    println!(
                                        "  vertex bytes: {:02x?}",
                                        &data[..data.len().min(48)]
                                    );
                                }
                            }

                            println!(
                                "draw vs{} ps{} count {} inst {} idx {:?} base {} topo {:?} blend {:?}\n  targets {:?}\n  depth {:?}\n  masks {:?} formats {:?}\n  vp {:?} sc {:?} depth_test {} write {} cmp {} cull {}/{} cw {}\n  textures {:?}",
                                draw.vertex.id,
                                draw.pixel.id,
                                draw.count,
                                draw.instances,
                                draw.index_offset,
                                draw.base_vertex,
                                draw.state.topology,
                                draw.state.blend[0],
                                draw.color_targets.iter().flatten().collect::<Vec<_>>(),
                                draw.depth_target,
                                draw.state.color_masks,
                                draw.state.color_formats,
                                draw.viewport,
                                draw.scissor,
                                draw.state.depth_test,
                                draw.state.depth_write,
                                draw.state.depth_compare,
                                draw.state.cull_front,
                                draw.state.cull_back,
                                draw.state.front_face_cw,
                                draw.textures
                                    .iter()
                                    .map(|t| (
                                        t.binding,
                                        t.key.address,
                                        t.key.format,
                                        t.key.width,
                                        t.key.height
                                    ))
                                    .collect::<Vec<_>>(),
                            );
                            if std::env::var_os("SHOCORA_TRACE_WGSL").is_some() {
                                println!("{}\n{}", draw.vertex.wgsl, draw.pixel.wgsl);
                            }
                        }
                        other => println!("{other:?}"),
                    }
                }

                // SHOCORA_TRACE_SPAN: frames to keep tracing after the first one.
                let span = std::env::var("SHOCORA_TRACE_SPAN")
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);

                if !commands.is_empty() && frame >= first + span {
                    let Some(renderer) = &mut renderer else { return Ok(()) };
                    renderer.execute(&commands);
                    // SHOCORA_TRACE_TEX=dir saves the 8-bit textures the traced draws read.
                    if let Some(dir) = std::env::var_os("SHOCORA_TRACE_TEX") {
                        let keys: std::collections::HashSet<_> = commands
                            .iter()
                            .filter_map(|c| {
                                if let RenderCommand::Draw(draw) = c {
                                    Some(draw.textures.iter().map(|t| t.key))
                                } else {
                                    None
                                }
                            })
                            .flatten()
                            .collect();

                        for key in keys {
                            if let Some((width, height, rgba)) = renderer.read_surface(key) {
                                let mean = |channel: usize| {
                                    rgba.iter()
                                        .skip(channel)
                                        .step_by(4)
                                        .map(|v| u64::from(*v))
                                        .sum::<u64>()
                                        / u64::from(width * height).max(1)
                                };

                                println!(
                                    "  texture {:#010x} {width}x{height}: mean rgba {} {} {} {}",
                                    key.address,
                                    mean(0),
                                    mean(1),
                                    mean(2),
                                    mean(3)
                                );

                                save_png(
                                    &std::path::Path::new(&dir)
                                        .join(format!("tex_{:08x}.png", key.address)),
                                    width,
                                    height,
                                    &rgba,
                                )?;
                            }
                        }
                    }
                    return Ok(());
                }
            }
        }

        // SHOCORA_TRACE_UBO="first_flip,last_flip,file": uniform blocks of every draw, per flip.
        if let Some((first, last, file)) = &ubo_trace {
            use std::fmt::Write as _;

            for command in &commands {
                match command {
                    RenderCommand::ArenaWrite { offset, bytes } => {
                        ubo_arena.insert(*offset, std::sync::Arc::clone(bytes));
                    }
                    // SHOCORA_TRACE_UBO_COUNT=n: only draws of n indices.
                    RenderCommand::Draw(draw)
                        if flips >= *first
                            && flips <= *last
                            && std::env::var("SHOCORA_TRACE_UBO_COUNT")
                                .ok()
                                .and_then(|n| n.parse::<u32>().ok())
                                .is_none_or(|n| n == draw.count) =>
                    {
                        let Some(params) = ubo_arena.get(&draw.params_offset) else { continue };
                        let word = |i: usize| {
                            u32::from_le_bytes([
                                params[i * 4],
                                params[i * 4 + 1],
                                params[i * 4 + 2],
                                params[i * 4 + 3],
                            ])
                        };
                        let _ = write!(
                            ubo_log,
                            "{flips} vs{} ps{} n{}",
                            draw.vertex.id, draw.pixel.id, draw.count
                        );

                        for block in 0..16 {
                            let Some(data) = ubo_arena.get(&word(8 + block)) else { continue };
                            let floats: Vec<String> = data
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .take(16)
                                .map(|b| {
                                    format!("{:.3}", f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                                })
                                .collect();
                            let _ =
                                write!(ubo_log, " | b{block}:{} {}", data.len(), floats.join(","));
                            // SHOCORA_TRACE_UBO_AT=n: also the four floats at vec4 index n.
                            if let Some(at) = std::env::var("SHOCORA_TRACE_UBO_AT")
                                .ok()
                                .and_then(|n| n.parse::<usize>().ok())
                                .filter(|at| data.len() >= (at + 1) * 16)
                            {
                                let floats: Vec<String> = data[at * 16..at * 16 + 16]
                                    .as_chunks::<4>()
                                    .0
                                    .iter()
                                    .map(|b| format!("{:.4}", f32::from_le_bytes(*b)))
                                    .collect();
                                let _ = write!(ubo_log, " @{at}:{}", floats.join(","));
                            }
                        }
                        ubo_log.push('\n');
                    }
                    _ => {}
                }
            }
            if flips > *last {
                std::fs::write(file, &ubo_log)?;
                return Ok(());
            }
        }

        if let (Some(renderer), Some((flip, dir, min_pixels))) = (&mut renderer, &capture) {
            // The frame's draws may come a vertical blank before its flip: the first batch
            // with many draws is the one worth looking at.
            let draws = commands.iter().filter(|c| matches!(c, RenderCommand::Draw(_))).count();
            let min_draws = std::env::var("SHOCORA_CAPTURE_MIN_DRAWS")
                .ok()
                .and_then(|n| n.parse().ok())
                .unwrap_or(100);
            let max_draws = std::env::var("SHOCORA_CAPTURE_MAX_DRAWS")
                .ok()
                .and_then(|n| n.parse().ok())
                .unwrap_or(usize::MAX);

            // SHOCORA_CAPTURE_SKY="x,y": wait until this TV pixel shows sky, not what covers it.
            let armed = capture_sky.is_none() || sky_seen;
            if flips >= *flip && (min_draws..=max_draws).contains(&draws) && armed {
                capture_frame(renderer, &commands, dir, *min_pixels)?;
                return Ok(());
            }
        }

        // Screenshots in render-thread mode (SHOCORA_SHOTS with SHOCORA_RENDER_THREAD).
        let shots_from = std::env::var("SHOCORA_SHOTS_FROM")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        if let (Some(dir), Some(thread), Some((device, queue))) =
            (&shot_dir, &render_thread, &rt_device)
            && new_flips > 0
            && flips >= shots_from
            && flips / shot_every != (flips + new_flips) / shot_every
        {
            for screen in Screen::ALL {
                let Some(image) = thread.screens().get(screen) else { continue };
                let (width, height) = (image.width, image.height);
                if let Some(rgba) = read_rgba(device, queue, &image.texture, width, height) {
                    let name = format!("{:?}_{:06}.png", screen, flips + new_flips);
                    save_png(&dir.join(name), width, height, &rgba)?;
                }
            }
        }

        if let Some(renderer) = &mut renderer {
            let render_start = Instant::now();
            renderer.execute(&commands);
            renderer.submit();
            render_time += render_start.elapsed();

            if let (Some((x, y)), Some((flip, ..)), true) = (capture_sky, &capture, new_flips > 0)
                && flips >= *flip
                && flips / sky_every != (flips + new_flips) / sky_every
                && let Some((width, _, rgba)) = renderer.read_screen(Screen::Tv)
                && let Some(pixel) = rgba.get((y * width + x) as usize * 4..)
                && pixel.len() >= 3
                && pixel[0] > sky_min
            {
                println!("sky at ({x},{y}) after flip {flips}: {:?}", &pixel[..3]);
                sky_seen = true;
            }

            // SHOCORA_SHOTS_FROM: first flip worth a screenshot.
            let shots_from = std::env::var("SHOCORA_SHOTS_FROM")
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            if new_flips > 0
                && flips >= shots_from
                && flips / shot_every != (flips + new_flips) / shot_every
            {
                if let Some(dir) = &shot_dir {
                    for screen in Screen::ALL {
                        if let Some((width, height, rgba)) = renderer.read_screen(screen) {
                            let name = format!("{:?}_{:06}.png", screen, flips + new_flips);
                            save_png(&dir.join(name), width, height, &rgba)?;
                        }
                        if let Some((width, height, rgba)) = renderer.read_generated(screen) {
                            let name = format!("Gen{:?}_{:06}.png", screen, flips + new_flips);
                            save_png(&dir.join(name), width, height, &rgba)?;
                        }
                    }

                    if std::env::var_os("SHOCORA_DUMP_TARGETS").is_some() {
                        for (key, draws) in renderer.take_target_log() {
                            println!(
                                "  target {:#010x} {}x{} {:?}: {draws} draws",
                                key.address, key.width, key.height, key.format
                            );
                            if let Some((width, height, rgba)) = renderer.read_surface(key) {
                                let name = format!(
                                    "rt{:06}_{:08x}_{}x{}.png",
                                    flips + new_flips,
                                    key.address,
                                    width,
                                    height
                                );
                                save_png(&dir.join(name), width, height, &rgba)?;
                            }
                        }
                    }
                }
            }
        }

        flips += new_flips;
        second_flips += new_flips;

        if new_flips > 0 {
            flip_gaps.push((last_flip.elapsed(), frame, run_elapsed, send_elapsed));
            last_flip = Instant::now();
        }

        if profile && second_start.elapsed() >= Duration::from_secs(1) {
            flip_rates.push(second_flips);
            if let Some(upscale) = &upscale {
                upscaled_rates.push(upscale.images_shown() - upscaled_before);
                upscaled_before = upscale.images_shown();
            }
            (second_start, second_flips) = (Instant::now(), 0);
        }

        for line in emu.take_console() {
            println!("[guest] {}", line.trim_end());
        }

        if *emu.status() != Status::Running {
            break;
        }

        if last_report.elapsed() > Duration::from_secs(10) {
            last_report = Instant::now();
            let stats = emu.stats();

            println!(
                "... frame {frame} · {:.0} MIPS · {} flips · {} draws ({} skipped)",
                stats.instructions as f64 / 1e6 / start.elapsed().as_secs_f64(),
                stats.gpu.flips,
                stats.gpu.draws,
                stats.gpu.skipped_draws
            );

            if profile {
                let ms = |now: u64, before: u64| now.saturating_sub(before) / 1_000_000;
                let (first, optimize) = emu.jit_queue_lengths();
                let (quick_mb, optimized_mb) = {
                    let (quick, optimized) = emu.jit_code_bytes();
                    (quick >> 20, optimized >> 20)
                };

                println!(
                    "    last 10 s: {} M instructions, guest {} ms, HLE {} ms, idle {} ms, lock {} ms, fast {} ms, other {} ms, GPU thread {} ms, per core {:?} ms, translating {} ms, {} blocks; queued {first} new, {optimize} to optimize; code {quick_mb} MB quick, {optimized_mb} MB optimized",
                    (stats.instructions - last_stats.instructions) / 1_000_000,
                    ms(stats.guest_nanos, last_stats.guest_nanos),
                    ms(stats.hle_nanos, last_stats.hle_nanos),
                    ms(stats.idle_nanos, last_stats.idle_nanos),
                    ms(stats.lock_nanos, last_stats.lock_nanos),
                    ms(stats.fast_nanos, last_stats.fast_nanos),
                    ms(stats.core_nanos, last_stats.core_nanos).saturating_sub(
                        ms(stats.guest_nanos, last_stats.guest_nanos)
                            + ms(stats.hle_nanos, last_stats.hle_nanos)
                            + ms(stats.idle_nanos, last_stats.idle_nanos)
                            + ms(stats.fast_nanos, last_stats.fast_nanos)
                    ),
                    ms(stats.gpu.busy_nanos, last_stats.gpu.busy_nanos),
                    std::array::from_fn::<u64, 3, _>(|core| ms(
                        stats.core_guest_nanos[core],
                        last_stats.core_guest_nanos[core]
                    )),
                    ms(stats.compile_nanos, last_stats.compile_nanos),
                    stats.compiled_blocks - last_stats.compiled_blocks,
                );
            }
            if profile {
                let (jit, last_jit) = (stats.jit, last_stats.jit);
                println!(
                    "    JIT: {} optimized ({} ms), {} invalidations, {} dropped",
                    jit.optimized - last_jit.optimized,
                    (jit.optimize_nanos - last_jit.optimize_nanos) / 1_000_000,
                    jit.invalidations - last_jit.invalidations,
                    jit.dropped - last_jit.dropped,
                );
                if wiiu_cpu::jit::exit_stats::enabled() {
                    let now = wiiu_cpu::jit::exit_stats::read();
                    let delta: Vec<u64> = now.iter().zip(last_exits).map(|(n, l)| n - l).collect();
                    last_exits = now;
                    let mut by_opcode = wiiu_cpu::jit::exit_stats::BY_OPCODE
                        .lock()
                        .map(|c| c.clone())
                        .unwrap_or_default();
                    by_opcode.sort_by_key(|entry| std::cmp::Reverse(entry.1));
                    by_opcode.truncate(12);
                    println!("    interpreted (whole run): {by_opcode:?}");
                    println!(
                        "    region exits [known, computed, interpreted, leaf calls]: {delta:?}, {} instructions",
                        stats.instructions - last_stats.instructions
                    );
                }
            }
            if profile {
                let waits: [[u64; 5]; 3] = std::array::from_fn(|core| {
                    std::array::from_fn(|i| {
                        let delta = stats.core_waits[core][i]
                            .saturating_sub(last_stats.core_waits[core][i]);
                        if i == 2 || i == 3 { delta / 1_000_000 } else { delta }
                    })
                });
                println!(
                    "    waits per core [waits, timed out then found work, idle ms, lock ms, locked calls]: {waits:?}, outside frames {} ms, core start late {} ms, join late {} ms",
                    stats.outside_nanos.saturating_sub(last_stats.outside_nanos) / 1_000_000,
                    stats.start_late_nanos.saturating_sub(last_stats.start_late_nanos) / 1_000_000,
                    stats.join_late_nanos.saturating_sub(last_stats.join_late_nanos) / 1_000_000
                );
                println!("    past the deadline [step, frames, ms]: {:?}", emu.take_straddles(6));
                let overshoots: [[[u64; 8]; 2]; 3] = std::array::from_fn(|core| {
                    std::array::from_fn(|path| {
                        std::array::from_fn(|bucket| {
                            stats.wait_overshoots[core][path][bucket]
                                - last_stats.wait_overshoots[core][path][bucket]
                        })
                    })
                });
                println!(
                    "    timed-out waits per core [sleep, spin] by overshoot (<.25 <.5 <1 <2 <4 <8 <16 >=16 ms): {overshoots:?}"
                );
            }
            last_stats = stats;
        }
    }

    if profile {
        println!("flips per second: {flip_rates:?}");
        if upscale.is_some() {
            println!("upscaled images per second: {upscaled_rates:?}");
        }

        // The first flips come while everything is loaded for the first time.
        let settled = flip_gaps.len() / 4;
        let mut gaps: Vec<_> = flip_gaps[settled..].to_vec();
        gaps.sort_by_key(|gap| gap.0);

        if let (Some(median), Some(p99), Some(worst)) =
            (gaps.get(gaps.len() / 2), gaps.get(gaps.len() * 99 / 100), gaps.last())
        {
            println!(
                "time between flips (last 3/4 of the run): median {:.2?}, 99% {:.2?}, worst {:.2?}",
                median.0, p99.0, worst.0
            );
        }

        for (gap, frame, run, send) in gaps.iter().rev().take(6) {
            println!(
                "  {gap:>10.2?} before frame {frame}: run_frame {run:.2?}, waiting for the renderer {send:.2?}"
            );
        }

        let stats = emu.stats();
        println!(
            "run_frame {run_time:.2?} (guest code {:.2?}, of it translating {} blocks {:.2?}, {:.1}% of instructions interpreted; HLE {:.2?}) · render {render_time:.2?}",
            Duration::from_nanos(stats.guest_nanos),
            stats.compiled_blocks,
            Duration::from_nanos(stats.compile_nanos),
            100.0 * stats.interpreted as f64 / stats.instructions.max(1) as f64,
            Duration::from_nanos(stats.hle_nanos),
        );

        for (name, calls, nanos) in emu.hle_slowest(16) {
            println!("  {:>10.2?} {calls:>10}  {name}", Duration::from_nanos(nanos));
        }
        println!("time slices ran out at:");

        for (address, slices) in emu.slice_end_profile(8) {
            println!("  {slices:>8}  {}", emu.disassemble_around(address, 0, 1).join(""));
        }
    }

    // SHOCORA_HLE_TOP=n: how many of the most called system functions to list.
    let top = std::env::var("SHOCORA_HLE_TOP").ok().and_then(|n| n.parse().ok()).unwrap_or(8);
    for (name, calls) in emu.hle_profile(top) {
        println!("  {calls:>12}  {name}");
    }

    if !matches!(emu.status(), Status::Exited(_)) {
        if let Some(cpu) = emu.core(1) {
            println!(
                "pc {:#010x} lr {:#010x} ctr {:#010x} cr {:08x}",
                cpu.pc, cpu.lr, cpu.ctr, cpu.cr
            );
            for row in 0..8 {
                let regs: Vec<String> = (0..4)
                    .map(|c| format!("r{:<2}={:08x}", row * 4 + c, cpu.gpr[row * 4 + c]))
                    .collect();
                println!("  {}", regs.join(" "));
            }
            for line in emu.disassemble_around(cpu.pc, 12, 16) {
                println!("  {line}");
            }
        }
        println!("recent HLE calls:");
        for line in emu.hle_trace() {
            println!("  {line}");
        }
    }

    for spec in
        std::env::var("SHOCORA_DISASM").unwrap_or_default().split(';').filter(|s| !s.is_empty())
    {
        let (at, count) = spec.split_once(',').ok_or("SHOCORA_DISASM: expected addr,count")?;
        let (at, count) = (u32::from_str_radix(at.trim_start_matches("0x"), 16)?, count.parse()?);
        println!("listing {at:#010x}:");
        for line in emu.disassemble_around(at, 0, count) {
            println!("  {line}");
        }
    }

    if let Some(path) = &wav {
        save_wav(path, &sound)?;
        std::fs::write(path.with_extension("times"), &sound_times)?;
        println!("sound: {}", emu.sound_summary());
    }

    for core in 0..3 {
        let top = emu.core_hle_top(core, 12);
        if !top.is_empty() {
            println!("core {core} HLE calls: {top:?}");
        }
    }
    let stats = emu.stats();
    println!("threads:");
    for line in emu.thread_report() {
        println!("  {line}");
    }

    if let Some(renderer) = &renderer {
        println!("generated frames: {}", renderer.frame_gen_setting().images_generated());
    }
    println!("status: {:?}", emu.status());
    println!(
        "frames {} · {:.1} M instructions · {} HLE calls ({} inline) · {} PM4 packets · {} draws ({} skipped) · {} flips · {:.2?}",
        stats.frames,
        stats.instructions as f64 / 1e6,
        stats.hle_calls,
        stats.inline_calls,
        stats.gpu.packets,
        stats.gpu.draws,
        stats.gpu.skipped_draws,
        stats.gpu.flips,
        start.elapsed()
    );
    Ok(())
}
