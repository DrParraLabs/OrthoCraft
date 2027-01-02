mod icp_seg_sim;
mod ortho;
mod prefs;
mod vault_sync;

pub use prefs::MissingToothPolicy;

use std::path::Path;
use std::sync::mpsc;
use std::time::Instant;

use crate::ceph_ui::CephUiState;
use crate::dicom_ui::DicomUiState;
use crate::photos_ui::PhotosUiState;
use crate::radiographs_ui::RadiographsUiState;
use crate::updater::UpdaterState;
use egui_wgpu::RenderState;
use glam::{DMat4, DVec3};
use orthocraft_core::{
    Aabb, AlignmentSimulation, ArchAnalysisOverlay, ArchForm, ArchKind, BaseBuildConfig,
    BaseBuildReport, BaseStyle, IcpResult, IntermolarCriterion, LABEL_GINGIVA, MeshBvh,
    MeshSegmentation, OcclusalContactStats, Ray, RaycastHit, TriangleMesh, build_printable_base,
    demo, load_mesh_from_bytes, save_binary_stl,
};
use orthocraft_ortho::{
    ArchDiscrepancyInput, BoltonInput, MixedDentitionInput, PointMeasurement, TransverseWidths,
};
use orthocraft_render::{
    ArchRenderState, CameraPreset, MeshGpuHandle, OrbitCamera, UpAxis,
    renderer::{remove_mesh, upload_mesh, upload_mesh_with_colors},
};
use orthocraft_vault::{
    PatientRecord, PatientVault, VisitRecord, load_arch_segmentation_cache,
    read_patient_media_bytes,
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

/// Snapshot of 3D orthodontic measurements preserved while previewing historical STLs or
/// running longitudinal ICP comparison so exiting restores them cleanly without touching 2D work.
#[derive(Debug, Clone)]
pub struct Ortho3DBackup {
    pub transverse: TransverseWidths,
    pub upper_discrepancy: ArchDiscrepancyInput,
    pub lower_discrepancy: ArchDiscrepancyInput,
    pub bolton: BoltonInput,
    pub manual_crowns: Vec<(ArchKind, u8, DVec3, DVec3)>,
}

/// In-memory clinical state for a single loaded arch.
pub struct LoadedArch {
    pub generation: u64,
    pub source_path: Option<String>,
    /// Content-addressed SHA-256 prefix of the STL bytes (16 hex chars), linking the cached
    /// `iMeshSegNet` segmentation (`.seg.bin`) permanently to this exact STL across visits/paths.
    pub stl_hash: Option<String>,
    pub mesh: TriangleMesh,
    pub bvh: MeshBvh,
    pub bvh_dirty: bool,
    pub gpu_handle: MeshGpuHandle,
    pub visible: bool,
    pub alpha: f32,
    pub color: [f32; 3],
    pub using_vertex_colors: bool,
    /// True only when FDI segmentation colors (not native scanner RGB) are displayed on GPU.
    pub showing_fdi_colors: bool,
    pub segmentation: Option<MeshSegmentation>,
    pub seg_source: Option<SegmentationSource>,
    pub analysis_overlay: Option<ArchAnalysisOverlay>,
    pub original_mesh_before_base: Option<TriangleMesh>,
    pub roots_mesh: Option<TriangleMesh>,
    pub roots_gpu_handle: Option<MeshGpuHandle>,
}

impl LoadedArch {
    /// Uploads `mesh` using its native `.ply`/`.obj` RGB vertex colors when present.
    pub fn upload_natural_mesh(
        wgpu_state: &RenderState,
        mesh: &TriangleMesh,
    ) -> (MeshGpuHandle, bool) {
        if let Some(ref cols) = mesh.vertex_colors {
            (upload_mesh_with_colors(wgpu_state, mesh, Some(cols)), true)
        } else {
            (upload_mesh(wgpu_state, mesh), false)
        }
    }

    /// Refreshes GPU vertices back to natural appearance (native scanner RGB if present,
    /// otherwise untextured dental stone), clearing `showing_fdi_colors`.
    pub fn refresh_natural_vertices(&mut self, wgpu_state: &RenderState) {
        if let Some(ref cols) = self.mesh.vertex_colors {
            orthocraft_render::renderer::update_mesh_vertices(
                wgpu_state,
                self.gpu_handle,
                &self.mesh,
                Some(cols),
            );
            self.using_vertex_colors = true;
        } else {
            orthocraft_render::renderer::update_mesh_vertices(
                wgpu_state,
                self.gpu_handle,
                &self.mesh,
                None,
            );
            self.using_vertex_colors = false;
        }
        self.showing_fdi_colors = false;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceMode {
    Models3D,
    Cephalometry2D,
    ClinicalPhotos,
    DicomCbct,
}

/// On-demand floating tool drawer in Medit-style 3D workspace (opened from the bottom dock).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveToolDrawer {
    Models,
    OrthoAnalysis,
    CrownsAi,
    Simulator,
    Occlusogram,
    IcpHeatmap,
    Bases3D,
}

impl ActiveToolDrawer {
    pub fn title(self) -> &'static str {
        match self {
            Self::Models => "Modelos 3D y Mediciones",
            Self::OrthoAnalysis => "Análisis Ortodóncico",
            Self::CrownsAi => "Coronas FDI (IA)",
            Self::Simulator => "Simulador de Alineamiento",
            Self::Occlusogram => "Oclusograma 3D",
            Self::IcpHeatmap => "Registro ICP y Mapa de Calor",
            Self::Bases3D => "Zócalos 3D (Impresión)",
        }
    }

    pub fn dock_label(self) -> &'static str {
        match self {
            Self::Models => "Modelos",
            Self::OrthoAnalysis => "Análisis",
            Self::CrownsAi => "Coronas IA",
            Self::Simulator => "Simulador",
            Self::Occlusogram => "Oclusograma",
            Self::IcpHeatmap => "ICP",
            Self::Bases3D => "Zócalos",
        }
    }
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
    IcpPairAdded {
        is_moving: bool,
    },
    ArchTransformApplied {
        kind: ArchKind,
        inverse_mat: DMat4,
    },
    SegmentationChanged {
        kind: ArchKind,
        prev_labels: Option<Vec<u8>>,
    },
    ManualCrownPending,
    ManualCrownAdded {
        arch: ArchKind,
        fdi: u8,
    },
    CrownsSnapshot(Vec<(ArchKind, u8, DVec3, DVec3)>),
}

