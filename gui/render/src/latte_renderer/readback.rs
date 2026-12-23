//! Reading surfaces back to the CPU: render targets in linear memory for the guest, and
//! screenshots and debugging.
use wiiu_gpu::render::MipData;

use super::*;

/// A render target copied to a buffer for the guest, until the GPU has done it.
pub(super) struct PendingReadback {
    buffer: wgpu::Buffer,
    /// Bytes of a row in `buffer`, padded for the copy.
    padded_row: u32,
    /// Bytes of a row of texels.
    row_bytes: u32,
    target: ReadbackTarget,
    reply: ReadbackReply,
    mapped: Arc<AtomicBool>,
    /// The part its copy was submitted with.
    part: u64,
}

impl LatteRenderer {
    /// Copies a render target in linear memory for the guest. Targets drawn larger than the
    /// guest's size, or in a format whose texels differ from the guest's, are left out.
    pub(super) fn readback(&mut self, target: ReadbackTarget, reply: &ReadbackReply) {
        let key = target.surface;
        let texture = self.surfaces.get(&key).map(|s| s.texture.clone()).filter(|texture| {
            !texture.format().is_depth_stencil_format()
                && texture.format().block_copy_size(None).is_some()
                && texture.width() == key.width
                && texture.height() == key.height
        });
        let Some(texture) = texture else {
            // The GPU counts its readbacks in flight: nothing to read is an answer too.
            let _ = reply.0.send(ReadbackData { target, rows: Vec::new() });
            return;
        };
        let bytes = texture.format().block_copy_size(None).unwrap_or(4);
        self.end_pass();
        let row_bytes = key.width * bytes;
        let padded_row = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shocora guest readback"),
            size: u64::from(padded_row) * u64::from(key.height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        self.encoder().copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d { width: key.width, height: key.height, depth_or_array_layers: 1 },
        );
        self.readbacks_recorded.push(PendingReadback {
            buffer,
            padded_row,
            row_bytes,
            target,
            reply: reply.clone(),
            mapped: Arc::default(),
            part: 0,
        });
    }

    /// Hands recorded readbacks over to be submitted: they are mapped once they are. Neither
    /// the finishing threads nor the GPU are waited for. Cemu submits its command buffer as
    /// soon as a readback starts, too.
    pub(super) fn start_readbacks(&mut self) {
        if !self.readbacks_recorded.is_empty() {
            self.cut();
        }
    }

    /// `GX2DrawDone`, which the GPU thread waits for: every readback is submitted and read
    /// now, as Cemu's `LatteTextureReadback_UpdateFinishedTransfers(true)` waits for them.
    /// Like Cemu's `WaitCommandBufferFinished`, only the parts up to the last copy are waited
    /// for: what was drawn after it goes on to the GPU meanwhile.
    pub(super) fn sync_readbacks(&mut self) {
        self.cut();
        if let Some(part) = self.readbacks_submitting.iter().map(|(part, _)| *part).max() {
            self.finisher.submit_through(&self.queue, part);
            self.after_submits();
        }
        let Some(part) = self.readbacks_in_flight.iter().map(|pending| pending.part).max() else {
            return;
        };
        let poll = match self.finisher.index_of(part) {
            Some(index) => wgpu::PollType::Wait { submission_index: Some(index), timeout: None },
            None => wgpu::PollType::wait_indefinitely(),
        };
        let _ = self.device.poll(poll);
        self.finish_readbacks();
    }

