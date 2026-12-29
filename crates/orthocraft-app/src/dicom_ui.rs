use std::path::Path;

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, TextureHandle,
    TextureOptions, Ui, Vec2,
};
use orthocraft_dicom::{
    DicomVolume, MprPlane, VolumeRenderMode, WindowPreset, eval_catmull_rom_2d, generate_demo_cbct,
    load_dicom_path, reconstruct_panoramic_mip_rgba, render_mpr_slice_rgba, render_volume_3d_rgba,
};

use crate::theme::{
    ACCENT_AMBER, ACCENT_EMERALD, ACCENT_ROSE, ACCENT_TEAL, BG_CARD, BORDER_SUBTLE, TEXT_MUTED,
};

#[derive(Debug, Clone, Copy)]
struct SliceView2D {
    zoom: f32,
    pan: Vec2,
}

impl Default for SliceView2D {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: Vec2::ZERO,
        }
    }
}

fn fit_image_rect_view(bounds: Rect, tex_size: Vec2, view: SliceView2D) -> Rect {
    let base = fit_image_rect(bounds, tex_size);
    let size = base.size() * view.zoom.clamp(1.0, 8.0);
    Rect::from_center_size(base.center() + view.pan, size)
}

fn handle_mpr_zoom_pan_slice(
    ui: &Ui,
    resp: &egui::Response,
    view: &mut SliceView2D,
    slice_idx: &mut usize,
    max_slice: usize,
    dirty: &mut bool,
    allow_pan_drag: bool,
) {
    if resp.double_clicked() {
        *view = SliceView2D::default();
    }
    if allow_pan_drag && resp.dragged_by(egui::PointerButton::Primary) {
        view.pan += resp.drag_delta();
    }
    if resp.hovered() {
        let (scroll_delta, pinch, modifiers, has_line_wheel) = ui.input(|i| {
            let line_wheel = i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Line,
                        ..
                    }
                )
            });
            (
                i.smooth_scroll_delta,
                i.zoom_delta(),
                i.modifiers,
                line_wheel,
            )
        });
        if (pinch - 1.0).abs() > 1e-4 {
            view.zoom = (view.zoom * pinch).clamp(1.0, 8.0);
            if view.zoom <= 1.01 {
                view.pan = Vec2::ZERO;
            }
        } else if scroll_delta.y.abs() > 1.5 {
            if has_line_wheel || modifiers.command || modifiers.ctrl {
                let factor = (scroll_delta.y * 0.0025).exp();
                view.zoom = (view.zoom * factor).clamp(1.0, 8.0);
                if view.zoom <= 1.01 {
                    view.pan = Vec2::ZERO;
                }
            } else {
                let delta = if scroll_delta.y > 0.0 {
                    1isize
                } else {
                    -1isize
                };
                let next = (*slice_idx as isize + delta).clamp(0, max_slice as isize) as usize;
                if next != *slice_idx {
                    *slice_idx = next;
                    *dirty = true;
                }
            }
        }
    }
}

pub struct DicomUiState {
    pub volume: Option<DicomVolume>,
    pub axial_idx: usize,
    pub coronal_idx: usize,
    pub sagittal_idx: usize,
    pub preset: WindowPreset,
    pub window_width: f32,
    pub window_level: f32,
    pub pano_slab_mm: f64,
    pub arch_curve_mm: Vec<[f64; 2]>,
    pub dragging_curve_pt: Option<usize>,
    pub show_crosshair: bool,
    pub show_pano_curve: bool,
    pub quadrant4_3d: bool,
    pub maximized_quadrant: Option<usize>,
    pub vol_mode: VolumeRenderMode,
    pub vol_yaw: f32,
    pub vol_pitch: f32,
    pub vol_zoom: f32,
    pub vol_pan_mm: [f32; 2],
    pub vol_thresh_offset: f32,
    pub vol_is_dragging: bool,
    view_axial: SliceView2D,
    view_coronal: SliceView2D,
    view_sagittal: SliceView2D,
    pub status: Option<String>,
    pub status_is_error: bool,

    // Cached GPU textures (re-rendered only when dirty)
    tex_axial: Option<TextureHandle>,
    tex_coronal: Option<TextureHandle>,
    tex_sagittal: Option<TextureHandle>,
    tex_pano: Option<TextureHandle>,
    tex_vol3d: Option<TextureHandle>,
    dirty_axial: bool,
    dirty_coronal: bool,
    dirty_sagittal: bool,
    dirty_pano: bool,
    dirty_vol3d: bool,
}

