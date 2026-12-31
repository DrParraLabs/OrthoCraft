//! `orthocraft-core` — Pure geometric core for OrthoCraft.
//!
//! Uses double-precision (`f64` / `glam::DVec3`) for all geometric operations,
//! bounding volumes, and ray-mesh intersections to ensure clinical accuracy on
//! intraoral scans without floating-point precision loss.

pub mod base_builder;
pub mod bvh;
pub mod demo;
pub mod mesh;
pub mod mesh_io;
#[cfg(feature = "onnx")]
pub mod onnx_seg;
pub mod registration;
pub mod segmentation;
pub mod simulator;
pub mod stl;
pub mod tooth_templates;

pub use base_builder::{BaseBuildConfig, BaseBuildReport, BaseStyle, build_printable_base};
pub use bvh::{MeshBvh, Ray, RaycastHit};
pub use mesh::{Aabb, ArchKind, MeshError, TriangleMesh};
pub use mesh_io::{
    load_mesh_from_bytes, load_mesh_from_path, load_obj_from_bytes, load_ply_from_bytes,
};
#[cfg(feature = "onnx")]
pub use onnx_seg::{segment_mesh_onnx, shared_ort_env};
pub use registration::{
    IcpConfig, IcpResult, OcclusalContactStats, compute_occlusal_clearance_colors,
    compute_vertex_distances_mm, distance_to_heatmap_rgb, kabsch_rigid_transform,
    occlusal_clearance_to_rgb, trimmed_icp,
};
pub use segmentation::{
    ArchAnalysisOverlay, IntermolarCriterion, LABEL_GINGIVA, LOWER_FDI_14, MeshSegmentation,
    SampledFaceFeatures, UPPER_FDI_14, compute_tooth_widths_mm,
    estimate_arch_perimeter_from_crowns, export_crown_md_dataset_json, fdi_to_color,
    heuristic_arch_segmentation, paint_segmentation_brush, propagate_and_smooth_labels,
    sample_mesh_for_segmentation, smooth_triangle_labels,
};
pub use simulator::{AlignmentPlanVariant, AlignmentSimulation, ArchForm, ToothAlignmentPlan};
pub use stl::{load_stl_from_bytes, load_stl_from_path, save_binary_stl, write_binary_stl_bytes};
pub use tooth_templates::{
    DUNDEE_ATLAS_ATTRIBUTION, DUNDEE_ATLAS_BASE_URL, DUNDEE_ATLAS_FILES, FittedToothTemplate,
    ToothTemplate, count_installed_templates, is_atlas_complete, parse_glb_mesh,
    template_filename_for_fdi,
};