    /// Starts mapping readbacks whose copies were submitted.
    pub(super) fn map_readbacks(
        &mut self,
        submitted: impl Iterator<Item = (u64, PendingReadback)>,
    ) {
        for (part, mut pending) in submitted {
            pending.part = part;
            let mapped = Arc::clone(&pending.mapped);
            pending.buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
                if result.is_ok() {
                    mapped.store(true, Ordering::Release);
                }
            });
            self.readbacks_in_flight.push(pending);
        }
    }

    /// Hands the readbacks the GPU has finished to the guest.
    pub(super) fn finish_readbacks(&mut self) {
        if self.readbacks_in_flight.is_empty() {
            return;
        }
        let _ = self.device.poll(wgpu::PollType::Poll);
        self.readbacks_in_flight.retain(|pending| {
            if !pending.mapped.load(Ordering::Acquire) {
                return true;
            }
            let height = pending.target.surface.height as usize;
            let mut rows = Vec::with_capacity(pending.row_bytes as usize * height);
            if let Ok(data) = pending.buffer.slice(..).get_mapped_range() {
                for line in data.chunks_exact(pending.padded_row as usize) {
                    rows.extend_from_slice(&line[..pending.row_bytes as usize]);
                }
            }
            pending.buffer.unmap();
            // Nobody waiting any more is no reason to stop.
            let _ = pending.reply.0.send(ReadbackData { target: pending.target, rows });
            false
        });
    }

    /// Render targets drawn since the last call, with their draw counts (tools).
    pub fn take_target_log(&mut self) -> Vec<(SurfaceKey, u32)> {
        let mut list: Vec<_> = std::mem::take(&mut self.target_log).into_iter().collect();
        list.sort_by_key(|(key, _)| key.address);
        list
    }

    /// Reads a surface back as RGBA8 when its format has a simple 8-bit layout (tools).
    pub fn read_surface(&mut self, key: SurfaceKey) -> Option<(u32, u32, Vec<u8>)> {
        self.submit();
        let format = wgpu_format(key.format);
        let texture = self.surfaces.get(&key)?.texture.clone();
        let key = SurfaceKey { width: texture.width(), height: texture.height(), ..key };
        match format {
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => {
                self.read_texture(&texture, key.width, key.height)
            }
            wgpu::TextureFormat::Rgb10a2Unorm
            | wgpu::TextureFormat::Rg11b10Ufloat
            | wgpu::TextureFormat::Rgba16Float
            | wgpu::TextureFormat::Rgba8Snorm
            | wgpu::TextureFormat::R16Float
            | wgpu::TextureFormat::Rg16Float
            | wgpu::TextureFormat::R8Unorm
            | wgpu::TextureFormat::Rg8Unorm
            | wgpu::TextureFormat::Depth16Unorm => {
                if format.is_depth_stencil_format() {
                    return None;
                }
                let (width, height, raw) =
                    self.read_raw(&texture, key.width, key.height, format)?;
                let eight = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u8;
                let half = |v: u16| half_to_f32(v);
                let rgba = match format {
                    wgpu::TextureFormat::Rgba8Snorm => {
                        raw.iter().map(|v| v.wrapping_add(128)).collect()
                    }
                    wgpu::TextureFormat::R8Unorm => {
                        raw.iter().flat_map(|v| [*v, *v, *v, 255]).collect()
                    }
                    wgpu::TextureFormat::Rg8Unorm => {
                        raw.as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[1], 0, 255]).collect()
                    }
                    wgpu::TextureFormat::R16Float => raw
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .flat_map(|p| {
                            // Linear depth and the like: the fraction shows the structure.
                            let value = half(u16::from_le_bytes(*p)).abs();
                            let v = eight(value.fract());
                            [v, v, eight(value / 256.0), 255]
                        })
                        .collect(),
                    wgpu::TextureFormat::Rg16Float => raw
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|p| {
                            let r = half(u16::from_le_bytes([p[0], p[1]])).abs();
                            let g = half(u16::from_le_bytes([p[2], p[3]])).abs();
                            [eight(r.fract()), eight(g.fract()), eight(r / 256.0), 255]
                        })
                        .collect(),
                    wgpu::TextureFormat::Rgba16Float => raw
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .flat_map(|p| {
                            let c = |i: usize| half(u16::from_le_bytes([p[i], p[i + 1]]));
                            [eight(c(0)), eight(c(2)), eight(c(4)), eight(c(6))]
                        })
                        .collect(),
                    wgpu::TextureFormat::Rgb10a2Unorm => raw
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|p| {
                            let v = u32::from_le_bytes(*p);
                            let c = |shift: u32| ((v >> shift) & 0x3FF) as f32 / 1023.0;
                            [eight(c(0)), eight(c(10)), eight(c(20)), (v >> 30) as u8 * 85]
                        })
                        .collect(),
                    _ => raw
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|p| {
                            let v = u32::from_le_bytes(*p);
                            let c = |shift: u32, bits: u32| {
                                let part = (v >> shift) & ((1 << bits) - 1);
                                half(((part << (15 - bits)) & 0xFFFF) as u16)
                            };
                            [eight(c(0, 11)), eight(c(11, 11)), eight(c(22, 10)), 255]
                        })
                        .collect(),
                };
                Some((width, height, rgba))
            }
            _ => None,
        }
    }

    /// One slice of a surface as the host holds it, without conversion (tools).
    pub fn read_surface_slice(
        &mut self,
        key: SurfaceKey,
        slice: u32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        self.submit();
        let texture = self.surfaces.get(&key)?.texture.clone();
        let bytes = texture.format().block_copy_size(None)?;
        if texture.format().is_compressed() || slice >= texture.depth_or_array_layers() {
            return None;
        }
        self.read_texels_at(&texture, texture.width(), texture.height(), bytes, slice)
    }

    fn read_raw(
        &self,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let bytes = format.block_copy_size(None)?;
        let (_, _, rows) = self.read_texels(texture, width, height, bytes)?;
        Some((width, height, rows))
    }

    pub(super) fn read_texture(
        &self,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        self.read_texels(texture, width, height, 4)
    }

    fn read_texels(
        &self,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
        bytes: u32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        self.read_texels_at(texture, width, height, bytes, 0)
    }

    fn read_texels_at(
        &self,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
        bytes: u32,
        slice: u32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        self.read_level(texture, (width, height), bytes, 0, slice)
    }

    /// Surfaces as an upload would bring them back, for a saved state. Those drawn larger than
    /// the title thinks are left out: their size means nothing at another scale.
    pub(super) fn read_surfaces(&mut self, keys: &[SurfaceKey]) -> Vec<TextureUpload> {
        self.submit();
        let mut surfaces = Vec::new();
        for key in keys {
            let Some(texture) = self.surfaces.get(key).map(|s| s.texture.clone()) else { continue };
            let format = texture.format();
            let Some(bytes) = format.block_copy_size(None) else { continue };
            if format.is_depth_stencil_format()
                || format.is_compressed()
                || texture.width() != key.width
                || texture.height() != key.height
            {
                continue;
            }
            let three_d = texture.dimension() == wgpu::TextureDimension::D3;
            let dim = match (three_d, texture.depth_or_array_layers()) {
                (true, _) => TextureDim::D3,
                (false, 1) => TextureDim::D2,
                _ => TextureDim::D2Array,
            };
            let mut mips = Vec::new();
            for level in 0..texture.mip_level_count() {
                let size = texture.size().mip_level_size(level, texture.dimension());
                let mut data = Vec::new();
                for slice in 0..size.depth_or_array_layers {
                    let read = (size.width, size.height);
                    let Some((_, _, part)) = self.read_level(&texture, read, bytes, level, slice)
                    else {
                        continue;
                    };
                    data.extend_from_slice(&part);
                }
                mips.push(MipData {
                    width: size.width,
                    height: size.height,
                    layers: size.depth_or_array_layers,
                    data,
                });
            }
            surfaces.push(TextureUpload { key: *key, dim, mips });
        }
        surfaces
    }

    fn read_level(
        &self,
        texture: &wgpu::Texture,
        (width, height): (u32, u32),
        bytes: u32,
        level: u32,
        slice: u32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let row = (width * bytes).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shocora readback"),
            size: u64::from(row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("shocora readback"),
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                mip_level: level,
                origin: wgpu::Origin3d { x: 0, y: 0, z: slice },
                ..texture.as_image_copy()
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let data = slice.get_mapped_range().ok()?;
        let mut out = Vec::with_capacity((width * height * bytes) as usize);
        for line in data.chunks_exact(row as usize) {
            out.extend_from_slice(&line[..(width * bytes) as usize]);
        }
        drop(data);
        buffer.unmap();
        Some((width, height, out))
    }

    /// The bytes of a surface's first level as the host keeps them. For tools.
    pub fn read_surface_bytes(&mut self, key: SurfaceKey) -> Option<(u32, u32, Vec<u8>)> {
        self.submit();
        let texture = self.surfaces.get(&key)?.texture.clone();
        let format = texture.format();
        if format.is_depth_stencil_format() || format.is_compressed() {
            return None;
        }
        self.read_raw(&texture, texture.width(), texture.height(), format)
    }

    /// The depth of a depth target (through its alias when it is drawn as one), when its
    /// format lets the depth be copied out (32-bit float depth). For tools.
    pub fn read_depth(&mut self, key: SurfaceKey) -> Option<(u32, u32, Vec<f32>)> {
        self.submit();
        let key = self.aliases.get(&key).copied().unwrap_or(key);
        let texture = self.surfaces.get(&key)?.texture.clone();
        if !matches!(
            texture.format(),
            wgpu::TextureFormat::Depth32Float | wgpu::TextureFormat::Depth32FloatStencil8
        ) {
            return None;
        }
        let (width, height) = (texture.width(), texture.height());
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shocora depth readback"),
            size: u64::from(row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("shocora depth readback"),
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                aspect: wgpu::TextureAspect::DepthOnly,
                ..texture.as_image_copy()
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let data = slice.get_mapped_range().ok()?;
        let mut out = Vec::with_capacity((width * height) as usize);
        for line in data.chunks_exact(row as usize) {
            out.extend(
                line[..(width * 4) as usize]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b)),
            );
        }
        drop(data);
        buffer.unmap();
        Some((width, height, out))
    }

    /// Reads a screen back as RGBA8 (tools and tests).
    #[inline]
    pub fn read_screen(&mut self, screen: Screen) -> Option<(u32, u32, Vec<u8>)> {
        self.submit();
        let image = self.screens.get(screen)?;
        self.read_texture(&image.texture, image.width, image.height)
    }
}

/// Decodes a 16-bit float; small floats of packed formats are shifted up to this layout.
fn half_to_f32(value: u16) -> f32 {
    let sign = if value & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((value >> 10) & 0x1F);
    let mantissa = f32::from(value & 0x3FF) / 1024.0;
    sign * match exponent {
        0 => mantissa * 2.0_f32.powi(-14),
        0x1F => f32::INFINITY,
        _ => (1.0 + mantissa) * 2.0_f32.powi(exponent - 15),
    }
}
