use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::ceph_ui::CephUiState;
use crate::photos_ui::PhotosUiState;
use egui_wgpu::RenderState;
use glam::{DMat4, DVec3};
use orthocraft_ceph::{CephCalibration, landmark_from_code};
use orthocraft_core::{
    Aabb, AlignmentSimulation, ArchAnalysisOverlay, ArchForm, ArchKind, IcpConfig, IcpResult,
    LABEL_GINGIVA, MeshBvh, MeshSegmentation, Ray, RaycastHit, TriangleMesh,
    compute_vertex_distances_mm, demo, distance_to_heatmap_rgb, heuristic_arch_segmentation,
    kabsch_rigid_transform, load_stl_from_path, paint_segmentation_brush, segment_mesh_onnx,
    trimmed_icp,
};
use orthocraft_ortho::{
    ArchDiscrepancyInput, BoltonInput, MeasurementLinkTarget, PointMeasurement, TransverseWidths,
};
use orthocraft_render::{
    ArchRenderState, CameraPreset, MeshGpuHandle, OrbitCamera, UpAxis,
    renderer::{remove_mesh, update_mesh_vertices, upload_mesh, upload_mesh_with_colors},
};
use orthocraft_vault::{
    PatientRecord, PatientVault, VisitRecord, VisitSnapshot, delete_patient_media,
    load_arch_segmentation_cache, save_arch_segmentation_cache, store_patient_media,
};

/// Engine that produced the current crown segmentation on an arch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentationSource {
    OnnxAi,
    GeometricFallback,
}

/// Message sent from background `iMeshSegNet` ONNX worker threads back to the UI thread.
pub struct BgSegResult {
    pub kind: ArchKind,
    pub generation: u64,
    pub apply_colors_immediately: bool,
    pub result: Result<MeshSegmentation, String>,
}

