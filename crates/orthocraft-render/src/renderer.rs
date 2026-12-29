use std::collections::HashMap;
use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};
use egui::PaintCallbackInfo;
use egui_wgpu::wgpu::util::DeviceExt;
use egui_wgpu::{CallbackResources, CallbackTrait, RenderState, ScreenDescriptor, wgpu};
use orthocraft_core::TriangleMesh;

use crate::camera::OrbitCamera;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuVertex {
    position: [f32; 3],
    normal: [f32; 3],
    color: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeshUniforms {
    view_proj: [[f32; 4]; 4],
    camera_pos: [f32; 4],
    base_color: [f32; 4],
}

/// Handle referencing an uploaded mesh in GPU memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MeshGpuHandle(pub u64);

/// Per-arch rendering settings for a single frame.
#[derive(Debug, Clone)]
pub struct ArchRenderState {
    pub handle: MeshGpuHandle,
    pub visible: bool,
    pub alpha: f32,
    pub color: [f32; 3],
}

/// Scene snapshot passed to the `egui_wgpu` paint callback each frame.
#[derive(Debug, Clone)]
pub struct ViewportScene {
    pub camera: OrbitCamera,
    pub arches: Vec<ArchRenderState>,
    pub clear_color: [f64; 3],
}

struct GpuMesh {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
}

struct OffscreenTarget {
    width: u32,
    height: u32,
    _color_tex: wgpu::Texture,
    color_view: wgpu::TextureView,
    _depth_tex: wgpu::Texture,
    depth_view: wgpu::TextureView,
    blit_bind_group: wgpu::BindGroup,
}

struct RendererResources {
    opaque_pipeline: wgpu::RenderPipeline,
    transparent_pipeline: wgpu::RenderPipeline,
    blit_pipeline: wgpu::RenderPipeline,
    blit_bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,
    meshes: HashMap<MeshGpuHandle, GpuMesh>,
    next_handle_id: u64,
    offscreen: Option<OffscreenTarget>,
}

const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

impl RendererResources {
    fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let mesh_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("OrthoCraft Mesh Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });

        let blit_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("OrthoCraft Blit Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("blit.wgsl").into()),
        });

        let uniform_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("OrthoCraft Uniform BGL"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: NonZeroU64::new(
                            std::mem::size_of::<MeshUniforms>() as u64
                        ),
                    },
                    count: None,
                }],
            });

        // Support up to 16 arch/object draws per frame with dynamic uniform offsets
        let align = device.limits().min_uniform_buffer_offset_alignment.max(256) as u64;
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("OrthoCraft Uniform Buffer"),
            size: align * 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let uniform_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("OrthoCraft Uniform BG"),
            layout: &uniform_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &uniform_buffer,
                    offset: 0,
                    size: NonZeroU64::new(std::mem::size_of::<MeshUniforms>() as u64),
                }),
            }],
        });

        let mesh_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("OrthoCraft Mesh Pipeline Layout"),
            bind_group_layouts: &[Some(&uniform_bind_group_layout)],
            immediate_size: 0,
        });

        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GpuVertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: wgpu::VertexFormat::Float32x3,
                },
                wgpu::VertexAttribute {
                    offset: 12,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x3,
                },
                wgpu::VertexAttribute {
                    offset: 24,
                    shader_location: 2,
                    format: wgpu::VertexFormat::Float32x3,
                },
            ],
        };

        let make_mesh_pipeline = |label: &str, depth_write: bool, blend: wgpu::BlendState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&mesh_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &mesh_shader,
                    entry_point: Some("vs_main"),
                    buffers: &[Some(vertex_layout.clone())],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &mesh_shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: OFFSCREEN_FORMAT,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };

        let opaque_pipeline = make_mesh_pipeline(
            "OrthoCraft Opaque Mesh Pipeline",
            true,
            wgpu::BlendState::REPLACE,
        );
        let transparent_pipeline = make_mesh_pipeline(
            "OrthoCraft Transparent Mesh Pipeline",
            false,
            wgpu::BlendState::ALPHA_BLENDING,
        );

        let blit_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("OrthoCraft Blit BGL"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("OrthoCraft Blit Sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let blit_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("OrthoCraft Blit Pipeline Layout"),
            bind_group_layouts: &[Some(&blit_bind_group_layout)],
            immediate_size: 0,
        });

        let blit_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("OrthoCraft Blit Pipeline"),
            layout: Some(&blit_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &blit_shader,
                entry_point: Some("vs_blit"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &blit_shader,
                entry_point: Some("fs_blit"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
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

        Self {
            opaque_pipeline,
            transparent_pipeline,
            blit_pipeline,
            blit_bind_group_layout,
            sampler,
            uniform_buffer,
            uniform_bind_group,
            meshes: HashMap::new(),
            next_handle_id: 1,
            offscreen: None,
        }
    }

    fn ensure_offscreen(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        if let Some(ref target) = self.offscreen
            && target.width == width
            && target.height == height
        {
            return;
        }

        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("OrthoCraft Offscreen Color"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("OrthoCraft Offscreen Depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let blit_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("OrthoCraft Blit BG"),
            layout: &self.blit_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });

        self.offscreen = Some(OffscreenTarget {
            width,
            height,
            _color_tex: color_tex,
            color_view,
            _depth_tex: depth_tex,
            depth_view,
            blit_bind_group,
        });
    }
}

/// Initializes GPU pipelines inside `egui_wgpu`'s `CallbackResources`.
pub fn init_renderer(render_state: &RenderState) {
    let res = RendererResources::new(&render_state.device, render_state.target_format);
    render_state.renderer.write().callback_resources.insert(res);
}

/// Uploads a `TriangleMesh` to GPU buffers with uniform white vertex colors.
pub fn upload_mesh(render_state: &RenderState, mesh: &TriangleMesh) -> MeshGpuHandle {
    upload_mesh_with_colors(render_state, mesh, None)
}

/// Uploads a `TriangleMesh` to GPU buffers with optional per-vertex RGB colors (e.g. distance heatmap).
pub fn upload_mesh_with_colors(
    render_state: &RenderState,
    mesh: &TriangleMesh,
    vertex_colors: Option<&[[f32; 3]]>,
) -> MeshGpuHandle {
    let vertices: Vec<GpuVertex> = mesh
        .positions
        .iter()
        .zip(mesh.normals.iter())
        .enumerate()
        .map(|(i, (p, n))| GpuVertex {
            position: [p.x as f32, p.y as f32, p.z as f32],
            normal: [n.x as f32, n.y as f32, n.z as f32],
            color: vertex_colors
                .and_then(|c| c.get(i).copied())
                .unwrap_or([1.0, 1.0, 1.0]),
        })
        .collect();

    let vertex_buffer = render_state
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("OrthoCraft Mesh VB"),
            contents: bytemuck::cast_slice(&vertices),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });

    let index_buffer = render_state
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("OrthoCraft Mesh IB"),
            contents: bytemuck::cast_slice(&mesh.indices),
            usage: wgpu::BufferUsages::INDEX,
        });

    let mut renderer = render_state.renderer.write();
    let res = renderer
        .callback_resources
        .get_mut::<RendererResources>()
        .expect("RendererResources initialized");

    let handle = MeshGpuHandle(res.next_handle_id);
    res.next_handle_id += 1;
    res.meshes.insert(
        handle,
        GpuMesh {
            vertex_buffer,
            index_buffer,
            index_count: mesh.indices.len() as u32,
        },
    );
    handle
}

