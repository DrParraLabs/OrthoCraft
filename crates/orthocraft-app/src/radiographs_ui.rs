//! `Radiografías` hub — Unified 2D Radiology workspace:
//! - Overview Grid (`Panorámica` + `Telerradiografía Lateral` + `Telerradiografía Frontal PA`)
//! - Panoramic viewer with brightness/contrast/invert + optional local YOLO11n screening ONNX
//!   (`liodon-ai/dental-panoramic-detector`, CC-BY-NC-4.0, downloaded on demand)
//! - Lateral Cephalometry (delegates directly to `ceph_ui`)
//! - Frontal (PA) Cephalogram viewer with midline & horizontal symmetry reference guides

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke,
    TextureHandle, TextureOptions, Ui, Vec2,
};
use image::{DynamicImage, RgbaImage, imageops};
#[cfg(feature = "photo-ai")]
use ort::session::Session;
#[cfg(feature = "photo-ai")]
use ort::value::Tensor;

use crate::ceph_ui::{CephUiState, draw_ceph_side_panel, draw_ceph_workspace};
use crate::photos_ui::read_image_bytes_supporting_heic;
use crate::theme::{
    ACCENT_AMBER, ACCENT_EMERALD, ACCENT_ROSE, ACCENT_TEAL, BG_CARD, BORDER_SUBTLE, TEXT_MUTED,
    inspector_section, set_inspector_section_open,
};

pub const PANO_DETECTOR_URL: &str =
    "https://huggingface.co/liodon-ai/dental-panoramic-detector/resolve/main/best.onnx";

pub fn default_pano_detector_model_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("OrthoCraft")
        .join("models")
        .join("dental-panoramic-detector.onnx")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RadiographSubView {
    #[default]
    OverviewGrid,
    Panoramic,
    LateralCeph,
    FrontalPA,
}

#[derive(Debug, Clone)]
pub struct PanoramicDetection {
    pub class_id: usize,
    pub label: String,
    pub score: f32,
    /// Normalized `[x0, y0, x1, y1]` in `0.0..=1.0`.
    pub bbox_norm: [f32; 4],
}

impl PanoramicDetection {
    pub fn color(&self) -> Color32 {
        match self.class_id {
            0 => ACCENT_AMBER,
            1 => ACCENT_ROSE,
            2 => ACCENT_TEAL,
            _ => ACCENT_EMERALD,
        }
    }
}

pub struct RadiographImageSlot {
    pub image_path: Option<String>,
    pub original: Option<DynamicImage>,
    pub texture: Option<TextureHandle>,
    pub image_size: [usize; 2],
    pub zoom: f32,
    pub pan: Vec2,
    pub brightness: f32,
    pub contrast: f32,
    pub invert: bool,
}

impl Default for RadiographImageSlot {
    fn default() -> Self {
        Self {
            image_path: None,
            original: None,
            texture: None,
            image_size: [0, 0],
            zoom: 1.0,
            pan: Vec2::ZERO,
            brightness: 0.0,
            contrast: 1.0,
            invert: false,
        }
    }
}

impl RadiographImageSlot {
    pub fn is_loaded(&self) -> bool {
        self.texture.is_some()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn load_from_path(
        &mut self,
        ctx: &egui::Context,
        tex_key: &str,
        path: &Path,
    ) -> Result<(), String> {
        let bytes = read_image_bytes_supporting_heic(path)?;
        self.load_from_bytes(ctx, tex_key, &path.display().to_string(), &bytes)
    }

    pub fn load_from_bytes(
        &mut self,
        ctx: &egui::Context,
        tex_key: &str,
        path_str: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        let img = image::load_from_memory(bytes)
            .map_err(|e| format!("No se pudo decodificar la radiografía: {e}"))?;
        let working = if img.width().max(img.height()) > 2200 {
            img.resize(2200, 2200, imageops::FilterType::Triangle)
        } else {
            img
        };
        self.image_path = Some(path_str.to_string());
        self.original = Some(working);
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
        self.brightness = 0.0;
        self.contrast = 1.0;
        self.invert = false;
        self.refresh_texture(ctx, tex_key);
        Ok(())
    }

    pub fn refresh_texture(&mut self, ctx: &egui::Context, tex_key: &str) {
        let Some(ref orig) = self.original else {
            return;
        };
        let rgba = apply_rx_adjustments(orig, self.brightness, self.contrast, self.invert);
        let sz = [rgba.width() as usize, rgba.height() as usize];
        let color_img = ColorImage::from_rgba_unmultiplied(sz, rgba.as_raw());
        let tex = ctx.load_texture(tex_key, color_img, TextureOptions::LINEAR);
        self.texture = Some(tex);
        self.image_size = sz;
    }
}

pub struct RadiographsUiState {
    pub sub_view: RadiographSubView,
    pub panoramic: RadiographImageSlot,
    pub frontal_pa: RadiographImageSlot,
    pub pa_show_symmetry_grid: bool,
    pub pano_detections: Vec<PanoramicDetection>,
    pub pano_show_detections: bool,
    pub pano_conf_threshold: f32,
    pub pano_model_dl_rx: Option<Receiver<Result<(), String>>>,
    pub pano_infer_rx: Option<Receiver<Result<Vec<PanoramicDetection>, String>>>,
    pub status: Option<String>,
}

impl Default for RadiographsUiState {
    fn default() -> Self {
        Self {
            sub_view: RadiographSubView::OverviewGrid,
            panoramic: RadiographImageSlot::default(),
            frontal_pa: RadiographImageSlot::default(),
            pa_show_symmetry_grid: true,
            pano_detections: Vec::new(),
            pano_show_detections: true,
            pano_conf_threshold: 0.35,
            pano_model_dl_rx: None,
            pano_infer_rx: None,
            status: None,
        }
    }
}

impl RadiographsUiState {
    pub fn clear_case(&mut self) {
        self.panoramic.clear();
        self.frontal_pa.clear();
        self.pano_detections.clear();
        self.pano_infer_rx = None;
        self.status = None;
    }