/// In-memory clinical state for a single loaded arch.
pub struct LoadedArch {
    pub generation: u64,
    pub source_path: Option<String>,
    pub mesh: TriangleMesh,
    pub bvh: MeshBvh,
    pub gpu_handle: MeshGpuHandle,
    pub visible: bool,
    pub alpha: f32,
    pub color: [f32; 3],
    pub using_vertex_colors: bool,
    pub segmentation: Option<MeshSegmentation>,
    pub seg_source: Option<SegmentationSource>,
    pub analysis_overlay: Option<ArchAnalysisOverlay>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceMode {
    Models3D,
    Cephalometry2D,
    ClinicalPhotos,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolMode {
    Navigate,
    MeasurePointToPoint,
    PickIcpPair,
    PaintToothLabel,
    MeasureCrownWidth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrthoMeasureMode {
    Automatic,
    Manual,
}

#[derive(Debug, Clone)]
pub enum UndoAction3D {
    PendingMeasurementPoint,
    MeasurementAdded(usize),
    MeasurementsCleared(Vec<PointMeasurement>),
    IcpPairAdded { is_moving: bool },
    ArchTransformApplied { kind: ArchKind, inverse_mat: DMat4 },
    SegmentationChanged { kind: ArchKind, prev_labels: Option<Vec<u8>> },
    ManualCrownPending,
    ManualCrownAdded { arch: ArchKind, fdi: u8 },
    CrownsSnapshot(Vec<(ArchKind, u8, DVec3, DVec3)>),
}

pub const UPPER_BOLTON_12: [u8; 12] = [16, 15, 14, 13, 12, 11, 21, 22, 23, 24, 25, 26];
pub const LOWER_BOLTON_12: [u8; 12] = [46, 45, 44, 43, 42, 41, 31, 32, 33, 34, 35, 36];

/// Complete in-memory application state (no patient data persisted to disk).
pub struct AppState {
    pub workspace_mode: WorkspaceMode,
    pub wgpu_state: Option<RenderState>,
    pub upper: Option<LoadedArch>,
    pub lower: Option<LoadedArch>,
    pub camera: OrbitCamera,
    pub tool_mode: ToolMode,
    pub ceph_ui: CephUiState,
    pub photos_ui: PhotosUiState,
    pub undo_3d_stack: Vec<UndoAction3D>,

    // Local opt-in SQLite Patient Vault
    pub vault: Option<PatientVault>,
    pub show_patients_window: bool,
    pub patients_cache: Vec<PatientRecord>,
    pub visits_cache: Vec<VisitRecord>,
    pub active_patient_id: Option<i64>,
    pub active_visit_id: Option<i64>,
    pub last_saved_snapshot_hash: Option<u64>,
    pub last_autosave_check: Instant,
    pub new_patient_name: String,
    pub new_patient_age: String,
    pub new_patient_notes: String,
    pub new_visit_label: String,

    // Point-to-point 3D measurements
    pub pending_point: Option<DVec3>,
    pub measurements: Vec<PointMeasurement>,
    pub next_measurement_id: usize,

    // Orthodontic clinical analysis fields
    pub transverse: TransverseWidths,
    pub upper_intercanine_link: Option<usize>,
    pub lower_intercanine_link: Option<usize>,
    pub upper_intermolar_link: Option<usize>,
    pub lower_intermolar_link: Option<usize>,

    pub upper_discrepancy: ArchDiscrepancyInput,
    pub lower_discrepancy: ArchDiscrepancyInput,
    pub upper_avail_link: Option<usize>,
    pub lower_avail_link: Option<usize>,

    pub bolton: BoltonInput,
    pub show_analysis_overlay: bool,

    // Guided manual / editable automatic crown mesiodistal points (Bolton 6/12 & Discrepancy)
    pub ortho_measure_mode: OrthoMeasureMode,
    pub manual_crown_arch: ArchKind,
    pub manual_crown_idx: usize,
    pub manual_crown_pending: Option<DVec3>,
    pub manual_crowns: Vec<(ArchKind, u8, DVec3, DVec3)>,
    /// Currently dragged crown endpoint `(index_in_manual_crowns, is_second_point)`.
    pub dragging_crown_pt: Option<(usize, bool)>,

    // ICP Registration & Heatmap
    pub icp_moving_arch: ArchKind,
    pub icp_trim_ratio: f64,
    pub icp_pairs_moving: Vec<DVec3>,
    pub icp_pairs_fixed: Vec<DVec3>,
    pub icp_last_result: Option<IcpResult>,
    pub heatmap_enabled: bool,
    pub heatmap_max_mm: f32,
    pub last_vertex_distances: Option<Vec<f32>>,

    // Crown Segmentation (Etapa 2) + Automatic background ONNX pipeline
    pub seg_target_arch: ArchKind,
    pub seg_onnx_path: String,
    pub seg_brush_label: u8,
    pub seg_brush_radius_mm: f64,
    pub auto_segment_on_load: bool,
    pub seg_bg_tx: mpsc::Sender<BgSegResult>,
    pub seg_bg_rx: mpsc::Receiver<BgSegResult>,
    pub seg_running_upper: bool,
    pub seg_running_lower: bool,
    pub seg_generation_counter: u64,
    pub pending_sim_after_seg: Option<ArchKind>,

    // Chairside Outcome Simulator (Fase 3)
    pub sim_arch: ArchKind,
    pub sim_arch_form: ArchForm,
    pub sim_progress: f32,
    pub sim_playing: bool,
    pub sim_show_ideal_curve: bool,
    pub sim_natural_color: bool,
    pub sim_stages: usize,
    pub sim_upper: Option<AlignmentSimulation>,
    pub sim_lower: Option<AlignmentSimulation>,

    // Welcome screen & First-run AI model setup modal
    pub show_welcome: bool,
    pub show_model_setup: bool,
    pub logo_texture: Option<eframe::egui::TextureHandle>,
    pub models_stl_auto_collapsed: bool,

    pub status_message: Option<String>,
}

impl AppState {
    pub fn new(wgpu_state: Option<RenderState>) -> Self {
        let ceph_ui = CephUiState::default();
        let default_imesh = dirs::data_local_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("."))
            .join("OrthoCraft")
            .join("models")
            .join("imeshsegnet_17.onnx");
        let seg_onnx_path = if default_imesh.exists() {
            default_imesh.display().to_string()
        } else {
            String::new()
        };
        let (seg_bg_tx, seg_bg_rx) = mpsc::channel();
        Self {
            workspace_mode: WorkspaceMode::Cephalometry2D,
            wgpu_state,
            upper: None,
            lower: None,
            camera: OrbitCamera::default(),
            tool_mode: ToolMode::Navigate,
            ceph_ui,
            photos_ui: PhotosUiState::default(),
            undo_3d_stack: Vec::new(),
            vault: None,
            show_patients_window: false,
            patients_cache: Vec::new(),
            visits_cache: Vec::new(),
            active_patient_id: None,
            active_visit_id: None,
            last_saved_snapshot_hash: None,
            last_autosave_check: Instant::now(),
            new_patient_name: String::new(),
            new_patient_age: String::new(),
            new_patient_notes: String::new(),
            new_visit_label: "Inicial".to_string(),
            pending_point: None,
            measurements: Vec::new(),
            next_measurement_id: 1,
            transverse: TransverseWidths::default(),
            upper_intercanine_link: None,
            lower_intercanine_link: None,
            upper_intermolar_link: None,
            lower_intermolar_link: None,
            upper_discrepancy: ArchDiscrepancyInput::default(),
            lower_discrepancy: ArchDiscrepancyInput::default(),
            upper_avail_link: None,
            lower_avail_link: None,
            bolton: BoltonInput::default(),
            show_analysis_overlay: true,
            ortho_measure_mode: OrthoMeasureMode::Automatic,
            manual_crown_arch: ArchKind::Upper,
            manual_crown_idx: 0,
            manual_crown_pending: None,
            manual_crowns: Vec::new(),
            dragging_crown_pt: None,
            icp_moving_arch: ArchKind::Lower,
            icp_trim_ratio: 0.80,
            icp_pairs_moving: Vec::new(),
            icp_pairs_fixed: Vec::new(),
            icp_last_result: None,
            heatmap_enabled: false,
            heatmap_max_mm: 3.0,
            last_vertex_distances: None,
            seg_target_arch: ArchKind::Upper,
            seg_onnx_path,
            seg_brush_label: LABEL_GINGIVA,
            seg_brush_radius_mm: 2.5,
            auto_segment_on_load: true,
            seg_bg_tx,
            seg_bg_rx,
            seg_running_upper: false,
            seg_running_lower: false,
            seg_generation_counter: 0,
            pending_sim_after_seg: None,
            sim_arch: ArchKind::Upper,
            sim_arch_form: ArchForm::Ovoid,
            sim_progress: 0.0,
            sim_playing: false,
            sim_show_ideal_curve: true,
            sim_natural_color: true,
            sim_stages: 12,
            sim_upper: None,
            sim_lower: None,
            show_welcome: true,
            show_model_setup: false,
            logo_texture: None,
            models_stl_auto_collapsed: false,
            status_message: None,
        }
    }

    pub fn load_arch_from_path(&mut self, kind: ArchKind, path: &Path) {
        match load_stl_from_path(path) {
            Ok(mesh) => {
                self.set_arch_mesh(kind, mesh);
                if let Some(arch) = self.arch_mut(kind) {
                    arch.source_path = Some(path.display().to_string());
                }
                let tris = self.arch(kind).map_or(0, |a| a.mesh.triangle_count());

                // If an active patient already has cached iMeshSegNet labels for this arch & triangle count,
                // restore them instantaneously instead of re-running ONNX!
                let arch_key = match kind {
                    ArchKind::Upper => "upper",
                    ArchKind::Lower => "lower",
                };
                if let Some(pid) = self.active_patient_id
                    && let Some(cached_labels) =
                        load_arch_segmentation_cache(&Self::vault_root_dir(), pid, arch_key, tris)
                {
                    let (seg, overlay) = {
                        let Some(arch) = self.arch(kind) else { return };
                        let seg = MeshSegmentation::from_triangle_labels(&arch.mesh, cached_labels);
                        let ov = seg.compute_arch_analysis(&arch.mesh, kind);
                        (seg, ov)
                    };
                    let count = seg.tooth_widths_mm.len();
                    if let Some(arch) = self.arch_mut(kind) {
                        arch.segmentation = Some(seg);
                        arch.seg_source = Some(SegmentationSource::OnnxAi);
                        arch.analysis_overlay = Some(overlay.clone());
                    }
                    self.manual_crowns.retain(|(a, _, _, _)| *a != kind);
                    for &(fdi, p_a, p_b, _) in &overlay.crown_chords {
                        self.manual_crowns.push((kind, fdi, p_a, p_b));
                    }
                    match kind {
                        ArchKind::Upper => {
                            self.upper_discrepancy.available_space_mm = overlay.available_space_mm;
                        }
                        ArchKind::Lower => {
                            self.lower_discrepancy.available_space_mm = overlay.available_space_mm;
                        }
                    }
                    self.recompute_from_manual_crowns();
                    self.status_message = Some(format!(
                        "{} cargado ({tris} triángulos) · Segmentación IA restaurada desde caché ({count} coronas FDI).",
                        kind.label()
                    ));
                    return;
                }

                if self.auto_segment_on_load && self.has_valid_onnx_model() {
                    self.start_onnx_segmentation_bg(kind, false);
                    self.status_message = Some(format!(
                        "{} cargado ({tris} triángulos) · Segmentando coronas con iMeshSegNet IA en segundo plano…",
                        kind.label()
                    ));
                } else {
                    self.status_message = Some(format!("{} cargado ({tris} triángulos)", kind.label()));
                }
            }
            Err(err) => {
                self.status_message = Some(format!("Error al cargar STL: {err}"));
            }
        }
    }

    pub fn load_demo_arches(&mut self) {
        let upper = demo::generate_demo_arch(ArchKind::Upper);
        let lower = demo::generate_demo_arch(ArchKind::Lower);
        self.set_arch_mesh(ArchKind::Upper, upper);
        self.set_arch_mesh(ArchKind::Lower, lower);
        self.status_message = Some("Modelos demo cargados en memoria".to_string());
    }

    pub fn set_arch_mesh(&mut self, kind: ArchKind, mesh: TriangleMesh) {
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };

        // Free previous GPU buffers if replacing
        if let Some(old) = self.arch_mut(kind).take() {
            remove_mesh(&wgpu_state, old.gpu_handle);
        }

        let bvh = MeshBvh::build(&mesh);
        let gpu_handle = upload_mesh(&wgpu_state, &mesh);
        let color = match kind {
            ArchKind::Upper => [0.89, 0.87, 0.82], // Warm dental stone ivory
            ArchKind::Lower => [0.78, 0.84, 0.90], // Subtle cool slate-ivory
        };

        self.seg_generation_counter += 1;
        let generation = self.seg_generation_counter;
        // Clear any stale simulation & crown endpoints belonging to this replaced arch
        match kind {
            ArchKind::Upper => self.sim_upper = None,
            ArchKind::Lower => self.sim_lower = None,
        }
        self.manual_crowns.retain(|(a, _, _, _)| *a != kind);

        let loaded = LoadedArch {
            generation,
            source_path: None,
            mesh,
            bvh,
            gpu_handle,
            visible: true,
            alpha: 1.0,
            color,
            using_vertex_colors: false,
            segmentation: None,
            seg_source: None,
            analysis_overlay: None,
        };

        *self.arch_mut(kind) = Some(loaded);
        self.auto_detect_up_axis();
        self.camera.set_preset(CameraPreset::Frontal);
        self.fit_camera();
    }

    /// Detects whether the loaded intraoral scan(s) use Y-Up (Medit/iTero) or Z-Up (3Shape/CAD).
    pub fn auto_detect_up_axis(&mut self) {
        if let (Some(u), Some(l)) = (&self.upper, &self.lower) {
            let delta = (u.mesh.aabb.center() - l.mesh.aabb.center()).abs();
            if delta.y > delta.z && delta.y > delta.x {
                self.camera.up_axis = UpAxis::YUp;
                return;
            } else if delta.z >= delta.y && delta.z > delta.x {
                self.camera.up_axis = UpAxis::ZUp;
                return;
            }
        }
        // Single arch fallback: vertical occlusal axis is the shortest AABB extent (~15mm vs ~55-65mm)
        let aabb = self.combined_aabb();
        if aabb.is_valid() {
            let sz = aabb.size();
            if sz.y < sz.z && sz.y < sz.x {
                self.camera.up_axis = UpAxis::YUp;
            } else {
                self.camera.up_axis = UpAxis::ZUp;
            }
        }
    }

    pub fn clear_arch(&mut self, kind: ArchKind) {
        let wgpu_state = self.wgpu_state.clone();
        if let (Some(wgpu_state), Some(old)) = (wgpu_state, self.arch_mut(kind).take()) {
            remove_mesh(&wgpu_state, old.gpu_handle);
        }
    }

    pub fn arch(&self, kind: ArchKind) -> Option<&LoadedArch> {
        match kind {
            ArchKind::Upper => self.upper.as_ref(),
            ArchKind::Lower => self.lower.as_ref(),
        }
    }

    pub fn arch_mut(&mut self, kind: ArchKind) -> &mut Option<LoadedArch> {
        match kind {
            ArchKind::Upper => &mut self.upper,
            ArchKind::Lower => &mut self.lower,
        }
    }

    pub fn combined_aabb(&self) -> Aabb {
        let mut aabb = Aabb::EMPTY;
        if let Some(ref u) = self.upper
            && u.visible
        {
            aabb = aabb.union(u.mesh.aabb);
        }
        if let Some(ref l) = self.lower
            && l.visible
        {
            aabb = aabb.union(l.mesh.aabb);
        }
        if !aabb.is_valid() {
            if let Some(ref u) = self.upper {
                aabb = aabb.union(u.mesh.aabb);
            }
            if let Some(ref l) = self.lower {
                aabb = aabb.union(l.mesh.aabb);
            }
        }
        aabb
    }

    pub fn fit_camera(&mut self) {
        let aabb = self.combined_aabb();
        if aabb.is_valid() {
            self.camera.fit_bounds(aabb);
        }
    }

    pub fn render_states(&self) -> Vec<ArchRenderState> {
        let mut out = Vec::with_capacity(2);
        if let Some(ref u) = self.upper {
            out.push(ArchRenderState {
                handle: u.gpu_handle,
                visible: u.visible,
                alpha: u.alpha,
                color: if u.using_vertex_colors { [1.0, 1.0, 1.0] } else { u.color },
            });
        }
        if let Some(ref l) = self.lower {
            out.push(ArchRenderState {
                handle: l.gpu_handle,
                visible: l.visible,
                alpha: l.alpha,
                color: if l.using_vertex_colors { [1.0, 1.0, 1.0] } else { l.color },
            });
        }
        out
    }

    pub fn load_icp_demo_pair(&mut self) {
        let reference = demo::generate_demo_arch(ArchKind::Upper);
        let mut moving = reference.clone();
        moving.name = "Demo_Despues_Desfasado.stl".to_string();
        let perturb = DMat4::from_translation(DVec3::new(3.5, -2.2, 1.6))
            * DMat4::from_rotation_z(9.0_f64.to_radians())
            * DMat4::from_rotation_x(3.0_f64.to_radians());
        moving.transform_in_place(perturb);

        self.set_arch_mesh(ArchKind::Upper, reference);
        self.set_arch_mesh(ArchKind::Lower, moving);
        self.icp_moving_arch = ArchKind::Lower;
        self.icp_pairs_moving.clear();
        self.icp_pairs_fixed.clear();
        self.icp_last_result = None;
        self.heatmap_enabled = false;
        self.last_vertex_distances = None;
        self.status_message = Some(
            "Par demo ICP cargado (Superior = Referencia, Inferior = Móvil desfasado).".into(),
        );
    }

    pub fn add_icp_pick(&mut self, point: DVec3) {
        if self.icp_pairs_moving.len() == self.icp_pairs_fixed.len() {
            self.icp_pairs_moving.push(point);
            self.push_undo_3d(UndoAction3D::IcpPairAdded { is_moving: true });
            let n = self.icp_pairs_moving.len();
            self.status_message = Some(format!(
                "Par #{n}: punto en móvil marcado. Ahora marca el punto homólogo en la referencia."
            ));
        } else {
            self.icp_pairs_fixed.push(point);
            self.push_undo_3d(UndoAction3D::IcpPairAdded { is_moving: false });
            let n = self.icp_pairs_fixed.len();
            self.status_message = Some(format!("Par #{n} completo ({n} pares listos para Kabsch)."));
        }
    }

    pub fn apply_kabsch_alignment(&mut self) {
        let pairs = self.icp_pairs_moving.len().min(self.icp_pairs_fixed.len());
        if pairs < 3 {
            self.status_message = Some("Marca al menos 3 pares de puntos homólogos para Kabsch.".into());
            return;
        }
        let Some(mat) = kabsch_rigid_transform(
            &self.icp_pairs_moving[..pairs],
            &self.icp_pairs_fixed[..pairs],
        ) else {
            self.status_message = Some("No se pudo calcular la transformación Kabsch.".into());
            return;
        };
        self.apply_transform_to_moving_arch(mat);
        self.icp_pairs_moving.clear();
        self.icp_pairs_fixed.clear();
        self.status_message = Some(format!("Alineación inicial Kabsch ({pairs} pares) aplicada."));
    }

    pub fn run_trimmed_icp(&mut self) {
        let moving_kind = self.icp_moving_arch;
        let fixed_kind = match moving_kind {
            ArchKind::Upper => ArchKind::Lower,
            ArchKind::Lower => ArchKind::Upper,
        };
        let (Some(moving), Some(fixed)) = (self.arch(moving_kind), self.arch(fixed_kind)) else {
            self.status_message = Some("Carga ambos modelos (Superior e Inferior) para ejecutar ICP.".into());
            return;
        };

        let config = IcpConfig {
            trim_ratio: self.icp_trim_ratio,
            ..Default::default()
        };
        let res = trimmed_icp(&moving.mesh, &fixed.mesh, &fixed.bvh, DMat4::IDENTITY, config);
        match res {
            Some(icp) => {
                self.apply_transform_to_moving_arch(icp.transform);
                self.icp_last_result = Some(icp);
                self.status_message = Some(format!(
                    "Trimmed ICP ({} iter.): RMSE {:.3} mm · Media inliers {:.3} mm",
                    icp.iterations, icp.rmse_mm, icp.mean_inlier_mm
                ));
                if self.heatmap_enabled {
                    self.refresh_heatmap();
                }
            }
            None => {
                self.status_message = Some("No se pudo converger ICP sobre estos modelos.".into());
            }
        }
    }

    fn apply_transform_to_moving_arch(&mut self, mat: DMat4) {
        let kind = self.icp_moving_arch;
        self.push_undo_3d(UndoAction3D::ArchTransformApplied {
            kind,
            inverse_mat: mat.inverse(),
        });
        self.apply_transform_to_arch_raw(kind, mat);
    }

    fn apply_transform_to_arch_raw(&mut self, kind: ArchKind, mat: DMat4) {
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };
        if let Some(arch) = self.arch_mut(kind) {
            arch.mesh.transform_in_place(mat);
            arch.bvh = MeshBvh::build(&arch.mesh);
            remove_mesh(&wgpu_state, arch.gpu_handle);
            arch.gpu_handle = upload_mesh(&wgpu_state, &arch.mesh);
            arch.using_vertex_colors = false;
        }
        self.last_vertex_distances = None;
    }

