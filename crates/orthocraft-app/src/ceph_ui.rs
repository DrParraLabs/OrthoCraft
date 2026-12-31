use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke,
    TextureHandle, TextureOptions, Ui, Vec2,
};
use orthocraft_ceph::{
    ALL_LANDMARKS, CEPHA29_ATTRIBUTION, CEPHA29_INT8_FILENAME, CEPHA29_INT8_URL, CephCalibration,
    CephPanel, CephReport, CephReportHeader, Cepha29OnnxDetector, CustomCephDef, CustomMetricKind,
    DetectorError, LandmarkDetector, LandmarkId, PredictedLandmark, SuperimpositionMode,
    align_trace_to_reference, evaluate_cephalometry, evaluate_custom_metric,
    export_markdown_with_header, export_pdf_bytes_with_header, landmark_from_code,
};

use crate::theme::{
    ACCENT_AMBER, ACCENT_EMERALD, ACCENT_ROSE, ACCENT_TEAL, BORDER_SUBTLE, TEXT_MUTED,
    inspector_section,
};

#[derive(Clone)]
pub struct ProfileOverlayState {
    pub texture: Option<TextureHandle>,
    pub image_size: [usize; 2],
    pub enabled: bool,
    pub opacity: f32,
    pub flip_x: bool,
    /// Scale of the profile photo height relative to the radiograph height (multiplied by `img_h`).
    pub scale: f32,
    /// Offset of the profile photo center from the radiograph center, in radiograph pixels.
    pub offset_px: [f32; 2],
    /// Rotation angle in degrees (clockwise positive).
    pub rotation_deg: f32,
    /// When `true`, dragging pans the profile photo instead of the radiograph.
    pub drag_mode: bool,
    /// Two-point soft-tissue anchor picking mode (`0` = none, `1` = waiting Prn on photo, `2` = waiting Pog' on photo).
    pub pick_step: u8,
    pub photo_prn_px: Option<[f64; 2]>,
    pub photo_pog_px: Option<[f64; 2]>,
    pub status: Option<String>,
}

impl Default for ProfileOverlayState {
    fn default() -> Self {
        Self {
            texture: None,
            image_size: [0, 0],
            enabled: false,
            opacity: 0.45,
            flip_x: false,
            scale: 0.90,
            offset_px: [0.0, 0.0],
            rotation_deg: 0.0,
            drag_mode: false,
            pick_step: 0,
            photo_prn_px: None,
            photo_pog_px: None,
            status: None,
        }
    }
}

impl ProfileOverlayState {
    pub fn reset_transform(&mut self) {
        self.scale = 0.90;
        self.offset_px = [0.0, 0.0];
        self.rotation_deg = 0.0;
        self.flip_x = false;
        self.pick_step = 0;
        self.photo_prn_px = None;
        self.photo_pog_px = None;
        self.status = None;
    }

    pub fn load_from_path(&mut self, ctx: &egui::Context, path: &Path) -> Result<(), String> {
        let bytes = crate::photos_ui::read_image_bytes_supporting_heic(path)?;
        let img = image::load_from_memory(&bytes)
            .map_err(|e| format!("No se pudo decodificar la foto: {e}"))?;
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        let color_img = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
        self.texture =
            Some(ctx.load_texture("ceph_profile_overlay", color_img, TextureOptions::LINEAR));
        self.image_size = [w as usize, h as usize];
        self.enabled = true;
        self.photo_prn_px = None;
        self.photo_pog_px = None;
        self.pick_step = 0;
        self.status = Some("Foto de perfil cargada.".into());
        Ok(())
    }

    pub fn load_from_texture(&mut self, tex: &TextureHandle, size: [usize; 2]) {
        self.texture = Some(tex.clone());
        self.image_size = size;
        self.enabled = true;
        self.photo_prn_px = None;
        self.photo_pog_px = None;
        self.pick_step = 0;
        self.status = Some("Usando foto 'Extraoral Perfil' de la sesión.".into());
    }

    /// Computes exact 2D similarity transform (`scale`, `rotation_deg`, `offset_px`) so
    /// `photo_prn_px → ceph_prn_px` and `photo_pog_px → ceph_pog_px` (respecting `flip_x`).
    pub fn apply_two_point_alignment(
        &mut self,
        ceph_size: [usize; 2],
        ceph_prn: [f64; 2],
        ceph_pog: [f64; 2],
    ) -> bool {
        let (Some(p_prn), Some(p_pog)) = (self.photo_prn_px, self.photo_pog_px) else {
            return false;
        };
        let Some((scale, rot_deg, offset_px)) = compute_two_point_similarity_transform(
            self.image_size,
            ceph_size,
            p_prn,
            p_pog,
            ceph_prn,
            ceph_pog,
            self.flip_x,
        ) else {
            self.status = Some("Puntos demasiado cercanos; marca Prn y Pog' separados.".into());
            return false;
        };
        self.scale = scale;
        self.rotation_deg = rot_deg;
        self.offset_px = offset_px;
        self.pick_step = 0;
        self.status = Some("✓ Perfil alineado con landmarks blandos (Prn / Pog').".into());
        true
    }
}

/// Pure-math 2D similarity transform aligning `(photo_a, photo_b)` onto `(ceph_a, ceph_b)`.
/// Returns `(scale_rel_to_ceph_h, rotation_deg_cw, offset_from_ceph_center_px)`.
pub fn compute_two_point_similarity_transform(
    photo_size: [usize; 2],
    ceph_size: [usize; 2],
    photo_a: [f64; 2],
    photo_b: [f64; 2],
    ceph_a: [f64; 2],
    ceph_b: [f64; 2],
    flip_x: bool,
) -> Option<(f32, f32, [f32; 2])> {
    let pw = photo_size[0].max(1) as f64;
    let ph = photo_size[1].max(1) as f64;
    let cw = ceph_size[0].max(1) as f64;
    let ch = ceph_size[1].max(1) as f64;

    let to_local = |p: [f64; 2]| -> [f64; 2] {
        let x = if flip_x {
            (pw - p[0]) - pw * 0.5
        } else {
            p[0] - pw * 0.5
        };
        [x, p[1] - ph * 0.5]
    };
    let la = to_local(photo_a);
    let lb = to_local(photo_b);
    let pv = [lb[0] - la[0], lb[1] - la[1]];
    let plen = (pv[0] * pv[0] + pv[1] * pv[1]).sqrt();

    let cv = [ceph_b[0] - ceph_a[0], ceph_b[1] - ceph_a[1]];
    let clen = (cv[0] * cv[0] + cv[1] * cv[1]).sqrt();
    if plen < 1.0 || clen < 1.0 {
        return None;
    }

    let abs_scale = clen / plen;
    let rot_rad = cv[1].atan2(cv[0]) - pv[1].atan2(pv[0]);
    let (sr, cr) = rot_rad.sin_cos();

    let rot_a = [la[0] * cr - la[1] * sr, la[0] * sr + la[1] * cr];
    let photo_center_ceph = [
        ceph_a[0] - rot_a[0] * abs_scale,
        ceph_a[1] - rot_a[1] * abs_scale,
    ];
    let offset_px = [
        (photo_center_ceph[0] - cw * 0.5) as f32,
        (photo_center_ceph[1] - ch * 0.5) as f32,
    ];
    let rel_scale = ((ph * abs_scale) / ch).clamp(0.15, 4.0) as f32;
    Some((rel_scale, rot_rad.to_degrees() as f32, offset_px))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CephTool {
    PlaceLandmark,
    CalibrateRuler,
}

#[derive(Clone)]
struct CephUndoSnapshot {
    points: HashMap<LandmarkId, [f64; 2]>,
    confidences: HashMap<LandmarkId, f32>,
    calibration: Option<CephCalibration>,
    calibration_pts: Vec<[f64; 2]>,
}

#[derive(Debug, Clone)]
pub struct NamedVtoPlan {
    pub name: String,
    pub state: VtoSimState,
}

#[derive(Debug, Clone, Copy)]
pub struct VtoSimState {
    pub enabled: bool,
    pub max_ap_mm: f32,
    pub mand_ap_mm: f32,
    pub u1_ap_mm: f32,
    pub l1_ap_mm: f32,
    pub warp_profile_photo: bool,
}

impl Default for VtoSimState {
    fn default() -> Self {
        Self {
            enabled: false,
            max_ap_mm: 0.0,
            mand_ap_mm: 0.0,
            u1_ap_mm: 0.0,
            l1_ap_mm: 0.0,
            warp_profile_photo: true,
        }
    }
}

impl VtoSimState {
    pub fn reset(&mut self) {
        self.max_ap_mm = 0.0;
        self.mand_ap_mm = 0.0;
        self.u1_ap_mm = 0.0;
        self.l1_ap_mm = 0.0;
    }

    pub fn has_displacement(&self) -> bool {
        self.max_ap_mm.abs() > 0.01
            || self.mand_ap_mm.abs() > 0.01
            || self.u1_ap_mm.abs() > 0.01
            || self.l1_ap_mm.abs() > 0.01
    }
}

pub struct CephUiState {
    pub image_name: Option<String>,
    pub image_path: Option<String>,
    pub image_bytes: Option<Vec<u8>>,
    pub image_size: [usize; 2],
    pub texture: Option<TextureHandle>,
    pub points: HashMap<LandmarkId, [f64; 2]>,
    pub confidences: HashMap<LandmarkId, f32>,
    undo_stack: Vec<CephUndoSnapshot>,
    pub active_landmark: Option<LandmarkId>,
    pub dragging_landmark: Option<LandmarkId>,
    pub tool: CephTool,
    pub calibration_pts: Vec<[f64; 2]>,
    pub ruler_known_mm: f64,
    pub calibration: Option<CephCalibration>,
    pub bridge_command: String,
    pub onnx_model_path: String,
    pub download_rx: Option<Receiver<Result<PathBuf, String>>>,
    pub trace_rx: Option<Receiver<Result<Vec<PredictedLandmark>, String>>>,
    pub show_lines: bool,
    pub zoom: f32,
    pub pan: Vec2,
    pub status: Option<String>,
    pub show_xi_warning: bool,
    pub profile_overlay: ProfileOverlayState,
    // Longitudinal ABO superimposition (T0 vs T1)
    pub superimpose_enabled: bool,
    pub superimpose_mode: SuperimpositionMode,
    pub superimpose_visit_id: Option<i64>,
    pub superimpose_label: Option<String>,
    pub superimpose_points: HashMap<LandmarkId, [f64; 2]>,
    pub superimpose_cal: Option<CephCalibration>,
    pub superimpose_load_request: Option<i64>,
    // 2D VTO / STO interactive profile simulation
    pub vto: VtoSimState,
    pub vto_plans: Vec<NamedVtoPlan>,
    pub vto_compare_idx: Option<usize>,
    // Guided step-by-step digitization & 4× point-locator loupe
    pub guided_mode: bool,
    pub guided_panel: Option<CephPanel>,
    pub show_magnifier: bool,
    // Global custom cephalometric analysis wizard (persisted in preferences.json)
    pub custom_defs: Vec<CustomCephDef>,
    pub custom_defs_changed: bool,
    pub draft_custom_name: String,
    pub draft_custom_kind: CustomMetricKind,
    pub draft_custom_pts: [LandmarkId; 4],
    pub draft_custom_has_norm: bool,
    pub draft_custom_mean: f64,
    pub draft_custom_sd: f64,
    // Radiograph image quality check (CephX-style pre-flight warning)
    pub image_quality_warnings: Vec<String>,
    pub quality_warning_dismissed: bool,
    // Composable report configuration (persisted in preferences.json except clinical notes)
    pub export_panels: Vec<(CephPanel, bool)>,
    pub export_include_profilogram: bool,
    pub export_include_custom: bool,
    pub export_clinical_notes: String,
    pub export_prefs_changed: bool,
}

pub fn default_cepha29_model_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("OrthoCraft")
        .join("models")
        .join(CEPHA29_INT8_FILENAME)
}

impl Default for CephUiState {
    fn default() -> Self {
        let default_model = default_cepha29_model_path();
        let onnx_model_path = if default_model.exists() {
            default_model.display().to_string()
        } else {
            String::new()
        };
        Self {
            image_name: None,
            image_path: None,
            image_bytes: None,
            image_size: [0, 0],
            texture: None,
            points: HashMap::new(),
            confidences: HashMap::new(),
            undo_stack: Vec::new(),
            active_landmark: None,
            dragging_landmark: None,
            tool: CephTool::PlaceLandmark,
            calibration_pts: Vec::new(),
            ruler_known_mm: 10.0,
            calibration: None,
            bridge_command: String::new(),
            onnx_model_path,
            download_rx: None,
            trace_rx: None,
            show_lines: true,
            zoom: 1.0,
            pan: Vec2::ZERO,
            status: None,
            show_xi_warning: false,
            profile_overlay: ProfileOverlayState::default(),
            superimpose_enabled: false,
            superimpose_mode: SuperimpositionMode::default(),
            superimpose_visit_id: None,
            superimpose_label: None,
            superimpose_points: HashMap::new(),
            superimpose_cal: None,
            superimpose_load_request: None,
            vto: VtoSimState::default(),
            vto_plans: Vec::new(),
            vto_compare_idx: None,
            guided_mode: false,
            guided_panel: None,
            show_magnifier: true,
            custom_defs: Vec::new(),
            custom_defs_changed: false,
            draft_custom_name: String::new(),
            draft_custom_kind: CustomMetricKind::default(),
            draft_custom_pts: [LandmarkId::S, LandmarkId::N, LandmarkId::A, LandmarkId::B],
            draft_custom_has_norm: false,
            draft_custom_mean: 0.0,
            draft_custom_sd: 2.0,
            image_quality_warnings: Vec::new(),
            quality_warning_dismissed: false,
            export_panels: CephPanel::ALL.into_iter().map(|p| (p, true)).collect(),
            export_include_profilogram: true,
            export_include_custom: true,
            export_clinical_notes: String::new(),
            export_prefs_changed: false,
        }
    }
}