/// Updates an existing mesh's GPU vertex buffer in place without reallocating GPU memory.
/// Ideal for real-time 60 FPS chairside simulation scrubbing on 700k+ triangle meshes.
pub fn update_mesh_vertices(
    render_state: &RenderState,
    handle: MeshGpuHandle,
    mesh: &TriangleMesh,
    vertex_colors: Option<&[[f32; 3]]>,
) -> bool {
    let vertices: Vec<GpuVertex> = mesh
        .positions
        .iter()
        .zip(mesh.normals.iter())
        .enumerate()
        .map(|(i, (p, n))| GpuVertex {
            position: [p.x as f32, p.y as f32, p.z as f32],
            normal: [n.x as f32, n.y as f32, n.z as f32],
            color: vertex_colors
                .and_then(|c| c.get(i).copied())
                .unwrap_or([1.0, 1.0, 1.0]),
        })
        .collect();

    let renderer = render_state.renderer.read();
    let Some(res) = renderer.callback_resources.get::<RendererResources>() else {
        return false;
    };
    let Some(gpu_mesh) = res.meshes.get(&handle) else {
        return false;
    };
    let bytes = bytemuck::cast_slice(&vertices);
    if bytes.len() as u64 != gpu_mesh.vertex_buffer.size() {
        return false;
    }
    render_state
        .queue
        .write_buffer(&gpu_mesh.vertex_buffer, 0, bytes);
    true
}