    pub fn refresh_heatmap(&mut self) {
        let moving_kind = self.icp_moving_arch;
        let fixed_kind = match moving_kind {
            ArchKind::Upper => ArchKind::Lower,
            ArchKind::Lower => ArchKind::Upper,
        };
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };

        if !self.heatmap_enabled {
            if let Some(arch) = self.arch_mut(moving_kind)
                && arch.using_vertex_colors
            {
                remove_mesh(&wgpu_state, arch.gpu_handle);
                arch.gpu_handle = upload_mesh(&wgpu_state, &arch.mesh);
                arch.using_vertex_colors = false;
            }
            return;
        }

        let distances = match (self.arch(moving_kind), self.arch(fixed_kind)) {
            (Some(moving), Some(fixed)) => {
                if let Some(ref cached) = self.last_vertex_distances
                    && cached.len() == moving.mesh.vertex_count()
                {
                    cached.clone()
                } else {
                    compute_vertex_distances_mm(&moving.mesh, &fixed.mesh, &fixed.bvh)
                }
            }
            _ => return,
        };

        let max_mm = self.heatmap_max_mm;
        let colors: Vec<[f32; 3]> = distances
            .iter()
            .map(|&d| distance_to_heatmap_rgb(d, max_mm))
            .collect();
        self.last_vertex_distances = Some(distances);