struct LocalBridgeDetector<'a> {
    command: &'a str,
}

impl LandmarkDetector for LocalBridgeDetector<'_> {
    fn detect(
        &self,
        encoded_image: &[u8],
        _image_width: usize,
        _image_height: usize,
    ) -> Result<Vec<PredictedLandmark>, DetectorError> {
        let mut parts = self.command.split_whitespace();
        let prog = parts.next().ok_or_else(|| {
            DetectorError::NotConfigured(
                "Ingresa un comando puente local (ej. python3 script.py)".into(),
            )
        })?;
        let args: Vec<&str> = parts.collect();

        let mut child = Command::new(prog)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| DetectorError::ExecutionFailed(e.to_string()))?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(encoded_image)
                .map_err(|e| DetectorError::ExecutionFailed(e.to_string()))?;
        }

        let output = child
            .wait_with_output()
            .map_err(|e| DetectorError::ExecutionFailed(e.to_string()))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(DetectorError::ExecutionFailed(err.trim().to_string()));
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_bridge_json(&stdout)
    }
}

/// Minimal dependency-free parser for `{"CODE": [x, y], ...}` JSON lines/objects.
fn parse_bridge_json(raw: &str) -> Result<Vec<PredictedLandmark>, DetectorError> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .ok_or_else(|| {
            DetectorError::InvalidOutput("Se esperaba objeto JSON { \"S\": [x, y], ... }".into())
        })?;

    let mut out = Vec::new();
    for entry in inner.split("],") {
        let Some((key_part, val_part)) = entry.split_once(':') else {
            continue;
        };
        let code = key_part.trim().trim_matches('"');
        let Some(id) = landmark_from_code(code) else {
            continue;
        };
        let coords: Vec<f64> = val_part
            .trim()
            .trim_matches(|c| c == '[' || c == ']' || c == ' ')
            .split(',')
            .filter_map(|n| n.trim().parse::<f64>().ok())
            .collect();
        if coords.len() >= 2 {
            let conf = coords.get(2).copied().unwrap_or(0.9) as f32;
            out.push(PredictedLandmark {
                id,
                x_px: coords[0],
                y_px: coords[1],
                confidence: conf,
            });
        }
    }
    if out.is_empty() {
        return Err(DetectorError::InvalidOutput(
            "No se encontraron puntos válidos en la salida".into(),
        ));
    }
    Ok(out)
}

impl CephUiState {
    pub fn clear_image(&mut self) {
        self.image_name = None;
        self.image_path = None;
        self.image_bytes = None;
        self.image_size = [0, 0];
        self.texture = None;
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
        self.image_quality_warnings.clear();
        self.quality_warning_dismissed = false;
    }

    pub fn clear_case(&mut self) {
        self.clear_image();
        self.points.clear();
        self.confidences.clear();
        self.undo_stack.clear();
        self.active_landmark = None;
        self.dragging_landmark = None;
        self.calibration_pts.clear();
        self.calibration = None;
        self.trace_rx = None;
        self.status = None;
        self.show_xi_warning = false;
        self.profile_overlay = ProfileOverlayState::default();
        self.superimpose_enabled = false;
        self.superimpose_mode = SuperimpositionMode::default();
        self.superimpose_visit_id = None;
        self.superimpose_label = None;
        self.superimpose_points.clear();
        self.superimpose_cal = None;
        self.superimpose_load_request = None;
        self.vto = VtoSimState::default();
        self.vto_plans.clear();
        self.vto_compare_idx = None;
        self.export_clinical_notes.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    fn push_undo(&mut self) {
        const MAX_UNDO: usize = 60;
        if self.undo_stack.len() >= MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(CephUndoSnapshot {
            points: self.points.clone(),
            confidences: self.confidences.clone(),
            calibration: self.calibration,
            calibration_pts: self.calibration_pts.clone(),
        });
    }

    pub fn undo(&mut self) {
        if let Some(snap) = self.undo_stack.pop() {
            self.points = snap.points;
            self.confidences = snap.confidences;
            self.calibration = snap.calibration;
            self.calibration_pts = snap.calibration_pts;
            self.dragging_landmark = None;
            self.status = Some("Deshecho (Cefalometría 2D)".into());
        }
    }

    pub fn load_image_from_path(&mut self, ctx: &egui::Context, path: &Path) {
        let raw_bytes = match crate::photos_ui::read_image_bytes_supporting_heic(path) {
            Ok(b) => b,
            Err(err) => {
                self.status = Some(err);
                return;
            }
        };
        self.load_image_from_bytes(ctx, &path.display().to_string(), raw_bytes);
    }

    pub fn load_image_from_bytes(
        &mut self,
        ctx: &egui::Context,
        path_str: &str,
        raw_bytes: Vec<u8>,
    ) {
        self.trace_rx = None;
        match image::load_from_memory(&raw_bytes) {
            Ok(dyn_img) => {
                let rgba = dyn_img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                self.image_quality_warnings =
                    evaluate_radiograph_quality(size[0], size[1], rgba.as_raw());
                self.quality_warning_dismissed = false;
                let color_img = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                let tex = ctx.load_texture("ceph_radiograph", color_img, TextureOptions::LINEAR);
                self.texture = Some(tex);
                self.image_bytes = Some(raw_bytes);
                self.image_size = size;
                self.image_path = Some(path_str.to_string());
                self.image_name = Path::new(path_str)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string);
                self.zoom = 1.0;
                self.pan = Vec2::ZERO;
                self.status = Some(format!(
                    "Telerradiografía cargada en memoria ({}×{} px)",
                    size[0], size[1]
                ));
            }
            Err(err) => {
                self.status = Some(format!("Error al cargar imagen: {err}"));
            }
        }
    }