/// Frees a previously uploaded mesh from GPU memory.
pub fn remove_mesh(render_state: &RenderState, handle: MeshGpuHandle) {
    let mut renderer = render_state.renderer.write();
    if let Some(res) = renderer.callback_resources.get_mut::<RendererResources>() {
        res.meshes.remove(&handle);
    }
}

/// `egui_wgpu` paint callback that renders the 3D scene offscreen and blits it into the viewport.
pub struct ViewportCallback {
    pub scene: ViewportScene,
    pub viewport_size_px: [u32; 2],
}

impl CallbackTrait for ViewportCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(res) = callback_resources.get_mut::<RendererResources>() else {
            return Vec::new();
        };

        let w = self.viewport_size_px[0].max(1);
        let h = self.viewport_size_px[1].max(1);
        res.ensure_offscreen(device, w, h);

        let aspect = w as f32 / h as f32;
        let vp = self.scene.camera.view_proj_f32(aspect).to_cols_array_2d();
        let eye = self.scene.camera.eye();
        let align = device.limits().min_uniform_buffer_offset_alignment.max(256) as u64;

        let visible_arches: Vec<&ArchRenderState> = self
            .scene
            .arches
            .iter()
            .filter(|a| a.visible && a.alpha > 0.01 && res.meshes.contains_key(&a.handle))
            .take(16)
            .collect();

        for (slot, arch) in visible_arches.iter().enumerate() {
            let uniforms = MeshUniforms {
                view_proj: vp,
                camera_pos: [eye.x as f32, eye.y as f32, eye.z as f32, 1.0],
                base_color: [arch.color[0], arch.color[1], arch.color[2], arch.alpha],
            };
            queue.write_buffer(
                &res.uniform_buffer,
                (slot as u64) * align,
                bytemuck::bytes_of(&uniforms),
            );
        }

        let offscreen = res.offscreen.as_ref().expect("offscreen created");
        {
            let mut pass = egui_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("OrthoCraft 3D Scene Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &offscreen.color_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: self.scene.clear_color[0],
                            g: self.scene.clear_color[1],
                            b: self.scene.clear_color[2],
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &offscreen.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            // 1. Opaque meshes first
            pass.set_pipeline(&res.opaque_pipeline);
            for (slot, arch) in visible_arches.iter().enumerate() {
                if arch.alpha < 0.99 {
                    continue;
                }
                if let Some(gpu_mesh) = res.meshes.get(&arch.handle) {
                    let offset = (slot as u32) * (align as u32);
                    pass.set_bind_group(0, &res.uniform_bind_group, &[offset]);
                    pass.set_vertex_buffer(0, gpu_mesh.vertex_buffer.slice(..));
                    pass.set_index_buffer(
                        gpu_mesh.index_buffer.slice(..),
                        wgpu::IndexFormat::Uint32,
                    );
                    pass.draw_indexed(0..gpu_mesh.index_count, 0, 0..1);
                }
            }

            // 2. Translucent meshes second
            pass.set_pipeline(&res.transparent_pipeline);
            for (slot, arch) in visible_arches.iter().enumerate() {
                if arch.alpha >= 0.99 {
                    continue;
                }
                if let Some(gpu_mesh) = res.meshes.get(&arch.handle) {
                    let offset = (slot as u32) * (align as u32);
                    pass.set_bind_group(0, &res.uniform_bind_group, &[offset]);
                    pass.set_vertex_buffer(0, gpu_mesh.vertex_buffer.slice(..));
                    pass.set_index_buffer(
                        gpu_mesh.index_buffer.slice(..),
                        wgpu::IndexFormat::Uint32,
                    );
                    pass.draw_indexed(0..gpu_mesh.index_count, 0, 0..1);
                }
            }
        }

        Vec::new()
    }

    fn paint(
        &self,
        _info: PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        let Some(res) = callback_resources.get::<RendererResources>() else {
            return;
        };
        let Some(ref offscreen) = res.offscreen else {
            return;
        };

        render_pass.set_pipeline(&res.blit_pipeline);
        render_pass.set_bind_group(0, &offscreen.blit_bind_group, &[]);
        render_pass.draw(0..3, 0..1);
    }
}