pub const UPPER_BOLTON_12: [u8; 12] = [16, 15, 14, 13, 12, 11, 21, 22, 23, 24, 25, 26];
pub const LOWER_BOLTON_12: [u8; 12] = [46, 45, 44, 43, 42, 41, 31, 32, 33, 34, 35, 36];

/// Complete application state (in-memory in Quick Analysis; auto-saved locally when a patient is active).
pub struct AppState {
    pub workspace_mode: WorkspaceMode,
    pub wgpu_state: Option<RenderState>,
    pub upper: Option<LoadedArch>,
    pub lower: Option<LoadedArch>,
    pub camera: OrbitCamera,
    pub tool_mode: ToolMode,
    pub ceph_ui: CephUiState,
    pub dicom_ui: DicomUiState,
    pub radiographs_ui: RadiographsUiState,
    pub photos_ui: PhotosUiState,
    pub updater: UpdaterState,
    pub undo_3d_stack: Vec<UndoAction3D>,

    // Local opt-in SQLite Patient Vault (encrypted with XChaCha20-Poly1305 + macOS Keychain)
    pub vault: Option<PatientVault>,
    pub vault_recovery_key_created: Option<String>,
    pub vault_needs_recovery_key: bool,
    pub vault_recovery_input: String,
    pub vault_remember_in_keychain: bool,
    pub vault_saved_in_keychain: bool,
    pub vault_error_message: Option<String>,
    pub patient_form_error: Option<String>,
    pub show_patients_window: bool,
    pub patients_cache: Vec<PatientRecord>,
    pub visits_cache: Vec<VisitRecord>,
    pub active_patient_id: Option<i64>,
    pub active_visit_id: Option<i64>,
    pub loaded_visit_id: Option<i64>,
    /// Set when inspecting 3D STL models from a previous visit via "Ver fechas previas…";
    /// pauses autosave so the active visit's STLs are never overwritten.
    pub viewing_prev_models_visit: Option<i64>,
    pub pre_preview_ortho_backup: Option<Ortho3DBackup>,
    pub last_saved_snapshot_hash: Option<u64>,
    pub last_autosave_check: Instant,
    pub new_patient_name: String,
    pub new_patient_age: String,
    pub new_patient_dob_year: Option<i32>,
    pub new_patient_dob_month: Option<u8>,
    pub new_patient_dob_day: Option<u8>,
    pub new_patient_notes: String,
    pub new_visit_label: String,
    pub new_visit_year: i32,
    pub new_visit_month: u8,
    pub new_visit_day: u8,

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
    pub mixed_dentition: MixedDentitionInput,
    pub show_analysis_overlay: bool,
    pub intermolar_criterion: IntermolarCriterion,
    pub missing_tooth_policy: MissingToothPolicy,
    pub bolton_est_notes: Vec<String>,

    // Guided manual / editable automatic crown mesiodistal points (Bolton 6/12 & Discrepancy)
    pub ortho_measure_mode: OrthoMeasureMode,
    pub manual_crown_arch: ArchKind,
    pub manual_crown_idx: usize,
    pub manual_crown_pending: Option<DVec3>,
    pub manual_crowns: Vec<(ArchKind, u8, DVec3, DVec3)>,
    /// Currently dragged crown endpoint `(index_in_manual_crowns, is_second_point)`.
    pub dragging_crown_pt: Option<(usize, bool)>,
    /// Editable control points along the green arch perimeter curve (available space).
    pub arch_curve_pts_upper: Vec<DVec3>,
    pub arch_curve_pts_lower: Vec<DVec3>,
    pub dragging_arch_pt: Option<(ArchKind, usize)>,

    // ICP Registration & Heatmap
    pub icp_compare_arch: ArchKind,
    pub icp_ref_visit_id: Option<i64>,
    pub icp_mov_visit_id: Option<i64>,
    pub icp_compare_active: bool,
    pub icp_moving_arch: ArchKind,
    pub icp_trim_ratio: f64,
    pub icp_pairs_moving: Vec<DVec3>,
    pub icp_pairs_fixed: Vec<DVec3>,
    pub icp_last_result: Option<IcpResult>,
    pub heatmap_enabled: bool,
    pub heatmap_max_mm: f32,
    pub last_vertex_distances: Option<Vec<f32>>,

    // 3D Occlusogram (opposing-arch contact clearance)
    pub occlusogram_enabled: bool,
    pub occlusogram_max_mm: f64,
    pub occlusogram_stats_upper: Option<OcclusalContactStats>,
    pub occlusogram_stats_lower: Option<OcclusalContactStats>,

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
    pub sim_show_vertical_axes: bool,
    pub sim_show_3d_roots: bool,
    pub sim_natural_color: bool,
    pub sim_stages: usize,
    pub sim_upper: Option<AlignmentSimulation>,
    pub sim_lower: Option<AlignmentSimulation>,
    pub sim_variants_upper: Vec<orthocraft_core::AlignmentPlanVariant>,
    pub sim_variants_lower: Vec<orthocraft_core::AlignmentPlanVariant>,
    pub active_sim_variant_upper: Option<usize>,
    pub active_sim_variant_lower: Option<usize>,
    pub templates_dl_rx: Option<mpsc::Receiver<Result<usize, String>>>,

