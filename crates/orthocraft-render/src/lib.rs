//! `orthocraft-render` — Native `wgpu` 3D dental mesh renderer for `egui_wgpu`.

pub mod camera;
pub mod renderer;

pub use camera::{CameraPreset, OrbitCamera, UpAxis};
pub use renderer::{ArchRenderState, MeshGpuHandle, ViewportCallback, ViewportScene};
