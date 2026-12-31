use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};
use egui::PaintCallbackInfo;
use egui_wgpu::{CallbackResources, CallbackTrait, RenderState, ScreenDescriptor, wgpu};
use orthocraft_dicom::{DicomVolume, VolumeRenderMode};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct VolumeUniforms {
    cam_target: [f32; 4],  // xyz = target (mm), w = half_span (mm)
    fwd: [f32; 4],         // xyz = forward dir, w = aspect (w/h)
    right: [f32; 4],       // xyz = right dir, w = radius (mm)
    up: [f32; 4],          // xyz = up dir, w = step_mm
    vol_size_mm: [f32; 4], // xyz = size (mm), w = grad_h (mm)
    hu_info: [f32; 4],     // x = min_hu, y = range_hu, z = thr_offset_hu, w = mode
    thresholds: [f32; 4],  // bone, enamel, soft, air (normalized 0..1)
    clip_min: [f32; 4],    // xyz = normalized [0..1] crop min
    clip_max: [f32; 4],    // xyz = normalized [0..1] crop max
}

/// Frame parameters passed to `VolumeViewportCallback`.
#[derive(Debug, Clone, Copy)]
pub struct VolumeRenderParams {
    pub mode: VolumeRenderMode,
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub zoom: f32,
    pub pan_mm: [f32; 2],
    pub threshold_offset_hu: f32,
    pub clip_min: [f32; 3],
    pub clip_max: [f32; 3],
    pub size_mm: [f32; 3],
    pub spacing_mm: [f32; 3],
    pub min_hu: f32,
    pub max_hu: f32,
}

struct VolumeResources {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform_buffer: wgpu::Buffer,
    bind_group: Option<wgpu::BindGroup>,
    _texture: Option<wgpu::Texture>,
}

impl VolumeResources {
    fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("OrthoCraft CBCT Volume Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("volume.wgsl").into()),
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("OrthoCraft Volume BGL"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(
                            std::mem::size_of::<VolumeUniforms>() as u64
                        ),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("OrthoCraft Volume Pipeline Layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("OrthoCraft Volume Pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("OrthoCraft Volume 3D Sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("OrthoCraft Volume Uniforms"),
            size: std::mem::size_of::<VolumeUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            pipeline,
            bgl,
            sampler,
            uniform_buffer,
            bind_group: None,
            _texture: None,
        }
    }
}

/// Pure-Rust IEEE-754 `f32 -> f16` conversion for compact `R16Float` 3D textures.
#[inline]
fn f32_to_f16(val: f32) -> u16 {
    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let frac = bits & 0x007f_ffff;
    if exp == 255 {
        return sign | 0x7c00 | if frac != 0 { 0x0200 } else { 0 };
    }
    let new_exp = exp - 127 + 15;
    if new_exp >= 31 {
        return sign | 0x7c00;
    }
    if new_exp <= 0 {
        if new_exp < -10 {
            return sign;
        }
        let m = (frac | 0x0080_0000) >> (1 - new_exp + 13);
        return sign | (m as u16);
    }
    sign | ((new_exp as u16) << 10) | ((frac >> 13) as u16)
}

/// Uploads a `DicomVolume` to GPU memory as a normalized `R16Float` 3D texture.
/// Returns `false` (falling back to CPU raymarching) if any axis exceeds the GPU's
/// `max_texture_dimension_3d`.
pub fn upload_volume(render_state: &RenderState, vol: &DicomVolume) -> bool {
    // Always release any previously uploaded patient volume first so a failed upload
    // never leaves stale 3D texture data bound in GPU memory.
    remove_volume(render_state);

    let device = &render_state.device;
    let queue = &render_state.queue;

    let max_dim = device.limits().max_texture_dimension_3d as usize;
    let [nx, ny, nz] = vol.dims;
    if nx == 0 || ny == 0 || nz == 0 || nx > max_dim || ny > max_dim || nz > max_dim {
        return false;
    }

    let min_hu = vol.min_hu as f32;
    let range_hu = (vol.max_hu as f32 - min_hu).max(1.0);
    let mut f16_data = Vec::with_capacity(vol.voxels.len());
    for &hu in &vol.voxels {
        let norm = ((hu as f32 - min_hu) / range_hu).clamp(0.0, 1.0);
        f16_data.push(f32_to_f16(norm));
    }

    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("OrthoCraft CBCT Volume 3D"),
        size: wgpu::Extent3d {
            width: nx as u32,
            height: ny as u32,
            depth_or_array_layers: nz as u32,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::R16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&f16_data),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some((nx * 2) as u32),
            rows_per_image: Some(ny as u32),
        },
        wgpu::Extent3d {
            width: nx as u32,
            height: ny as u32,
            depth_or_array_layers: nz as u32,
        },
    );

    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D3),
        ..Default::default()
    });

    let mut renderer = render_state.renderer.write();
    let res = renderer
        .callback_resources
        .entry::<VolumeResources>()
        .or_insert_with(|| VolumeResources::new(device, render_state.target_format));

    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("OrthoCraft Volume BG"),
        layout: &res.bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: res.uniform_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&res.sampler),
            },
        ],
    });
    res.bind_group = Some(bg);
    res._texture = Some(texture);
    true
}