    // 3D-Printable Orthodontic Model Bases (Zócalos 3D)
    pub base_target_arch: ArchKind,
    pub base_style: BaseStyle,
    pub base_height_mm: f64,
    pub base_gingival_trim_mm: f64,
    pub base_posterior_trim_mm: f64,
    pub base_flip_side: bool,
    pub base_hollow: bool,
    pub base_wall_mm: f64,
    pub base_emboss_text: String,
    pub base_emboss_depth_mm: f64,
    pub base_report_upper: Option<BaseBuildReport>,
    pub base_report_lower: Option<BaseBuildReport>,

    // Welcome screen & First-run AI model setup modal
    pub show_welcome: bool,
    pub show_model_setup: bool,
    pub presentation_mode: bool,
    pub clinical_theme: crate::theme::ClinicalTheme,
    pub applied_theme: Option<crate::theme::ClinicalTheme>,
    pub clinic_name: String,
    pub doctor_name: String,
    pub clinic_logo_path: String,
    pub clinic_logo_cache: Option<(String, orthocraft_ceph::ClinicLogoRgb)>,
    pub logo_texture: Option<eframe::egui::TextureHandle>,
    pub models_stl_auto_collapsed: bool,
    pub active_3d_drawer: Option<ActiveToolDrawer>,
    pub show_data_tree: bool,

    pub arch_load_error_upper: Option<String>,
    pub arch_load_error_lower: Option<String>,