        if let Some(arch) = self.arch_mut(moving_kind) {
            remove_mesh(&wgpu_state, arch.gpu_handle);
            arch.gpu_handle = upload_mesh_with_colors(&wgpu_state, &arch.mesh, Some(&colors));
            arch.using_vertex_colors = true;
        }
    }

    pub fn has_valid_onnx_model(&self) -> bool {
        let trimmed = self.seg_onnx_path.trim();
        !trimmed.is_empty() && Path::new(trimmed).exists()
    }

    pub fn is_seg_running(&self, kind: ArchKind) -> bool {
        match kind {
            ArchKind::Upper => self.seg_running_upper,
            ArchKind::Lower => self.seg_running_lower,
        }
    }

    pub fn is_any_seg_running(&self) -> bool {
        self.seg_running_upper || self.seg_running_lower
    }

    pub fn set_segmentation_colors_visible(&mut self, kind: ArchKind, visible: bool) {
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };
        if let Some(arch) = self.arch_mut(kind) {
            if visible {
                if let Some(ref seg) = arch.segmentation
                    && !arch.using_vertex_colors
                {
                    let colors = seg.vertex_colors();
                    remove_mesh(&wgpu_state, arch.gpu_handle);
                    arch.gpu_handle =
                        upload_mesh_with_colors(&wgpu_state, &arch.mesh, Some(&colors));
                    arch.using_vertex_colors = true;
                }
            } else if arch.using_vertex_colors {
                remove_mesh(&wgpu_state, arch.gpu_handle);
                arch.gpu_handle = upload_mesh(&wgpu_state, &arch.mesh);
                arch.using_vertex_colors = false;
            }
        }
    }

    pub fn run_heuristic_segmentation(&mut self, kind: ArchKind) {
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };
        let Some(arch) = self.arch_mut(kind) else {
            self.status_message = Some(format!("Carga primero el {}.", kind.label()));
            return;
        };
        let seg = heuristic_arch_segmentation(&arch.mesh, kind);
        let count = seg.tooth_widths_mm.len();
        let colors = seg.vertex_colors();
        remove_mesh(&wgpu_state, arch.gpu_handle);
        arch.gpu_handle = upload_mesh_with_colors(&wgpu_state, &arch.mesh, Some(&colors));
        arch.using_vertex_colors = true;
        arch.segmentation = Some(seg);
        arch.seg_source = Some(SegmentationSource::GeometricFallback);
        self.status_message = Some(format!(
            "Segmentación geométrica ({}): {count} coronas FDI detectadas (sin IA).",
            kind.label()
        ));
    }

    /// Launches `iMeshSegNet` ONNX segmentation on a background thread so the 3D viewport stays 60fps.
    pub fn start_onnx_segmentation_bg(&mut self, kind: ArchKind, apply_colors_immediately: bool) {
        let model_path = PathBuf::from(self.seg_onnx_path.trim());
        if self.seg_onnx_path.trim().is_empty() || !model_path.exists() {
            self.status_message =
                Some("Selecciona primero un modelo .onnx válido (iMeshSegNet).".into());
            return;
        }
        let Some(arch) = self.arch(kind) else {
            self.status_message = Some(format!("Carga primero el {}.", kind.label()));
            return;
        };
        if self.is_seg_running(kind) {
            return;
        }

        let generation = arch.generation;
        let mesh_clone = arch.mesh.clone();
        let tx = self.seg_bg_tx.clone();
        match kind {
            ArchKind::Upper => self.seg_running_upper = true,
            ArchKind::Lower => self.seg_running_lower = true,
        }

        std::thread::spawn(move || {
            let result = segment_mesh_onnx(&model_path, &mesh_clone, kind, 10_000);
            let _ = tx.send(BgSegResult {
                kind,
                generation,
                apply_colors_immediately,
                result,
            });
        });
    }

    /// Polls background `iMeshSegNet` ONNX results and updates segmentation, orthodontic metrics,
    /// editable 3D crown endpoints, and any queued chairside simulation.
    pub fn poll_background_segmentation(&mut self, ctx: &eframe::egui::Context) {
        if self.is_any_seg_running() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        while let Ok(msg) = self.seg_bg_rx.try_recv() {
            match msg.kind {
                ArchKind::Upper => self.seg_running_upper = false,
                ArchKind::Lower => self.seg_running_lower = false,
            }

            // Discard stale result if the user already replaced or cleared the arch
            let current_gen = self.arch(msg.kind).map(|a| a.generation);
            if current_gen != Some(msg.generation) {
                continue;
            }

            match msg.result {
                Ok(seg) => {
                    let count = seg.tooth_widths_mm.len();
                    let overlay = {
                        let Some(arch) = self.arch(msg.kind) else {
                            continue;
                        };
                        seg.compute_arch_analysis(&arch.mesh, msg.kind)
                    };

                    let should_color = msg.apply_colors_immediately
                        || self
                            .arch(msg.kind)
                            .is_some_and(|a| a.using_vertex_colors);

                    let active_pid = self.active_patient_id;
                    if let Some(wgpu_state) = self.wgpu_state.clone()
                        && let Some(arch) = self.arch_mut(msg.kind)
                    {
                        if should_color {
                            let colors = seg.vertex_colors();
                            remove_mesh(&wgpu_state, arch.gpu_handle);
                            arch.gpu_handle =
                                upload_mesh_with_colors(&wgpu_state, &arch.mesh, Some(&colors));
                            arch.using_vertex_colors = true;
                        }
                        if let Some(pid) = active_pid {
                            let arch_key = match msg.kind {
                                ArchKind::Upper => "upper",
                                ArchKind::Lower => "lower",
                            };
                            let _ = save_arch_segmentation_cache(
                                &Self::vault_root_dir(),
                                pid,
                                arch_key,
                                &seg.triangle_labels,
                            );
                        }
                        arch.segmentation = Some(seg);
                        arch.seg_source = Some(SegmentationSource::OnnxAi);
                        arch.analysis_overlay = Some(overlay.clone());
                    }

                    // Populate editable 3D crown endpoints & orthodontic metrics automatically
                    // if the user hasn't manually placed/edited crowns for this arch yet
                    let has_existing = self
                        .manual_crowns
                        .iter()
                        .any(|(a, _, _, _)| *a == msg.kind);
                    if !has_existing {
                        for &(fdi, p_a, p_b, _) in &overlay.crown_chords {
                            self.manual_crowns.push((msg.kind, fdi, p_a, p_b));
                        }
                        match msg.kind {
                            ArchKind::Upper => {
                                self.upper_discrepancy.available_space_mm =
                                    overlay.available_space_mm;
                            }
                            ArchKind::Lower => {
                                self.lower_discrepancy.available_space_mm =
                                    overlay.available_space_mm;
                            }
                        }
                        self.recompute_from_manual_crowns();
                    }

                    self.status_message = Some(format!(
                        "✓ {} segmentado con iMeshSegNet IA ({count} coronas FDI). Análisis y simulador listos.",
                        msg.kind.label()
                    ));

                    // If the user requested a simulation while ONNX was running, build it now!
                    if self.pending_sim_after_seg == Some(msg.kind) {
                        self.pending_sim_after_seg = None;
                        self.build_alignment_simulation(msg.kind);
                    }
                    ctx.request_repaint();
                }
                Err(err) => {
                    if self.pending_sim_after_seg == Some(msg.kind) {
                        self.pending_sim_after_seg = None;
                    }
                    self.status_message = Some(format!("Error iMeshSegNet IA: {err}"));
                }
            }
        }
    }

    pub fn apply_segmentation_brush(&mut self, hit_point: DVec3) {
        let kind = self.seg_target_arch;
        let radius = self.seg_brush_radius_mm;
        let label = self.seg_brush_label;
        let prev_labels = self
            .arch(kind)
            .and_then(|a| a.segmentation.as_ref())
            .map(|s| s.triangle_labels.clone());
        if prev_labels.is_none() {
            return;
        }
        self.push_undo_3d(UndoAction3D::SegmentationChanged { kind, prev_labels });
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };
        let active_pid = self.active_patient_id;
        let Some(arch) = self.arch_mut(kind) else {
            return;
        };
        let Some(ref mut seg) = arch.segmentation else {
            return;
        };
        paint_segmentation_brush(&arch.mesh, seg, hit_point, radius, label);
        if let Some(pid) = active_pid {
            let arch_key = match kind {
                ArchKind::Upper => "upper",
                ArchKind::Lower => "lower",
            };
            let _ = save_arch_segmentation_cache(
                &Self::vault_root_dir(),
                pid,
                arch_key,
                &seg.triangle_labels,
            );
        }
        let colors = seg.vertex_colors();
        remove_mesh(&wgpu_state, arch.gpu_handle);
        arch.gpu_handle = upload_mesh_with_colors(&wgpu_state, &arch.mesh, Some(&colors));
        arch.using_vertex_colors = true;
    }

    pub fn send_segmentation_to_bolton(&mut self, kind: ArchKind) {
        let Some(arch) = self.arch(kind) else {
            return;
        };
        let Some(ref seg) = arch.segmentation else {
            return;
        };
        let ant6 = seg.anterior_6_sum_mm(kind);
        let ov12 = seg.overall_12_sum_mm(kind);
        match kind {
            ArchKind::Upper => {
                if ant6 > 0.0 {
                    self.bolton.upper_anterior_6_mm = ant6;
                }
                if ov12 > 0.0 {
                    self.bolton.upper_overall_12_mm = ov12;
                }
            }
            ArchKind::Lower => {
                if ant6 > 0.0 {
                    self.bolton.lower_anterior_6_mm = ant6;
                }
                if ov12 > 0.0 {
                    self.bolton.lower_overall_12_mm = ov12;
                }
            }
        }
        self.status_message = Some(format!(
            "Bolton actualizado ({}): Ant. 6 = {ant6:.1} mm · Total 12 = {ov12:.1} mm",
            kind.label()
        ));
    }

    /// Runs crown segmentation (if needed, asynchronously via iMeshSegNet ONNX) on all loaded arches,
    /// computes 3D reference lines (crown mesiodistal chords, arch perimeter, intercanine/intermolar chords),
    /// and fills Transverse Widths, Arch Discrepancy, and Bolton 6 & 12 automatically.
    pub fn compute_auto_orthodontic_analysis(&mut self) {
        let prev_crowns = self.manual_crowns.clone();
        let has_onnx = self.has_valid_onnx_model();
        let mut updated = 0usize;
        let mut started_bg = 0usize;

        for kind in [ArchKind::Upper, ArchKind::Lower] {
            let Some(arch) = self.arch(kind) else {
                continue;
            };
            let needs_onnx = has_onnx && arch.seg_source != Some(SegmentationSource::OnnxAi);
            if needs_onnx {
                // Clear stale geometric crowns so background ONNX populates fresh AI endpoints
                self.manual_crowns.retain(|(a, _, _, _)| *a != kind);
                self.start_onnx_segmentation_bg(kind, false);
                started_bg += 1;
                continue;
            }
            if arch.segmentation.is_none() {
                self.run_heuristic_segmentation(kind);
            }
            let overlay = {
                let Some(arch) = self.arch(kind) else { continue };
                let Some(ref seg) = arch.segmentation else { continue };
                seg.compute_arch_analysis(&arch.mesh, kind)
            };

            // Populate unified editable crown endpoints so the clinician can drag/adjust any point in 3D!
            self.manual_crowns.retain(|(a, _, _, _)| *a != kind);
            for &(fdi, p_a, p_b, _) in &overlay.crown_chords {
                self.manual_crowns.push((kind, fdi, p_a, p_b));
            }

            match kind {
                ArchKind::Upper => {
                    self.upper_discrepancy.available_space_mm = overlay.available_space_mm;
                }
                ArchKind::Lower => {
                    self.lower_discrepancy.available_space_mm = overlay.available_space_mm;
                }
            }

            if let Some(arch) = self.arch_mut(kind) {
                arch.analysis_overlay = Some(overlay);
            }
            updated += 1;
        }

        if updated > 0 {
            self.push_undo_3d(UndoAction3D::CrownsSnapshot(prev_crowns));
            self.recompute_from_manual_crowns();
            self.show_analysis_overlay = true;
            if started_bg > 0 {
                self.status_message = Some(
                    "Segmentando arcada pendiente con iMeshSegNet IA en segundo plano…".into(),
                );
            } else {
                self.status_message = Some(
                    "Cálculo automático listo. Arrastra cualquier punto ámbar sobre el STL para ajustarlo.".into(),
                );
            }
        } else if started_bg > 0 {
            self.show_analysis_overlay = true;
            self.status_message = Some(
                "Segmentando coronas con iMeshSegNet IA en segundo plano… Los resultados aparecerán solos.".into(),
            );
        } else {
            self.status_message = Some("Carga al menos un modelo STL para calcular el análisis.".into());
        }
    }

    pub fn build_alignment_simulation(&mut self, kind: ArchKind) {
        if self.arch(kind).is_none() {
            self.status_message = Some(format!("Carga primero el {}.", kind.label()));
            return;
        }
        // Reset previous simulation back to 0% before rebuilding
        self.apply_simulation_progress(kind, 0.0);

        // If ONNX AI is installed and this arch is not yet segmented by ONNX (e.g., still running
        // in background or previously segmented with geometric fallback), run ONNX in background
        // and automatically build the simulation as soon as it finishes!
        let has_onnx = self.has_valid_onnx_model();
        let has_onnx_seg = self
            .arch(kind)
            .is_some_and(|a| a.seg_source == Some(SegmentationSource::OnnxAi));
        if has_onnx && !has_onnx_seg {
            self.pending_sim_after_seg = Some(kind);
            if !self.is_seg_running(kind) {
                self.start_onnx_segmentation_bg(kind, false);
            }
            self.status_message = Some(format!(
                "Segmentando {} con iMeshSegNet IA antes de simular… Se generará automáticamente al terminar.",
                kind.label()
            ));
            return;
        }

        // Fallback if ONNX is not installed
        if self.arch(kind).and_then(|a| a.segmentation.as_ref()).is_none() {
            self.run_heuristic_segmentation(kind);
        }

        let form = self.sim_arch_form;
        let sim = {
            let Some(arch) = self.arch(kind) else { return };
            let Some(ref seg) = arch.segmentation else { return };
            AlignmentSimulation::build(&arch.mesh, seg, kind, form)
        };

        match sim {
            Some(s) => {
                let n = s.plans.len();
                let max_d = s.max_displacement_mm();
                let max_r = s.max_rotation_deg();
                match kind {
                    ArchKind::Upper => self.sim_upper = Some(s),
                    ArchKind::Lower => self.sim_lower = Some(s),
                }
                self.sim_progress = 0.0;
                self.sim_playing = false;
                self.apply_simulation_progress(kind, 0.0);
                self.status_message = Some(format!(
                    "Simulación lista ({n} coronas · máx. {max_d:.1} mm / {max_r:.0}°). Desliza Antes ↔ Después."
                ));
            }
            None => {
                self.status_message = Some("No se detectaron suficientes coronas para simular.".into());
            }
        }
    }

    pub fn apply_simulation_progress(&mut self, kind: ArchKind, progress: f32) {
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };
        let sim_opt = match kind {
            ArchKind::Upper => self.sim_upper.clone(),
            ArchKind::Lower => self.sim_lower.clone(),
        };
        let Some(sim) = sim_opt else {
            return;
        };
        let natural = self.sim_natural_color;

        if let Some(arch) = self.arch_mut(kind)
            && let Some(ref seg) = arch.segmentation
        {
            sim.apply_at_progress(&mut arch.mesh, &seg.vertex_labels, progress as f64);
            if natural {
                update_mesh_vertices(&wgpu_state, arch.gpu_handle, &arch.mesh, None);
                arch.using_vertex_colors = false;
            } else {
                let colors = seg.vertex_colors();
                update_mesh_vertices(&wgpu_state, arch.gpu_handle, &arch.mesh, Some(&colors));
                arch.using_vertex_colors = true;
            }
        }
    }

    pub fn active_simulation(&self, kind: ArchKind) -> Option<&AlignmentSimulation> {
        match kind {
            ArchKind::Upper => self.sim_upper.as_ref(),
            ArchKind::Lower => self.sim_lower.as_ref(),
        }
    }

    pub fn vault_root_dir() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("OrthoCraft")
    }

    pub fn ensure_vault_open(&mut self) {
        if self.vault.is_some() {
            return;
        }
        let db_path = Self::vault_root_dir().join("vault.db");
        match PatientVault::open_file(&db_path) {
            Ok(v) => {
                self.vault = Some(v);
                self.refresh_patients_list();
            }
            Err(e) => {
                self.status_message = Some(format!("No se pudo abrir vault local: {e}"));
            }
        }
    }

    pub fn delete_patient_and_media(&mut self, pid: i64) {
        if let Some(ref vault) = self.vault {
            let _ = vault.delete_patient(pid);
        }
        delete_patient_media(&Self::vault_root_dir(), pid);
        if self.active_patient_id == Some(pid) {
            self.active_patient_id = None;
            self.active_visit_id = None;
            self.visits_cache.clear();
        }
        self.refresh_patients_list();
    }

    /// When a patient is active, ensures any newly imported STL, lateral cephalogram, or
    /// clinical photograph is copied into `OrthoCraft/patients/patient_<id>/` and auto-saved
    /// into the patient's active SQLite visit snapshot. In Quick Analysis (no active patient),
    /// does nothing (100% in-memory).
    pub fn sync_active_patient_media_and_autosave(&mut self) {
        let Some(pid) = self.active_patient_id else {
            return;
        };
        let root = Self::vault_root_dir();
        let patient_dir = root.join("patients").join(format!("patient_{pid}"));
        let mut changed = false;

        // 1. Archive Upper & Lower STLs
        for arch_opt in [&mut self.upper, &mut self.lower] {
            if let Some(arch) = arch_opt.as_mut()
                && let Some(ref p_str) = arch.source_path
            {
                let src = Path::new(p_str);
                if src.exists()
                    && !src.starts_with(&patient_dir)
                    && let Ok(dest) = store_patient_media(&root, pid, "stl", src)
                {
                    arch.source_path = Some(dest.display().to_string());
                    changed = true;
                }
            }
        }

        // 2. Archive 2D Cephalometry radiograph
        if let Some(ref p_str) = self.ceph_ui.image_path {
            let src = Path::new(p_str);
            if src.exists()
                && !src.starts_with(&patient_dir)
                && let Ok(dest) = store_patient_media(&root, pid, "ceph", src)
            {
                self.ceph_ui.image_path = Some(dest.display().to_string());
                changed = true;
            }
        }

        // 3. Archive Clinical Photos
        for photo in self.photos_ui.photos.values_mut() {
            let src = Path::new(&photo.edit.path);
            if !photo.edit.path.is_empty()
                && src.exists()
                && !src.starts_with(&patient_dir)
                && let Ok(dest) = store_patient_media(&root, pid, "photos", src)
            {
                photo.edit.path = dest.display().to_string();
                changed = true;
            }
        }

        if changed {
            self.ensure_vault_open();
            let snap = self.build_visit_snapshot();
            self.persist_active_patient_snapshot(pid, &snap);
            self.refresh_patients_list();
            self.status_message = Some("Archivos guardados en la ficha local del paciente.".into());
            return;
        }

        // Periodically auto-save cephalometry landmarks/calibration, photo edits, and 3D metrics
        // whenever they change for an active patient (~every 800 ms, zero disk writes in Quick Analysis).
        if self.last_autosave_check.elapsed() >= Duration::from_millis(800) {
            self.last_autosave_check = Instant::now();
            let snap = self.build_visit_snapshot();
            if let Ok(json) = serde_json::to_string(&snap) {
                let mut h = DefaultHasher::new();
                pid.hash(&mut h);
                self.active_visit_id.hash(&mut h);
                json.hash(&mut h);
                let sig = h.finish();
                if self.last_saved_snapshot_hash != Some(sig) {
                    let has_any_data = snap.upper_stl_path.is_some()
                        || snap.lower_stl_path.is_some()
                        || snap.ceph_image_path.is_some()
                        || !snap.ceph_landmarks.is_empty()
                        || !snap.photos.is_empty();
                    if has_any_data {
                        self.ensure_vault_open();
                        self.persist_active_patient_snapshot(pid, &snap);
                        self.last_saved_snapshot_hash = Some(sig);
                    }
                }
            }
        }
    }

    fn persist_active_patient_snapshot(&mut self, pid: i64, snap: &VisitSnapshot) {
        if let Some(vid) = self.active_visit_id {
            if let Some(ref vault) = self.vault {
                let _ = vault.save_visit_snapshot(vid, snap);
            }
        } else if let Some(ref vault) = self.vault {
            if let Some(latest) = self.visits_cache.first() {
                let vid = latest.id;
                let _ = vault.save_visit_snapshot(vid, snap);
                self.active_visit_id = Some(vid);
            } else if let Ok(vid) = vault.create_visit(pid, "Inicial", "2026-12-26", snap) {
                self.active_visit_id = Some(vid);
                self.refresh_patients_list();
            }
        }
        if let Ok(json) = serde_json::to_string(snap) {
            let mut h = DefaultHasher::new();
            pid.hash(&mut h);
            self.active_visit_id.hash(&mut h);
            json.hash(&mut h);
            self.last_saved_snapshot_hash = Some(h.finish());
        }
    }

    pub fn refresh_patients_list(&mut self) {
        if let Some(ref vault) = self.vault {
            if let Ok(list) = vault.list_patients() {
                self.patients_cache = list;
            }
            if let Some(pid) = self.active_patient_id
                && let Ok(vlist) = vault.list_visits(pid)
            {
                self.visits_cache = vlist;
            }
        }
    }

    pub fn build_visit_snapshot(&self) -> VisitSnapshot {
        let mut ceph_landmarks = HashMap::new();
        for (id, pt) in &self.ceph_ui.points {
            ceph_landmarks.insert(id.info().code.to_string(), *pt);
        }
        VisitSnapshot {
            upper_stl_path: self.upper.as_ref().and_then(|a| a.source_path.clone()),
            lower_stl_path: self.lower.as_ref().and_then(|a| a.source_path.clone()),
            upper_intercanine_mm: self.transverse.upper_intercanine_mm,
            lower_intercanine_mm: self.transverse.lower_intercanine_mm,
            upper_intermolar_mm: self.transverse.upper_intermolar_mm,
            lower_intermolar_mm: self.transverse.lower_intermolar_mm,
            upper_available_mm: self.upper_discrepancy.available_space_mm,
            upper_required_mm: self.upper_discrepancy.required_space_mm,
            lower_available_mm: self.lower_discrepancy.available_space_mm,
            lower_required_mm: self.lower_discrepancy.required_space_mm,
            bolton_u6: self.bolton.upper_anterior_6_mm,
            bolton_l6: self.bolton.lower_anterior_6_mm,
            bolton_u12: self.bolton.upper_overall_12_mm,
            bolton_l12: self.bolton.lower_overall_12_mm,
            ceph_image_path: self.ceph_ui.image_path.clone(),
            ceph_pixels_per_mm: self.ceph_ui.calibration.map(|c| c.pixels_per_mm),
            ceph_landmarks,
            photos: self.photos_ui.export_records(),
        }
    }

    pub fn restore_visit_snapshot(&mut self, ctx: &eframe::egui::Context, snap: VisitSnapshot) {
        if let Some(ref p) = snap.upper_stl_path
            && Path::new(p).exists()
        {
            self.load_arch_from_path(ArchKind::Upper, Path::new(p));
        }
        if let Some(ref p) = snap.lower_stl_path
            && Path::new(p).exists()
        {
            self.load_arch_from_path(ArchKind::Lower, Path::new(p));
        }

        self.transverse.upper_intercanine_mm = snap.upper_intercanine_mm;
        self.transverse.lower_intercanine_mm = snap.lower_intercanine_mm;
        self.transverse.upper_intermolar_mm = snap.upper_intermolar_mm;
        self.transverse.lower_intermolar_mm = snap.lower_intermolar_mm;
        self.upper_discrepancy.available_space_mm = snap.upper_available_mm;
        self.upper_discrepancy.required_space_mm = snap.upper_required_mm;
        self.lower_discrepancy.available_space_mm = snap.lower_available_mm;
        self.lower_discrepancy.required_space_mm = snap.lower_required_mm;
        self.bolton.upper_anterior_6_mm = snap.bolton_u6;
        self.bolton.lower_anterior_6_mm = snap.bolton_l6;
        self.bolton.upper_overall_12_mm = snap.bolton_u12;
        self.bolton.lower_overall_12_mm = snap.bolton_l12;

        if let Some(ref p) = snap.ceph_image_path
            && Path::new(p).exists()
        {
            self.ceph_ui.load_image_from_path(ctx, Path::new(p));
        }
        self.ceph_ui.calibration = snap.ceph_pixels_per_mm.map(|px| CephCalibration {
            pixels_per_mm: px,
            reference_mm: 10.0,
        });
        self.ceph_ui.points.clear();
        for (code, pt) in snap.ceph_landmarks {
            if let Some(id) = landmark_from_code(&code) {
                self.ceph_ui.points.insert(id, pt);
            }
        }

        self.photos_ui.photos.clear();
        for (slot, edit) in snap.photos {
            let p = Path::new(&edit.path);
            if p.exists() {
                self.photos_ui
                    .load_photo_into_slot(ctx, slot, p, Some(edit.clone()));
            }
        }
        if let Some(pid) = self.active_patient_id
            && let Ok(json) = serde_json::to_string(&self.build_visit_snapshot())
        {
            let mut h = DefaultHasher::new();
            pid.hash(&mut h);
            self.active_visit_id.hash(&mut h);
            json.hash(&mut h);
            self.last_saved_snapshot_hash = Some(h.finish());
        }
        self.status_message = Some("Visita clínica restaurada desde el vault local.".into());
    }

    /// Raycasts against all visible arches and returns the closest hit.
    pub fn raycast_visible(&self, ray: Ray) -> Option<RaycastHit> {
        let mut best: Option<RaycastHit> = None;
        for arch in [&self.upper, &self.lower].into_iter().flatten() {
            if !arch.visible {
                continue;
            }
            if let Some(hit) = arch.bvh.raycast(&arch.mesh, ray)
                && best.is_none_or(|b| hit.distance < b.distance)
            {
                best = Some(hit);
            }
        }
        best
    }

    pub fn can_undo_3d(&self) -> bool {
        !self.undo_3d_stack.is_empty()
    }

    pub fn push_undo_3d(&mut self, action: UndoAction3D) {
        const MAX_UNDO: usize = 60;
        if self.undo_3d_stack.len() >= MAX_UNDO {
            self.undo_3d_stack.remove(0);
        }
        self.undo_3d_stack.push(action);
    }

    pub fn undo_3d(&mut self) {
        let Some(action) = self.undo_3d_stack.pop() else {
            return;
        };
        match action {
            UndoAction3D::PendingMeasurementPoint => {
                self.pending_point = None;
                self.status_message = Some("Deshecho: punto inicial de regla cancelado".into());
            }
            UndoAction3D::MeasurementAdded(id) => {
                self.measurements.retain(|m| m.id != id);
                self.status_message = Some(format!("Deshecho: medición #{id} eliminada"));
            }
            UndoAction3D::MeasurementsCleared(prev) => {
                self.measurements = prev;
                self.status_message = Some("Deshecho: mediciones restauradas".into());
            }
            UndoAction3D::IcpPairAdded { is_moving } => {
                if is_moving {
                    self.icp_pairs_moving.pop();
                } else {
                    self.icp_pairs_fixed.pop();
                }
                self.status_message = Some("Deshecho: último punto ICP eliminado".into());
            }
            UndoAction3D::ArchTransformApplied { kind, inverse_mat } => {
                self.apply_transform_to_arch_raw(kind, inverse_mat);
                self.status_message = Some(format!("Deshecho: alineación en {} revertida", kind.label()));
            }
            UndoAction3D::SegmentationChanged { kind, prev_labels } => {
                let Some(wgpu_state) = self.wgpu_state.clone() else {
                    return;
                };
                if let Some(arch) = self.arch_mut(kind) {
                    remove_mesh(&wgpu_state, arch.gpu_handle);
                    if let Some(labels) = prev_labels {
                        let seg = MeshSegmentation::from_triangle_labels(&arch.mesh, labels);
                        let colors = seg.vertex_colors();
                        arch.gpu_handle =
                            upload_mesh_with_colors(&wgpu_state, &arch.mesh, Some(&colors));
                        arch.using_vertex_colors = true;
                        arch.segmentation = Some(seg);
                    } else {
                        arch.gpu_handle = upload_mesh(&wgpu_state, &arch.mesh);
                        arch.using_vertex_colors = false;
                        arch.segmentation = None;
                    }
                }
                self.status_message = Some("Deshecho: segmentación anterior restaurada".into());
            }
            UndoAction3D::ManualCrownPending => {
                self.manual_crown_pending = None;
                self.status_message = Some("Deshecho: punto mesial cancelado".into());
            }
            UndoAction3D::ManualCrownAdded { arch, fdi } => {
                self.manual_crowns
                    .retain(|(a, f, _, _)| !(*a == arch && *f == fdi));
                self.recompute_from_manual_crowns();
                self.status_message = Some(format!("Deshecho: medición FDI {fdi} eliminada"));
            }
            UndoAction3D::CrownsSnapshot(prev) => {
                self.manual_crowns = prev;
                self.dragging_crown_pt = None;
                self.recompute_from_manual_crowns();
                self.status_message = Some("Deshecho: puntos coronarios anteriores restaurados".into());
            }
        }
    }

    pub fn active_manual_fdi(&self) -> u8 {
        let list = match self.manual_crown_arch {
            ArchKind::Upper => UPPER_BOLTON_12,
            ArchKind::Lower => LOWER_BOLTON_12,
        };
        list[self.manual_crown_idx.min(list.len() - 1)]
    }

    pub fn add_manual_crown_point(&mut self, point: DVec3) {
        let arch = self.manual_crown_arch;
        let fdi = self.active_manual_fdi();
        if let Some(start) = self.manual_crown_pending.take() {
            self.manual_crowns
                .retain(|(a, f, _, _)| !(*a == arch && *f == fdi));
            self.manual_crowns.push((arch, fdi, start, point));
            self.push_undo_3d(UndoAction3D::ManualCrownAdded { arch, fdi });

            let w = (point - start).length();
            if self.manual_crown_idx + 1 < 12 {
                self.manual_crown_idx += 1;
            }
            let next_fdi = self.active_manual_fdi();
            self.recompute_from_manual_crowns();
            self.status_message = Some(format!(
                "FDI {fdi}: {w:.2} mm registrado. Siguiente: FDI {next_fdi}."
            ));
        } else {
            self.manual_crown_pending = Some(point);
            self.push_undo_3d(UndoAction3D::ManualCrownPending);
            self.status_message = Some(format!(
                "FDI {fdi}: primer contacto fijado. Haz clic en el contacto opuesto."
            ));
        }
    }

    pub fn recompute_from_manual_crowns(&mut self) {
        for kind in [ArchKind::Upper, ArchKind::Lower] {
            let crowns: Vec<(u8, DVec3, DVec3, f64)> = self
                .manual_crowns
                .iter()
                .filter(|(a, _, _, _)| *a == kind)
                .map(|(_, fdi, a, b)| (*fdi, *a, *b, (*b - *a).length()))
                .collect();
            if crowns.is_empty() {
                continue;
            }

            let ant6_ids: &[u8] = match kind {
                ArchKind::Upper => &[13, 12, 11, 21, 22, 23],
                ArchKind::Lower => &[43, 42, 41, 31, 32, 33],
            };
            let req10_ids: &[u8] = match kind {
                ArchKind::Upper => &[15, 14, 13, 12, 11, 21, 22, 23, 24, 25],
                ArchKind::Lower => &[45, 44, 43, 42, 41, 31, 32, 33, 34, 35],
            };
            let (c_r, c_l, m_r, m_l) = match kind {
                ArchKind::Upper => (13u8, 23u8, 16u8, 26u8),
                ArchKind::Lower => (43u8, 33u8, 46u8, 36u8),
            };

            let ant6: f64 = crowns
                .iter()
                .filter(|(f, _, _, _)| ant6_ids.contains(f))
                .map(|(_, _, _, w)| *w)
                .sum();
            let ov12: f64 = crowns.iter().map(|(_, _, _, w)| *w).sum();
            let req10: f64 = crowns
                .iter()
                .filter(|(f, _, _, _)| req10_ids.contains(f))
                .map(|(_, _, _, w)| *w)
                .sum();

            let mid_of = |target_fdi: u8| -> Option<DVec3> {
                crowns
                    .iter()
                    .find(|(f, _, _, _)| *f == target_fdi)
                    .map(|(_, a, b, _)| (*a + *b) * 0.5)
            };

            let ic = mid_of(c_r).zip(mid_of(c_l)).map(|(a, b)| (b - a).length());
            let im = mid_of(m_r).zip(mid_of(m_l)).map(|(a, b)| (b - a).length());

            match kind {
                ArchKind::Upper => {
                    if ant6 > 0.0 {
                        self.bolton.upper_anterior_6_mm = ant6;
                    }
                    if ov12 > 0.0 {
                        self.bolton.upper_overall_12_mm = ov12;
                    }
                    if req10 > 0.0 {
                        self.upper_discrepancy.required_space_mm = req10;
                    }
                    if let Some(w) = ic {
                        self.transverse.upper_intercanine_mm = Some(w);
                    }
                    if let Some(w) = im {
                        self.transverse.upper_intermolar_mm = Some(w);
                    }
                }
                ArchKind::Lower => {
                    if ant6 > 0.0 {
                        self.bolton.lower_anterior_6_mm = ant6;
                    }
                    if ov12 > 0.0 {
                        self.bolton.lower_overall_12_mm = ov12;
                    }
                    if req10 > 0.0 {
                        self.lower_discrepancy.required_space_mm = req10;
                    }
                    if let Some(w) = ic {
                        self.transverse.lower_intercanine_mm = Some(w);
                    }
                    if let Some(w) = im {
                        self.transverse.lower_intermolar_mm = Some(w);
                    }
                }
            }
        }
    }

    pub fn add_measurement_point(&mut self, point: DVec3) {
        if let Some(start) = self.pending_point.take() {
            let id = self.next_measurement_id;
            self.next_measurement_id += 1;
            let m = PointMeasurement {
                id,
                label: format!("Medición #{id}"),
                start: [start.x, start.y, start.z],
                end: [point.x, point.y, point.z],
            };
            self.status_message = Some(format!("{}: {:.2} mm", m.label, m.distance_mm()));
            self.measurements.push(m);
            self.push_undo_3d(UndoAction3D::MeasurementAdded(id));
        } else {
            self.pending_point = Some(point);
            self.push_undo_3d(UndoAction3D::PendingMeasurementPoint);
            self.status_message = Some("Punto inicial fijado. Haz clic en el punto destino.".into());
        }
    }

    pub fn link_measurement(&mut self, measurement_id: usize, target: MeasurementLinkTarget) {
        let Some(m) = self.measurements.iter().find(|m| m.id == measurement_id) else {
            return;
        };
        let dist = m.distance_mm();
        match target {
            MeasurementLinkTarget::UpperIntercanine => {
                self.transverse.upper_intercanine_mm = Some(dist);
                self.upper_intercanine_link = Some(measurement_id);
            }
            MeasurementLinkTarget::LowerIntercanine => {
                self.transverse.lower_intercanine_mm = Some(dist);
                self.lower_intercanine_link = Some(measurement_id);
            }
            MeasurementLinkTarget::UpperIntermolar => {
                self.transverse.upper_intermolar_mm = Some(dist);
                self.upper_intermolar_link = Some(measurement_id);
            }
            MeasurementLinkTarget::LowerIntermolar => {
                self.transverse.lower_intermolar_mm = Some(dist);
                self.lower_intermolar_link = Some(measurement_id);
            }
            MeasurementLinkTarget::UpperAvailableSpace => {
                self.upper_discrepancy.available_space_mm = dist;
                self.upper_avail_link = Some(measurement_id);
            }
            MeasurementLinkTarget::LowerAvailableSpace => {
                self.lower_discrepancy.available_space_mm = dist;
                self.lower_avail_link = Some(measurement_id);
            }
        }
    }

    /// Infer arch kind from filename or current slot occupancy.
    pub fn infer_drop_arch(&self, path: &Path) -> ArchKind {
        let lower_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase();
        if lower_name.contains("lower")
            || lower_name.contains("inferior")
            || lower_name.contains("mand")
            || lower_name.contains("_inf")
        {
            ArchKind::Lower
        } else if lower_name.contains("upper")
            || lower_name.contains("superior")
            || lower_name.contains("max")
            || lower_name.contains("_sup")
            || self.upper.is_none()
        {
            ArchKind::Upper
        } else {
            ArchKind::Lower
        }
    }
}