    pub fn poll_background_tasks(&mut self) {
        if let Some(ref rx) = self.download_rx {
            match rx.try_recv() {
                Ok(res) => {
                    self.download_rx = None;
                    match res {
                        Ok(path) => {
                            self.onnx_model_path = path.display().to_string();
                            self.status =
                                Some("Modelo CEPHA29 descargado y listo para auto-trazar.".into());
                        }
                        Err(err) => {
                            self.status = Some(format!("Error al descargar modelo: {err}"));
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.download_rx = None;
                    self.status = Some("La descarga de CEPHA29 se interrumpió.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(ref rx) = self.trace_rx {
            match rx.try_recv() {
                Ok(res) => {
                    self.trace_rx = None;
                    match res {
                        Ok(preds) => {
                            self.push_undo();
                            let count = preds.len();
                            for p in preds {
                                self.points.insert(p.id, [p.x_px, p.y_px]);
                                self.confidences.insert(p.id, p.confidence);
                            }
                            self.status = Some(format!(
                                "Auto-trazado CEPHA29: {count} puntos detectados. Revisa ★ PT y ★ Xi."
                            ));
                        }
                        Err(err) => {
                            self.status = Some(err);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.trace_rx = None;
                    self.status = Some("El auto-trazado CEPHA29 se interrumpió.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    pub fn start_cepha29_download(&mut self, ctx: &egui::Context) {
        if self.download_rx.is_some() {
            return;
        }
        let dest = default_cepha29_model_path();
        let (tx, rx) = mpsc::channel();
        self.download_rx = Some(rx);
        self.status = Some("Descargando modelo CEPHA29 desde Hugging Face…".into());
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            let res = (|| -> Result<PathBuf, String> {
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                let mut resp = ureq::get(CEPHA29_INT8_URL)
                    .call()
                    .map_err(|e| e.to_string())?;
                let mut reader = resp.body_mut().as_reader();
                let part = dest.with_extension("onnx.part");
                let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
                std::io::copy(&mut reader, &mut file).map_err(|e| e.to_string())?;
                std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
                Ok(dest)
            })();
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    pub fn run_auto_trace(&mut self, ctx: &egui::Context) {
        if self.trace_rx.is_some() {
            return;
        }
        let Some(ref bytes) = self.image_bytes else {
            self.status = Some("Carga primero una telerradiografía PNG/JPG.".into());
            return;
        };

        let model_path = PathBuf::from(self.onnx_model_path.trim());
        if !self.onnx_model_path.trim().is_empty() && model_path.exists() {
            let bytes = bytes.clone();
            let (w, h) = (self.image_size[0], self.image_size[1]);
            let (tx, rx) = mpsc::channel();
            self.trace_rx = Some(rx);
            self.status = Some("Ejecutando auto-trazado CEPHA29 en memoria…".into());
            let ctx = ctx.clone();

            std::thread::spawn(move || {
                let res = orthocraft_core::shared_ort_env().and_then(|env| {
                    Cepha29OnnxDetector::from_file_with_env(&model_path, env)
                        .and_then(|det| det.detect(&bytes, w, h))
                        .map_err(|e| e.to_string())
                });
                let _ = tx.send(res);
                ctx.request_repaint();
            });
        } else if !self.bridge_command.trim().is_empty() {
            let detector = LocalBridgeDetector {
                command: &self.bridge_command,
            };
            match detector.detect(bytes, self.image_size[0], self.image_size[1]) {
                Ok(preds) => {
                    let count = preds.len();
                    for p in preds {
                        self.points.insert(p.id, [p.x_px, p.y_px]);
                        self.confidences.insert(p.id, p.confidence);
                    }
                    self.status = Some(format!(
                        "Auto-trazado: {count} puntos detectados. Revisa ★ PT y ★ Xi."
                    ));
                }
                Err(err) => {
                    self.status = Some(err.to_string());
                }
            }
        } else {
            self.status =
                Some("Descarga el modelo CEPHA29 o selecciona un archivo .onnx local.".into());
        }
    }

    pub fn report(&self) -> CephReport {
        evaluate_cephalometry(&self.points, self.calibration)
    }

    pub fn guided_sequence(&self) -> Vec<LandmarkId> {
        self.guided_panel
            .map(|p| p.required_landmarks().to_vec())
            .unwrap_or_else(|| ALL_LANDMARKS.iter().map(|l| l.id).collect())
    }

    pub fn advance_guided_landmark(&mut self) {
        let seq = self.guided_sequence();
        if seq.is_empty() {
            return;
        }
        let start = self
            .active_landmark
            .and_then(|id| seq.iter().position(|&x| x == id))
            .map_or(0, |idx| (idx + 1) % seq.len());
        for offset in 0..seq.len() {
            let candidate = seq[(start + offset) % seq.len()];
            if !self.points.contains_key(&candidate) {
                self.active_landmark = Some(candidate);
                self.tool = CephTool::PlaceLandmark;
                return;
            }
        }
        self.active_landmark = None;
        self.status = Some("✓ Todos los puntos del análisis seleccionado están trazados.".into());
    }

    pub fn low_confidence_landmarks(&self) -> Vec<(LandmarkId, f32)> {
        let mut out: Vec<(LandmarkId, f32)> = self
            .points
            .keys()
            .filter_map(|&id| {
                let conf = *self.confidences.get(&id)?;
                (conf < 0.55).then_some((id, conf))
            })
            .collect();
        out.sort_by(|a, b| a.1.total_cmp(&b.1));
        out
    }
}

pub fn draw_ceph_side_panel(
    ui: &mut Ui,
    ceph: &mut CephUiState,
    profile_photo: Option<(&TextureHandle, [usize; 2])>,
    saved_visits: &[(i64, String)],
    report_header: &CephReportHeader,
) {
    ceph.poll_background_tasks();
    let report = ceph.report();

    egui::ScrollArea::vertical().show(ui, |ui| {
        // 1. Telerradiografía Lateral (auto-collapsed when loaded)
        let rx_loaded = ceph.texture.is_some();
        let (rx_badge, rx_color) = if rx_loaded {
            ("Cargada", ACCENT_EMERALD)
        } else {
            ("Vacía", TEXT_MUTED)
        };
        inspector_section(
            ui,
            "ceph_sec_image_cal",
            "Telerradiografía Lateral",
            Some((rx_badge, rx_color)),
            !rx_loaded,
            |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Abrir Rx…").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .set_title("Seleccionar telerradiografía (PNG / JPG / HEIC)")
                            .add_filter(
                                "Imágenes",
                                &["png", "jpg", "jpeg", "heic", "heif", "PNG", "JPG", "JPEG", "HEIC", "HEIF"],
                            )
                            .pick_file()
                    {
                        ceph.load_image_from_path(ui.ctx(), &path);
                    }
                });
            },
        );

        // 2. Auto-trazado IA, Calibración & Puntos anatómicos
        let pts_badge = match ceph.calibration {
            Some(cal) => format!(
                "{}/{} · {:.1} px/mm",
                ceph.points.len(),
                ALL_LANDMARKS.len(),
                cal.pixels_per_mm
            ),
            None => format!("{}/{} · Sin cal.", ceph.points.len(), ALL_LANDMARKS.len()),
        };
        inspector_section(
            ui,
            "ceph_sec_points",
            "Auto-trazado IA & Calibración",
            Some((&pts_badge, ACCENT_TEAL)),
            true,
            |ui| {
                // Ruler 2-pt calibration (mm)
                ui.horizontal(|ui| {
                    let cal_active = ceph.tool == CephTool::CalibrateRuler;
                    if ui.selectable_label(cal_active, "Regla 2 pts").clicked() {
                        ceph.tool = if cal_active {
                            CephTool::PlaceLandmark
                        } else {
                            ceph.calibration_pts.clear();
                            CephTool::CalibrateRuler
                        };
                    }
                    ui.label(RichText::new("Longitud:").size(11.0).color(TEXT_MUTED));
                    ui.add(
                        egui::DragValue::new(&mut ceph.ruler_known_mm)
                            .speed(0.5)
                            .range(1.0..=100.0)
                            .suffix(" mm"),
                    );
                });
                if ceph.calibration.is_none() {
                    ui.label(
                        RichText::new("Sin calibrar: solo ángulos (marca 2 puntos en la regla).")
                            .size(10.5)
                            .color(ACCENT_AMBER),
                    );
                }
                ui.separator();
                let model_ready = !ceph.onnx_model_path.trim().is_empty()
                    && Path::new(ceph.onnx_model_path.trim()).exists();
                let downloading = ceph.download_rx.is_some();
                let tracing = ceph.trace_rx.is_some();

                if model_ready {
                    ui.horizontal(|ui| {
                        let btn_label = if tracing { "Trazando…" } else { "Auto-trazar (CEPHA29)" };
                        if ui
                            .add_enabled(ceph.image_bytes.is_some() && !tracing, egui::Button::new(btn_label))
                            .clicked()
                        {
                            ceph.run_auto_trace(ui.ctx());
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.checkbox(&mut ceph.show_lines, "Planos");
                            ui.checkbox(&mut ceph.show_magnifier, "Lupa 4×");
                        });
                    });
                } else {
                    ui.horizontal(|ui| {
                        let dl_label = if downloading { "Descargando…" } else { "Descargar CEPHA29" };
                        if ui.add_enabled(!downloading, egui::Button::new(dl_label)).clicked() {
                            ceph.start_cepha29_download(ui.ctx());
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.checkbox(&mut ceph.show_lines, "Planos");
                            ui.checkbox(&mut ceph.show_magnifier, "Lupa 4×");
                        });
                    });
                }

                // Guided step-by-step tracing selector (filter by analysis)
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut ceph.guided_mode, "Guiado");
                    let cur_guided_lbl = match ceph.guided_panel {
                        None => format!("Todos ({}/{})", ceph.points.len(), ALL_LANDMARKS.len()),
                        Some(p) => {
                            let req = p.required_landmarks();
                            let done = req.iter().filter(|id| ceph.points.contains_key(id)).count();
                            format!("{} ({done}/{})", p.title(), req.len())
                        }
                    };
                    egui::ComboBox::from_id_salt("ceph_guided_panel")
                        .selected_text(cur_guided_lbl)
                        .width(160.0)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(
                                    ceph.guided_panel.is_none(),
                                    format!("Todos ({})", ALL_LANDMARKS.len()),
                                )
                                .clicked()
                            {
                                ceph.guided_panel = None;
                            }
                            for p in CephPanel::ALL {
                                let req = p.required_landmarks();
                                let done = req.iter().filter(|id| ceph.points.contains_key(id)).count();
                                if ui
                                    .selectable_label(
                                        ceph.guided_panel == Some(p),
                                        format!("{} ({done}/{})", p.title(), req.len()),
                                    )
                                    .clicked()
                                {
                                    ceph.guided_panel = Some(p);
                                    if ceph.guided_mode {
                                        ceph.active_landmark = None;
                                        ceph.advance_guided_landmark();
                                    }
                                }
                            }
                        });
                    if ui.small_button("Siguiente →").clicked() {
                        ceph.advance_guided_landmark();
                    }
                });

                let guided_seq = ceph.guided_sequence();
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("ceph_landmark_select")
                        .selected_text(match ceph.active_landmark {
                            Some(id) => {
                                let info = id.info();
                                format!("{} — {}", info.code, info.name)
                            }
                            None => "Seleccionar punto… (navegar)".to_string(),
                        })
                        .width(215.0)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(ceph.active_landmark.is_none(), "Ninguno (solo navegar)")
                                .clicked()
                            {
                                ceph.active_landmark = None;
                            }
                            for id in &guided_seq {
                                let info = id.info();
                                let placed = ceph.points.contains_key(&info.id);
                                let check = if placed { " ✓" } else { "" };
                                let label = format!("{} — {}{check}", info.code, info.name);
                                if ui
                                    .selectable_label(ceph.active_landmark == Some(info.id), label)
                                    .clicked()
                                {
                                    ceph.active_landmark = Some(info.id);
                                    ceph.tool = CephTool::PlaceLandmark;
                                }
                            }
                        });
                    if !ceph.points.is_empty() && ui.small_button("Limpiar").clicked() {
                        ceph.push_undo();
                        ceph.points.clear();
                        ceph.confidences.clear();
                    }
                });

                // Pre-flight radiograph quality alert (resolution / contrast / clipping)
                if !ceph.image_quality_warnings.is_empty() && !ceph.quality_warning_dismissed {
                    ui.add_space(4.0);
                    egui::Frame::NONE
                        .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 24))
                        .stroke(Stroke::new(1.0, ACCENT_AMBER))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("⚠ Calidad de imagen")
                                        .strong()
                                        .size(10.5)
                                        .color(ACCENT_AMBER),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("Ocultar").clicked() {
                                            ceph.quality_warning_dismissed = true;
                                        }
                                    },
                                );
                            });
                            for w in &ceph.image_quality_warnings {
                                ui.label(RichText::new(format!("• {w}")).size(10.0).color(ACCENT_AMBER));
                            }
                        });
                }

                // 2D vector craniofacial schematic + concise anatomical guide for active landmark
                if let Some(active_id) = ceph.active_landmark {
                    let info = active_id.info();
                    let placed_pt = ceph.points.contains_key(&active_id);
                    let conf_opt = ceph.confidences.get(&active_id).copied();
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        draw_landmark_schematic_2d(ui, active_id);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(format!("{} — {}", info.code, info.name))
                                    .strong()
                                    .size(11.0)
                                    .color(ACCENT_AMBER),
                            );
                            ui.label(RichText::new(info.guide).size(10.2).color(ACCENT_TEAL));
                            let status_txt = if placed_pt {
                                if let Some(c) = conf_opt {
                                    format!("✓ Marcado (IA {:.0}%)", c * 100.0)
                                } else {
                                    "✓ Marcado (manual)".to_string()
                                }
                            } else {
                                "Pendiente de marcar en la radiografía".to_string()
                            };
                            ui.label(
                                RichText::new(status_txt)
                                    .size(9.8)
                                    .color(if placed_pt { ACCENT_EMERALD } else { TEXT_MUTED }),
                            );
                        });
                    });
                }

                // Explicit AI low-confidence alert banner with 1-click jump to review with loupe
                let low_conf = ceph.low_confidence_landmarks();
                if !low_conf.is_empty() {
                    ui.add_space(4.0);
                    egui::Frame::NONE
                        .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 24))
                        .stroke(Stroke::new(1.0, ACCENT_AMBER))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "⚠ IA: {} punto(s) de baja confianza — clic para revisar con lupa:",
                                    low_conf.len()
                                ))
                                .size(10.5)
                                .color(ACCENT_AMBER),
                            );
                            ui.horizontal_wrapped(|ui| {
                                for (id, conf) in low_conf {
                                    let lbl = format!("{} ({:.0}%)", id.info().code, conf * 100.0);
                                    if ui
                                        .selectable_label(ceph.active_landmark == Some(id), lbl)
                                        .clicked()
                                    {
                                        ceph.active_landmark = Some(id);
                                        ceph.tool = CephTool::PlaceLandmark;
                                    }
                                }
                            });
                        });
                }

                // Compact quick-picks for Ricketts manual points not predicted by CEPHA29
                let ricketts_manual = [LandmarkId::PT, LandmarkId::Xi, LandmarkId::Ba, LandmarkId::Pm];
                let missing_any = ricketts_manual.iter().any(|id| !ceph.points.contains_key(id));
                if missing_any {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Manuales Ricketts:").size(10.5).color(TEXT_MUTED));
                        for id in ricketts_manual {
                            let placed = ceph.points.contains_key(&id);
                            let txt = if placed {
                                format!("{} ✓", id.info().code)
                            } else {
                                id.info().code.to_string()
                            };
                            if ui.selectable_label(ceph.active_landmark == Some(id), txt).clicked() {
                                ceph.active_landmark = if ceph.active_landmark == Some(id) {
                                    None
                                } else {
                                    Some(id)
                                };
                                ceph.tool = CephTool::PlaceLandmark;
                            }
                        }
                    });
                }

                if let Some(ref msg) = ceph.status {
                    ui.label(RichText::new(msg).size(10.5).color(ACCENT_TEAL));
                }
            },
        );

        // 2b. Profilograma visual (Wigglegram SD)
        inspector_section(
            ui,
            "ceph_profilogram",
            "Profilograma (Desviación Estándar)",
            Some(("±3,5 DE", TEXT_MUTED)),
            false,
            |ui| {
                let rows: Vec<_> = report
                    .metrics
                    .iter()
                    .filter_map(|m| {
                        let val = m.value?;
                        let norm = m.norm?;
                        if norm.sd <= 1e-6 {
                            return None;
                        }
                        let z = ((val - norm.mean) / norm.sd).clamp(-3.5, 3.5) as f32;
                        Some((m.name, z, m.is_within_norm().unwrap_or(true)))
                    })
                    .collect();
                if rows.is_empty() {
                    ui.label(
                        RichText::new("Traza puntos cefalométricos para ver el perfil de desviaciones estándar.")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                } else {
                    let row_h = 18.0;
                    let total_h = rows.len() as f32 * row_h + 18.0;
                    let width = ui.available_width().max(180.0);
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(width, total_h), Sense::hover());
                    let painter = ui.painter_at(rect);
                    let label_w = (width * 0.44).clamp(90.0, 150.0);
                    let plot_l = rect.left() + label_w;
                    let plot_r = rect.right() - 8.0;
                    let plot_w = (plot_r - plot_l).max(60.0);
                    let z_to_x = |z: f32| plot_l + (z + 3.5) / 7.0 * plot_w;

                    // ±1 SD band
                    painter.rect_filled(
                        Rect::from_min_max(
                            Pos2::new(z_to_x(-1.0), rect.top() + 14.0),
                            Pos2::new(z_to_x(1.0), rect.bottom() - 2.0),
                        ),
                        CornerRadius::ZERO,
                        Color32::from_rgba_unmultiplied(16, 185, 129, 32),
                    );
                    for (z, col) in [
                        (-2.0, Color32::from_gray(70)),
                        (0.0, Color32::from_gray(115)),
                        (2.0, Color32::from_gray(70)),
                    ] {
                        let x = z_to_x(z);
                        painter.line_segment(
                            [Pos2::new(x, rect.top() + 14.0), Pos2::new(x, rect.bottom() - 2.0)],
                            Stroke::new(if z == 0.0 { 1.0 } else { 0.7 }, col),
                        );
                        painter.text(
                            Pos2::new(x, rect.top() + 2.0),
                            egui::Align2::CENTER_TOP,
                            format!("{z:+.0}"),
                            FontId::proportional(9.0),
                            TEXT_MUTED,
                        );
                    }
                    let mut prev_pt: Option<Pos2> = None;
                    for (i, (name, z, ok)) in rows.iter().enumerate() {
                        let cy = rect.top() + 14.0 + (i as f32 + 0.5) * row_h;
                        let short: String = name.chars().take(18).collect();
                        painter.text(
                            Pos2::new(rect.left() + 2.0, cy),
                            egui::Align2::LEFT_CENTER,
                            short,
                            FontId::proportional(9.5),
                            TEXT_MUTED,
                        );
                        let p = Pos2::new(z_to_x(*z), cy);
                        if let Some(pp) = prev_pt {
                            painter.line_segment([pp, p], Stroke::new(1.2, ACCENT_TEAL));
                        }
                        prev_pt = Some(p);
                        let col = if *ok { ACCENT_EMERALD } else { ACCENT_ROSE };
                        painter.circle_filled(p, 3.0, col);
                    }
                }
            },
        );

        // 3. Clinical panels (Steiner & Ricketts default open; rest collapsed)
        for panel in CephPanel::ALL {
            let default_open = matches!(panel, CephPanel::Steiner | CephPanel::Ricketts);
            let items: Vec<_> = report.by_panel(panel).collect();
            let measured = items.iter().filter(|m| m.value.is_some()).count();
            let badge = format!("{measured}/{}", items.len());
            inspector_section(
                ui,
                &format!("ceph_panel_{panel:?}"),
                panel.title(),
                Some((&badge, if measured > 0 { ACCENT_EMERALD } else { TEXT_MUTED })),
                default_open,
                |ui| {
                    for m in items {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(m.name).size(11.5));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if let Some(norm) = m.norm {
                                    ui.label(RichText::new(norm.label).size(10.0).color(TEXT_MUTED));
                                }
                                let (txt, color) = match m.value {
                                    Some(v) => {
                                        let c = match m.is_within_norm() {
                                            Some(true) => ACCENT_EMERALD,
                                            Some(false) => ACCENT_ROSE,
                                            None => ACCENT_TEAL,
                                        };
                                        (format!("{v:.1}{}", m.unit), c)
                                    }
                                    None => ("—".to_string(), TEXT_MUTED),
                                };
                                ui.label(RichText::new(txt).strong().size(11.5).color(color));
                            });
                        });
                    }
                },
            );
        }

        // 3b. Mi Análisis Personalizado (Wizard)
        let custom_badge = format!("{}", ceph.custom_defs.len());
        inspector_section(
            ui,
            "ceph_panel_custom",
            "Mi Análisis Personalizado (Wizard)",
            Some((
                &custom_badge,
                if ceph.custom_defs.is_empty() {
                    TEXT_MUTED
                } else {
                    ACCENT_TEAL
                },
            )),
            false,
            |ui| {
                let mut remove_idx = None;
                for (i, def) in ceph.custom_defs.iter().enumerate() {
                    let val = evaluate_custom_metric(def, &ceph.points, ceph.calibration);
                    let unit = def.kind.unit();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&def.name).size(11.5));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button(RichText::new("×").color(ACCENT_ROSE))
                                .clicked()
                            {
                                remove_idx = Some(i);
                            }
                            if let Some((mean, sd)) = def.norm {
                                ui.label(
                                    RichText::new(format!("{mean:.1}±{sd:.1}{unit}"))
                                        .size(10.0)
                                        .color(TEXT_MUTED),
                                );
                            }
                            let (txt, col) = match val {
                                Some(v) => {
                                    let c = match def.norm {
                                        Some((mean, sd)) if (v - mean).abs() <= sd => {
                                            ACCENT_EMERALD
                                        }
                                        Some(_) => ACCENT_ROSE,
                                        None => ACCENT_TEAL,
                                    };
                                    (format!("{v:.1}{unit}"), c)
                                }
                                None => ("—".to_string(), TEXT_MUTED),
                            };
                            ui.label(RichText::new(txt).strong().size(11.5).color(col));
                        });
                    });
                }
                if let Some(i) = remove_idx {
                    ceph.custom_defs.remove(i);
                    ceph.custom_defs_changed = true;
                }
                egui::CollapsingHeader::new(
                    RichText::new("➕ Nueva medida personalizada").size(11.5),
                )
                .id_salt("ceph_custom_wizard_form")
                .default_open(ceph.custom_defs.is_empty())
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Nombre:").size(11.0).color(TEXT_MUTED));
                        ui.add(
                            egui::TextEdit::singleline(&mut ceph.draft_custom_name)
                                .hint_text("Ej. SN–PP, Co–Me…")
                                .desired_width(175.0),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Tipo:").size(11.0).color(TEXT_MUTED));
                        egui::ComboBox::from_id_salt("ceph_custom_kind_combo")
                            .selected_text(ceph.draft_custom_kind.label())
                            .width(195.0)
                            .show_ui(ui, |ui| {
                                for kind in CustomMetricKind::ALL {
                                    ui.selectable_value(
                                        &mut ceph.draft_custom_kind,
                                        kind,
                                        kind.label(),
                                    );
                                }
                            });
                    });
                    let role_labels: &[&str] = match ceph.draft_custom_kind {
                        CustomMetricKind::Angle3Pt => &["Punto A", "Vértice V", "Punto C"],
                        CustomMetricKind::Angle4Pt => {
                            &["Línea 1 (A)", "Línea 1 (B)", "Línea 2 (C)", "Línea 2 (D)"]
                        }
                        CustomMetricKind::PointToLineMm => &["Punto P", "Línea (A)", "Línea (B)"],
                        CustomMetricKind::DistanceMm => &["Punto A", "Punto B"],
                    };
                    for (slot_i, role_lbl) in role_labels.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{role_lbl}:")).size(10.5).color(TEXT_MUTED));
                            let cur = ceph.draft_custom_pts[slot_i];
                            egui::ComboBox::from_id_salt(("ceph_custom_pt_combo", slot_i))
                                .selected_text(format!("{} — {}", cur.info().code, cur.info().name))
                                .width(175.0)
                                .show_ui(ui, |ui| {
                                    for info in ALL_LANDMARKS {
                                        ui.selectable_value(
                                            &mut ceph.draft_custom_pts[slot_i],
                                            info.id,
                                            format!("{} — {}", info.code, info.name),
                                        );
                                    }
                                });
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut ceph.draft_custom_has_norm, "Norma");
                        if ceph.draft_custom_has_norm {
                            ui.add(
                                egui::DragValue::new(&mut ceph.draft_custom_mean)
                                    .speed(0.2)
                                    .prefix("x̄ "),
                            );
                            ui.add(
                                egui::DragValue::new(&mut ceph.draft_custom_sd)
                                    .speed(0.1)
                                    .range(0.1..=50.0)
                                    .prefix("± "),
                            );
                        }
                    });
                    let can_add = !ceph.draft_custom_name.trim().is_empty();
                    if ui
                        .add_enabled(can_add, egui::Button::new("Agregar medida").small())
                        .clicked()
                    {
                        let arity = ceph.draft_custom_kind.arity();
                        let def = CustomCephDef {
                            name: ceph.draft_custom_name.trim().to_string(),
                            kind: ceph.draft_custom_kind,
                            landmarks: ceph.draft_custom_pts[..arity].to_vec(),
                            norm: ceph
                                .draft_custom_has_norm
                                .then_some((ceph.draft_custom_mean, ceph.draft_custom_sd.max(0.1))),
                        };
                        ceph.custom_defs.push(def);
                        ceph.draft_custom_name.clear();
                        ceph.custom_defs_changed = true;
                        ceph.status = Some("Medida personalizada guardada en preferencias.".into());
                    }
                });
            },
        );

        // 4. Export Markdown / PDF (Composable report builder)
        inspector_section(
            ui,
            "ceph_sec_export",
            "Exportar Informe",
            Some(("MD · PDF", TEXT_MUTED)),
            false,
            |ui| {
                egui::CollapsingHeader::new(
                    RichText::new("Componer bloques del informe").size(11.5),
                )
                .id_salt("ceph_export_composer")
                .default_open(false)
                .show(ui, |ui| {
                    let mut move_swap: Option<(usize, usize)> = None;
                    let len = ceph.export_panels.len();
                    for idx in 0..len {
                        let (panel, ref mut enabled) = ceph.export_panels[idx];
                        ui.horizontal(|ui| {
                            if ui.checkbox(enabled, panel.title()).changed() {
                                ceph.export_prefs_changed = true;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add_enabled(idx + 1 < len, egui::Button::new("↓").small())
                                        .clicked()
                                    {
                                        move_swap = Some((idx, idx + 1));
                                    }
                                    if ui
                                        .add_enabled(idx > 0, egui::Button::new("↑").small())
                                        .clicked()
                                    {
                                        move_swap = Some((idx, idx - 1));
                                    }
                                },
                            );
                        });
                    }
                    if let Some((a, b)) = move_swap {
                        ceph.export_panels.swap(a, b);
                        ceph.export_prefs_changed = true;
                    }
                    ui.separator();
                    if ui
                        .checkbox(
                            &mut ceph.export_include_profilogram,
                            "Incluir Profilograma gráfico (DE)",
                        )
                        .changed()
                    {
                        ceph.export_prefs_changed = true;
                    }
                    if ui
                        .checkbox(
                            &mut ceph.export_include_custom,
                            "Incluir Mi Análisis Personalizado",
                        )
                        .changed()
                    {
                        ceph.export_prefs_changed = true;
                    }
                    ui.add_space(3.0);
                    ui.add(
                        egui::TextEdit::multiline(&mut ceph.export_clinical_notes)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .hint_text("Notas clínicas / diagnóstico para el informe (opcional)…"),
                    );
                });
                ui.add_space(4.0);
                if ceph.show_xi_warning {
                    ui.label(
                        RichText::new("Falta marcar Xi (necesario para Altura facial inf. y Arco mandibular). Pulsa de nuevo para exportar igual.")
                            .size(10.5)
                            .color(ACCENT_AMBER),
                    );
                }
                let has_any_block = ceph.export_panels.iter().any(|&(_, en)| en)
                    || ceph.export_include_profilogram
                    || (ceph.export_include_custom && !ceph.custom_defs.is_empty())
                    || !ceph.export_clinical_notes.trim().is_empty();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(has_any_block, egui::Button::new("Markdown (.md)…"))
                        .clicked()
                    {
                        if !ceph.points.contains_key(&LandmarkId::Xi) && !ceph.show_xi_warning {
                            ceph.show_xi_warning = true;
                            ceph.active_landmark = Some(LandmarkId::Xi);
                        } else {
                            ceph.show_xi_warning = false;
                            if let Some(path) = rfd::FileDialog::new()
                                .set_file_name("informe_cefalometrico.md")
                                .add_filter("Markdown", &["md"])
                                .save_file()
                            {
                                let md = export_markdown_with_header(
                                    &report,
                                    ceph.calibration,
                                    Some(report_header),
                                );
                                match std::fs::write(&path, md) {
                                    Ok(()) => {
                                        ceph.status = Some("Informe Markdown exportado.".into());
                                    }
                                    Err(err) => {
                                        ceph.status =
                                            Some(format!("Error exportando Markdown: {err}"));
                                    }
                                }
                            }
                        }
                    }
                    if ui
                        .add_enabled(has_any_block, egui::Button::new("PDF (.pdf)…"))
                        .clicked()
                    {
                        if !ceph.points.contains_key(&LandmarkId::Xi) && !ceph.show_xi_warning {
                            ceph.show_xi_warning = true;
                            ceph.active_landmark = Some(LandmarkId::Xi);
                        } else {
                            ceph.show_xi_warning = false;
                            if let Some(path) = rfd::FileDialog::new()
                                .set_file_name("informe_cefalometrico.pdf")
                                .add_filter("PDF", &["pdf"])
                                .save_file()
                            {
                                let pdf = export_pdf_bytes_with_header(
                                    &report,
                                    ceph.calibration,
                                    Some(report_header),
                                );
                                match std::fs::write(&path, pdf) {
                                    Ok(()) => {
                                        ceph.status = Some("Informe PDF exportado.".into());
                                    }
                                    Err(err) => {
                                        ceph.status = Some(format!("Error exportando PDF: {err}"));
                                    }
                                }
                            }
                        }
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new(CEPHA29_ATTRIBUTION).size(9.5).color(TEXT_MUTED));
            },
        );

        // 5. Superposición Longitudinal ABO (T0 vs T1)
        let sup_badge = if ceph.superimpose_enabled && !ceph.superimpose_points.is_empty() {
            Some(("T0 activo", ACCENT_AMBER))
        } else {
            None
        };
        inspector_section(
            ui,
            "ceph_superimpose",
            "Superposición Longitudinal (ABO)",
            sup_badge,
            false,
            |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Plano:").size(11.0).color(TEXT_MUTED));
                    egui::ComboBox::from_id_salt("ceph_sup_plane_combo")
                        .selected_text(ceph.superimpose_mode.label())
                        .width(175.0)
                        .show_ui(ui, |ui| {
                            for mode in SuperimpositionMode::ALL {
                                ui.selectable_value(
                                    &mut ceph.superimpose_mode,
                                    mode,
                                    mode.label(),
                                );
                            }
                        });
                });
                if !saved_visits.is_empty() {
                    let sel_lbl = ceph
                        .superimpose_visit_id
                        .and_then(|vid| saved_visits.iter().find(|(id, _)| *id == vid))
                        .map(|(_, l)| l.as_str())
                        .unwrap_or("Elegir visita guardada…");
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("T0 visita:").size(11.0).color(TEXT_MUTED));
                        egui::ComboBox::from_id_salt("ceph_sup_visit_combo")
                            .selected_text(sel_lbl)
                            .width(165.0)
                            .show_ui(ui, |ui| {
                                for (vid, label) in saved_visits {
                                    if ui
                                        .selectable_label(
                                            ceph.superimpose_visit_id == Some(*vid),
                                            label,
                                        )
                                        .clicked()
                                    {
                                        ceph.superimpose_load_request = Some(*vid);
                                    }
                                }
                            });
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            !ceph.points.is_empty(),
                            egui::Button::new("Fijar trazado actual como T0").small(),
                        )
                        .clicked()
                    {
                        ceph.superimpose_visit_id = None;
                        ceph.superimpose_label = Some("T0 fijado manualmente".into());
                        ceph.superimpose_points = ceph.points.clone();
                        ceph.superimpose_cal = ceph.calibration;
                        ceph.superimpose_enabled = true;
                        ceph.status = Some("Trazado T0 fijado para superposición ABO.".into());
                    }
                    if !ceph.superimpose_points.is_empty()
                        && ui
                            .small_button(RichText::new("Limpiar T0").color(ACCENT_ROSE))
                            .clicked()
                    {
                        ceph.superimpose_enabled = false;
                        ceph.superimpose_visit_id = None;
                        ceph.superimpose_label = None;
                        ceph.superimpose_points.clear();
                        ceph.superimpose_cal = None;
                    }
                });
                if !ceph.superimpose_points.is_empty() {
                    ui.checkbox(&mut ceph.superimpose_enabled, "Mostrar trazado T0 (ámbar)");
                    if let Some(ref lbl) = ceph.superimpose_label {
                        ui.label(
                            RichText::new(format!("Ref. T0: {lbl}"))
                                .size(10.0)
                                .color(ACCENT_AMBER),
                        );
                    }
                    let t0_report =
                        evaluate_cephalometry(&ceph.superimpose_points, ceph.superimpose_cal);
                    let delta_keys = ["SNA", "SNB", "ANB", "U1–NA (°)", "L1–NB (°)"];
                    ui.separator();
                    ui.label(
                        RichText::new("Cambios T1 − T0")
                            .strong()
                            .size(11.0)
                            .color(ACCENT_TEAL),
                    );
                    for key in delta_keys {
                        let v1 = report.metrics.iter().find(|m| m.name == key).and_then(|m| m.value);
                        let v0 = t0_report.metrics.iter().find(|m| m.name == key).and_then(|m| m.value);
                        if let (Some(a1), Some(a0)) = (v1, v0) {
                            let diff = a1 - a0;
                            ui.label(
                                RichText::new(format!(
                                    "Δ{key}: {diff:+.1}°  ({a0:.1}° → {a1:.1}°)"
                                ))
                                .size(10.5)
                                .color(TEXT_MUTED),
                            );
                        }
                    }
                }
            },
        );

        // 6. Simulador VTO / STO 2D (Perfil)
        let vto_badge = if ceph.vto.enabled {
            Some(("Activo", ACCENT_EMERALD))
        } else {
            None
        };
        inspector_section(
            ui,
            "ceph_vto",
            "Simulador VTO / STO 2D (Perfil)",
            vto_badge,
            false,
            |ui| {
                ui.checkbox(&mut ceph.vto.enabled, "Activar simulación VTO 2D");
                ui.add(
                    egui::Slider::new(&mut ceph.vto.max_ap_mm, -8.0..=8.0)
                        .text("Maxilar AP")
                        .suffix(" mm"),
                );
                ui.add(
                    egui::Slider::new(&mut ceph.vto.mand_ap_mm, -10.0..=10.0)
                        .text("Mandíbula AP")
                        .suffix(" mm"),
                );
                ui.add(
                    egui::Slider::new(&mut ceph.vto.u1_ap_mm, -6.0..=6.0)
                        .text("Inc. sup. (U1)")
                        .suffix(" mm"),
                );
                ui.add(
                    egui::Slider::new(&mut ceph.vto.l1_ap_mm, -6.0..=6.0)
                        .text("Inc. inf. (L1)")
                        .suffix(" mm"),
                );
                ui.horizontal(|ui| {
                    ui.checkbox(&mut ceph.vto.warp_profile_photo, "Deformar foto de perfil");
                    if ui.small_button("Reset").clicked() {
                        ceph.vto.reset();
                    }
                    if ui
                        .add_enabled(
                            ceph.vto_plans.len() < 4,
                            egui::Button::new("+ Guardar plan").small(),
                        )
                        .clicked()
                    {
                        let letter = (b'A' + (ceph.vto_plans.len() as u8)) as char;
                        ceph.vto.enabled = true;
                        ceph.vto_plans.push(NamedVtoPlan {
                            name: format!("Plan {letter}"),
                            state: ceph.vto,
                        });
                    }
                });
                if !ceph.vto_plans.is_empty() {
                    let mut load_idx = None;
                    let mut rm_idx = None;
                    ui.separator();
                    for (i, plan) in ceph.vto_plans.iter().enumerate() {
                        ui.horizontal_wrapped(|ui| {
                            if ui.small_button(&plan.name).clicked() {
                                load_idx = Some(i);
                            }
                            let is_cmp = ceph.vto_compare_idx == Some(i);
                            if ui.selectable_label(is_cmp, "Comparar").clicked() {
                                ceph.vto_compare_idx = if is_cmp { None } else { Some(i) };
                            }
                            ui.label(
                                RichText::new(format!(
                                    "Mx{:+.1} Md{:+.1} U1{:+.1} L1{:+.1}",
                                    plan.state.max_ap_mm,
                                    plan.state.mand_ap_mm,
                                    plan.state.u1_ap_mm,
                                    plan.state.l1_ap_mm
                                ))
                                .size(9.5)
                                .color(TEXT_MUTED),
                            );
                            if ui
                                .small_button(RichText::new("×").color(ACCENT_ROSE))
                                .clicked()
                            {
                                rm_idx = Some(i);
                            }
                        });
                    }
                    if let Some(i) = load_idx
                        && let Some(p) = ceph.vto_plans.get(i)
                    {
                        ceph.vto = p.state;
                        ceph.vto.enabled = true;
                    }
                    if let Some(i) = rm_idx {
                        ceph.vto_plans.remove(i);
                        if ceph.vto_compare_idx == Some(i) {
                            ceph.vto_compare_idx = None;
                        } else if let Some(ci) = ceph.vto_compare_idx
                            && ci > i
                        {
                            ceph.vto_compare_idx = Some(ci - 1);
                        }
                    }
                }
                ui.label(
                    RichText::new(
                        "⚠ Simulación educativa ilustrativa basada en proporciones medias de tejido blando; no predice resultados quirúrgicos u ortodóncicos reales.",
                    )
                    .size(10.0)
                    .color(ACCENT_AMBER),
                );
            },
        );

        let ov_badge = if ceph.profile_overlay.enabled && ceph.profile_overlay.texture.is_some() {
            Some(("Activo", ACCENT_EMERALD))
        } else {
            None
        };
        inspector_section(
            ui,
            "ceph_profile_overlay",
            "Superposición Foto de Perfil (Tejido Blando)",
            ov_badge,
            false,
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    if let Some((tex, sz)) = profile_photo
                        && ui.small_button("Usar foto de Perfil").clicked()
                    {
                        ceph.profile_overlay.load_from_texture(tex, sz);
                    }
                    if ui.small_button("Cargar otra…").clicked()
                        && let Some(file) = rfd::FileDialog::new()
                            .set_title("Seleccionar fotografía de perfil lateral")
                            .add_filter("Imágenes", &["png", "jpg", "jpeg", "heic", "heif"])
                            .pick_file()
                        && let Err(err) = ceph.profile_overlay.load_from_path(ui.ctx(), &file)
                    {
                        ceph.profile_overlay.status = Some(err);
                    }
                    if ceph.profile_overlay.texture.is_some()
                        && ui
                            .small_button(RichText::new("Quitar").color(ACCENT_ROSE))
                            .clicked()
                    {
                        ceph.profile_overlay = ProfileOverlayState::default();
                    }
                });
                if profile_photo.is_none() && ceph.profile_overlay.texture.is_none() {
                    ui.label(
                        RichText::new(
                            "Tip: carga 'Extraoral Perfil' en Fotografías para usarla con 1 clic.",
                        )
                        .size(10.0)
                        .color(TEXT_MUTED),
                    );
                }

                if ceph.profile_overlay.texture.is_some() {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut ceph.profile_overlay.enabled, "Mostrar");
                        let flip_changed = ui
                            .checkbox(&mut ceph.profile_overlay.flip_x, "Espejar")
                            .changed();
                        ui.checkbox(&mut ceph.profile_overlay.drag_mode, "Arrastrar foto");
                        if flip_changed
                            && ceph.profile_overlay.photo_prn_px.is_some()
                            && ceph.profile_overlay.photo_pog_px.is_some()
                            && let (Some(&c_prn), Some(&c_pog)) = (
                                ceph.points.get(&LandmarkId::Prn),
                                ceph.points.get(&LandmarkId::PogSoft),
                            )
                        {
                            ceph.profile_overlay.apply_two_point_alignment(
                                ceph.image_size,
                                c_prn,
                                c_pog,
                            );
                        }
                    });
                    ui.add(
                        egui::Slider::new(&mut ceph.profile_overlay.opacity, 0.05..=1.0)
                            .text("Opacidad"),
                    );
                    ui.add(
                        egui::Slider::new(&mut ceph.profile_overlay.scale, 0.2..=2.5)
                            .text("Escala"),
                    );
                    ui.add(
                        egui::Slider::new(&mut ceph.profile_overlay.rotation_deg, -45.0..=45.0)
                            .text("Rotación")
                            .suffix("°"),
                    );
                    let has_soft = ceph.points.contains_key(&LandmarkId::Prn)
                        && ceph.points.contains_key(&LandmarkId::PogSoft);
                    ui.horizontal(|ui| {
                        let pick_label = match ceph.profile_overlay.pick_step {
                            1 => "Clic en Prn (nariz)…",
                            2 => "Clic en Pog' (mentón)…",
                            _ => "Alinear con Prn / Pog'",
                        };
                        if ui
                            .add_enabled(
                                has_soft && ceph.profile_overlay.enabled,
                                egui::Button::new(pick_label),
                            )
                            .on_hover_text(
                                "Marca Pronasal (Prn) y Pogonion blando (Pog') sobre la foto para encajarla con los landmarks de la RX",
                            )
                            .clicked()
                        {
                            ceph.profile_overlay.pick_step = 1;
                            ceph.profile_overlay.photo_prn_px = None;
                            ceph.profile_overlay.photo_pog_px = None;
                        }
                        if ui.small_button("Reset").clicked() {
                            ceph.profile_overlay.reset_transform();
                        }
                    });
                    if !has_soft {
                        ui.label(
                            RichText::new(
                                "Traza primero Prn y Pog' en la RX (o ejecuta CEPHA29) para alineación automática de tejido blando.",
                            )
                            .size(10.0)
                            .color(ACCENT_AMBER),
                        );
                    }
                    if let Some(ref st) = ceph.profile_overlay.status {
                        let col = if st.starts_with('✓') {
                            ACCENT_EMERALD
                        } else {
                            TEXT_MUTED
                        };
                        ui.label(RichText::new(st).size(10.0).color(col));
                    }
                }
            },
        );
    });
}