impl Default for DicomUiState {
    fn default() -> Self {
        let (w, l) = WindowPreset::Bone.window_level();
        Self {
            volume: None,
            axial_idx: 0,
            coronal_idx: 0,
            sagittal_idx: 0,
            preset: WindowPreset::Bone,
            window_width: w,
            window_level: l,
            pano_slab_mm: 8.0,
            arch_curve_mm: Vec::new(),
            dragging_curve_pt: None,
            show_crosshair: true,
            show_pano_curve: true,
            quadrant4_3d: false,
            maximized_quadrant: None,
            vol_mode: VolumeRenderMode::Bone3D,
            vol_yaw: 0.35,
            vol_pitch: 0.12,
            vol_zoom: 1.0,
            vol_pan_mm: [0.0, 0.0],
            vol_thresh_offset: 0.0,
            vol_is_dragging: false,
            view_axial: SliceView2D::default(),
            view_coronal: SliceView2D::default(),
            view_sagittal: SliceView2D::default(),
            status: None,
            status_is_error: false,
            tex_axial: None,
            tex_coronal: None,
            tex_sagittal: None,
            tex_pano: None,
            tex_vol3d: None,
            dirty_axial: true,
            dirty_coronal: true,
            dirty_sagittal: true,
            dirty_pano: true,
            dirty_vol3d: true,
        }
    }
}

impl DicomUiState {
    pub fn clear_case(&mut self) {
        self.volume = None;
        self.axial_idx = 0;
        self.coronal_idx = 0;
        self.sagittal_idx = 0;
        self.arch_curve_mm.clear();
        self.dragging_curve_pt = None;
        self.tex_axial = None;
        self.tex_coronal = None;
        self.tex_sagittal = None;
        self.tex_pano = None;
        self.tex_vol3d = None;
        self.vol_is_dragging = false;
        self.maximized_quadrant = None;
        self.view_axial = SliceView2D::default();
        self.view_coronal = SliceView2D::default();
        self.view_sagittal = SliceView2D::default();
        self.status = None;
        self.status_is_error = false;
    }

    pub fn set_volume(&mut self, vol: DicomVolume) {
        self.axial_idx = vol.dims[2] / 2;
        self.coronal_idx = vol.dims[1] / 2;
        self.sagittal_idx = vol.dims[0] / 2;
        self.arch_curve_mm = vol.default_panoramic_curve_mm();
        self.status = Some(format!(
            "CBCT cargado: {} × {} × {} vóxeles ({:.2} mm)",
            vol.dims[0], vol.dims[1], vol.dims[2], vol.spacing_mm[0]
        ));
        self.status_is_error = false;
        self.volume = Some(vol);
        self.mark_all_dirty();
    }

    pub fn load_from_path(&mut self, path: &Path) {
        match load_dicom_path(path) {
            Ok(vol) => self.set_volume(vol),
            Err(err) => {
                self.status = Some(err.to_string());
                self.status_is_error = true;
            }
        }
    }

    pub fn load_demo(&mut self) {
        self.set_volume(generate_demo_cbct());
    }

    pub fn mark_all_dirty(&mut self) {
        self.dirty_axial = true;
        self.dirty_coronal = true;
        self.dirty_sagittal = true;
        self.dirty_pano = true;
        self.dirty_vol3d = true;
    }

    fn ensure_textures(&mut self, ctx: &egui::Context) {
        let Some(ref vol) = self.volume else {
            return;
        };
        if self.dirty_axial {
            let (w, h, rgba) = render_mpr_slice_rgba(
                vol,
                MprPlane::Axial,
                self.axial_idx,
                self.window_width,
                self.window_level,
            );
            let img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            self.tex_axial = Some(ctx.load_texture("cbct_axial", img, TextureOptions::LINEAR));
            self.dirty_axial = false;
        }
        if self.dirty_coronal {
            let (w, h, rgba) = render_mpr_slice_rgba(
                vol,
                MprPlane::Coronal,
                self.coronal_idx,
                self.window_width,
                self.window_level,
            );
            let img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            self.tex_coronal = Some(ctx.load_texture("cbct_coronal", img, TextureOptions::LINEAR));
            self.dirty_coronal = false;
        }
        if self.dirty_sagittal {
            let (w, h, rgba) = render_mpr_slice_rgba(
                vol,
                MprPlane::Sagittal,
                self.sagittal_idx,
                self.window_width,
                self.window_level,
            );
            let img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            self.tex_sagittal =
                Some(ctx.load_texture("cbct_sagittal", img, TextureOptions::LINEAR));
            self.dirty_sagittal = false;
        }
        if !self.quadrant4_3d && self.dirty_pano {
            let (w, h, rgba) = reconstruct_panoramic_mip_rgba(
                vol,
                &self.arch_curve_mm,
                self.pano_slab_mm,
                self.window_width,
                self.window_level,
            );
            let img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            self.tex_pano = Some(ctx.load_texture("cbct_pano", img, TextureOptions::LINEAR));
            self.dirty_pano = false;
        }
        if self.quadrant4_3d && self.dirty_vol3d {
            let res = if self.vol_is_dragging {
                172
            } else if self.maximized_quadrant == Some(3) {
                560
            } else {
                420
            };
            let rgba = render_volume_3d_rgba(
                vol,
                self.vol_mode,
                self.vol_yaw,
                self.vol_pitch,
                self.vol_zoom,
                self.vol_pan_mm,
                res,
                res,
                self.vol_thresh_offset,
            );
            let img = ColorImage::from_rgba_unmultiplied([res, res], &rgba);
            self.tex_vol3d = Some(ctx.load_texture("cbct_vol3d", img, TextureOptions::LINEAR));
            self.dirty_vol3d = false;
        }
    }
}