    pub fn is_pano_ai_ready(&self) -> bool {
        default_pano_detector_model_path().exists()
    }

    pub fn start_pano_model_download(&mut self, ctx: &egui::Context) {
        if self.pano_model_dl_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pano_model_dl_rx = Some(rx);
        self.status = Some("Descargando detector panorámico (~10.6 MB, CC-BY-NC-4.0)…".into());
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            let dest = default_pano_detector_model_path();
            let res = download_model_atomic(PANO_DETECTOR_URL, &dest);
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    pub fn start_pano_ai_screening(&mut self, ctx: &egui::Context) {
        if self.pano_infer_rx.is_some() {
            return;
        }
        let model_path = default_pano_detector_model_path();
        if !model_path.exists() {
            self.start_pano_model_download(ctx);
            return;
        }
        let Some(ref orig) = self.panoramic.original else {
            self.status = Some("Carga primero una radiografía panorámica.".into());
            return;
        };
        let img = orig.clone();
        let conf = self.pano_conf_threshold;
        let (tx, rx) = mpsc::channel();
        self.pano_infer_rx = Some(rx);
        self.status = Some("Analizando panorámica con IA local (YOLO11n)…".into());
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            let res = run_panoramic_yolo_onnx(&model_path, &img, conf);
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    pub fn poll_background_tasks(&mut self, ctx: &egui::Context) {
        if self.pano_model_dl_rx.is_some() || self.pano_infer_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
        if let Some(ref rx) = self.pano_model_dl_rx {
            match rx.try_recv() {
                Ok(res) => {
                    self.pano_model_dl_rx = None;
                    match res {
                        Ok(()) => {
                            self.status =
                                Some("Detector panorámico ONNX instalado y listo.".into());
                        }
                        Err(e) => {
                            self.status = Some(format!("Error descargando modelo panorámico: {e}"));
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pano_model_dl_rx = None;
                    self.status =
                        Some("La descarga del detector panorámico se interrumpió.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(ref rx) = self.pano_infer_rx {
            match rx.try_recv() {
                Ok(res) => {
                    self.pano_infer_rx = None;
                    match res {
                        Ok(dets) => {
                            let n = dets.len();
                            self.pano_detections = dets;
                            self.pano_show_detections = true;
                            self.status = Some(format!(
                                "Screening IA panorámico completado: {n} hallazgo(s) sugerido(s)."
                            ));
                        }
                        Err(e) => {
                            self.status = Some(format!("Error en análisis panorámico IA: {e}"));
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pano_infer_rx = None;
                    self.status = Some("El análisis panorámico IA se interrumpió.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }
}

pub fn draw_radiographs_side_panel(
    ui: &mut Ui,
    rx_state: &mut RadiographsUiState,
    ceph_state: &mut CephUiState,
    profile_photo: Option<(&TextureHandle, [usize; 2])>,
    saved_visits: &[(i64, String)],
    report_header: &orthocraft_ceph::CephReportHeader,
) {
    // Sub-view switcher at top of Radiografías side panel
    ui.horizontal_wrapped(|ui| {
        for (sv, short) in [
            (RadiographSubView::OverviewGrid, "Grilla"),
            (RadiographSubView::Panoramic, "Panorámica"),
            (RadiographSubView::LateralCeph, "Lateral"),
            (RadiographSubView::FrontalPA, "Frontal PA"),
        ] {
            if ui
                .selectable_label(rx_state.sub_view == sv, RichText::new(short).size(11.5))
                .clicked()
            {
                rx_state.sub_view = sv;
            }
        }
    });
    ui.separator();

    match rx_state.sub_view {
        RadiographSubView::LateralCeph => {
            draw_ceph_side_panel(ui, ceph_state, profile_photo, saved_visits, report_header);
        }
        RadiographSubView::OverviewGrid => {
            draw_overview_side_panel(ui, rx_state, ceph_state);
        }
        RadiographSubView::Panoramic => {
            draw_panoramic_side_panel(ui, rx_state);
        }
        RadiographSubView::FrontalPA => {
            draw_frontal_pa_side_panel(ui, rx_state);
        }
    }
}

pub fn draw_radiographs_workspace(
    ui: &mut Ui,
    rx_state: &mut RadiographsUiState,
    ceph_state: &mut CephUiState,
) {
    match rx_state.sub_view {
        RadiographSubView::LateralCeph => {
            draw_ceph_workspace(ui, ceph_state);
        }
        RadiographSubView::OverviewGrid => {
            draw_overview_grid_workspace(ui, rx_state, ceph_state);
        }
        RadiographSubView::Panoramic => {
            let mut dropped_pano = false;
            let mut drop_err = None;
            draw_single_rx_viewer(
                ui,
                &mut rx_state.panoramic,
                "rx_panoramic",
                Some(&rx_state.pano_detections),
                rx_state.pano_show_detections,
                false,
                &mut dropped_pano,
                &mut drop_err,
            );
            if dropped_pano {
                rx_state.pano_infer_rx = None;
                rx_state.pano_detections.clear();
                rx_state.status = Some("Panorámica cargada.".into());
            } else if let Some(err) = drop_err {
                rx_state.status = Some(err);
            }
        }
        RadiographSubView::FrontalPA => {
            let mut _dropped_pa = false;
            let mut drop_err = None;
            draw_single_rx_viewer(
                ui,
                &mut rx_state.frontal_pa,
                "rx_frontal_pa",
                None,
                false,
                rx_state.pa_show_symmetry_grid,
                &mut _dropped_pa,
                &mut drop_err,
            );
            if let Some(err) = drop_err {
                rx_state.status = Some(err);
            }
        }
    }
}

fn draw_overview_side_panel(
    ui: &mut Ui,
    rx_state: &mut RadiographsUiState,
    ceph_state: &mut CephUiState,
) {
    let loaded_count = usize::from(rx_state.panoramic.is_loaded())
        + usize::from(ceph_state.texture.is_some())
        + usize::from(rx_state.frontal_pa.is_loaded());
    let badge = format!("{loaded_count}/3");

    inspector_section(
        ui,
        "rx_sec_overview",
        "Estudio Radiográfico 2D",
        Some((
            &badge,
            if loaded_count == 3 {
                ACCENT_EMERALD
            } else {
                TEXT_MUTED
            },
        )),
        true,
        |ui| {
            ui.label(
                RichText::new(
                    "Haz clic en cualquier radiografía de la grilla para abrir su visor, calibrar o ejecutar análisis IA.",
                )
                .size(11.0)
                .color(TEXT_MUTED),
            );
            ui.add_space(6.0);

            for (label, loaded, sv) in [
                (
                    "Panorámica",
                    rx_state.panoramic.is_loaded(),
                    RadiographSubView::Panoramic,
                ),
                (
                    "Telerradiografía Lateral (Cefalometría)",
                    ceph_state.texture.is_some(),
                    RadiographSubView::LateralCeph,
                ),
                (
                    "Telerradiografía Frontal (PA)",
                    rx_state.frontal_pa.is_loaded(),
                    RadiographSubView::FrontalPA,
                ),
            ] {
                ui.horizontal(|ui| {
                    let mark = if loaded { "✓" } else { "○" };
                    let col = if loaded { ACCENT_EMERALD } else { TEXT_MUTED };
                    ui.label(RichText::new(mark).color(col).strong());
                    if ui.selectable_label(false, label).clicked() {
                        rx_state.sub_view = sv;
                    }
                });
            }
        },
    );

    if let Some(ref msg) = rx_state.status {
        ui.add_space(6.0);
        ui.label(RichText::new(msg).size(10.5).color(ACCENT_TEAL));
    }
}

fn draw_panoramic_side_panel(ui: &mut Ui, state: &mut RadiographsUiState) {
    let loaded = state.panoramic.is_loaded();
    inspector_section(
        ui,
        "rx_sec_pano_img",
        "Radiografía Panorámica",
        Some((
            if loaded { "Cargada" } else { "Vacía" },
            if loaded { ACCENT_EMERALD } else { TEXT_MUTED },
        )),
        !loaded,
        |ui| {
            ui.horizontal(|ui| {
                if ui.button("Cargar Panorámica…").clicked()
                    && let Some(path) = pick_rx_file("Seleccionar Radiografía Panorámica")
                {
                    match state
                        .panoramic
                        .load_from_path(ui.ctx(), "rx_panoramic", &path)
                    {
                        Ok(()) => {
                            state.pano_infer_rx = None;
                            state.pano_detections.clear();
                            state.status = Some("Panorámica cargada.".into());
                        }
                        Err(e) => state.status = Some(e),
                    }
                }
                if loaded && ui.small_button("Quitar").clicked() {
                    state.panoramic.clear();
                    state.pano_infer_rx = None;
                    state.pano_detections.clear();
                }
            });

            if loaded {
                ui.add_space(6.0);
                let mut adj = false;
                if ui
                    .add(
                        egui::Slider::new(&mut state.panoramic.brightness, -0.4..=0.4)
                            .text("Brillo"),
                    )
                    .changed()
                {
                    adj = true;
                }
                if ui
                    .add(
                        egui::Slider::new(&mut state.panoramic.contrast, 0.5..=2.0)
                            .text("Contraste"),
                    )
                    .changed()
                {
                    adj = true;
                }
                if ui
                    .checkbox(&mut state.panoramic.invert, "Negativo (invertir grises)")
                    .changed()
                {
                    adj = true;
                }
                if ui.small_button("Restablecer vista").clicked() {
                    state.panoramic.zoom = 1.0;
                    state.panoramic.pan = Vec2::ZERO;
                    state.panoramic.brightness = 0.0;
                    state.panoramic.contrast = 1.0;
                    state.panoramic.invert = false;
                    adj = true;
                }
                if adj {
                    state.panoramic.refresh_texture(ui.ctx(), "rx_panoramic");
                }
            }
        },
    );

    // Optional AI Screening (liodon-ai/dental-panoramic-detector, CC-BY-NC-4.0)
    let ai_ready = state.is_pano_ai_ready();
    let busy = state.pano_model_dl_rx.is_some() || state.pano_infer_rx.is_some();
    inspector_section(
        ui,
        "rx_sec_pano_ai",
        "Screening IA Panorámica",
        Some((
            if ai_ready { "ONNX ✓" } else { "Opcional" },
            if ai_ready { ACCENT_EMERALD } else { TEXT_MUTED },
        )),
        true,
        |ui| {
            ui.horizontal(|ui| {
                let lbl = if busy {
                    "Procesando…"
                } else if ai_ready {
                    "Analizar Panorámica (IA)"
                } else {
                    "Descargar modelo (~10.6 MB)"
                };
                if ui
                    .add_enabled(!busy && (loaded || !ai_ready), egui::Button::new(lbl))
                    .clicked()
                {
                    if ai_ready {
                        state.start_pano_ai_screening(ui.ctx());
                    } else {
                        state.start_pano_model_download(ui.ctx());
                    }
                }
                if !state.pano_detections.is_empty() && ui.small_button("Limpiar").clicked() {
                    state.pano_detections.clear();
                }
            });

            ui.add(
                egui::Slider::new(&mut state.pano_conf_threshold, 0.15..=0.80)
                    .text("Umbral conf.")
                    .step_by(0.05),
            );
            ui.checkbox(&mut state.pano_show_detections, "Mostrar recuadros IA");

            if !state.pano_detections.is_empty() {
                ui.separator();
                for det in &state.pano_detections {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("■").color(det.color()));
                        ui.label(
                            RichText::new(format!("{} ({:.0}%)", det.label, det.score * 100.0))
                                .size(11.0),
                        );
                    });
                }
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Modelo: liodon-ai/dental-panoramic-detector (CC-BY-NC-4.0 · dentición permanente/adultos; en dentición mixta los gérmenes en desarrollo pueden generar falsos positivos). Confirmar siempre con evaluación clínica.",
                )
                .size(10.0)
                .color(TEXT_MUTED),
            );
        },
    );

    if let Some(ref msg) = state.status {
        ui.add_space(4.0);
        ui.label(RichText::new(msg).size(10.5).color(ACCENT_TEAL));
    }
}

fn draw_frontal_pa_side_panel(ui: &mut Ui, state: &mut RadiographsUiState) {
    let loaded = state.frontal_pa.is_loaded();
    inspector_section(
        ui,
        "rx_sec_pa_img",
        "Telerradiografía Frontal (PA)",
        Some((
            if loaded { "Cargada" } else { "Vacía" },
            if loaded { ACCENT_EMERALD } else { TEXT_MUTED },
        )),
        true,
        |ui| {
            ui.horizontal(|ui| {
                if ui.button("Cargar Frontal PA…").clicked()
                    && let Some(path) = pick_rx_file("Seleccionar Telerradiografía Frontal (PA)")
                {
                    match state
                        .frontal_pa
                        .load_from_path(ui.ctx(), "rx_frontal_pa", &path)
                    {
                        Ok(()) => {
                            state.status = Some("Telerradiografía Frontal (PA) cargada.".into())
                        }
                        Err(e) => state.status = Some(e),
                    }
                }
                if loaded && ui.small_button("Quitar").clicked() {
                    state.frontal_pa.clear();
                }
            });

            if loaded {
                ui.add_space(6.0);
                ui.checkbox(
                    &mut state.pa_show_symmetry_grid,
                    "Guías de línea media y simetría",
                );
                let mut adj = false;
                if ui
                    .add(
                        egui::Slider::new(&mut state.frontal_pa.brightness, -0.4..=0.4)
                            .text("Brillo"),
                    )
                    .changed()
                {
                    adj = true;
                }
                if ui
                    .add(
                        egui::Slider::new(&mut state.frontal_pa.contrast, 0.5..=2.0)
                            .text("Contraste"),
                    )
                    .changed()
                {
                    adj = true;
                }
                if ui
                    .checkbox(&mut state.frontal_pa.invert, "Negativo (invertir grises)")
                    .changed()
                {
                    adj = true;
                }
                if ui.small_button("Restablecer vista").clicked() {
                    state.frontal_pa.zoom = 1.0;
                    state.frontal_pa.pan = Vec2::ZERO;
                    state.frontal_pa.brightness = 0.0;
                    state.frontal_pa.contrast = 1.0;
                    state.frontal_pa.invert = false;
                    adj = true;
                }
                if adj {
                    state.frontal_pa.refresh_texture(ui.ctx(), "rx_frontal_pa");
                }
            }
        },
    );
}

fn draw_overview_grid_workspace(
    ui: &mut Ui,
    rx_state: &mut RadiographsUiState,
    ceph_state: &mut CephUiState,
) {
    let rect = ui.available_rect_before_wrap().shrink(14.0);
    let gap = 12.0;

    // Layout: Top wide card (Panorámica 2:1) + Bottom 2 cards (Telerradiografía Lateral | Telerradiografía Frontal PA)
    let top_h = ((rect.height() - gap) * 0.48).max(160.0);
    let bot_h = (rect.height() - top_h - gap).max(160.0);
    let half_w = ((rect.width() - gap) * 0.5).max(160.0);

    let pano_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), top_h));
    let lat_rect = Rect::from_min_size(
        Pos2::new(rect.min.x, rect.min.y + top_h + gap),
        Vec2::new(half_w, bot_h),
    );
    let pa_rect = Rect::from_min_size(
        Pos2::new(rect.min.x + half_w + gap, rect.min.y + top_h + gap),
        Vec2::new(half_w, bot_h),
    );

    // 1. Panorámica card
    let pano_click = draw_rx_grid_card(
        ui,
        pano_rect,
        "rx_card_pano",
        "Radiografía Panorámica",
        rx_state.panoramic.texture.as_ref(),
        rx_state.panoramic.image_size,
        if rx_state.pano_detections.is_empty() {
            None
        } else {
            Some(format!("{} hallazgos IA", rx_state.pano_detections.len()))
        },
    );
    if pano_click {
        if rx_state.panoramic.is_loaded() {
            set_inspector_section_open(ui.ctx(), "rx_sec_pano_img", false);
            rx_state.sub_view = RadiographSubView::Panoramic;
        } else if let Some(path) = pick_rx_file("Seleccionar Radiografía Panorámica") {
            match rx_state
                .panoramic
                .load_from_path(ui.ctx(), "rx_panoramic", &path)
            {
                Ok(()) => {
                    rx_state.pano_infer_rx = None;
                    rx_state.pano_detections.clear();
                    set_inspector_section_open(ui.ctx(), "rx_sec_pano_img", false);
                    rx_state.sub_view = RadiographSubView::Panoramic;
                }
                Err(e) => rx_state.status = Some(e),
            }
        }
    }

    // 2. Telerradiografía Lateral card
    let lat_badge = if !ceph_state.points.is_empty() {
        Some(format!("{} puntos", ceph_state.points.len()))
    } else {
        None
    };
    let lat_click = draw_rx_grid_card(
        ui,
        lat_rect,
        "rx_card_lat",
        "Telerradiografía Lateral (Cefalometría 2D)",
        ceph_state.texture.as_ref(),
        ceph_state.image_size,
        lat_badge,
    );
    if lat_click {
        if ceph_state.texture.is_some() {
            set_inspector_section_open(ui.ctx(), "ceph_sec_image_cal", false);
            rx_state.sub_view = RadiographSubView::LateralCeph;
        } else if let Some(path) = pick_rx_file("Seleccionar Telerradiografía Lateral") {
            ceph_state.load_image_from_path(ui.ctx(), &path);
            set_inspector_section_open(ui.ctx(), "ceph_sec_image_cal", false);
            rx_state.sub_view = RadiographSubView::LateralCeph;
        }
    }

    // 3. Telerradiografía Frontal PA card
    let pa_click = draw_rx_grid_card(
        ui,
        pa_rect,
        "rx_card_pa",
        "Telerradiografía Frontal (PA)",
        rx_state.frontal_pa.texture.as_ref(),
        rx_state.frontal_pa.image_size,
        None,
    );
    if pa_click {
        if rx_state.frontal_pa.is_loaded() {
            rx_state.sub_view = RadiographSubView::FrontalPA;
        } else if let Some(path) = pick_rx_file("Seleccionar Telerradiografía Frontal (PA)") {
            match rx_state
                .frontal_pa
                .load_from_path(ui.ctx(), "rx_frontal_pa", &path)
            {
                Ok(()) => rx_state.sub_view = RadiographSubView::FrontalPA,
                Err(e) => rx_state.status = Some(e),
            }
        }
    }
}

fn draw_rx_grid_card(
    ui: &mut Ui,
    rect: Rect,
    id_salt: &str,
    title: &str,
    tex: Option<&TextureHandle>,
    img_size: [usize; 2],
    badge: Option<String>,
) -> bool {
    let resp = ui.interact(rect, egui::Id::unique(id_salt), Sense::click());
    let painter = ui.painter_at(rect);
    let border_col = if resp.hovered() {
        ACCENT_TEAL
    } else {
        BORDER_SUBTLE
    };

    painter.rect_filled(rect, CornerRadius::same(10), BG_CARD);
    let inner = Rect::from_min_max(
        rect.min + Vec2::splat(6.0),
        Pos2::new(rect.max.x - 6.0, rect.max.y - 30.0),
    );

    if let Some(t) = tex {
        let iw = img_size[0].max(1) as f32;
        let ih = img_size[1].max(1) as f32;
        let scale = (inner.width() / iw).min(inner.height() / ih);
        let draw_sz = Vec2::new(iw * scale, ih * scale);
        let img_rect = Rect::from_center_size(inner.center(), draw_sz);
        painter.image(
            t.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        painter.text(
            inner.center(),
            Align2::CENTER_CENTER,
            "Haz clic para cargar radiografía…",
            FontId::proportional(12.5),
            TEXT_MUTED,
        );
    }

    if let Some(b) = badge {
        let pill = Rect::from_min_size(
            Pos2::new(rect.max.x - 108.0, rect.min.y + 8.0),
            Vec2::new(100.0, 20.0),
        );
        painter.rect_filled(
            pill,
            CornerRadius::same(5),
            Color32::from_rgba_unmultiplied(15, 20, 28, 220),
        );
        painter.text(
            pill.center(),
            Align2::CENTER_CENTER,
            b,
            FontId::proportional(10.5),
            ACCENT_EMERALD,
        );
    }

    let cap = Rect::from_min_max(Pos2::new(rect.min.x, rect.max.y - 26.0), rect.max);
    painter.rect_filled(
        cap,
        CornerRadius::same(6),
        Color32::from_rgba_unmultiplied(13, 15, 20, 220),
    );
    painter.text(
        cap.center(),
        Align2::CENTER_CENTER,
        title,
        FontId::proportional(12.0),
        if resp.hovered() {
            Color32::WHITE
        } else {
            TEXT_MUTED
        },
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(if resp.hovered() { 1.6 } else { 1.0 }, border_col),
        egui::StrokeKind::Inside,
    );

    resp.clicked()
}

#[allow(clippy::too_many_arguments)]
fn draw_single_rx_viewer(
    ui: &mut Ui,
    slot: &mut RadiographImageSlot,
    tex_key: &str,
    detections: Option<&[PanoramicDetection]>,
    show_detections: bool,
    show_symmetry_grid: bool,
    dropped_loaded: &mut bool,
    drop_error: &mut Option<String>,
) {
    // Handle drag & drop onto viewer
    let dropped = ui.ctx().input(|i| i.raw.dropped_files.clone());
    for file in dropped {
        let p = file.path();
        if p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "heic" | "heif" | "bmp" | "webp"
            )
        }) {
            match slot.load_from_path(ui.ctx(), tex_key, p) {
                Ok(()) => *dropped_loaded = true,
                Err(e) => *drop_error = Some(e),
            }
        }
    }

    let rect = ui.available_rect_before_wrap();
    let resp = ui.allocate_rect(rect, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(13, 15, 20));

    let Some(ref tex) = slot.texture else {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Arrastra una radiografía aquí o cárgala desde el panel derecho.",
            FontId::proportional(13.5),
            TEXT_MUTED,
        );
        return;
    };

    // Smooth pinch/scroll zoom & drag pan
    if resp.hovered() {
        let zoom_delta = ui.ctx().input(|i| i.zoom_delta());
        let scroll_y = ui.ctx().input(|i| i.smooth_scroll_delta.y);
        if (zoom_delta - 1.0).abs() > 1e-4 {
            slot.zoom = (slot.zoom * zoom_delta).clamp(0.4, 8.0);
        } else if scroll_y.abs() > 0.5
            && ui.ctx().input(|i| i.modifiers.ctrl || i.modifiers.command)
        {
            slot.zoom = (slot.zoom * (1.0 + scroll_y * 0.004)).clamp(0.4, 8.0);
        }
    }
    if resp.dragged() {
        slot.pan += resp.drag_delta();
    }

    let iw = slot.image_size[0].max(1) as f32;
    let ih = slot.image_size[1].max(1) as f32;
    let fit = ((rect.width() - 24.0) / iw)
        .min((rect.height() - 24.0) / ih)
        .max(0.05);
    let draw_sz = Vec2::new(iw * fit * slot.zoom, ih * fit * slot.zoom);
    let img_rect = Rect::from_center_size(rect.center() + slot.pan, draw_sz);

    painter.image(
        tex.id(),
        img_rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );

    if show_symmetry_grid {
        let gcol = Color32::from_rgba_unmultiplied(56, 189, 248, 120);
        // Vertical facial midline
        painter.line_segment(
            [
                Pos2::new(img_rect.center().x, img_rect.min.y),
                Pos2::new(img_rect.center().x, img_rect.max.y),
            ],
            Stroke::new(1.4, gcol),
        );
        // Horizontal supraorbital, occlusal, and bigonial reference lines
        for frac in [0.30, 0.55, 0.75] {
            let y = img_rect.min.y + img_rect.height() * frac;
            painter.line_segment(
                [Pos2::new(img_rect.min.x, y), Pos2::new(img_rect.max.x, y)],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(56, 189, 248, 75)),
            );
        }
    }

    if show_detections && let Some(dets) = detections {
        for det in dets {
            let [x0, y0, x1, y1] = det.bbox_norm;
            let b_rect = Rect::from_min_max(
                Pos2::new(
                    img_rect.min.x + x0 * img_rect.width(),
                    img_rect.min.y + y0 * img_rect.height(),
                ),
                Pos2::new(
                    img_rect.min.x + x1 * img_rect.width(),
                    img_rect.min.y + y1 * img_rect.height(),
                ),
            );
            let col = det.color();
            painter.rect_stroke(
                b_rect,
                CornerRadius::same(4),
                Stroke::new(2.0, col),
                egui::StrokeKind::Outside,
            );
            let lbl = format!("{} {:.0}%", det.label, det.score * 100.0);
            let tag_pos = Pos2::new(b_rect.min.x, (b_rect.min.y - 16.0).max(img_rect.min.y));
            let tag_rect = Rect::from_min_size(
                tag_pos,
                Vec2::new((lbl.len() as f32 * 6.5 + 10.0).min(150.0), 16.0),
            );
            painter.rect_filled(
                tag_rect,
                CornerRadius::same(3),
                Color32::from_rgba_unmultiplied(15, 20, 28, 220),
            );
            painter.text(
                tag_rect.center(),
                Align2::CENTER_CENTER,
                lbl,
                FontId::proportional(10.0),
                col,
            );
        }
    }
}

fn pick_rx_file(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter(
            "Radiografías",
            &[
                "png", "jpg", "jpeg", "heic", "heif", "PNG", "JPG", "JPEG", "HEIC", "HEIF",
            ],
        )
        .pick_file()
}

fn apply_rx_adjustments(
    img: &DynamicImage,
    brightness: f32,
    contrast: f32,
    invert: bool,
) -> RgbaImage {
    let mut rgba = img.to_rgba8();
    if brightness.abs() < 1e-3 && (contrast - 1.0).abs() < 1e-3 && !invert {
        return rgba;
    }
    // 256-entry LUT avoids ~12M float ops per slider drag on 2K radiographs
    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let mut v = (i as f32 / 255.0 - 0.5) * contrast + 0.5 + brightness;
        if invert {
            v = 1.0 - v;
        }
        *slot = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    for px in rgba.pixels_mut() {
        px[0] = lut[px[0] as usize];
        px[1] = lut[px[1] as usize];
        px[2] = lut[px[2] as usize];
    }
    rgba
}

fn download_model_atomic(url: &str, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("No se pudo crear carpeta: {e}"))?;
    }
    let resp = ureq::get(url)
        .call()
        .map_err(|e| format!("Error descargando desde Hugging Face: {e}"))?;
    let mut reader = resp.into_body().into_reader();
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut reader, &mut bytes)
        .map_err(|e| format!("Error leyendo descarga: {e}"))?;
    if bytes.len() < 100_000 {
        return Err("Descarga incompleta del modelo ONNX.".into());
    }
    let tmp = dest.with_extension("onnx.tmp");
    std::fs::write(&tmp, &bytes).map_err(|e| format!("Error guardando temporal: {e}"))?;
    std::fs::rename(&tmp, dest).map_err(|e| format!("Error renombrando modelo: {e}"))?;
    Ok(())
}

/// Runs YOLO11n panoramic dental screening (`liodon-ai/dental-panoramic-detector`, 640×640 RGB).
#[cfg(feature = "photo-ai")]
fn run_panoramic_yolo_onnx(
    model_path: &Path,
    img: &DynamicImage,
    conf_thresh: f32,
) -> Result<Vec<PanoramicDetection>, String> {
    let env = orthocraft_core::shared_ort_env()?;
    let mut session = Session::builder(env)
        .map_err(|e| format!("ORT session builder error: {e}"))?
        .commit_from_file(model_path)
        .map_err(|e| format!("No se pudo cargar modelo panorámico ONNX: {e}"))?;

    let inp = 640u32;
    let rgb = img.to_rgb8();
    let (ow, oh) = (rgb.width() as f32, rgb.height() as f32);
    let scale = (inp as f32 / ow).min(inp as f32 / oh);
    let nw = ((ow * scale).round() as u32).clamp(1, inp);
    let nh = ((oh * scale).round() as u32).clamp(1, inp);
    let pad_x = (inp - nw) / 2;
    let pad_y = (inp - nh) / 2;

    let resized = imageops::resize(&rgb, nw, nh, imageops::FilterType::Triangle);
    let hw = (inp * inp) as usize;
    let mut nchw = vec![114.0f32 / 255.0; 3 * hw];
    for y in 0..nh {
        for x in 0..nw {
            let p = resized.get_pixel(x, y);
            let dst = ((y + pad_y) * inp + (x + pad_x)) as usize;
            nchw[dst] = p[0] as f32 / 255.0;
            nchw[hw + dst] = p[1] as f32 / 255.0;
            nchw[2 * hw + dst] = p[2] as f32 / 255.0;
        }
    }

    let tensor = Tensor::from_array(([1usize, 3, inp as usize, inp as usize], nchw))
        .map_err(|e| format!("Tensor error: {e}"))?;
    let outputs = session
        .run(ort::inputs![tensor])
        .map_err(|e| format!("Error ejecutando YOLO11n panorámico: {e}"))?;
    let (shape, data) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("Error leyendo tensor de salida: {e}"))?;