pub fn draw_ceph_workspace(ui: &mut Ui, ceph: &mut CephUiState) {
    let rect = ui.available_rect_before_wrap();
    let response = ui.allocate_rect(rect, Sense::click_and_drag());

    // Handle dropped PNG/JPG radiograph
    let dropped = ui.ctx().input(|i| i.raw.dropped_files.clone());
    for file in dropped {
        let path = file.path();
        let is_img = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "heic" | "heif"
            )
        });
        if is_img {
            ceph.load_image_from_path(ui.ctx(), path);
        }
    }

    let Some(tex_id) = ceph.texture.as_ref().map(|t| t.id()) else {
        egui::Area::new(egui::Id::unique("ceph_empty"))
            .fixed_pos(rect.center() - Vec2::new(190.0, 80.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(20, 23, 29, 230))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::same(20))
                    .show(ui, |ui| {
                        ui.set_width(350.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("Sin telerradiografía cargada")
                                    .strong()
                                    .size(15.5)
                                    .color(Color32::WHITE),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(
                                    "Arrastra una imagen PNG/JPG aquí o pulsa 'Abrir Rx…' en el panel derecho. Procesamiento 100% en memoria.",
                                )
                                .size(12.0)
                                .color(TEXT_MUTED),
                            );
                        });
                    });
            });
        return;
    };

    let img_w = ceph.image_size[0].max(1) as f32;
    let img_h = ceph.image_size[1].max(1) as f32;
    let fit_scale = (rect.width() / img_w).min(rect.height() / img_h) * 0.94 * ceph.zoom;
    let draw_size = Vec2::new(img_w * fit_scale, img_h * fit_scale);
    let img_rect = Rect::from_center_size(rect.center() + ceph.pan, draw_size);

    // Hit-test existing landmarks in screen space (12 px radius)
    fn find_landmark_near(
        points: &HashMap<LandmarkId, [f64; 2]>,
        img_min: Pos2,
        fit_scale: f32,
        screen_pos: Pos2,
    ) -> Option<LandmarkId> {
        points
            .iter()
            .filter_map(|(&id, pt)| {
                let sp = Pos2::new(
                    img_min.x + (pt[0] as f32) * fit_scale,
                    img_min.y + (pt[1] as f32) * fit_scale,
                );
                let d = sp.distance(screen_pos);
                (d <= 12.0).then_some((id, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    // Organic trackpad & mouse navigation:
    // - Pinch-to-zoom (trackpad) or Cmd/Ctrl + scroll -> zoom anchored at cursor
    // - Two-finger scroll (all directions) -> smooth pan
    // - Dragging on a landmark (incl. macOS 3-finger drag) -> moves ONLY that landmark
    // - Dragging elsewhere -> pans the radiograph
    let (pinch_zoom, scroll_delta, cmd_or_ctrl, pointer_pos, primary_down, primary_pressed) = ui
        .input(|i| {
            (
                i.zoom_delta(),
                i.smooth_scroll_delta,
                i.modifiers.command || i.modifiers.ctrl,
                i.pointer.hover_pos(),
                i.pointer.primary_down(),
                i.pointer.primary_pressed(),
            )
        });

    if response.hovered() {
        let mut zoom_factor = 1.0f32;
        if (pinch_zoom - 1.0).abs() > 1e-4 {
            zoom_factor *= pinch_zoom;
        }
        if cmd_or_ctrl && scroll_delta.y.abs() > 0.0 {
            zoom_factor *= (scroll_delta.y * 0.003).exp();
        } else if !cmd_or_ctrl && scroll_delta.length_sq() > 0.0 {
            ceph.pan += scroll_delta;
        }

        if (zoom_factor - 1.0).abs() > 1e-4 {
            let old_zoom = ceph.zoom;
            let new_zoom = (old_zoom * zoom_factor).clamp(0.2, 12.0);
            let ratio = new_zoom / old_zoom;
            if let Some(cursor) = pointer_pos {
                let rel = cursor - (rect.center() + ceph.pan);
                ceph.pan -= rel * (ratio - 1.0);
            }
            ceph.zoom = new_zoom;
        }
    }

    // Start dragging a landmark if primary press (or 3-finger drag) begins on it (when not calibrating ruler)
    if primary_pressed
        && ceph.tool != CephTool::CalibrateRuler
        && response.hovered()
        && let Some(pos) = pointer_pos
        && let Some(hit_id) = find_landmark_near(&ceph.points, img_rect.min, fit_scale, pos)
    {
        ceph.push_undo();
        ceph.dragging_landmark = Some(hit_id);
        ceph.active_landmark = Some(hit_id);
        ceph.tool = CephTool::PlaceLandmark;
    }

    if !primary_down {
        ceph.dragging_landmark = None;
    }

    // Recompute img_rect in case zoom/pan changed above
    let fit_scale = (rect.width() / img_w).min(rect.height() / img_h) * 0.94 * ceph.zoom;
    let draw_size = Vec2::new(img_w * fit_scale, img_h * fit_scale);
    let img_rect = Rect::from_center_size(rect.center() + ceph.pan, draw_size);

    if let Some(drag_id) = ceph.dragging_landmark {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        let pointer_moved = ui.input(|i| i.pointer.delta().length_sq() > 0.0);
        if pointer_moved && let Some(pos) = pointer_pos {
            let px_x = ((pos.x - img_rect.min.x) / fit_scale) as f64;
            let px_y = ((pos.y - img_rect.min.y) / fit_scale) as f64;
            ceph.points.insert(drag_id, [px_x, px_y]);
            ceph.confidences.insert(drag_id, 1.0);
            ceph.status = Some(format!(
                "Moviendo {} ({px_x:.0}, {px_y:.0} px)",
                drag_id.info().code
            ));
        }
    } else {
        if response.hovered()
            && let Some(pos) = pointer_pos
            && find_landmark_near(&ceph.points, img_rect.min, fit_scale, pos).is_some()
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }

        if response.dragged_by(egui::PointerButton::Primary)
            || response.dragged_by(egui::PointerButton::Secondary)
            || response.dragged_by(egui::PointerButton::Middle)
        {
            if ceph.profile_overlay.enabled
                && ceph.profile_overlay.drag_mode
                && ceph.profile_overlay.texture.is_some()
                && ceph.profile_overlay.pick_step == 0
                && response.dragged_by(egui::PointerButton::Primary)
            {
                let d = response.drag_delta();
                ceph.profile_overlay.offset_px[0] += d.x / fit_scale;
                ceph.profile_overlay.offset_px[1] += d.y / fit_scale;
            } else {
                ceph.pan += response.drag_delta();
            }
        }
    }

    // Re-evaluate img_rect after possible pan
    let img_rect = Rect::from_center_size(rect.center() + ceph.pan, draw_size);
    let to_screen = |pt: [f64; 2]| -> Pos2 {
        Pos2::new(
            img_rect.min.x + (pt[0] as f32) * fit_scale,
            img_rect.min.y + (pt[1] as f32) * fit_scale,
        )
    };

    let painter = ui.painter_at(rect);
    painter.image(
        tex_id,
        img_rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );

    // Optional soft-tissue profile photo overlay (rotated/scaled/flipped GPU quad)
    let overlay_transform = if ceph.profile_overlay.enabled
        && let Some(ref ov_tex) = ceph.profile_overlay.texture
    {
        let pw = ceph.profile_overlay.image_size[0].max(1) as f32;
        let ph = ceph.profile_overlay.image_size[1].max(1) as f32;
        let abs_scale = (img_h * ceph.profile_overlay.scale) / ph;
        let draw_s = abs_scale * fit_scale;
        let rot = ceph.profile_overlay.rotation_deg.to_radians();
        let (sr, cr) = rot.sin_cos();
        let center_ceph = [
            img_w * 0.5 + ceph.profile_overlay.offset_px[0],
            img_h * 0.5 + ceph.profile_overlay.offset_px[1],
        ];
        let center_scr = to_screen([center_ceph[0] as f64, center_ceph[1] as f64]);
        let hw = pw * 0.5 * draw_s;
        let hh = ph * 0.5 * draw_s;
        let rot_pt = |lx: f32, ly: f32| -> Pos2 {
            Pos2::new(
                center_scr.x + lx * cr - ly * sr,
                center_scr.y + lx * sr + ly * cr,
            )
        };
        let (u0, u1) = if ceph.profile_overlay.flip_x {
            (1.0, 0.0)
        } else {
            (0.0, 1.0)
        };
        let alpha = (ceph.profile_overlay.opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        let tint = Color32::from_rgba_unmultiplied(255, 255, 255, alpha);
        let mut mesh = egui::Mesh::with_texture(ov_tex.id());
        let px_per_mm = ceph
            .calibration
            .map(|c| c.pixels_per_mm as f32)
            .unwrap_or_else(|| (img_h / 160.0).max(1.0));
        let do_warp =
            ceph.vto.enabled && ceph.vto.warp_profile_photo && ceph.vto.has_displacement();
        if do_warp {
            let face_dir: f32 = if let (Some(prn), Some(n)) = (
                ceph.points.get(&LandmarkId::Prn),
                ceph.points.get(&LandmarkId::N),
            ) {
                if prn[0] < n[0] { -1.0 } else { 1.0 }
            } else {
                1.0
            };
            // Approximate normalized facial anchor heights in photo space
            let sn_ref = ceph.points.get(&LandmarkId::Sn).copied();
            let ul_ref = ceph.points.get(&LandmarkId::UL).copied();
            let ll_ref = ceph.points.get(&LandmarkId::LL).copied();
            let pog_ref = ceph.points.get(&LandmarkId::PogSoft).copied();
            let disp_px = |ceph_x: f32, ceph_y: f32| -> f32 {
                let mut total_mm = 0.0f32;
                let gauss_y = |ref_pt: Option<[f64; 2]>, fallback_yf: f32, sigma_mm: f32| -> f32 {
                    let ry = ref_pt.map(|p| p[1] as f32).unwrap_or(img_h * fallback_yf);
                    let dy_mm = (ceph_y - ry) / px_per_mm;
                    (-0.5 * (dy_mm / sigma_mm).powi(2)).exp()
                };
                total_mm += ceph.vto.max_ap_mm * 0.55 * gauss_y(sn_ref, 0.45, 16.0);
                total_mm += ceph.vto.u1_ap_mm * 0.65 * gauss_y(ul_ref, 0.52, 12.0);
                total_mm += ceph.vto.l1_ap_mm * 0.65 * gauss_y(ll_ref, 0.59, 12.0);
                total_mm += ceph.vto.mand_ap_mm * 0.85 * gauss_y(pog_ref, 0.68, 18.0);
                // Smoothly attenuate behind mid-face so ear/back of head stays fixed
                let mid_x = ceph
                    .points
                    .get(&LandmarkId::S)
                    .map(|p| p[0] as f32)
                    .unwrap_or(img_w * 0.5);
                let anterior_t = (((ceph_x - mid_x) * face_dir) / (img_w * 0.20)).clamp(0.0, 1.0);
                let smooth = anterior_t * anterior_t * (3.0 - 2.0 * anterior_t);
                face_dir * total_mm * px_per_mm * smooth
            };
            const GX: usize = 24;
            const GY: usize = 16;
            for gy in 0..=GY {
                let ty = gy as f32 / GY as f32;
                let ly = -hh + ty * (2.0 * hh);
                for gx in 0..=GX {
                    let tx = gx as f32 / GX as f32;
                    let lx = -hw + tx * (2.0 * hw);
                    let mut p = rot_pt(lx, ly);
                    let cx = (p.x - img_rect.min.x) / fit_scale;
                    let cy = (p.y - img_rect.min.y) / fit_scale;
                    p.x += disp_px(cx, cy) * fit_scale;
                    let u = u0 + (u1 - u0) * tx;
                    mesh.vertices.push(egui::epaint::Vertex {
                        pos: p,
                        uv: Pos2::new(u, ty),
                        color: tint,
                    });
                }
            }
            let stride = (GX + 1) as u32;
            for gy in 0..GY as u32 {
                for gx in 0..GX as u32 {
                    let i0 = gy * stride + gx;
                    let i1 = i0 + 1;
                    let i2 = i0 + stride + 1;
                    let i3 = i0 + stride;
                    mesh.indices.extend_from_slice(&[i0, i1, i2, i0, i2, i3]);
                }
            }
        } else {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: rot_pt(-hw, -hh),
                uv: Pos2::new(u0, 0.0),
                color: tint,
            });
            mesh.vertices.push(egui::epaint::Vertex {
                pos: rot_pt(hw, -hh),
                uv: Pos2::new(u1, 0.0),
                color: tint,
            });
            mesh.vertices.push(egui::epaint::Vertex {
                pos: rot_pt(hw, hh),
                uv: Pos2::new(u1, 1.0),
                color: tint,
            });
            mesh.vertices.push(egui::epaint::Vertex {
                pos: rot_pt(-hw, hh),
                uv: Pos2::new(u0, 1.0),
                color: tint,
            });
            mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        }
        painter.add(egui::Shape::mesh(mesh));
        Some((pw, ph, abs_scale, sr, cr, center_ceph))
    } else {
        None
    };

    // Clean click (not a drag) places active landmark, profile anchor, or ruler point
    if response.clicked_by(egui::PointerButton::Primary)
        && let Some(pos) = response.interact_pointer_pos()
        && img_rect.contains(pos)
    {
        let px_x = ((pos.x - img_rect.min.x) / fit_scale) as f64;
        let px_y = ((pos.y - img_rect.min.y) / fit_scale) as f64;

        if ceph.profile_overlay.pick_step > 0
            && let Some((pw, ph, abs_scale, sr, cr, center_ceph)) = overlay_transform
        {
            let dx = (px_x as f32 - center_ceph[0]) / abs_scale.max(1e-5);
            let dy = (px_y as f32 - center_ceph[1]) / abs_scale.max(1e-5);
            let lx = dx * cr + dy * sr;
            let ly = -dx * sr + dy * cr;
            let photo_x = if ceph.profile_overlay.flip_x {
                pw as f64 - (lx + pw * 0.5) as f64
            } else {
                (lx + pw * 0.5) as f64
            };
            let photo_y = (ly + ph * 0.5) as f64;
            if ceph.profile_overlay.pick_step == 1 {
                ceph.profile_overlay.photo_prn_px = Some([photo_x, photo_y]);
                ceph.profile_overlay.pick_step = 2;
                ceph.profile_overlay.status =
                    Some("Ahora haz clic en Pog' (mentón blando) sobre la foto.".into());
            } else {
                ceph.profile_overlay.photo_pog_px = Some([photo_x, photo_y]);
                if let (Some(&c_prn), Some(&c_pog)) = (
                    ceph.points.get(&LandmarkId::Prn),
                    ceph.points.get(&LandmarkId::PogSoft),
                ) {
                    ceph.profile_overlay
                        .apply_two_point_alignment(ceph.image_size, c_prn, c_pog);
                }
            }
            return;
        }

        match ceph.tool {
            CephTool::CalibrateRuler => {
                ceph.push_undo();
                ceph.calibration_pts.push([px_x, px_y]);
                if ceph.calibration_pts.len() == 2 {
                    ceph.calibration = CephCalibration::from_ruler(
                        ceph.calibration_pts[0],
                        ceph.calibration_pts[1],
                        ceph.ruler_known_mm,
                    );
                    ceph.tool = CephTool::PlaceLandmark;
                    if let Some(cal) = ceph.calibration {
                        ceph.status =
                            Some(format!("Escala calibrada: {:.2} px/mm", cal.pixels_per_mm));
                    }
                } else {
                    ceph.status = Some("Marca el segundo punto de la regla.".into());
                }
            }
            CephTool::PlaceLandmark => {
                if let Some(hit_id) = find_landmark_near(&ceph.points, img_rect.min, fit_scale, pos)
                {
                    ceph.active_landmark = Some(hit_id);
                    ceph.status = Some(format!("Punto {} seleccionado", hit_id.info().code));
                } else if let Some(active_id) = ceph.active_landmark {
                    ceph.push_undo();
                    ceph.points.insert(active_id, [px_x, px_y]);
                    ceph.confidences.insert(active_id, 1.0);
                    ceph.show_xi_warning = false;
                    ceph.status = Some(format!(
                        "Punto {} marcado ({px_x:.0}, {px_y:.0} px)",
                        active_id.info().code
                    ));
                    if ceph.guided_mode {
                        ceph.advance_guided_landmark();
                    }
                }
            }
        }
    }

    // Draw calibration ruler points/line if active
    if !ceph.calibration_pts.is_empty() {
        for &pt in &ceph.calibration_pts {
            let sp = to_screen(pt);
            painter.circle_filled(sp, 4.5, ACCENT_EMERALD);
            painter.circle_stroke(sp, 6.0, Stroke::new(1.2, Color32::WHITE));
        }
        if ceph.calibration_pts.len() == 2 {
            painter.line_segment(
                [
                    to_screen(ceph.calibration_pts[0]),
                    to_screen(ceph.calibration_pts[1]),
                ],
                Stroke::new(2.0, ACCENT_EMERALD),
            );
        }
    }

    let to_screen = |pt: [f64; 2]| -> Pos2 {
        Pos2::new(
            img_rect.min.x + (pt[0] as f32) * fit_scale,
            img_rect.min.y + (pt[1] as f32) * fit_scale,
        )
    };

    // Draw reference lines
    if ceph.show_lines {
        let segs: &[(&[LandmarkId], Color32)] = &[
            (
                &[LandmarkId::S, LandmarkId::N],
                Color32::from_rgb(69, 214, 203),
            ),
            (
                &[LandmarkId::N, LandmarkId::A],
                Color32::from_rgb(255, 123, 114),
            ),
            (
                &[LandmarkId::N, LandmarkId::B],
                Color32::from_rgb(138, 211, 95),
            ),
            (
                &[LandmarkId::Go, LandmarkId::Gn],
                Color32::from_rgb(198, 155, 255),
            ),
            (
                &[LandmarkId::Or, LandmarkId::Po],
                Color32::from_rgb(159, 224, 255),
            ),
            (
                &[LandmarkId::N, LandmarkId::Ba],
                Color32::from_rgb(148, 163, 184),
            ),
            (&[LandmarkId::PT, LandmarkId::Gn], ACCENT_AMBER),
            (&[LandmarkId::ANS, LandmarkId::Xi], ACCENT_TEAL),
            (&[LandmarkId::Xi, LandmarkId::Pm], ACCENT_TEAL),
        ];
        for (pair, color) in segs {
            if let (Some(a), Some(b)) = (ceph.points.get(&pair[0]), ceph.points.get(&pair[1])) {
                painter.line_segment([to_screen(*a), to_screen(*b)], Stroke::new(1.6, *color));
            }
        }
    }

    // Draw landmarks
    for (id, pt) in &ceph.points {
        let p = to_screen(*pt);
        let low_conf = ceph.confidences.get(id).is_some_and(|&c| c < 0.5);
        let color = if ceph.active_landmark == Some(*id) || low_conf {
            ACCENT_AMBER
        } else if id.info().priority_manual {
            ACCENT_ROSE
        } else {
            ACCENT_TEAL
        };
        painter.circle_filled(p, 4.0, color);
        painter.circle_stroke(p, 5.0, Stroke::new(1.0, Color32::WHITE));
        painter.text(
            p + Vec2::new(7.0, -7.0),
            egui::Align2::LEFT_BOTTOM,
            id.info().code,
            FontId::proportional(11.0),
            Color32::WHITE,
        );
    }

    // Draw ABO Longitudinal Superimposition (T0 wireframe in amber)
    if ceph.superimpose_enabled
        && !ceph.superimpose_points.is_empty()
        && let Some(aligned_t0) = align_trace_to_reference(
            &ceph.points,
            ceph.calibration,
            &ceph.superimpose_points,
            ceph.superimpose_cal,
            ceph.superimpose_mode,
        )
    {
        let t0_stroke = Stroke::new(1.5, ACCENT_AMBER);
        let t0_pairs: &[(LandmarkId, LandmarkId)] = &[
            (LandmarkId::S, LandmarkId::N),
            (LandmarkId::N, LandmarkId::A),
            (LandmarkId::N, LandmarkId::B),
            (LandmarkId::ANS, LandmarkId::PNS),
            (LandmarkId::Go, LandmarkId::Gn),
            (LandmarkId::U1Root, LandmarkId::U1Tip),
            (LandmarkId::L1Root, LandmarkId::L1Tip),
            (LandmarkId::Prn, LandmarkId::Sn),
            (LandmarkId::Sn, LandmarkId::UL),
            (LandmarkId::UL, LandmarkId::LL),
            (LandmarkId::LL, LandmarkId::PogSoft),
        ];
        for &(a, b) in t0_pairs {
            if let (Some(pa), Some(pb)) = (aligned_t0.get(&a), aligned_t0.get(&b)) {
                painter.line_segment([to_screen(*pa), to_screen(*pb)], t0_stroke);
            }
        }
        painter.text(
            rect.left_top() + Vec2::new(12.0, 12.0),
            egui::Align2::LEFT_TOP,
            format!(
                "T0 (ámbar · {}) vs T1 (actual)",
                ceph.superimpose_mode.label()
            ),
            FontId::proportional(11.0),
            ACCENT_AMBER,
        );
    }

    // Draw 2D VTO / STO simulated soft-tissue profile & incisor axes in emerald
    if ceph.vto.enabled {
        let px_per_mm = ceph
            .calibration
            .map(|c| c.pixels_per_mm)
            .unwrap_or_else(|| (img_h as f64 / 160.0).max(1.0));
        let face_dir = if let (Some(prn), Some(n)) = (
            ceph.points.get(&LandmarkId::Prn),
            ceph.points.get(&LandmarkId::N),
        ) {
            if prn[0] < n[0] { -1.0 } else { 1.0 }
        } else {
            1.0
        };
        let shift = |id: LandmarkId, dx_mm: f32| -> Option<Pos2> {
            let &[x, y] = ceph.points.get(&id)?;
            Some(to_screen([x + face_dir * dx_mm as f64 * px_per_mm, y]))
        };
        let vto_stroke = Stroke::new(2.0, ACCENT_EMERALD);
        let soft_seq = [
            shift(LandmarkId::Prn, ceph.vto.max_ap_mm * 0.2),
            shift(LandmarkId::Sn, ceph.vto.max_ap_mm * 0.55),
            shift(
                LandmarkId::UL,
                ceph.vto.max_ap_mm * 0.45 + ceph.vto.u1_ap_mm * 0.65,
            ),
            shift(
                LandmarkId::LL,
                ceph.vto.mand_ap_mm * 0.5 + ceph.vto.l1_ap_mm * 0.65,
            ),
            shift(LandmarkId::PogSoft, ceph.vto.mand_ap_mm * 0.85),
        ];
        for w in soft_seq.windows(2) {
            if let (Some(a), Some(b)) = (w[0], w[1]) {
                painter.line_segment([a, b], vto_stroke);
            }
        }
        // Simulated E-Line (Prn' - Pog'')
        if let (Some(prn_s), Some(pog_s)) = (soft_seq[0], soft_seq[4]) {
            painter.line_segment(
                [prn_s, pog_s],
                Stroke::new(1.1, Color32::from_rgba_unmultiplied(16, 185, 129, 150)),
            );
        }
        // Simulated incisor axes
        if let (Some(ur), Some(ut)) = (
            shift(LandmarkId::U1Root, ceph.vto.max_ap_mm),
            shift(LandmarkId::U1Tip, ceph.vto.max_ap_mm + ceph.vto.u1_ap_mm),
        ) {
            painter.line_segment([ur, ut], vto_stroke);
        }
        if let (Some(lr), Some(lt)) = (
            shift(LandmarkId::L1Root, ceph.vto.mand_ap_mm),
            shift(LandmarkId::L1Tip, ceph.vto.mand_ap_mm + ceph.vto.l1_ap_mm),
        ) {
            painter.line_segment([lr, lt], vto_stroke);
        }

        // Optional second VTO plan overlay for side-by-side comparison (teal)
        if let Some(cmp) = ceph.vto_compare_idx.and_then(|i| ceph.vto_plans.get(i)) {
            let cmp_shift = |id: LandmarkId, dx_mm: f32| -> Option<Pos2> {
                let &[x, y] = ceph.points.get(&id)?;
                Some(to_screen([x + face_dir * dx_mm as f64 * px_per_mm, y]))
            };
            let cmp_stroke = Stroke::new(1.8, ACCENT_TEAL);
            let cmp_seq = [
                cmp_shift(LandmarkId::Prn, cmp.state.max_ap_mm * 0.2),
                cmp_shift(LandmarkId::Sn, cmp.state.max_ap_mm * 0.55),
                cmp_shift(
                    LandmarkId::UL,
                    cmp.state.max_ap_mm * 0.45 + cmp.state.u1_ap_mm * 0.65,
                ),
                cmp_shift(
                    LandmarkId::LL,
                    cmp.state.mand_ap_mm * 0.5 + cmp.state.l1_ap_mm * 0.65,
                ),
                cmp_shift(LandmarkId::PogSoft, cmp.state.mand_ap_mm * 0.85),
            ];
            for w in cmp_seq.windows(2) {
                if let (Some(a), Some(b)) = (w[0], w[1]) {
                    painter.line_segment([a, b], cmp_stroke);
                }
            }
            if let (Some(ur), Some(ut)) = (
                cmp_shift(LandmarkId::U1Root, cmp.state.max_ap_mm),
                cmp_shift(LandmarkId::U1Tip, cmp.state.max_ap_mm + cmp.state.u1_ap_mm),
            ) {
                painter.line_segment([ur, ut], cmp_stroke);
            }
            if let (Some(lr), Some(lt)) = (
                cmp_shift(LandmarkId::L1Root, cmp.state.mand_ap_mm),
                cmp_shift(LandmarkId::L1Tip, cmp.state.mand_ap_mm + cmp.state.l1_ap_mm),
            ) {
                painter.line_segment([lr, lt], cmp_stroke);
            }
            painter.text(
                rect.left_top() + Vec2::new(12.0, 28.0),
                egui::Align2::LEFT_TOP,
                format!("VTO Activo (verde) vs {} (celeste)", cmp.name),
                FontId::proportional(11.0),
                ACCENT_TEAL,
            );
        }
    }

    // 4× Point-Locator Magnifier Loupe (zero extra texture memory: GPU UV crop)
    let needs_loupe = ceph.show_magnifier
        && (ceph.dragging_landmark.is_some()
            || ceph.active_landmark.is_some()
            || ceph.tool == CephTool::CalibrateRuler
            || ceph.profile_overlay.pick_step > 0);
    if needs_loupe
        && let Some(cursor) = pointer_pos
        && img_rect.contains(cursor)
    {
        let u = ((cursor.x - img_rect.min.x) / img_rect.width()).clamp(0.0, 1.0);
        let v = ((cursor.y - img_rect.min.y) / img_rect.height()).clamp(0.0, 1.0);
        let du = (42.0 / img_w).min(0.45);
        let dv = (42.0 / img_h).min(0.45);
        let cu = u.clamp(du, 1.0 - du);
        let cv = v.clamp(dv, 1.0 - dv);
        let uv_rect = Rect::from_min_max(Pos2::new(cu - du, cv - dv), Pos2::new(cu + du, cv + dv));

        let flip_left = cursor.x > rect.right() - 190.0 && cursor.y < rect.top() + 190.0;
        let card_pos = if flip_left {
            rect.left_top() + Vec2::new(12.0, 12.0)
        } else {
            rect.right_top() + Vec2::new(-150.0, 12.0)
        };
        let card_rect = Rect::from_min_size(card_pos, Vec2::new(138.0, 156.0));
        let view_rect = Rect::from_min_size(card_pos + Vec2::new(4.0, 4.0), Vec2::splat(130.0));

        painter.rect_filled(
            card_rect,
            CornerRadius::same(8),
            Color32::from_rgba_unmultiplied(15, 19, 26, 238),
        );
        painter.rect_stroke(
            card_rect,
            CornerRadius::same(8),
            Stroke::new(1.2, ACCENT_TEAL),
            egui::StrokeKind::Inside,
        );
        painter.image(tex_id, view_rect, uv_rect, Color32::WHITE);

        let loupe_painter = painter.with_clip_rect(view_rect);
        let map_uv = |nu: f32, nv: f32| -> Pos2 {
            Pos2::new(
                view_rect.min.x + ((nu - (cu - du)) / (2.0 * du)) * view_rect.width(),
                view_rect.min.y + ((nv - (cv - dv)) / (2.0 * dv)) * view_rect.height(),
            )
        };
        for (id, pt) in &ceph.points {
            let nu = (pt[0] as f32) / img_w;
            let nv = (pt[1] as f32) / img_h;
            if nu >= cu - du && nu <= cu + du && nv >= cv - dv && nv <= cv + dv {
                let lp = map_uv(nu, nv);
                let col = if ceph.active_landmark == Some(*id) {
                    ACCENT_AMBER
                } else {
                    ACCENT_TEAL
                };
                loupe_painter.circle_filled(lp, 3.0, col);
                loupe_painter.circle_stroke(lp, 4.0, Stroke::new(1.0, Color32::WHITE));
            }
        }
        // Precision crosshair with 3 px open gap at center
        let cross = map_uv(u, v);
        let ch_stroke = Stroke::new(1.1, ACCENT_TEAL);
        loupe_painter.line_segment(
            [
                Pos2::new(cross.x - 16.0, cross.y),
                Pos2::new(cross.x - 3.0, cross.y),
            ],
            ch_stroke,
        );
        loupe_painter.line_segment(
            [
                Pos2::new(cross.x + 3.0, cross.y),
                Pos2::new(cross.x + 16.0, cross.y),
            ],
            ch_stroke,
        );
        loupe_painter.line_segment(
            [
                Pos2::new(cross.x, cross.y - 16.0),
                Pos2::new(cross.x, cross.y - 3.0),
            ],
            ch_stroke,
        );
        loupe_painter.line_segment(
            [
                Pos2::new(cross.x, cross.y + 3.0),
                Pos2::new(cross.x, cross.y + 16.0),
            ],
            ch_stroke,
        );

        let target_lbl = if ceph.profile_overlay.pick_step == 1 {
            "Ancla perfil: Prn".to_string()
        } else if ceph.profile_overlay.pick_step == 2 {
            "Ancla perfil: Pog'".to_string()
        } else if ceph.tool == CephTool::CalibrateRuler {
            "Regla (2 pts)".to_string()
        } else if let Some(id) = ceph.dragging_landmark.or(ceph.active_landmark) {
            format!("{} · {}", id.info().code, id.info().name)
        } else {
            "Lupa 4×".to_string()
        };
        let short_lbl: String = target_lbl.chars().take(21).collect();
        painter.text(
            Pos2::new(card_rect.center().x, card_rect.max.y - 10.0),
            egui::Align2::CENTER_CENTER,
            short_lbl,
            FontId::proportional(10.0),
            Color32::WHITE,
        );
    }
}

/// Evaluates basic pre-flight image quality of a lateral cephalogram before AI/manual tracing.
pub fn evaluate_radiograph_quality(width: usize, height: usize, rgba: &[u8]) -> Vec<String> {
    let mut warnings = Vec::new();
    if width.min(height) < 600 {
        warnings.push(format!(
            "Resolución baja ({width}×{height} px; se recomienda ≥ 800 px para trazado preciso)."
        ));
    }

    let pixel_count = (rgba.len() / 4).min(width.saturating_mul(height));
    if pixel_count == 0 {
        return warnings;
    }
    let step = (pixel_count / 8192).max(1);
    let mut hist = [0usize; 256];
    let mut sampled = 0usize;
    let mut clipped = 0usize;

    let mut i = 0usize;
    while i < pixel_count {
        let base = i * 4;
        let r = rgba[base] as f32;
        let g = rgba[base + 1] as f32;
        let b = rgba[base + 2] as f32;
        let luma = (0.299 * r + 0.587 * g + 0.114 * b)
            .round()
            .clamp(0.0, 255.0) as usize;
        hist[luma] += 1;
        if luma <= 3 || luma >= 252 {
            clipped += 1;
        }
        sampled += 1;
        i += step;
    }

    if sampled > 0 {
        let target_p05 = (sampled as f64 * 0.05) as usize;
        let target_p95 = (sampled as f64 * 0.95) as usize;
        let mut acc = 0usize;
        let mut p05 = 0usize;
        let mut p95 = 255usize;
        for (bin, &cnt) in hist.iter().enumerate() {
            let prev = acc;
            acc += cnt;
            if prev <= target_p05 && acc >= target_p05 {
                p05 = bin;
            }
            if prev <= target_p95 && acc >= target_p95 {
                p95 = bin;
                break;
            }
        }
        if p95.saturating_sub(p05) < 45 {
            warnings.push(
                "Bajo contraste dinámico (rango P5–P95 < 45 niveles); verifica ventana/exposición antes de usar CEPHA29.".to_string(),
            );
        }
        if (clipped as f64 / sampled as f64) > 0.45 {
            warnings.push(
                "Exposición extrema (>45% de píxeles saturados en negro o blanco); posibles bordes anatómicos lavados.".to_string(),
            );
        }
    }

    warnings
}

/// Draws a pure-vector 2D craniofacial lateral schematic (`104×104 px`) highlighting `active`.
fn draw_landmark_schematic_2d(ui: &mut Ui, active: LandmarkId) {
    let pal = crate::theme::palette(ui.ctx());
    let size = Vec2::new(104.0, 104.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CornerRadius::same(6), pal.bg_card);
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0, pal.border_subtle),
        egui::StrokeKind::Inside,
    );

    let to_pos = |u: f32, v: f32| -> Pos2 {
        Pos2::new(
            rect.left() + u * rect.width(),
            rect.top() + v * rect.height(),
        )
    };
    let stroke_bone = Stroke::new(1.15, pal.text_muted.gamma_multiply(0.85));
    let stroke_soft = Stroke::new(1.0, ACCENT_TEAL.gamma_multiply(0.45));
    let stroke_dental = Stroke::new(1.15, Color32::from_rgb(205, 222, 232).gamma_multiply(0.75));

    let draw_poly = |pts: &[[f32; 2]], stroke: Stroke| {
        let mapped: Vec<Pos2> = pts.iter().map(|p| to_pos(p[0], p[1])).collect();
        painter.add(egui::Shape::line(mapped, stroke));
    };

    // Cranial vault & cranial base (Po - Ba - S - N)
    draw_poly(
        &[
            [0.14, 0.48],
            [0.13, 0.31],
            [0.24, 0.16],
            [0.44, 0.11],
            [0.62, 0.14],
            [0.72, 0.22],
            [0.74, 0.28],
        ],
        stroke_bone,
    );
    draw_poly(&[[0.23, 0.54], [0.38, 0.36], [0.74, 0.28]], stroke_bone);
    // Sella turca cup & orbit contour
    draw_poly(
        &[[0.35, 0.34], [0.36, 0.39], [0.40, 0.39], [0.41, 0.34]],
        stroke_bone,
    );
    draw_poly(
        &[
            [0.61, 0.31],
            [0.69, 0.32],
            [0.68, 0.40],
            [0.61, 0.39],
            [0.61, 0.31],
        ],
        stroke_bone,
    );
    // Maxilla (PNS - ANS - A)
    draw_poly(
        &[
            [0.45, 0.46],
            [0.47, 0.56],
            [0.77, 0.56],
            [0.74, 0.60],
            [0.75, 0.64],
        ],
        stroke_bone,
    );
    // Mandible (Co - Ar - Go - Me - Gn - Pog - Pm - B)
    draw_poly(
        &[
            [0.28, 0.46],
            [0.27, 0.51],
            [0.31, 0.74],
            [0.54, 0.86],
            [0.66, 0.90],
            [0.71, 0.89],
            [0.73, 0.85],
            [0.72, 0.81],
            [0.71, 0.77],
            [0.72, 0.72],
        ],
        stroke_bone,
    );
    // Ramus anterior border to coronoid
    draw_poly(
        &[[0.28, 0.46], [0.39, 0.49], [0.42, 0.66], [0.62, 0.73]],
        stroke_bone,
    );
    // Dental (U1, L1, U6)
    draw_poly(&[[0.69, 0.59], [0.76, 0.68]], stroke_dental);
    draw_poly(&[[0.68, 0.77], [0.74, 0.67]], stroke_dental);
    painter.circle_stroke(to_pos(0.55, 0.64), 3.0, stroke_dental);
    // Soft-tissue profile
    draw_poly(
        &[
            [0.77, 0.25],
            [0.80, 0.38],
            [0.90, 0.51],
            [0.82, 0.57],
            [0.85, 0.64],
            [0.81, 0.68],
            [0.83, 0.72],
            [0.79, 0.79],
            [0.81, 0.85],
            [0.73, 0.94],
        ],
        stroke_soft,
    );

    // Subtle reference dots for all 28 landmarks
    for info in ALL_LANDMARKS {
        let p = to_pos(info.schematic_uv[0], info.schematic_uv[1]);
        painter.circle_filled(p, 1.4, pal.text_muted.gamma_multiply(0.55));
    }

    // Highlight active landmark with amber target ring + crosshair + code label
    let info = active.info();
    let target = to_pos(info.schematic_uv[0], info.schematic_uv[1]);
    painter.circle_filled(
        target,
        7.0,
        Color32::from_rgba_unmultiplied(245, 158, 11, 48),
    );
    painter.circle_stroke(target, 6.2, Stroke::new(1.5, ACCENT_AMBER));
    painter.line_segment(
        [
            Pos2::new(target.x - 9.0, target.y),
            Pos2::new(target.x + 9.0, target.y),
        ],
        Stroke::new(0.8, ACCENT_AMBER.gamma_multiply(0.85)),
    );
    painter.line_segment(
        [
            Pos2::new(target.x, target.y - 9.0),
            Pos2::new(target.x, target.y + 9.0),
        ],
        Stroke::new(0.8, ACCENT_AMBER.gamma_multiply(0.85)),
    );
    painter.circle_filled(target, 2.5, ACCENT_AMBER);

    painter.text(
        Pos2::new(rect.left() + 5.0, rect.top() + 4.0),
        egui::Align2::LEFT_TOP,
        info.code,
        FontId::proportional(9.5),
        ACCENT_AMBER,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radiograph_quality_flags_low_res_and_low_contrast() {
        // Low resolution + flat mid-gray image
        let low = vec![128u8; 400 * 300 * 4];
        let warnings = evaluate_radiograph_quality(400, 300, &low);
        assert!(warnings.iter().any(|w| w.contains("Resolución baja")));
        assert!(warnings.iter().any(|w| w.contains("Bajo contraste")));

        // Good resolution + wide contrast gradient
        let (w, h) = (800usize, 800usize);
        let mut good = vec![255u8; w * h * 4];
        for y in 0..h {
            let v = ((y * 230) / h + 12) as u8;
            for x in 0..w {
                let idx = (y * w + x) * 4;
                good[idx] = v;
                good[idx + 1] = v;
                good[idx + 2] = v;
            }
        }
        let ok_warnings = evaluate_radiograph_quality(w, h, &good);
        assert!(
            ok_warnings.is_empty(),
            "unexpected warnings: {ok_warnings:?}"
        );
    }

    #[test]
    fn two_point_similarity_aligns_soft_tissue_prn_and_pog() {
        let photo_sz = [1000, 1200];
        let ceph_sz = [800, 800];
        let p_prn = [650.0, 500.0];
        let p_pog = [610.0, 820.0];
        let c_prn = [520.0, 360.0];
        let c_pog = [490.0, 540.0];

        for flip_x in [false, true] {
            let (scale, rot_deg, off) = compute_two_point_similarity_transform(
                photo_sz, ceph_sz, p_prn, p_pog, c_prn, c_pog, flip_x,
            )
            .expect("similarity transform");
            let abs_s = (ceph_sz[1] as f64 * scale as f64) / photo_sz[1] as f64;
            let (sr, cr) = (rot_deg as f64).to_radians().sin_cos();
            let center = [
                ceph_sz[0] as f64 * 0.5 + off[0] as f64,
                ceph_sz[1] as f64 * 0.5 + off[1] as f64,
            ];
            let map = |p: [f64; 2]| -> [f64; 2] {
                let lx = if flip_x {
                    (photo_sz[0] as f64 - p[0]) - photo_sz[0] as f64 * 0.5
                } else {
                    p[0] - photo_sz[0] as f64 * 0.5
                };
                let ly = p[1] - photo_sz[1] as f64 * 0.5;
                [
                    center[0] + (lx * cr - ly * sr) * abs_s,
                    center[1] + (lx * sr + ly * cr) * abs_s,
                ]
            };
            let mp = map(p_prn);
            let mq = map(p_pog);
            assert!((mp[0] - c_prn[0]).abs() < 0.5 && (mp[1] - c_prn[1]).abs() < 0.5);
            assert!((mq[0] - c_pog[0]).abs() < 0.5 && (mq[1] - c_pog[1]).abs() < 0.5);
        }
    }
}