pub fn draw_dicom_side_panel(ui: &mut Ui, dicom: &mut DicomUiState) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.label(RichText::new("CBCT / DICOM").strong().size(15.0));
        ui.label(
            RichText::new("MPR sincronizado + reconstrucción panorámica curva (OPG).")
                .size(11.0)
                .color(TEXT_MUTED),
        );
        ui.add_space(8.0);

        // Load card
        egui::Frame::NONE
            .fill(BG_CARD)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Abrir .dcm…").clicked()
                        && let Some(file) = rfd::FileDialog::new()
                            .set_title("Seleccionar archivo CBCT / DICOM (.dcm)")
                            .add_filter("DICOM", &["dcm", "DCM", "dicom", "DICOM", "ima", "IMA"])
                            .pick_file()
                    {
                        dicom.load_from_path(&file);
                    }
                    if ui.button("Abrir carpeta…").clicked()
                        && let Some(dir) = rfd::FileDialog::new()
                            .set_title("Seleccionar carpeta de serie CBCT / DICOM")
                            .pick_folder()
                    {
                        dicom.load_from_path(&dir);
                    }
                    if ui.button("Demo CBCT").clicked() {
                        dicom.load_demo();
                    }
                });
                if let Some(ref vol) = dicom.volume {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "{} ({}) · {}×{}×{} · {:.2}×{:.2}×{:.2} mm",
                            vol.series_label,
                            vol.modality,
                            vol.dims[0],
                            vol.dims[1],
                            vol.dims[2],
                            vol.spacing_mm[0],
                            vol.spacing_mm[1],
                            vol.spacing_mm[2],
                        ))
                        .size(10.5)
                        .color(ACCENT_TEAL),
                    );
                    ui.label(
                        RichText::new(format!("Rango HU: {} .. {}", vol.min_hu, vol.max_hu))
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                    if ui.small_button("Limpiar serie").clicked() {
                        dicom.clear_case();
                    }
                }
                if let Some(ref msg) = dicom.status {
                    ui.label(RichText::new(msg).size(10.5).color(
                        if dicom.status_is_error {
                            ACCENT_ROSE
                        } else {
                            ACCENT_EMERALD
                        },
                    ));
                }
            });

        if let Some(vol_dims) = dicom.volume.as_ref().map(|v| v.dims) {
            ui.add_space(10.0);

            // Window / Level presets
            ui.label(RichText::new("Window / Level (HU)").strong().size(12.5));
            egui::Frame::NONE
                .fill(BG_CARD)
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for preset in WindowPreset::ALL {
                            if ui
                                .selectable_label(dicom.preset == preset, preset.label())
                                .clicked()
                            {
                                dicom.preset = preset;
                                let (w, l) = preset.window_level();
                                dicom.window_width = w;
                                dicom.window_level = l;
                                dicom.mark_all_dirty();
                            }
                        }
                    });
                    if ui
                        .add(egui::Slider::new(&mut dicom.window_width, 100.0..=5000.0).text("W"))
                        .changed()
                    {
                        dicom.mark_all_dirty();
                    }
                    if ui
                        .add(egui::Slider::new(&mut dicom.window_level, -1000.0..=2500.0).text("L"))
                        .changed()
                    {
                        dicom.mark_all_dirty();
                    }
                });

            ui.add_space(10.0);

            // Slice sliders
            ui.label(RichText::new("Cortes MPR").strong().size(12.5));
            egui::Frame::NONE
                .fill(BG_CARD)
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    let max_z = vol_dims[2].saturating_sub(1);
                    let max_y = vol_dims[1].saturating_sub(1);
                    let max_x = vol_dims[0].saturating_sub(1);
                    if ui
                        .add(egui::Slider::new(&mut dicom.axial_idx, 0..=max_z).text("Axial"))
                        .changed()
                    {
                        dicom.dirty_axial = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut dicom.coronal_idx, 0..=max_y).text("Coronal"))
                        .changed()
                    {
                        dicom.dirty_coronal = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut dicom.sagittal_idx, 0..=max_x).text("Sagital"))
                        .changed()
                    {
                        dicom.dirty_sagittal = true;
                    }
                    ui.separator();
                    ui.checkbox(&mut dicom.show_crosshair, "Mostrar cruceta sincronizada");
                    ui.checkbox(
                        &mut dicom.show_pano_curve,
                        "Mostrar curva panorámica (Axial)",
                    );
                    if ui
                        .add(
                            egui::Slider::new(&mut dicom.pano_slab_mm, 1.0..=24.0)
                                .text("Grosor OPG")
                                .suffix(" mm"),
                        )
                        .changed()
                    {
                        dicom.dirty_pano = true;
                    }
                    if ui.small_button("Restablecer curva OPG").clicked()
                        && let Some(ref vol) = dicom.volume
                    {
                        dicom.arch_curve_mm = vol.default_panoramic_curve_mm();
                        dicom.dirty_pano = true;
                    }
                });

            ui.add_space(10.0);

            // 4th Quadrant mode: Panoramic vs 3D Volume Rendering
            ui.label(RichText::new("Vista 4 / Render 3D CBCT").strong().size(12.5));
            egui::Frame::NONE
                .fill(BG_CARD)
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(!dicom.quadrant4_3d, "Panorámica OPG")
                            .clicked()
                        {
                            dicom.quadrant4_3d = false;
                            dicom.dirty_pano = true;
                        }
                        if ui
                            .selectable_label(dicom.quadrant4_3d, "3D Volumétrico")
                            .clicked()
                        {
                            dicom.quadrant4_3d = true;
                            dicom.dirty_vol3d = true;
                        }
                    });
                    if dicom.quadrant4_3d {
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            for mode in VolumeRenderMode::ALL {
                                if ui
                                    .selectable_label(dicom.vol_mode == mode, mode.label())
                                    .clicked()
                                {
                                    dicom.vol_mode = mode;
                                    dicom.dirty_vol3d = true;
                                }
                            }
                        });
                        if ui
                            .add(
                                egui::Slider::new(&mut dicom.vol_thresh_offset, -800.0..=800.0)
                                    .text("Umbral HU"),
                            )
                            .changed()
                        {
                            dicom.dirty_vol3d = true;
                        }
                        ui.horizontal(|ui| {
                            if ui.small_button("Frontal").clicked() {
                                dicom.vol_yaw = 0.0;
                                dicom.vol_pitch = 0.0;
                                dicom.vol_zoom = 1.0;
                                dicom.vol_pan_mm = [0.0, 0.0];
                                dicom.dirty_vol3d = true;
                            }
                            if ui.small_button("3/4").clicked() {
                                dicom.vol_yaw = 0.45;
                                dicom.vol_pitch = 0.12;
                                dicom.vol_zoom = 1.0;
                                dicom.vol_pan_mm = [0.0, 0.0];
                                dicom.dirty_vol3d = true;
                            }
                            if ui.small_button("Lateral").clicked() {
                                dicom.vol_yaw = std::f32::consts::FRAC_PI_2;
                                dicom.vol_pitch = 0.0;
                                dicom.vol_zoom = 1.0;
                                dicom.vol_pan_mm = [0.0, 0.0];
                                dicom.dirty_vol3d = true;
                            }
                            if ui.small_button("Superior").clicked() {
                                dicom.vol_yaw = 0.0;
                                dicom.vol_pitch = -1.52;
                                dicom.vol_zoom = 1.0;
                                dicom.vol_pan_mm = [0.0, 0.0];
                                dicom.dirty_vol3d = true;
                            }
                        });
                        ui.label(
                            RichText::new("Arrastrar/3 dedos: Pan · 2 dedos/Shift/Der.: Rotar · Pinch/Rueda: Zoom")
                                .size(10.0)
                                .color(TEXT_MUTED),
                        );
                    }
                });

            ui.add_space(10.0);
            ui.label(
                RichText::new(
                    "⚠ Visualizador CBCT de apoyo educativo/investigación. Verifica siempre en el software certificado del equipo antes de decidir tratamientos.",
                )
                .size(10.0)
                .color(ACCENT_AMBER),
            );
        }
    });
}