    // Standard Ultralytics YOLO11 ONNX output: [1, 4 + num_classes, num_boxes]
    if shape.len() < 3 {
        return Err(format!("Forma de salida inesperada: {:?}", shape));
    }
    let d1 = shape[1] as usize;
    let d2 = shape[2] as usize;
    let transposed = d1 < d2; // typical: d1 = 7 (4 + 3 classes), d2 = 8400
    let (num_attrs, num_boxes) = if transposed { (d1, d2) } else { (d2, d1) };
    if num_attrs < 5 {
        return Ok(Vec::new());
    }
    let Some(needed) = num_attrs.checked_mul(num_boxes) else {
        return Err("Dimensiones de salida YOLO panorámico inválidas (overflow).".into());
    };
    if data.len() < needed {
        return Err(format!(
            "Tensor YOLO panorámico truncado: {} < {needed}.",
            data.len()
        ));
    }
    let num_classes = num_attrs - 4;
    let class_names = [
        "Caries",
        "Lesión periapical",
        "Diente impactado",
        "Hallazgo",
    ];

    let get_val = |attr: usize, b: usize| -> f32 {
        if transposed {
            data[attr * num_boxes + b]
        } else {
            data[b * num_attrs + attr]
        }
    };

    let mut raw_dets = Vec::new();
    for b in 0..num_boxes {
        let mut best_c = 0usize;
        let mut best_s = 0.0f32;
        for c in 0..num_classes {
            let s = get_val(4 + c, b);
            if s > best_s {
                best_s = s;
                best_c = c;
            }
        }
        if best_s < conf_thresh {
            continue;
        }
        let cx = get_val(0, b);
        let cy = get_val(1, b);
        let bw = get_val(2, b);
        let bh = get_val(3, b);

        // Un-letterbox back to normalized [0..1] original image coords
        let x0 = ((cx - bw * 0.5 - pad_x as f32) / scale / ow).clamp(0.0, 1.0);
        let y0 = ((cy - bh * 0.5 - pad_y as f32) / scale / oh).clamp(0.0, 1.0);
        let x1 = ((cx + bw * 0.5 - pad_x as f32) / scale / ow).clamp(0.0, 1.0);
        let y1 = ((cy + bh * 0.5 - pad_y as f32) / scale / oh).clamp(0.0, 1.0);
        if (x1 - x0) < 0.008 || (y1 - y0) < 0.008 {
            continue;
        }
        let lbl = class_names
            .get(best_c)
            .copied()
            .unwrap_or("Hallazgo")
            .to_string();
        raw_dets.push(PanoramicDetection {
            class_id: best_c,
            label: lbl,
            score: best_s,
            bbox_norm: [x0, y0, x1, y1],
        });
    }