/// Releases the currently uploaded GPU 3D volume texture.
pub fn remove_volume(render_state: &RenderState) {
    let mut renderer = render_state.renderer.write();
    if let Some(res) = renderer.callback_resources.get_mut::<VolumeResources>() {
        res.bind_group = None;
        res._texture = None;
    }
}

/// `egui_wgpu` paint callback rendering the 3D CBCT volume at native viewport resolution.
pub struct VolumeViewportCallback {
    pub params: VolumeRenderParams,
    pub viewport_size_px: [u32; 2],
}

impl CallbackTrait for VolumeViewportCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(res) = callback_resources.get::<VolumeResources>() else {
            return Vec::new();
        };
        if res.bind_group.is_none() {
            return Vec::new();
        }

        let p = self.params;
        let [lx, ly, lz] = p.size_mm;
        let center = [lx * 0.5, ly * 0.5, lz * 0.5];
        let radius = (lx * lx + ly * ly + lz * lz).sqrt() * 0.52;

        let cy = p.yaw_rad.cos();
        let sy = p.yaw_rad.sin();
        let cp = p.pitch_rad.cos();
        let sp = p.pitch_rad.sin();

        let fwd = [-sy * cp, cy * cp, -sp];
        let right = [cy, sy, 0.0];
        let up = [-sy * sp, cy * sp, cp];

        let max_dim = lx.max(ly).max(lz).max(1.0);
        let safe_zoom = p.zoom.clamp(0.35, 5.0);
        let half_span = (max_dim * 0.62) / safe_zoom;
        let aspect =
            self.viewport_size_px[0].max(1) as f32 / self.viewport_size_px[1].max(1) as f32;
        let step_mm = (max_dim / 320.0).max(0.18);
        let grad_h = p.spacing_mm[0].max(p.spacing_mm[1]).max(0.35);

        let cam_target = [
            center[0] + right[0] * p.pan_mm[0] + up[0] * p.pan_mm[1],
            center[1] + right[1] * p.pan_mm[0] + up[1] * p.pan_mm[1],
            center[2] + right[2] * p.pan_mm[0] + up[2] * p.pan_mm[1],
        ];

        let range_hu = (p.max_hu - p.min_hu).max(1.0);
        let norm = |hu: f32| ((hu - p.min_hu) / range_hu).clamp(0.0, 1.0);
        let auto_bone = (p.min_hu + range_hu * 0.48).clamp(250.0, 950.0);
        let auto_enamel = (p.min_hu + range_hu * 0.68).clamp(900.0, 2100.0);
        let auto_soft = (p.min_hu + range_hu * 0.24).clamp(-450.0, -50.0);
        let thr_bone = norm(auto_bone + p.threshold_offset_hu);
        let thr_enamel = norm(auto_enamel + p.threshold_offset_hu);
        let thr_soft = norm(auto_soft + p.threshold_offset_hu);
        let thr_air = norm(-500.0 + p.threshold_offset_hu * 0.5);

        let mode_id = match p.mode {
            VolumeRenderMode::Bone3D => 0.0,
            VolumeRenderMode::DentalEnamel => 1.0,
            VolumeRenderMode::Mip => 2.0,
            VolumeRenderMode::XRaySum => 3.0,
            VolumeRenderMode::SoftTissue => 4.0,
            VolumeRenderMode::Airway => 5.0,
            VolumeRenderMode::BoneDensity => 6.0,
        };

        let uniforms = VolumeUniforms {
            cam_target: [cam_target[0], cam_target[1], cam_target[2], half_span],
            fwd: [fwd[0], fwd[1], fwd[2], aspect],
            right: [right[0], right[1], right[2], radius],
            up: [up[0], up[1], up[2], step_mm],
            vol_size_mm: [lx, ly, lz, grad_h],
            hu_info: [p.min_hu, range_hu, p.threshold_offset_hu, mode_id],
            thresholds: [thr_bone, thr_enamel, thr_soft, thr_air],
            clip_min: [p.clip_min[0], p.clip_min[1], p.clip_min[2], 0.0],
            clip_max: [p.clip_max[0], p.clip_max[1], p.clip_max[2], 0.0],
        };
        queue.write_buffer(&res.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
        Vec::new()
    }

    fn paint(
        &self,
        _info: PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        let Some(res) = callback_resources.get::<VolumeResources>() else {
            return;
        };
        let Some(ref bg) = res.bind_group else {
            return;
        };
        render_pass.set_pipeline(&res.pipeline);
        render_pass.set_bind_group(0, bg, &[]);
        render_pass.draw(0..3, 0..1);
    }
}