fn fit_image_rect(bounds: Rect, tex_size: Vec2) -> Rect {
    let inner = bounds.shrink(8.0);
    let scale = (inner.width() / tex_size.x.max(1.0))
        .min(inner.height() / tex_size.y.max(1.0))
        .max(0.01);
    let size = tex_size * scale;
    Rect::from_center_size(inner.center(), size)
}

pub fn draw_dicom_workspace(ui: &mut Ui, dicom: &mut DicomUiState) {
    let ctx = ui.ctx().clone();
    if dicom.volume.is_none() {
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(120.0);
                ui.label(
                    RichText::new("Visor CBCT / DICOM")
                        .strong()
                        .size(20.0)
                        .color(Color32::WHITE),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Abre una carpeta con cortes .dcm para ver Axial, Coronal, Sagital y Panorámica curva.",
                    )
                    .size(12.5)
                    .color(TEXT_MUTED),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui.button("Abrir .dcm…").clicked()
                        && let Some(file) = rfd::FileDialog::new()
                            .set_title("Seleccionar archivo CBCT / DICOM (.dcm)")
                            .add_filter("DICOM", &["dcm", "DCM", "dicom", "DICOM", "ima", "IMA"])
                            .pick_file()
                    {
                        dicom.load_from_path(&file);
                    }
                    if ui.button("Abrir carpeta…").clicked()
                        && let Some(dir) = rfd::FileDialog::new()
                            .set_title("Seleccionar carpeta de serie CBCT / DICOM")
                            .pick_folder()
                    {
                        dicom.load_from_path(&dir);
                    }
                    if ui.button("Cargar Demo CBCT").clicked() {
                        dicom.load_demo();
                    }
                });
            });
        });
        return;
    }

    dicom.ensure_textures(&ctx);
    let (dims, size_mm) = {
        let vol = dicom.volume.as_ref().unwrap();
        (vol.dims, vol.size_mm())
    };
    let [nx, ny, nz] = dims;

    let full = ui.available_rect_before_wrap();
    let half_w = full.width() * 0.5;
    let half_h = full.height() * 0.5;
    let quadrants = match dicom.maximized_quadrant {
        Some(_) => [full, full, full, full],
        None => [
            Rect::from_min_size(full.min, Vec2::new(half_w, half_h)), // Axial
            Rect::from_min_size(
                Pos2::new(full.min.x + half_w, full.min.y),
                Vec2::new(half_w, half_h),
            ), // Coronal
            Rect::from_min_size(
                Pos2::new(full.min.x, full.min.y + half_h),
                Vec2::new(half_w, half_h),
            ), // Sagittal
            Rect::from_min_size(
                Pos2::new(full.min.x + half_w, full.min.y + half_h),
                Vec2::new(half_w, half_h),
            ), // Panoramic / 3D
        ],
    };

    if dicom.maximized_quadrant.is_some() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        dicom.maximized_quadrant = None;
        if dicom.quadrant4_3d {
            dicom.dirty_vol3d = true;
        }
    }

    let show_q = |idx: usize| -> bool {
        dicom.maximized_quadrant.is_none() || dicom.maximized_quadrant == Some(idx)
    };

    let painter = ui.painter();
    for (idx, &q) in quadrants.iter().enumerate() {
        if !show_q(idx) {
            continue;
        }
        painter.rect_filled(q, CornerRadius::ZERO, Color32::from_rgb(10, 12, 16));
        painter.rect_stroke(
            q,
            CornerRadius::ZERO,
            Stroke::new(1.0, BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );
    }

    // 1. AXIAL (interactive crosshair + draggable 7-point panoramic spline + zoom/pan)
    if show_q(0)
        && let Some(ref tex) = dicom.tex_axial
    {
        let img_rect = fit_image_rect_view(quadrants[0], tex.resolution_vec2(), dicom.view_axial);
        let resp = ui.allocate_rect(quadrants[0], Sense::click_and_drag());
        let ax_painter = ui.painter().with_clip_rect(quadrants[0]);
        ax_painter.image(
            tex.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );

        let to_screen = |xy: [f64; 2]| -> Pos2 {
            Pos2::new(
                img_rect.min.x + (xy[0] / size_mm[0].max(1e-6)) as f32 * img_rect.width(),
                img_rect.min.y + (xy[1] / size_mm[1].max(1e-6)) as f32 * img_rect.height(),
            )
        };
        let to_mm = |sp: Pos2| -> [f64; 2] {
            let u = ((sp.x - img_rect.min.x) / img_rect.width().max(1.0)).clamp(0.0, 1.0) as f64;
            let v = ((sp.y - img_rect.min.y) / img_rect.height().max(1.0)).clamp(0.0, 1.0) as f64;
            [u * size_mm[0], v * size_mm[1]]
        };

        if dicom.show_crosshair {
            let cx = img_rect.min.x
                + (dicom.sagittal_idx as f32 / (nx.saturating_sub(1).max(1)) as f32)
                    * img_rect.width();
            let cy = img_rect.min.y
                + (dicom.coronal_idx as f32 / (ny.saturating_sub(1).max(1)) as f32)
                    * img_rect.height();
            ax_painter.line_segment(
                [Pos2::new(img_rect.min.x, cy), Pos2::new(img_rect.max.x, cy)],
                Stroke::new(1.0, ACCENT_TEAL),
            );
            ax_painter.line_segment(
                [Pos2::new(cx, img_rect.min.y), Pos2::new(cx, img_rect.max.y)],
                Stroke::new(1.0, ACCENT_AMBER),
            );
        }

        if dicom.show_pano_curve && dicom.arch_curve_mm.len() >= 2 {
            let dense = eval_catmull_rom_2d(&dicom.arch_curve_mm, 10);
            for seg in dense.windows(2) {
                ax_painter.line_segment(
                    [to_screen(seg[0]), to_screen(seg[1])],
                    Stroke::new(2.0, ACCENT_EMERALD),
                );
            }
            for &cp in &dicom.arch_curve_mm {
                let sp = to_screen(cp);
                ax_painter.circle_filled(sp, 4.5, ACCENT_EMERALD);
                ax_painter.circle_stroke(sp, 5.5, Stroke::new(1.0, Color32::WHITE));
            }
        }

        let (down, pressed, hover_pos) = ui.input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.primary_pressed(),
                i.pointer.hover_pos(),
            )
        });
        if pressed
            && dicom.show_pano_curve
            && let Some(p) = hover_pos
            && quadrants[0].contains(p)
        {
            let mut hit = None;
            for (i, &cp) in dicom.arch_curve_mm.iter().enumerate() {
                if to_screen(cp).distance(p) <= 10.0 {
                    hit = Some(i);
                    break;
                }
            }
            dicom.dragging_curve_pt = hit;
        }
        if !down {
            dicom.dragging_curve_pt = None;
        }
        handle_mpr_zoom_pan_slice(
            ui,
            &resp,
            &mut dicom.view_axial,
            &mut dicom.axial_idx,
            nz.saturating_sub(1),
            &mut dicom.dirty_axial,
            dicom.dragging_curve_pt.is_none(),
        );
        if let Some(i) = dicom.dragging_curve_pt
            && let Some(p) = hover_pos
        {
            dicom.arch_curve_mm[i] = to_mm(p);
            dicom.dirty_pano = true;
        } else if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
            && img_rect.contains(p)
        {
            let u = ((p.x - img_rect.min.x) / img_rect.width()).clamp(0.0, 1.0);
            let v = ((p.y - img_rect.min.y) / img_rect.height()).clamp(0.0, 1.0);
            dicom.sagittal_idx = (u * (nx.saturating_sub(1) as f32)).round() as usize;
            dicom.coronal_idx = (v * (ny.saturating_sub(1) as f32)).round() as usize;
            dicom.dirty_sagittal = true;
            dicom.dirty_coronal = true;
        }

        ax_painter.text(
            quadrants[0].min + Vec2::new(8.0, 6.0),
            egui::Align2::LEFT_TOP,
            format!(
                "Axial  {}/{}  ({:.1}×)",
                dicom.axial_idx + 1,
                nz,
                dicom.view_axial.zoom
            ),
            egui::FontId::proportional(11.5),
            ACCENT_TEAL,
        );
    }

    // 2. CORONAL
    if show_q(1)
        && let Some(ref tex) = dicom.tex_coronal
    {
        let img_rect = fit_image_rect_view(quadrants[1], tex.resolution_vec2(), dicom.view_coronal);
        let resp = ui.allocate_rect(quadrants[1], Sense::click_and_drag());
        let cor_painter = ui.painter().with_clip_rect(quadrants[1]);
        cor_painter.image(
            tex.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        if dicom.show_crosshair {
            let cx = img_rect.min.x
                + (dicom.sagittal_idx as f32 / (nx.saturating_sub(1).max(1)) as f32)
                    * img_rect.width();
            let cy = img_rect.min.y
                + ((nz.saturating_sub(1) - dicom.axial_idx) as f32
                    / (nz.saturating_sub(1).max(1)) as f32)
                    * img_rect.height();
            cor_painter.line_segment(
                [Pos2::new(img_rect.min.x, cy), Pos2::new(img_rect.max.x, cy)],
                Stroke::new(1.0, ACCENT_EMERALD),
            );
            cor_painter.line_segment(
                [Pos2::new(cx, img_rect.min.y), Pos2::new(cx, img_rect.max.y)],
                Stroke::new(1.0, ACCENT_AMBER),
            );
        }
        handle_mpr_zoom_pan_slice(
            ui,
            &resp,
            &mut dicom.view_coronal,
            &mut dicom.coronal_idx,
            ny.saturating_sub(1),
            &mut dicom.dirty_coronal,
            true,
        );
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
            && img_rect.contains(p)
        {
            let u = ((p.x - img_rect.min.x) / img_rect.width()).clamp(0.0, 1.0);
            let v = ((p.y - img_rect.min.y) / img_rect.height()).clamp(0.0, 1.0);
            dicom.sagittal_idx = (u * (nx.saturating_sub(1) as f32)).round() as usize;
            dicom.axial_idx = ((1.0 - v) * (nz.saturating_sub(1) as f32)).round() as usize;
            dicom.dirty_sagittal = true;
            dicom.dirty_axial = true;
        }
        cor_painter.text(
            quadrants[1].min + Vec2::new(8.0, 6.0),
            egui::Align2::LEFT_TOP,
            format!(
                "Coronal  {}/{}  ({:.1}×)",
                dicom.coronal_idx + 1,
                ny,
                dicom.view_coronal.zoom
            ),
            egui::FontId::proportional(11.5),
            ACCENT_AMBER,
        );
    }

    // 3. SAGITTAL
    if show_q(2)
        && let Some(ref tex) = dicom.tex_sagittal
    {
        let img_rect =
            fit_image_rect_view(quadrants[2], tex.resolution_vec2(), dicom.view_sagittal);
        let resp = ui.allocate_rect(quadrants[2], Sense::click_and_drag());
        let sag_painter = ui.painter().with_clip_rect(quadrants[2]);
        sag_painter.image(
            tex.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        if dicom.show_crosshair {
            let cx = img_rect.min.x
                + (dicom.coronal_idx as f32 / (ny.saturating_sub(1).max(1)) as f32)
                    * img_rect.width();
            let cy = img_rect.min.y
                + ((nz.saturating_sub(1) - dicom.axial_idx) as f32
                    / (nz.saturating_sub(1).max(1)) as f32)
                    * img_rect.height();
            sag_painter.line_segment(
                [Pos2::new(img_rect.min.x, cy), Pos2::new(img_rect.max.x, cy)],
                Stroke::new(1.0, ACCENT_EMERALD),
            );
            sag_painter.line_segment(
                [Pos2::new(cx, img_rect.min.y), Pos2::new(cx, img_rect.max.y)],
                Stroke::new(1.0, ACCENT_TEAL),
            );
        }
        handle_mpr_zoom_pan_slice(
            ui,
            &resp,
            &mut dicom.view_sagittal,
            &mut dicom.sagittal_idx,
            nx.saturating_sub(1),
            &mut dicom.dirty_sagittal,
            true,
        );
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
            && img_rect.contains(p)
        {
            let u = ((p.x - img_rect.min.x) / img_rect.width()).clamp(0.0, 1.0);
            let v = ((p.y - img_rect.min.y) / img_rect.height()).clamp(0.0, 1.0);
            dicom.coronal_idx = (u * (ny.saturating_sub(1) as f32)).round() as usize;
            dicom.axial_idx = ((1.0 - v) * (nz.saturating_sub(1) as f32)).round() as usize;
            dicom.dirty_coronal = true;
            dicom.dirty_axial = true;
        }
        sag_painter.text(
            quadrants[2].min + Vec2::new(8.0, 6.0),
            egui::Align2::LEFT_TOP,
            format!(
                "Sagital  {}/{}  ({:.1}×)",
                dicom.sagittal_idx + 1,
                nx,
                dicom.view_sagittal.zoom
            ),
            egui::FontId::proportional(11.5),
            Color32::from_rgb(192, 132, 252),
        );
    }

    // 4. PANORAMIC CURVE RECONSTRUCTION (OPG MIP) OR 3D VOLUME RENDERING
    if show_q(3) && dicom.quadrant4_3d {
        let resp = ui.allocate_rect(quadrants[3], Sense::click_and_drag());
        let shift = ui.input(|i| i.modifiers.shift);
        let mut interacting = false;

        // Trackpad / mouse ergonomics matching 3D STL viewport:
        // - Left-click / 3-finger drag: Pan
        // - 2-finger slide / Right-click / Middle-click / Shift+drag: Orbit
        // - Pinch / Cmd+scroll / Mouse wheel: Zoom
        if resp.dragged_by(egui::PointerButton::Primary) && !shift {
            let delta = resp.drag_delta();
            let max_dim = size_mm[0].max(size_mm[1]).max(size_mm[2]).max(1.0) as f32;
            let mm_per_px = (max_dim * 1.24 / dicom.vol_zoom.max(0.35))
                / quadrants[3].width().min(quadrants[3].height()).max(1.0);
            dicom.vol_pan_mm[0] -= delta.x * mm_per_px;
            dicom.vol_pan_mm[1] += delta.y * mm_per_px;
            interacting = true;
            dicom.dirty_vol3d = true;
        } else if resp.dragged_by(egui::PointerButton::Secondary)
            || resp.dragged_by(egui::PointerButton::Middle)
            || (resp.dragged_by(egui::PointerButton::Primary) && shift)
        {
            let delta = resp.drag_delta();
            dicom.vol_yaw += delta.x * 0.012;
            dicom.vol_pitch = (dicom.vol_pitch + delta.y * 0.012).clamp(-1.55, 1.55);
            interacting = true;
            dicom.dirty_vol3d = true;
        }

        if resp.hovered() {
            let (scroll_delta, pinch, modifiers, has_line_wheel) = ui.input(|i| {
                let line_wheel = i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Line,
                            ..
                        }
                    )
                });
                (
                    i.smooth_scroll_delta,
                    i.zoom_delta(),
                    i.modifiers,
                    line_wheel,
                )
            });

            if (pinch - 1.0).abs() > 1e-4 {
                dicom.vol_zoom = (dicom.vol_zoom * pinch).clamp(0.35, 5.0);
                interacting = true;
                dicom.dirty_vol3d = true;
            } else if scroll_delta.length_sq() > 0.0 {
                if has_line_wheel || modifiers.command || modifiers.ctrl {
                    let factor = (scroll_delta.y * 0.0025).exp();
                    dicom.vol_zoom = (dicom.vol_zoom * factor).clamp(0.35, 5.0);
                } else {
                    dicom.vol_yaw += scroll_delta.x * 0.010;
                    dicom.vol_pitch = (dicom.vol_pitch - scroll_delta.y * 0.010).clamp(-1.55, 1.55);
                }
                interacting = true;
                dicom.dirty_vol3d = true;
            }
        }

        if interacting {
            dicom.vol_is_dragging = true;
        } else if dicom.vol_is_dragging {
            dicom.vol_is_dragging = false;
            dicom.dirty_vol3d = true;
        }
        if let Some(ref tex) = dicom.tex_vol3d {
            let img_rect = fit_image_rect(quadrants[3], tex.resolution_vec2());
            ui.painter().image(
                tex.id(),
                img_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        ui.painter().text(
            quadrants[3].min + Vec2::new(8.0, 6.0),
            egui::Align2::LEFT_TOP,
            format!("3D Volumétrico · {}", dicom.vol_mode.label()),
            egui::FontId::proportional(11.5),
            ACCENT_TEAL,
        );
    } else if show_q(3)
        && let Some(ref tex) = dicom.tex_pano
    {
        let img_rect = fit_image_rect(quadrants[3], tex.resolution_vec2());
        ui.painter().image(
            tex.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        ui.painter().text(
            quadrants[3].min + Vec2::new(8.0, 6.0),
            egui::Align2::LEFT_TOP,
            format!("Panorámica curva (MIP {:.0} mm)", dicom.pano_slab_mm),
            egui::FontId::proportional(11.5),
            ACCENT_EMERALD,
        );
    }

    // Top-right maximize / restore button overlay on every visible quadrant
    let mut toggle_quad: Option<usize> = None;
    for (idx, &q) in quadrants.iter().enumerate() {
        if !show_q(idx) {
            continue;
        }
        let is_max = dicom.maximized_quadrant == Some(idx);
        let btn_size = if is_max {
            Vec2::new(76.0, 22.0)
        } else {
            Vec2::new(26.0, 22.0)
        };
        let btn_rect = Rect::from_min_size(
            Pos2::new(q.max.x - btn_size.x - 6.0, q.min.y + 5.0),
            btn_size,
        );
        let btn_resp = ui.interact(
            btn_rect,
            egui::Id::unique(("cbct_quad_max_btn", idx)),
            Sense::click(),
        );
        let bg = if btn_resp.hovered() {
            Color32::from_rgba_unmultiplied(45, 55, 72, 235)
        } else {
            Color32::from_rgba_unmultiplied(20, 24, 32, 200)
        };
        ui.painter()
            .rect_filled(btn_rect, CornerRadius::same(5), bg);
        ui.painter().rect_stroke(
            btn_rect,
            CornerRadius::same(5),
            Stroke::new(1.0, BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            btn_rect.center(),
            egui::Align2::CENTER_CENTER,
            if is_max { "↙ 4 vistas" } else { "⛶" },
            egui::FontId::proportional(11.5),
            Color32::WHITE,
        );
        if btn_resp.clicked() {
            toggle_quad = Some(idx);
        }
    }
    if let Some(idx) = toggle_quad {
        dicom.maximized_quadrant = if dicom.maximized_quadrant == Some(idx) {
            None
        } else {
            Some(idx)
        };
        if idx == 3 && dicom.quadrant4_3d {
            dicom.dirty_vol3d = true;
        }
    }
}