    // Class-aware NMS (IoU 0.45)
    raw_dets.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<PanoramicDetection> = Vec::new();
    for cand in raw_dets {
        let suppressed = kept
            .iter()
            .any(|k| k.class_id == cand.class_id && bbox_iou(k.bbox_norm, cand.bbox_norm) > 0.45);
        if !suppressed {
            kept.push(cand);
            if kept.len() >= 30 {
                break;
            }
        }
    }

    Ok(kept)
}

#[cfg(not(feature = "photo-ai"))]
fn run_panoramic_yolo_onnx(
    _model_path: &Path,
    _img: &DynamicImage,
    _conf_thresh: f32,
) -> Result<Vec<PanoramicDetection>, String> {
    Err("Soporte ONNX deshabilitado (compilado sin 'photo-ai').".into())
}

#[cfg(feature = "photo-ai")]
fn bbox_iou(a: [f32; 4], b: [f32; 4]) -> f32 {
    let ix0 = a[0].max(b[0]);
    let iy0 = a[1].max(b[1]);
    let ix1 = a[2].min(b[2]);
    let iy1 = a[3].min(b[3]);
    let inter = (ix1 - ix0).max(0.0) * (iy1 - iy0).max(0.0);
    let area_a = (a[2] - a[0]).max(0.0) * (a[3] - a[1]).max(0.0);
    let area_b = (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0);
    let union = (area_a + area_b - inter).max(1e-6);
    inter / union
}
