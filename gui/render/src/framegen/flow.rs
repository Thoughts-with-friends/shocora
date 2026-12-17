//! Motion search for frame generation: FSR 3's optical flow (see `framegen_flow.wgsl`).
//!
//! ```text
//!  frame ─► luma ─► pyramid (7 levels, kept for the next frame's search)
//!                     │
//!  level 6 ─► search ─► filter ─► scale ─┐
//!  level 5 ◄──────────────────────────────┘ ... level 0 ─► search ─► filter ─► motion
//! ```
use egui_wgpu::wgpu;

const SHADER: &str = include_str!("../framegen_flow.wgsl");
/// Levels of the pyramid: FSR's `advancedAlgorithmIterations`.
const LEVELS: usize = 7;
/// Pixels of a block searched as one.
const BLOCK: u32 = 8;
/// Bytes between the parameters of two levels: uniform offsets must be aligned to this.
const PARAMS_STRIDE: u64 = 256;

/// Pipelines and what bindings a pass leaves out point at.
pub(super) struct FlowPipelines {
    layout: wgpu::BindGroupLayout,
    prepare_luma: wgpu::ComputePipeline,
    downsample: wgpu::ComputePipeline,
    search: wgpu::ComputePipeline,
    filter: wgpu::ComputePipeline,
    scale: wgpu::ComputePipeline,
    write_motion: wgpu::ComputePipeline,
    /// `{ level, top }` for each level, [`PARAMS_STRIDE`] apart.
    params: wgpu::Buffer,
    unused: Unused,
}

/// Stand-ins for the bindings a pass does not use.
struct Unused {
    color: wgpu::TextureView,
    luma: wgpu::TextureView,
    flow: wgpu::TextureView,
    luma_out: wgpu::TextureView,
    flow_out: wgpu::TextureView,
    motion_out: wgpu::TextureView,
}

/// What one screen's motion search keeps.
pub(super) struct FlowState {
    /// Luma pyramids of this frame and the one before.
    luma: [Vec<wgpu::Texture>; 2],
    /// Which of [`Self::luma`] is this frame's.
    current: usize,
    /// Motion per level: predicted from the level above, found, and filtered.
    predicted: Vec<wgpu::Texture>,
    found: Vec<wgpu::Texture>,
    filtered: Vec<wgpu::Texture>,
    /// Level 0's motion from the previous frame to this one, in pixels, for the composite.
    pub(super) motion: wgpu::Texture,
}

fn texture(
    device: &wgpu::Device,
    label: &str,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    })
}

fn view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// Sizes of the luma levels and of their motion, finest first.
fn level_sizes(width: u32, height: u32) -> [((u32, u32), (u32, u32)); LEVELS] {
    let mut flow = (width.div_ceil(BLOCK), height.div_ceil(BLOCK));
    std::array::from_fn(|level| {
        let luma = ((width >> level).max(1), (height >> level).max(1));
        let this = flow;
        flow = (flow.0.div_ceil(2), flow.1.div_ceil(2));
        (luma, this)
    })
}

impl FlowState {
    pub(super) fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let sizes = level_sizes(width, height);
        let pyramid = |label| {
            sizes
                .iter()
                .map(|(luma, _)| texture(device, label, *luma, wgpu::TextureFormat::R32Uint))
                .collect()
        };
        let motion = |label| {
            sizes
                .iter()
                .map(|(_, flow)| texture(device, label, *flow, wgpu::TextureFormat::Rg32Sint))
                .collect()
        };
        Self {
            luma: [pyramid("shocora luma"), pyramid("shocora luma")],
            current: 0,
            predicted: motion("shocora predicted motion"),
            found: motion("shocora found motion"),
            filtered: motion("shocora filtered motion"),
            motion: texture(device, "shocora motion", sizes[0].1, wgpu::TextureFormat::Rgba16Float),
        }
    }
}

impl FlowPipelines {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let visibility = wgpu::ShaderStages::COMPUTE;
        let sampled = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let storage = |binding, format| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shocora motion search"),
            entries: &[
                sampled(0, wgpu::TextureSampleType::Float { filterable: false }),
                sampled(1, wgpu::TextureSampleType::Uint),
                sampled(2, wgpu::TextureSampleType::Uint),
                sampled(3, wgpu::TextureSampleType::Sint),
                storage(4, wgpu::TextureFormat::R32Uint),
                storage(5, wgpu::TextureFormat::Rg32Sint),
                storage(6, wgpu::TextureFormat::Rgba16Float),
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shocora motion search"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shocora motion search"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let mut bytes = vec![0_u8; PARAMS_STRIDE as usize * LEVELS];
        for level in 0..LEVELS {
            let at = level * PARAMS_STRIDE as usize;
            bytes[at..at + 4].copy_from_slice(&(level as u32).to_le_bytes());
            let top = u32::from(level == LEVELS - 1);
            bytes[at + 4..at + 8].copy_from_slice(&top.to_le_bytes());
        }
        let params = wgpu::util::DeviceExt::create_buffer_init(
            device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("shocora motion search levels"),
                contents: &bytes,
                usage: wgpu::BufferUsages::UNIFORM,
            },
        );
        let one = (1, 1);
        let unused = Unused {
            color: view(&texture(device, "unused", one, wgpu::TextureFormat::Rgba16Float)),
            luma: view(&texture(device, "unused", one, wgpu::TextureFormat::R32Uint)),
            flow: view(&texture(device, "unused", one, wgpu::TextureFormat::Rg32Sint)),
            luma_out: view(&texture(device, "unused", one, wgpu::TextureFormat::R32Uint)),
            flow_out: view(&texture(device, "unused", one, wgpu::TextureFormat::Rg32Sint)),
            motion_out: view(&texture(device, "unused", one, wgpu::TextureFormat::Rgba16Float)),
        };
        Self {
            prepare_luma: pipeline("prepare_luma"),
            downsample: pipeline("downsample"),
            search: pipeline("search"),
            filter: pipeline("filter_flow"),
            scale: pipeline("scale"),
            write_motion: pipeline("write_motion"),
            layout,
            params,
            unused,
        }
    }
}

