//! `orthocraft-render` — Native `wgpu` 3D dental mesh renderer for `egui_wgpu`.

pub mod camera;
pub mod renderer;
pub mod volume;

pub use camera::{CameraPreset, OrbitCamera, UpAxis};
pub use renderer::{ArchRenderState, MeshGpuHandle, ViewportCallback, ViewportScene};
pub use volume::{VolumeRenderParams, VolumeViewportCallback, remove_volume, upload_volume};