    pub status_message: Option<String>,
    pub status_is_error: bool,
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
        let (today_y, today_m, today_d) = orthocraft_vault::today_ymd();
        let mut state = Self {
            workspace_mode: WorkspaceMode::Cephalometry2D,
            wgpu_state,
            upper: None,
            lower: None,
            camera: OrbitCamera::default(),
            tool_mode: ToolMode::Navigate,
            ceph_ui,
            dicom_ui: DicomUiState::default(),
            radiographs_ui: RadiographsUiState::default(),
            photos_ui: PhotosUiState::default(),
            updater: UpdaterState::default(),
            undo_3d_stack: Vec::new(),
            vault: None,
            vault_recovery_key_created: None,
            vault_needs_recovery_key: false,
            vault_recovery_input: String::new(),
            vault_remember_in_keychain: false,
            vault_saved_in_keychain: false,
            vault_error_message: None,
            patient_form_error: None,
            show_patients_window: false,
            patients_cache: Vec::new(),
            visits_cache: Vec::new(),
            active_patient_id: None,
            active_visit_id: None,
            loaded_visit_id: None,
            viewing_prev_models_visit: None,
            pre_preview_ortho_backup: None,
            last_saved_snapshot_hash: None,
            last_autosave_check: Instant::now(),
            new_patient_name: String::new(),
            new_patient_age: String::new(),
            new_patient_dob_year: None,
            new_patient_dob_month: None,
            new_patient_dob_day: None,
            new_patient_notes: String::new(),
            new_visit_label: "Inicial".to_string(),
            new_visit_year: today_y,
            new_visit_month: today_m,
            new_visit_day: today_d,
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
            mixed_dentition: MixedDentitionInput::default(),
            show_analysis_overlay: true,
            intermolar_criterion: IntermolarCriterion::CentralFossa,
            missing_tooth_policy: MissingToothPolicy::BlockUntilComplete,
            bolton_est_notes: Vec::new(),
            ortho_measure_mode: OrthoMeasureMode::Automatic,
            manual_crown_arch: ArchKind::Upper,
            manual_crown_idx: 0,
            manual_crown_pending: None,
            manual_crowns: Vec::new(),
            dragging_crown_pt: None,
            arch_curve_pts_upper: Vec::new(),
            arch_curve_pts_lower: Vec::new(),
            dragging_arch_pt: None,
            icp_compare_arch: ArchKind::Upper,
            icp_ref_visit_id: None,
            icp_mov_visit_id: None,
            icp_compare_active: false,
            icp_moving_arch: ArchKind::Lower,
            icp_trim_ratio: 0.80,
            icp_pairs_moving: Vec::new(),
            icp_pairs_fixed: Vec::new(),
            icp_last_result: None,
            heatmap_enabled: false,
            heatmap_max_mm: 3.0,
            last_vertex_distances: None,
            occlusogram_enabled: false,
            occlusogram_max_mm: 2.0,
            occlusogram_stats_upper: None,
            occlusogram_stats_lower: None,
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
            sim_show_vertical_axes: true,
            sim_show_3d_roots: true,
            sim_natural_color: true,
            sim_stages: 12,
            sim_upper: None,
            sim_lower: None,
            sim_variants_upper: Vec::new(),
            sim_variants_lower: Vec::new(),
            active_sim_variant_upper: None,
            active_sim_variant_lower: None,
            templates_dl_rx: None,
            base_target_arch: ArchKind::Upper,
            base_style: BaseStyle::Horseshoe,
            base_height_mm: 5.0,
            base_gingival_trim_mm: 0.0,
            base_posterior_trim_mm: 2.0,
            base_flip_side: false,
            base_hollow: false,
            base_wall_mm: 2.5,
            base_emboss_text: String::new(),
            base_emboss_depth_mm: 0.6,
            base_report_upper: None,
            base_report_lower: None,
            show_welcome: true,
            show_model_setup: false,
            presentation_mode: false,
            clinical_theme: crate::theme::ClinicalTheme::default(),
            applied_theme: None,
            clinic_name: String::new(),
            doctor_name: String::new(),
            clinic_logo_path: String::new(),
            clinic_logo_cache: None,
            logo_texture: None,
            models_stl_auto_collapsed: false,
            active_3d_drawer: None,
            show_data_tree: true,
            arch_load_error_upper: None,
            arch_load_error_lower: None,
            status_message: None,
            status_is_error: false,
        };
        state.load_user_preferences();
        state
    }

    pub fn set_status_ok(&mut self, msg: impl Into<String>) {
        self.status_message = Some(msg.into());
        self.status_is_error = false;
    }

    pub fn set_status_error(&mut self, msg: impl Into<String>) {
        self.status_message = Some(msg.into());
        self.status_is_error = true;
    }

    /// Returns the decoded clinic logo thumbnail, caching it by file path so disk I/O
    /// only runs when the configured path changes.
    pub fn cached_clinic_logo(&mut self) -> Option<orthocraft_ceph::ClinicLogoRgb> {
        let trimmed = self.clinic_logo_path.trim().to_string();
        if trimmed.is_empty() {
            self.clinic_logo_cache = None;
            return None;
        }
        if let Some((ref cached_path, ref logo)) = self.clinic_logo_cache
            && cached_path == &trimmed
        {
            return Some(logo.clone());
        }
        let bytes = std::fs::read(&trimmed).ok()?;
        let logo = orthocraft_ceph::decode_clinic_logo_rgb(&bytes)?;
        self.clinic_logo_cache = Some((trimmed, logo.clone()));
        Some(logo)
    }

    pub fn arch_load_error(&self, kind: ArchKind) -> Option<&str> {
        match kind {
            ArchKind::Upper => self.arch_load_error_upper.as_deref(),
            ArchKind::Lower => self.arch_load_error_lower.as_deref(),
        }
    }

    fn set_arch_load_error(&mut self, kind: ArchKind, err: Option<String>) {
        match kind {
            ArchKind::Upper => self.arch_load_error_upper = err,
            ArchKind::Lower => self.arch_load_error_lower = err,
        }
    }

    /// Returns a per-STL segmentation cache key linked directly to the STL's content SHA-256
    /// (identical to `<16hex>.enc` for encrypted vault files, and safe against filename leaks).
    /// Returns `None` during read-only preview / ICP comparison when writing should be skipped;
    /// for read-only lookups pass `allow_preview = true`.
    pub fn arch_seg_cache_key_with_mode(
        &self,
        kind: ArchKind,
        allow_preview: bool,
    ) -> Option<String> {
        if !allow_preview && (self.icp_compare_active || self.viewing_prev_models_visit.is_some()) {
            return None;
        }
        let base = match kind {
            ArchKind::Upper => "upper",
            ArchKind::Lower => "lower",
        };
        if let Some(hash) = self.arch(kind).and_then(|a| a.stl_hash.as_deref())
            && !hash.is_empty()
        {
            return Some(format!("{base}_{hash}"));
        }
        let path_str = self.arch(kind).and_then(|a| a.source_path.as_deref())?;
        let p = Path::new(path_str);
        let patients_root = Self::vault_root_dir().join("patients");
        if !p.starts_with(&patients_root) {
            return None;
        }
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if stem.is_empty() {
            return None;
        }
        let safe: String = stem
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let trimmed: String = if safe.chars().count() > 48 {
            safe.chars()
                .rev()
                .take(48)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect()
        } else {
            safe
        };
        Some(format!("{base}_{trimmed}"))
    }

    pub fn arch_seg_cache_key(&self, kind: ArchKind) -> Option<String> {
        self.arch_seg_cache_key_with_mode(kind, false)
    }

    pub fn clear_measurement_links_for(&mut self, id: usize) {
        if self.upper_intercanine_link == Some(id) {
            self.upper_intercanine_link = None;
        }
        if self.lower_intercanine_link == Some(id) {
            self.lower_intercanine_link = None;
        }
        if self.upper_intermolar_link == Some(id) {
            self.upper_intermolar_link = None;
        }
        if self.lower_intermolar_link == Some(id) {
            self.lower_intermolar_link = None;
        }
        if self.upper_avail_link == Some(id) {
            self.upper_avail_link = None;
        }
        if self.lower_avail_link == Some(id) {
            self.lower_avail_link = None;
        }
    }

    pub fn clear_all_measurement_links(&mut self) {
        self.upper_intercanine_link = None;
        self.lower_intercanine_link = None;
        self.upper_intermolar_link = None;
        self.lower_intermolar_link = None;
        self.upper_avail_link = None;
        self.lower_avail_link = None;
    }

    pub fn ensure_bvh_fresh(&mut self) {
        for arch_opt in [&mut self.upper, &mut self.lower] {
            if let Some(arch) = arch_opt.as_mut()
                && arch.bvh_dirty
            {
                arch.bvh = MeshBvh::build(&arch.mesh);
                arch.bvh_dirty = false;
            }
        }
    }

    pub fn load_arch_from_path(&mut self, kind: ArchKind, path: &Path) {
        let crypto = self.vault.as_ref().and_then(|v| v.crypto());
        let raw_bytes = match read_patient_media_bytes(path, crypto, self.active_patient_id, "stl")
        {
            Ok(b) => b,
            Err(err) => {
                let msg = format!("No se pudo cargar el modelo: {err}");
                self.set_arch_load_error(kind, Some(msg.clone()));
                self.set_status_error(msg);
                return;
            }
        };
        let mesh_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("model.stl");
        let stl_hash = orthocraft_vault::sha256_hex_prefix(&raw_bytes, 16);
        match load_mesh_from_bytes(mesh_name, &raw_bytes) {
            Ok(mesh) => {
                self.set_arch_load_error(kind, None);
                self.set_arch_mesh(kind, mesh);
                if let Some(arch) = self.arch_mut(kind) {
                    arch.source_path = Some(path.display().to_string());
                    arch.stl_hash = Some(stl_hash);
                }
                let tris = self.arch(kind).map_or(0, |a| a.mesh.triangle_count());

                // If an active patient already has cached iMeshSegNet labels for this exact STL
                // (by SHA-256 content hash, even during read-only preview), restore them
                // instantaneously instead of re-running ONNX!
                let crypto = self.vault.as_ref().and_then(|v| v.crypto());
                if let Some(pid) = self.active_patient_id
                    && let Some(arch_key) = self.arch_seg_cache_key_with_mode(kind, true)
                    && let Some(cached_labels) = load_arch_segmentation_cache(
                        &Self::vault_root_dir(),
                        crypto,
                        pid,
                        &arch_key,
                        tris,
                    )
                {
                    let (seg, overlay) = {
                        let Some(arch) = self.arch(kind) else { return };
                        let seg = MeshSegmentation::from_triangle_labels(&arch.mesh, cached_labels);
                        let ov = seg.compute_arch_analysis_with_criterion(
                            &arch.mesh,
                            kind,
                            self.intermolar_criterion,
                        );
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
                    self.seed_arch_curve_pts_from_overlay(kind);
                    self.recompute_from_manual_crowns();
                    self.set_status_ok(format!(
                        "{} cargado ({tris} triángulos) · Segmentación IA restaurada desde caché ({count} coronas FDI).",
                        kind.label()
                    ));
                    return;
                }

                if self.auto_segment_on_load
                    && self.has_valid_onnx_model()
                    && self.viewing_prev_models_visit.is_none()
                    && !self.icp_compare_active
                {
                    self.start_onnx_segmentation_bg(kind, false);
                    self.set_status_ok(format!(
                        "{} cargado ({tris} triángulos) · Segmentando coronas con iMeshSegNet IA en segundo plano…",
                        kind.label()
                    ));
                } else {
                    self.set_status_ok(format!("{} cargado ({tris} triángulos)", kind.label()));
                }
            }
            Err(err) => {
                let msg = format!("No se pudo cargar el modelo: {err}");
                self.set_arch_load_error(kind, Some(msg.clone()));
                self.set_status_error(msg);
            }
        }
    }

    pub fn load_demo_arches(&mut self) {
        self.icp_compare_active = false;
        self.viewing_prev_models_visit = None;
        self.pre_preview_ortho_backup = None;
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
            if let Some(rh) = old.roots_gpu_handle {
                remove_mesh(&wgpu_state, rh);
            }
        }

        let bvh = MeshBvh::build(&mesh);
        let (gpu_handle, has_native_colors) = LoadedArch::upload_natural_mesh(&wgpu_state, &mesh);
        let color = match kind {
            ArchKind::Upper => [0.89, 0.87, 0.82], // Warm dental stone ivory
            ArchKind::Lower => [0.78, 0.84, 0.90], // Subtle cool slate-ivory
        };

        self.seg_generation_counter += 1;
        let generation = self.seg_generation_counter;
        // Clear any stale running flag, simulation & crown endpoints belonging to this replaced arch
        match kind {
            ArchKind::Upper => {
                self.seg_running_upper = false;
                self.sim_upper = None;
                self.sim_variants_upper.clear();
                self.active_sim_variant_upper = None;
                self.base_report_upper = None;
                self.arch_curve_pts_upper.clear();
            }
            ArchKind::Lower => {
                self.seg_running_lower = false;
                self.sim_lower = None;
                self.sim_variants_lower.clear();
                self.active_sim_variant_lower = None;
                self.base_report_lower = None;
                self.arch_curve_pts_lower.clear();
            }
        }
        if self.dragging_arch_pt.is_some_and(|(k, _)| k == kind) {
            self.dragging_arch_pt = None;
        }
        if self.pending_sim_after_seg == Some(kind) {
            self.pending_sim_after_seg = None;
        }
        self.occlusogram_enabled = false;
        self.occlusogram_stats_upper = None;
        self.occlusogram_stats_lower = None;
        self.manual_crowns.retain(|(a, _, _, _)| *a != kind);
        self.recompute_from_manual_crowns();

        let loaded = LoadedArch {
            generation,
            source_path: None,
            stl_hash: None,
            mesh,
            bvh,
            bvh_dirty: false,
            gpu_handle,
            visible: true,
            alpha: 1.0,
            color,
            using_vertex_colors: has_native_colors,
            showing_fdi_colors: false,
            segmentation: None,
            seg_source: None,
            analysis_overlay: None,
            original_mesh_before_base: None,
            roots_mesh: None,
            roots_gpu_handle: None,
        };

        *self.arch_mut(kind) = Some(loaded);
        self.auto_detect_up_axis();
        self.camera.set_preset(CameraPreset::Frontal);
        self.fit_camera();
    }

    /// Generates a watertight 3D-printable model base for the selected arch, preserving the
    /// untouched original mesh so the clinician can tweak parameters or restore in 1 click.
    pub fn generate_printable_base(&mut self, kind: ArchKind) {
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };
        let z_up = matches!(self.camera.up_axis, UpAxis::ZUp);
        let cfg = BaseBuildConfig {
            arch: kind,
            style: self.base_style,
            z_up,
            flip_base_side: self.base_flip_side,
            base_height_mm: self.base_height_mm,
            gingival_trim_mm: self.base_gingival_trim_mm,
            posterior_trim_mm: self.base_posterior_trim_mm,
            hollow: self.base_hollow,
            wall_thickness_mm: self.base_wall_mm,
            emboss_text: self.base_emboss_text.clone(),
            emboss_depth_mm: self.base_emboss_depth_mm,
            keep_largest_component: true,
        };

        let source_mesh = {
            let Some(arch) = self.arch_mut(kind) else {
                self.status_message = Some(format!("Carga primero el STL de {}.", kind.label()));
                return;
            };
            arch.original_mesh_before_base
                .get_or_insert_with(|| arch.mesh.clone())
                .clone()
        };

        match build_printable_base(&source_mesh, &cfg) {
            Ok((new_mesh, report)) => {
                let new_bvh = MeshBvh::build(&new_mesh);
                let new_handle = upload_mesh(&wgpu_state, &new_mesh);
                self.seg_generation_counter += 1;
                let new_gen = self.seg_generation_counter;
                if let Some(arch) = self.arch_mut(kind) {
                    remove_mesh(&wgpu_state, arch.gpu_handle);
                    if let Some(rh) = arch.roots_gpu_handle.take() {
                        remove_mesh(&wgpu_state, rh);
                    }
                    arch.generation = new_gen;
                    arch.mesh = new_mesh;
                    arch.bvh = new_bvh;
                    arch.bvh_dirty = false;
                    arch.gpu_handle = new_handle;
                    arch.using_vertex_colors = false;
                    arch.showing_fdi_colors = false;
                    arch.segmentation = None;
                    arch.seg_source = None;
                    arch.analysis_overlay = None;
                    arch.roots_mesh = None;
                }
                match kind {
                    ArchKind::Upper => {
                        self.seg_running_upper = false;
                        self.sim_upper = None;
                        self.sim_variants_upper.clear();
                        self.active_sim_variant_upper = None;
                    }
                    ArchKind::Lower => {
                        self.seg_running_lower = false;
                        self.sim_lower = None;
                        self.sim_variants_lower.clear();
                        self.active_sim_variant_lower = None;
                    }
                }
                if self.pending_sim_after_seg == Some(kind) {
                    self.pending_sim_after_seg = None;
                }
                self.sim_playing = false;
                self.sim_progress = 0.0;
                self.undo_3d_stack.clear();
                let wt = if report.is_watertight() {
                    "Estanco ✓"
                } else {
                    "Revisar bordes"
                };
                self.status_message = Some(format!(
                    "Zócalo {} generado ({wt} · {:.1} mL · {} triángulos).",
                    kind.label(),
                    report.estimated_volume_cm3,
                    report.triangle_count
                ));
                match kind {
                    ArchKind::Upper => self.base_report_upper = Some(report),
                    ArchKind::Lower => self.base_report_lower = Some(report),
                }
            }
            Err(err) => {
                self.status_message = Some(format!("Error generando zócalo 3D: {err}"));
            }
        }
    }

    /// Restores the original un-based intraoral STL scan for the selected arch.
    pub fn restore_original_mesh_before_base(&mut self, kind: ArchKind) {
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };
        let mut restore_done = false;
        let new_gen = self.seg_generation_counter + 1;
        if let Some(arch) = self.arch_mut(kind)
            && let Some(orig) = arch.original_mesh_before_base.take()
        {
            let bvh = MeshBvh::build(&orig);
            let (handle, has_cols) = LoadedArch::upload_natural_mesh(&wgpu_state, &orig);
            remove_mesh(&wgpu_state, arch.gpu_handle);
            if let Some(rh) = arch.roots_gpu_handle.take() {
                remove_mesh(&wgpu_state, rh);
            }
            arch.generation = new_gen;
            arch.mesh = orig;
            arch.bvh = bvh;
            arch.bvh_dirty = false;
            arch.gpu_handle = handle;
            arch.using_vertex_colors = has_cols;
            arch.showing_fdi_colors = false;
            arch.segmentation = None;
            arch.seg_source = None;
            arch.analysis_overlay = None;
            arch.roots_mesh = None;
            restore_done = true;
        }
        if restore_done {
            self.seg_generation_counter = new_gen;
            match kind {
                ArchKind::Upper => {
                    self.seg_running_upper = false;
                    self.base_report_upper = None;
                    self.sim_upper = None;
                    self.sim_variants_upper.clear();
                    self.active_sim_variant_upper = None;
                }
                ArchKind::Lower => {
                    self.seg_running_lower = false;
                    self.base_report_lower = None;
                    self.sim_lower = None;
                    self.sim_variants_lower.clear();
                    self.active_sim_variant_lower = None;
                }
            }
            if self.pending_sim_after_seg == Some(kind) {
                self.pending_sim_after_seg = None;
            }
            self.sim_playing = false;
            self.sim_progress = 0.0;
            self.undo_3d_stack.clear();
            self.status_message = Some(format!("STL original restaurado ({}).", kind.label()));
        }
    }

    /// Exports the current arch mesh (including generated base) to a binary `.stl` file.
    pub fn export_arch_stl(&mut self, kind: ArchKind, dest: &Path) {
        let Some(arch) = self.arch(kind) else {
            return;
        };
        match save_binary_stl(&arch.mesh, dest) {
            Ok(()) => {
                self.status_message = Some(format!(
                    "STL exportado ({} triángulos): {}",
                    arch.mesh.triangle_count(),
                    dest.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("modelo.stl")
                ));
            }
            Err(err) => {
                self.status_message = Some(format!("Error exportando STL: {err}"));
            }
        }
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
            if let Some(rh) = old.roots_gpu_handle {
                remove_mesh(&wgpu_state, rh);
            }
        }
        match kind {
            ArchKind::Upper => {
                self.seg_running_upper = false;
                self.sim_upper = None;
                self.sim_variants_upper.clear();
                self.active_sim_variant_upper = None;
                self.base_report_upper = None;
                self.arch_curve_pts_upper.clear();
            }
            ArchKind::Lower => {
                self.seg_running_lower = false;
                self.sim_lower = None;
                self.sim_variants_lower.clear();
                self.active_sim_variant_lower = None;
                self.base_report_lower = None;
                self.arch_curve_pts_lower.clear();
            }
        }
        if self.dragging_arch_pt.is_some_and(|(k, _)| k == kind) {
            self.dragging_arch_pt = None;
        }
        if self.pending_sim_after_seg == Some(kind) {
            self.pending_sim_after_seg = None;
        }
        self.occlusogram_enabled = false;
        self.occlusogram_stats_upper = None;
        self.occlusogram_stats_lower = None;
        self.manual_crowns.retain(|(a, _, _, _)| *a != kind);
        self.recompute_from_manual_crowns();
        self.last_vertex_distances = None;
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
        let mut out = Vec::with_capacity(4);
        if let Some(ref u) = self.upper {
            out.push(ArchRenderState {
                handle: u.gpu_handle,
                visible: u.visible,
                alpha: u.alpha,
                color: if u.using_vertex_colors {
                    [1.0, 1.0, 1.0]
                } else {
                    u.color
                },
            });
            if self.sim_show_3d_roots
                && u.visible
                && let Some(rh) = u.roots_gpu_handle
            {
                out.push(ArchRenderState {
                    handle: rh,
                    visible: true,
                    alpha: 0.62,
                    color: [0.94, 0.80, 0.72],
                });
            }
        }
        if let Some(ref l) = self.lower {
            out.push(ArchRenderState {
                handle: l.gpu_handle,
                visible: l.visible,
                alpha: l.alpha,
                color: if l.using_vertex_colors {
                    [1.0, 1.0, 1.0]
                } else {
                    l.color
                },
            });
            if self.sim_show_3d_roots
                && l.visible
                && let Some(rh) = l.roots_gpu_handle
            {
                out.push(ArchRenderState {
                    handle: rh,
                    visible: true,
                    alpha: 0.62,
                    color: [0.85, 0.82, 0.92],
                });
            }
        }
        out
    }

    /// Standard local directory where the optional University of Dundee CC-BY 3D tooth
    /// templates (`.glb`) are cached.
    pub fn default_templates_dir() -> std::path::PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("."))
            .join("OrthoCraft")
            .join("templates")
    }

    /// Downloads all 14 permanent tooth `.glb` templates from the University of Dundee CC-BY
    /// atlas (`sameralseedbth-Dental/dental-3d-models@v1`) in a background thread.
    pub fn start_templates_download(&mut self, ctx: &eframe::egui::Context) {
        if self.templates_dl_rx.is_some() {
            return;
        }
        let dir = Self::default_templates_dir();
        let (tx, rx) = mpsc::channel();
        self.templates_dl_rx = Some(rx);
        self.status_message =
            Some("Descargando Atlas 3D de raíces (14 piezas · University of Dundee CC-BY)…".into());
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res: Result<usize, String> = (|| {
                std::fs::create_dir_all(&dir).map_err(|e| format!("create_dir_all: {e}"))?;
                let mut downloaded = 0usize;
                for fname in orthocraft_core::DUNDEE_ATLAS_FILES {
                    let dest = dir.join(fname);
                    if dest.is_file() && std::fs::metadata(&dest).is_ok_and(|m| m.len() > 10_000) {
                        downloaded += 1;
                        continue;
                    }
                    let url = format!("{}/{fname}", orthocraft_core::DUNDEE_ATLAS_BASE_URL);
                    let resp = ureq::get(&url)
                        .call()
                        .map_err(|e| format!("Error descargando {fname}: {e}"))?;
                    let mut bytes = Vec::new();
                    std::io::Read::read_to_end(&mut resp.into_body().into_reader(), &mut bytes)
                        .map_err(|e| format!("Error leyendo {fname}: {e}"))?;
                    if bytes.len() < 10_000 || &bytes[0..4] != b"glTF" {
                        return Err(format!("Archivo GLB inválido recibido para {fname}"));
                    }
                    let tmp = dir.join(format!("{fname}.tmp"));
                    std::fs::write(&tmp, &bytes)
                        .map_err(|e| format!("Error escribiendo {fname}: {e}"))?;
                    std::fs::rename(&tmp, &dest)
                        .map_err(|e| format!("Error guardando {fname}: {e}"))?;
                    downloaded += 1;
                }
                Ok(downloaded)
            })();
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    pub fn poll_templates_download(&mut self, ctx: &eframe::egui::Context) {
        let Some(ref rx) = self.templates_dl_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(n)) => {
                self.templates_dl_rx = None;
                self.status_message = Some(format!(
                    "✓ Atlas 3D de raíces listo ({n}/14 piezas · University of Dundee CC-BY). Regenera la simulación para ajustar las raíces 3D."
                ));
                ctx.request_repaint();
            }
            Ok(Err(err)) => {
                self.templates_dl_rx = None;
                self.status_message = Some(format!("Error descargando Atlas 3D: {err}"));
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.templates_dl_rx = None;
            }
        }
    }

    pub fn raycast_arch(&self, kind: ArchKind, ray: Ray) -> Option<RaycastHit> {
        let arch = self.arch(kind)?;
        if !arch.visible {
            return None;
        }
        arch.bvh.raycast(&arch.mesh, ray)
    }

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
                self.clear_measurement_links_for(id);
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
                if self.heatmap_enabled {
                    self.refresh_heatmap();
                }
                self.status_message = Some(format!(
                    "Deshecho: alineación en {} revertida",
                    kind.label()
                ));
            }
            UndoAction3D::SegmentationChanged { kind, prev_labels } => {
                let Some(wgpu_state) = self.wgpu_state.clone() else {
                    return;
                };
                let active_pid = self.active_patient_id;
                let crypto = self.vault.as_ref().and_then(|v| v.crypto()).cloned();
                let seg_cache_key = self.arch_seg_cache_key(kind);
                if let Some(arch) = self.arch_mut(kind) {
                    if let Some(labels) = prev_labels {
                        if labels.len() != arch.mesh.triangle_count() {
                            return;
                        }
                        if let Some(pid) = active_pid
                            && let Some(ref key) = seg_cache_key
                        {
                            let _ = orthocraft_vault::save_arch_segmentation_cache(
                                &Self::vault_root_dir(),
                                crypto.as_ref(),
                                pid,
                                key,
                                &labels,
                            );
                        }
                        remove_mesh(&wgpu_state, arch.gpu_handle);
                        let seg = MeshSegmentation::from_triangle_labels(&arch.mesh, labels);
                        let colors = seg.vertex_colors();
                        arch.gpu_handle =
                            upload_mesh_with_colors(&wgpu_state, &arch.mesh, Some(&colors));
                        arch.using_vertex_colors = true;
                        arch.showing_fdi_colors = true;
                        arch.segmentation = Some(seg);
                    } else {
                        remove_mesh(&wgpu_state, arch.gpu_handle);
                        let (h, has_cols) =
                            LoadedArch::upload_natural_mesh(&wgpu_state, &arch.mesh);
                        arch.gpu_handle = h;
                        arch.using_vertex_colors = has_cols;
                        arch.showing_fdi_colors = false;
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
                self.status_message =
                    Some("Deshecho: puntos coronarios anteriores restaurados".into());
            }
        }
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_workspace_resets_case_state_preserving_global_prefs() {
        let mut state = AppState::new(None);
        state.clinic_name = "Clínica Test".into();
        state.doctor_name = "Dr. Test".into();
        state.clinic_logo_path = "/logos/clinica.png".into();
        state
            .ceph_ui
            .custom_defs
            .push(orthocraft_ceph::CustomCephDef {
                name: "Medida Test".into(),
                kind: orthocraft_ceph::CustomMetricKind::DistanceMm,
                landmarks: vec![
                    orthocraft_ceph::LandmarkId::S,
                    orthocraft_ceph::LandmarkId::N,
                ],
                norm: Some((70.0, 3.0)),
            });

        // Populate patient-scoped state
        state.measurements.push(PointMeasurement {
            id: 1,
            label: "M1".into(),
            start: [0.0, 0.0, 0.0],
            end: [10.0, 0.0, 0.0],
        });
        state.occlusogram_enabled = true;
        state.heatmap_enabled = true;
        state.presentation_mode = true;
        state.dicom_ui.cross_tilt_deg = 22.0;
        state.ceph_ui.export_clinical_notes = "Nota temporal".into();
        state
            .ceph_ui
            .image_quality_warnings
            .push("Resolución baja".into());
        state.ceph_ui.vto_plans.push(crate::ceph_ui::NamedVtoPlan {
            name: "Plan A".into(),
            state: crate::ceph_ui::VtoSimState::default(),
        });

        state.clear_workspace();

        assert!(state.measurements.is_empty());
        assert!(!state.occlusogram_enabled);
        assert!(!state.heatmap_enabled);
        assert!(!state.presentation_mode);
        assert_eq!(state.dicom_ui.cross_tilt_deg, 0.0);
        assert!(state.ceph_ui.export_clinical_notes.is_empty());
        assert!(state.ceph_ui.vto_plans.is_empty());
        assert!(state.ceph_ui.image_quality_warnings.is_empty());
        // Global clinician preferences must survive patient reset
        assert_eq!(state.clinic_name, "Clínica Test");
        assert_eq!(state.doctor_name, "Dr. Test");
        assert_eq!(state.clinic_logo_path, "/logos/clinica.png");
        assert_eq!(state.ceph_ui.custom_defs.len(), 1);
    }

    #[test]
    fn occlusogram_and_icp_heatmap_flags_guard_cleanly() {
        let mut state = AppState::new(None);
        state.occlusogram_enabled = true;
        state.heatmap_enabled = true;
        // Without a GPU state both refresh helpers return cleanly without panicking.
        state.refresh_occlusogram();
        state.refresh_heatmap();
        // Verify VTO plan removal index hygiene
        state.ceph_ui.vto_plans.push(crate::ceph_ui::NamedVtoPlan {
            name: "P1".into(),
            state: crate::ceph_ui::VtoSimState::default(),
        });
        state.ceph_ui.vto_plans.push(crate::ceph_ui::NamedVtoPlan {
            name: "P2".into(),
            state: crate::ceph_ui::VtoSimState::default(),
        });
        state.ceph_ui.vto_compare_idx = Some(1);
        state.clear_workspace();
        assert_eq!(state.ceph_ui.vto_compare_idx, None);
    }
}