/// What a pass binds; `None` takes the stand-in.
#[derive(Default)]
struct Bindings<'a> {
    color: Option<&'a wgpu::TextureView>,
    luma_cur: Option<&'a wgpu::Texture>,
    luma_prev: Option<&'a wgpu::Texture>,
    flow_in: Option<&'a wgpu::Texture>,
    luma_out: Option<&'a wgpu::Texture>,
    flow_out: Option<&'a wgpu::Texture>,
    motion_out: Option<&'a wgpu::Texture>,
    level: usize,
}

fn dispatch(
    device: &wgpu::Device,
    pass: &mut wgpu::ComputePass<'_>,
    pipelines: &FlowPipelines,
    pipeline: &wgpu::ComputePipeline,
    bindings: &Bindings<'_>,
    groups: (u32, u32),
) {
    let unused = &pipelines.unused;
    let or = |texture: Option<&wgpu::Texture>, stand_in: &wgpu::TextureView| {
        texture.map_or_else(|| stand_in.clone(), view)
    };
    let views = [
        bindings.color.cloned().unwrap_or_else(|| unused.color.clone()),
        or(bindings.luma_cur, &unused.luma),
        or(bindings.luma_prev, &unused.luma),
        or(bindings.flow_in, &unused.flow),
        or(bindings.luma_out, &unused.luma_out),
        or(bindings.flow_out, &unused.flow_out),
        or(bindings.motion_out, &unused.motion_out),
    ];
    let mut entries: Vec<wgpu::BindGroupEntry<'_>> = (0..)
        .zip(&views)
        .map(|(binding, view)| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        })
        .collect();
    entries.push(wgpu::BindGroupEntry {
        binding: 7,
        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &pipelines.params,
            offset: bindings.level as u64 * PARAMS_STRIDE,
            size: wgpu::BufferSize::new(8),
        }),
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("shocora motion search"),
        layout: &pipelines.layout,
        entries: &entries,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.dispatch_workgroups(groups.0.max(1), groups.1.max(1), 1);
}

/// Groups of eight by eight covering `size`.
fn groups_of_8((width, height): (u32, u32)) -> (u32, u32) {
    (width.div_ceil(8), height.div_ceil(8))
}

/// Takes `frame` as the newest frame: its luma pyramid is kept for the next search.
pub(super) fn record_luma(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    pipelines: &FlowPipelines,
    state: &mut FlowState,
    frame: &wgpu::TextureView,
) {
    state.current ^= 1;
    let pyramid = &state.luma[state.current];
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("shocora luma"),
        timestamp_writes: None,
    });
    let size = |texture: &wgpu::Texture| (texture.width(), texture.height());
    dispatch(
        device,
        &mut pass,
        pipelines,
        &pipelines.prepare_luma,
        &Bindings { color: Some(frame), luma_out: Some(&pyramid[0]), ..Default::default() },
        groups_of_8(size(&pyramid[0])),
    );
    for level in 1..LEVELS {
        dispatch(
            device,
            &mut pass,
            pipelines,
            &pipelines.downsample,
            &Bindings {
                luma_cur: Some(&pyramid[level - 1]),
                luma_out: Some(&pyramid[level]),
                ..Default::default()
            },
            groups_of_8(size(&pyramid[level])),
        );
    }
}

/// The motion from the frame before the newest to the newest, into [`FlowState::motion`].
pub(super) fn record_search(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    pipelines: &FlowPipelines,
    state: &FlowState,
) {
    let cur = &state.luma[state.current];
    let prev = &state.luma[state.current ^ 1];
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("shocora motion search"),
        timestamp_writes: None,
    });
    let size = |texture: &wgpu::Texture| (texture.width(), texture.height());
    for level in (0..LEVELS).rev() {
        let top = level == LEVELS - 1;
        dispatch(
            device,
            &mut pass,
            pipelines,
            &pipelines.search,
            &Bindings {
                luma_cur: Some(&cur[level]),
                luma_prev: Some(&prev[level]),
                flow_in: (!top).then_some(&state.predicted[level]),
                flow_out: Some(&state.found[level]),
                level,
                ..Default::default()
            },
            size(&state.found[level]),
        );
        dispatch(
            device,
            &mut pass,
            pipelines,
            &pipelines.filter,
            &Bindings {
                flow_in: Some(&state.found[level]),
                flow_out: Some(&state.filtered[level]),
                level,
                ..Default::default()
            },
            groups_of_8(size(&state.filtered[level])),
        );
        if level > 0 {
            dispatch(
                device,
                &mut pass,
                pipelines,
                &pipelines.scale,
                &Bindings {
                    luma_cur: Some(&cur[level]),
                    luma_prev: Some(&prev[level]),
                    flow_in: Some(&state.filtered[level]),
                    flow_out: Some(&state.predicted[level - 1]),
                    level,
                    ..Default::default()
                },
                groups_of_8(size(&state.predicted[level - 1])),
            );
        }
    }
    dispatch(
        device,
        &mut pass,
        pipelines,
        &pipelines.write_motion,
        &Bindings {
            flow_in: Some(&state.filtered[0]),
            motion_out: Some(&state.motion),
            ..Default::default()
        },
        groups_of_8(size(&state.motion)),
    );
}
