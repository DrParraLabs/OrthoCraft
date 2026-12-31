mod modals;
mod models_3d;
mod viewport_3d;

use eframe::egui::{self, Align, Color32, CornerRadius, Layout, RichText, Stroke, Ui};
use egui_wgpu::RenderState;
use orthocraft_core::ArchKind;
use orthocraft_ortho::{BoltonDiagnosis, CrowdingSeverity};

use crate::dicom_ui::{draw_dicom_side_panel, draw_dicom_workspace};
use crate::photos_ui::{draw_photos_side_panel, draw_photos_workspace};
use crate::radiographs_ui::{draw_radiographs_side_panel, draw_radiographs_workspace};
use crate::state::{AppState, SegmentationSource, ToolMode, UndoAction3D, WorkspaceMode};
use crate::theme::{
    ACCENT_AMBER, ACCENT_EMERALD, ACCENT_ROSE, ACCENT_TEAL, BORDER_SUBTLE, TEXT_MUTED, card_frame,
    inspector_section, set_inspector_section_open,
};

pub struct OrthoCraftApp {
    state: AppState,
}

impl OrthoCraftApp {
    pub fn new(wgpu_state: Option<RenderState>) -> Self {
        Self {
            state: AppState::new(wgpu_state),
        }
    }
}

impl eframe::App for OrthoCraftApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.state.applied_theme != Some(self.state.clinical_theme) {
            crate::theme::apply_clinical_theme(&ctx, self.state.clinical_theme);
            self.state.applied_theme = Some(self.state.clinical_theme);
        }
        self.state.ceph_ui.poll_background_tasks();
        self.state.radiographs_ui.poll_background_tasks(&ctx);
        self.state.photos_ui.poll_background_tasks(&ctx);
        self.state.poll_background_segmentation(&ctx);
        self.state.poll_templates_download(&ctx);
        self.state.updater.poll(&ctx);
        if self.state.dicom_ui.dicom_root_changed {
            self.state.dicom_ui.dicom_root_changed = false;
            self.state.save_user_preferences();
        }
        if self.state.ceph_ui.custom_defs_changed {
            self.state.ceph_ui.custom_defs_changed = false;
            self.state.save_user_preferences();
        }
        if self.state.dicom_ui.volume.is_none() && self.state.dicom_ui.gpu_needs_release {
            if let Some(ref rs) = self.state.wgpu_state {
                orthocraft_render::remove_volume(rs);
            }
            self.state.dicom_ui.gpu_needs_release = false;
        }
        self.state.sync_active_patient_media_and_autosave();
        self.handle_shortcuts(&ctx);
        self.handle_dropped_files(&ctx);

        if self.state.show_welcome {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(crate::theme::palette(&ctx).bg_panel))
                .show(ui, |ui| {
                    self.draw_welcome_screen(ui);
                });
            if self.state.show_model_setup {
                self.draw_model_setup_window(&ctx);
            }
            if self.state.show_patients_window {
                self.draw_patients_window(&ctx);
            }
            if self.state.updater.show_window {
                self.state.updater.draw_window(&ctx);
            }
            return;
        }

        let panel_style = ui.style().clone();

        if !self.state.presentation_mode {
            egui::Panel::top("top_bar")
                .frame(
                    egui::Frame::side_top_panel(&panel_style)
                        .inner_margin(egui::Margin::symmetric(12, 8)),
                )
                .show(ui, |ui| {
                    self.draw_top_bar(ui);
                });

            egui::Panel::bottom("status_bar")
                .frame(
                    egui::Frame::side_top_panel(&panel_style)
                        .inner_margin(egui::Margin::symmetric(12, 5)),
                )
                .show(ui, |ui| {
                    self.draw_status_bar(ui);
                });

            egui::Panel::right("clinical_panel")
                .resizable(true)
                .default_size(350.0)
                .size_range(300.0..=480.0)
                .frame(
                    egui::Frame::side_top_panel(&panel_style).inner_margin(egui::Margin::same(12)),
                )
                .show(ui, |ui| match self.state.workspace_mode {
                    WorkspaceMode::Models3D => self.draw_side_panel(ui),
                    WorkspaceMode::Cephalometry2D => {
                        let clinic_logo = self.state.cached_clinic_logo();
                        let profile_photo = self
                            .state
                            .photos_ui
                            .photos
                            .get(&orthocraft_vault::PhotoSlot::ExtraoralProfile)
                            .map(|p| (&p.texture, p.display_size));
                        let saved_visits: Vec<(i64, String)> = self
                            .state
                            .visits_cache
                            .iter()
                            .filter(|v| Some(v.id) != self.state.loaded_visit_id)
                            .map(|v| (v.id, format!("{} · {}", v.label, v.date_iso)))
                            .collect();
                        let (ty, tm, td) = orthocraft_vault::today_ymd();
                        let active_patient_name = self
                            .state
                            .active_patient_id
                            .and_then(|pid| self.state.patients_cache.iter().find(|p| p.id == pid))
                            .map(|p| p.code_or_name.clone())
                            .unwrap_or_default();
                        let (visit_label, date_iso) = self
                            .state
                            .active_visit_id
                            .and_then(|vid| self.state.visits_cache.iter().find(|v| v.id == vid))
                            .map(|v| (v.label.clone(), v.date_iso.clone()))
                            .unwrap_or_else(|| (String::new(), format!("{ty:04}-{tm:02}-{td:02}")));
                        let custom_metrics = if self.state.ceph_ui.export_include_custom {
                            self.state
                                .ceph_ui
                                .custom_defs
                                .iter()
                                .map(|def| {
                                    (
                                        def.name.clone(),
                                        orthocraft_ceph::evaluate_custom_metric(
                                            def,
                                            &self.state.ceph_ui.points,
                                            self.state.ceph_ui.calibration,
                                        ),
                                        def.kind.unit(),
                                        def.norm,
                                    )
                                })
                                .collect()
                        } else {
                            Vec::new()
                        };
                        let enabled_panels: Vec<orthocraft_ceph::CephPanel> = self
                            .state
                            .ceph_ui
                            .export_panels
                            .iter()
                            .filter_map(|&(panel, enabled)| enabled.then_some(panel))
                            .collect();
                        let clinic_logo_markdown_path =
                            (!self.state.clinic_logo_path.trim().is_empty())
                                .then(|| self.state.clinic_logo_path.trim().to_string());
                        let report_header = orthocraft_ceph::CephReportHeader {
                            clinic_name: self.state.clinic_name.clone(),
                            doctor_name: self.state.doctor_name.clone(),
                            patient_name: active_patient_name,
                            visit_label,
                            date_iso,
                            custom_metrics,
                            enabled_panels: Some(enabled_panels),
                            include_profilogram: self.state.ceph_ui.export_include_profilogram,
                            clinical_notes: self.state.ceph_ui.export_clinical_notes.clone(),
                            clinic_logo,
                            clinic_logo_markdown_path,
                        };
                        draw_radiographs_side_panel(
                            ui,
                            &mut self.state.radiographs_ui,
                            &mut self.state.ceph_ui,
                            profile_photo,
                            &saved_visits,
                            &report_header,
                        );
                        if self.state.ceph_ui.export_prefs_changed {
                            self.state.ceph_ui.export_prefs_changed = false;
                            self.state.save_user_preferences();
                        }
                        if let Some(vid) = self.state.ceph_ui.superimpose_load_request.take()
                            && let Some(ref vault) = self.state.vault
                            && let Ok(snap) = vault.load_visit_snapshot(vid)
                        {
                            let mut pts = std::collections::HashMap::new();
                            for (code, pt) in snap.ceph_landmarks {
                                if let Some(id) = orthocraft_ceph::landmark_from_code(&code) {
                                    pts.insert(id, pt);
                                }
                            }
                            if pts.is_empty() {
                                self.state.ceph_ui.status = Some(
                                    "La visita seleccionada no tiene landmarks cefalométricos."
                                        .into(),
                                );
                            } else {
                                let label = self
                                    .state
                                    .visits_cache
                                    .iter()
                                    .find(|v| v.id == vid)
                                    .map(|v| format!("{} · {}", v.label, v.date_iso))
                                    .unwrap_or_else(|| format!("Visita #{vid}"));
                                self.state.ceph_ui.superimpose_visit_id = Some(vid);
                                self.state.ceph_ui.superimpose_label = Some(label);
                                self.state.ceph_ui.superimpose_points = pts;
                                self.state.ceph_ui.superimpose_cal =
                                    snap.ceph_pixels_per_mm.map(|px| {
                                        orthocraft_ceph::CephCalibration {
                                            pixels_per_mm: px,
                                            reference_mm: 10.0,
                                        }
                                    });
                                self.state.ceph_ui.superimpose_enabled = true;
                            }
                        }
                    }
                    WorkspaceMode::ClinicalPhotos => {
                        let saved_visits: Vec<(i64, String)> = self
                            .state
                            .visits_cache
                            .iter()
                            .filter(|v| Some(v.id) != self.state.loaded_visit_id)
                            .map(|v| (v.id, format!("{} · {}", v.label, v.date_iso)))
                            .collect();
                        draw_photos_side_panel(ui, &mut self.state.photos_ui, &saved_visits);
                        if let Some(vid) = self.state.photos_ui.compare_load_request.take()
                            && let Some(ref vault) = self.state.vault
                            && let Ok(snap) = vault.load_visit_snapshot(vid)
                        {
                            let slot = self.state.photos_ui.selected_slot;
                            if let Some(rec) = snap.photos.get(&slot) {
                                let root = AppState::vault_root_dir();
                                let resolved =
                                    orthocraft_vault::resolve_vault_path(&root, &rec.path);
                                let crypto = vault.crypto();
                                let bytes = if resolved.extension().and_then(|e| e.to_str())
                                    == Some("enc")
                                {
                                    orthocraft_vault::read_patient_media_bytes(
                                        &resolved,
                                        crypto,
                                        self.state.active_patient_id,
                                        "photos",
                                    )
                                    .ok()
                                } else {
                                    crate::photos_ui::read_image_bytes_supporting_heic(&resolved)
                                        .ok()
                                };
                                if let Some(b) = bytes
                                    && let Ok(img) = image::load_from_memory(&b)
                                {
                                    let rgba = crate::photos_ui::apply_photo_edits(&img, rec, None);
                                    let sz = [rgba.width() as usize, rgba.height() as usize];
                                    let ci =
                                        egui::ColorImage::from_rgba_unmultiplied(sz, rgba.as_raw());
                                    let tex = ctx.load_texture(
                                        "photo_compare_before",
                                        ci,
                                        egui::TextureOptions::LINEAR,
                                    );
                                    let label = self
                                        .state
                                        .visits_cache
                                        .iter()
                                        .find(|v| v.id == vid)
                                        .map(|v| format!("{} · {}", v.label, v.date_iso))
                                        .unwrap_or_else(|| format!("Visita #{vid}"));
                                    self.state.photos_ui.compare_visit_id = Some(vid);
                                    self.state.photos_ui.compare_slot = Some(slot);
                                    self.state.photos_ui.compare_texture = Some(tex);
                                    self.state.photos_ui.compare_size = sz;
                                    self.state.photos_ui.compare_label = Some(label);
                                }
                            } else {
                                self.state.photos_ui.compare_texture = None;
                                self.state.photos_ui.compare_slot = Some(slot);
                                self.state.photos_ui.status = Some(
                                    "La visita seleccionada no tiene foto para esta vista.".into(),
                                );
                            }
                        }
                    }
                    WorkspaceMode::DicomCbct => draw_dicom_side_panel(
                        ui,
                        &mut self.state.dicom_ui,
                        self.state.upper.as_ref().map(|a| &a.mesh),
                        self.state.lower.as_ref().map(|a| &a.mesh),
                    ),
                });
        } else if self.state.workspace_mode == WorkspaceMode::Models3D && self.state.sim_playing {
            let kind = self.state.sim_arch;
            if self.state.active_simulation(kind).is_some() {
                let dt = ui.input(|i| i.unstable_dt).min(0.05);
                self.state.sim_progress += dt * 0.28;
                if self.state.sim_progress >= 1.0 {
                    self.state.sim_progress = 1.0;
                    self.state.sim_playing = false;
                }
                self.state
                    .apply_simulation_progress(kind, self.state.sim_progress);
                ctx.request_repaint();
            } else {
                self.state.sim_playing = false;
            }
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::from_rgb(17, 19, 24)))
            .show(ui, |ui| match self.state.workspace_mode {
                WorkspaceMode::Models3D => self.draw_viewport(ui),
                WorkspaceMode::Cephalometry2D => draw_radiographs_workspace(
                    ui,
                    &mut self.state.radiographs_ui,
                    &mut self.state.ceph_ui,
                ),
                WorkspaceMode::ClinicalPhotos => {
                    let slot = self.state.photos_ui.selected_slot;
                    if self.state.presentation_mode
                        && let Some(ref before_tex) = self.state.photos_ui.compare_texture
                        && let Some(after_photo) = self.state.photos_ui.photos.get(&slot)
                    {
                        let r = ui.available_rect_before_wrap().shrink(24.0);
                        let (iw, ih) = (
                            after_photo.display_size[0].max(1) as f32,
                            after_photo.display_size[1].max(1) as f32,
                        );
                        let scale = (r.width() / iw).min(r.height() / ih).max(0.05);
                        let img_rect = egui::Rect::from_center_size(
                            r.center(),
                            egui::Vec2::new(iw * scale, ih * scale),
                        );
                        let painter = ui.painter_at(img_rect);
                        let split_x = img_rect.left()
                            + img_rect.width()
                                * self.state.photos_ui.compare_curtain_frac.clamp(0.0, 1.0);
                        painter.image(
                            after_photo.texture.id(),
                            img_rect,
                            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        let left_rect = egui::Rect::from_min_max(
                            img_rect.min,
                            egui::Pos2::new(split_x, img_rect.max.y),
                        );
                        painter.with_clip_rect(left_rect).image(
                            before_tex.id(),
                            img_rect,
                            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        painter.line_segment(
                            [
                                egui::Pos2::new(split_x, img_rect.top()),
                                egui::Pos2::new(split_x, img_rect.bottom()),
                            ],
                            Stroke::new(2.0, ACCENT_AMBER),
                        );
                        if let Some(ref lbl) = self.state.photos_ui.compare_label {
                            painter.text(
                                img_rect.left_top() + egui::Vec2::new(10.0, 10.0),
                                egui::Align2::LEFT_TOP,
                                lbl,
                                egui::FontId::proportional(13.0),
                                ACCENT_AMBER,
                            );
                        }
                    } else {
                        draw_photos_workspace(ui, &mut self.state.photos_ui);
                    }
                }
                WorkspaceMode::DicomCbct => draw_dicom_workspace(
                    ui,
                    &mut self.state.dicom_ui,
                    self.state.wgpu_state.as_ref(),
                ),
            });

        if self.state.presentation_mode {
            self.draw_presentation_hud(&ctx);
        }

        if self.state.show_model_setup {
            self.draw_model_setup_window(&ctx);
        }
        if self.state.show_patients_window {
            self.draw_patients_window(&ctx);
        }
        if self.state.updater.show_window {
            self.state.updater.draw_window(&ctx);
        }
    }
}

impl OrthoCraftApp {
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        ctx.input(|i| {
            if (i.modifiers.command || i.modifiers.ctrl) && i.key_pressed(egui::Key::Z) {
                match self.state.workspace_mode {
                    WorkspaceMode::Models3D => self.state.undo_3d(),
                    WorkspaceMode::Cephalometry2D => self.state.ceph_ui.undo(),
                    WorkspaceMode::ClinicalPhotos => self.state.photos_ui.undo(ctx),
                    WorkspaceMode::DicomCbct => {}
                }
            }
            if i.key_pressed(egui::Key::M) {
                self.state.tool_mode = match self.state.tool_mode {
                    ToolMode::MeasurePointToPoint => {
                        self.state.pending_point = None;
                        ToolMode::Navigate
                    }
                    _ => ToolMode::MeasurePointToPoint,
                };
            }
            if i.key_pressed(egui::Key::F11) {
                self.state.presentation_mode = !self.state.presentation_mode;
            }
            if i.key_pressed(egui::Key::Escape) {
                if self.state.presentation_mode
                    && self.state.photos_ui.fullscreen_slot.is_none()
                    && self.state.dicom_ui.maximized_quadrant.is_none()
                {
                    self.state.presentation_mode = false;
                }
                self.state.pending_point = None;
                self.state.tool_mode = ToolMode::Navigate;
            }
            if i.key_pressed(egui::Key::F) {
                self.state.fit_camera();
            }
        });
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for file in dropped {
            let path = file.path();
            if !path.as_os_str().is_empty() {
                let is_mesh = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    matches!(e.to_ascii_lowercase().as_str(), "stl" | "ply" | "obj")
                });
                let is_dcm = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    matches!(e.to_ascii_lowercase().as_str(), "dcm" | "dicom" | "ima")
                });
                if is_mesh {
                    let kind = self.state.infer_drop_arch(path);
                    self.state.load_arch_from_path(kind, path);
                } else if is_dcm || path.is_dir() {
                    self.state.workspace_mode = WorkspaceMode::DicomCbct;
                    self.state.dicom_ui.load_from_path(path);
                } else {
                    self.state.status_message = Some(
                        "Formato no soportado aún. Arrastra un archivo .STL, .PLY, .OBJ o .DCM"
                            .into(),
                    );
                }
            }
        }
    }

    fn draw_top_bar(&mut self, ui: &mut Ui) {
        let pal = crate::theme::palette(ui.ctx());
        ui.horizontal(|ui| {
            if ui
                .button(
                    RichText::new("OrthoCraft")
                        .strong()
                        .size(14.5)
                        .color(pal.text_strong),
                )
                .on_hover_text("Volver a la pantalla de inicio")
                .clicked()
            {
                self.state.presentation_mode = false;
                self.state.show_welcome = true;
            }
            ui.label(
                RichText::new(format!("v{} · Local", env!("CARGO_PKG_VERSION")))
                    .size(11.0)
                    .color(pal.accent_emerald),
            );

            ui.separator();

            // Workspace mode switcher with live case pipeline status dots
            let n_rx = usize::from(self.state.radiographs_ui.panoramic.is_loaded())
                + usize::from(self.state.ceph_ui.texture.is_some())
                + usize::from(self.state.radiographs_ui.frontal_pa.is_loaded());
            let tabs = format_case_pipeline_tabs(
                self.state.photos_ui.photos.len(),
                n_rx,
                !self.state.ceph_ui.points.is_empty(),
                self.state.upper.is_some(),
                self.state.lower.is_some(),
                self.state.dicom_ui.volume.is_some(),
            );
            let modes = [
                WorkspaceMode::ClinicalPhotos,
                WorkspaceMode::Cephalometry2D,
                WorkspaceMode::Models3D,
                WorkspaceMode::DicomCbct,
            ];
            for (mode, (lbl, populated)) in modes.into_iter().zip(tabs) {
                let selected = self.state.workspace_mode == mode;
                let text = if selected {
                    RichText::new(lbl).strong()
                } else if populated {
                    RichText::new(lbl).color(pal.accent_emerald)
                } else {
                    RichText::new(lbl)
                };
                if ui.selectable_label(selected, text).clicked() {
                    self.state.workspace_mode = mode;
                }
            }

            ui.separator();

            let active_patient_lbl = self
                .state
                .active_patient_id
                .and_then(|pid| self.state.patients_cache.iter().find(|p| p.id == pid))
                .map(|p| format!("Paciente: {}", p.code_or_name))
                .unwrap_or_else(|| "Pacientes".to_string());
            if ui
                .button(active_patient_lbl)
                .on_hover_text("Registro local opt-in de pacientes y visitas (SQLite)")
                .clicked()
            {
                self.state.show_patients_window = !self.state.show_patients_window;
                if self.state.show_patients_window {
                    self.state.ensure_vault_open();
                }
            }

            let can_undo = match self.state.workspace_mode {
                WorkspaceMode::Models3D => self.state.can_undo_3d(),
                WorkspaceMode::Cephalometry2D => self.state.ceph_ui.can_undo(),
                WorkspaceMode::ClinicalPhotos => self.state.photos_ui.can_undo(),
                WorkspaceMode::DicomCbct => false,
            };
            let undo_label = if cfg!(target_os = "macos") {
                "Deshacer (⌘Z)"
            } else {
                "Deshacer (Ctrl+Z)"
            };
            if ui
                .add_enabled(can_undo, egui::Button::new(undo_label))
                .clicked()
            {
                match self.state.workspace_mode {
                    WorkspaceMode::Models3D => self.state.undo_3d(),
                    WorkspaceMode::Cephalometry2D => self.state.ceph_ui.undo(),
                    WorkspaceMode::ClinicalPhotos => self.state.photos_ui.undo(ui.ctx()),
                    WorkspaceMode::DicomCbct => {}
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("Configuración")
                    .on_hover_text("Configuración clínica, tema, modelos IA locales y atlas 3D")
                    .clicked()
                {
                    self.state.show_model_setup = !self.state.show_model_setup;
                }
                let theme_lbl = match self.state.clinical_theme {
                    crate::theme::ClinicalTheme::DarkRadiology => "☀ Claro",
                    crate::theme::ClinicalTheme::LightClinic => "🌙 Oscuro",
                };
                if ui
                    .button(theme_lbl)
                    .on_hover_text("Cambiar entre tema Oscuro (Radiología) y Claro (Consulta)")
                    .clicked()
                {
                    self.state.clinical_theme = match self.state.clinical_theme {
                        crate::theme::ClinicalTheme::DarkRadiology => {
                            crate::theme::ClinicalTheme::LightClinic
                        }
                        crate::theme::ClinicalTheme::LightClinic => {
                            crate::theme::ClinicalTheme::DarkRadiology
                        }
                    };
                    self.state.save_user_preferences();
                }
                let upd_label = if self.state.updater.has_update() {
                    RichText::new("● Actualizar").strong().color(ACCENT_EMERALD)
                } else {
                    RichText::new("Actualizar")
                };
                if ui
                    .button(upd_label)
                    .on_hover_text("Buscar y aplicar actualizaciones desde GitHub (1 clic)")
                    .clicked()
                {
                    self.state.updater.show_window = true;
                    if self.state.updater.latest.is_none() {
                        self.state.updater.start_check();
                    }
                }
                if ui
                    .button(RichText::new("Presentar").color(ACCENT_TEAL))
                    .on_hover_text("Modo presentación limpio para paciente (F11)")
                    .clicked()
                {
                    self.state.presentation_mode = true;
                }
            });
        });
    }

    fn draw_presentation_hud(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("chairside_presentation_hud"))
            .anchor(egui::Align2::CENTER_TOP, egui::Vec2::new(0.0, 12.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(18, 22, 29, 232))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(12, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let title = self
                                .state
                                .active_patient_id
                                .and_then(|pid| {
                                    self.state.patients_cache.iter().find(|p| p.id == pid)
                                })
                                .map(|p| p.code_or_name.as_str())
                                .unwrap_or("Modo Presentación");
                            ui.label(
                                RichText::new(title)
                                    .strong()
                                    .size(12.0)
                                    .color(Color32::WHITE),
                            );
                            ui.separator();

                            for (mode, lbl) in [
                                (WorkspaceMode::ClinicalPhotos, "Fotografías"),
                                (WorkspaceMode::Cephalometry2D, "Radiografías"),
                                (WorkspaceMode::Models3D, "Modelos 3D"),
                                (WorkspaceMode::DicomCbct, "CBCT / DICOM"),
                            ] {
                                if ui
                                    .selectable_label(self.state.workspace_mode == mode, lbl)
                                    .clicked()
                                {
                                    self.state.workspace_mode = mode;
                                }
                            }

                            match self.state.workspace_mode {
                                WorkspaceMode::Models3D => {
                                    let kind = self.state.sim_arch;
                                    if self.state.active_simulation(kind).is_some() {
                                        ui.separator();
                                        let play_lbl =
                                            if self.state.sim_playing { "⏸" } else { "▶" };
                                        if ui.small_button(play_lbl).clicked() {
                                            if !self.state.sim_playing
                                                && self.state.sim_progress >= 0.99
                                            {
                                                self.state.sim_progress = 0.0;
                                            }
                                            self.state.sim_playing = !self.state.sim_playing;
                                        }
                                        if ui
                                            .add(
                                                egui::Slider::new(
                                                    &mut self.state.sim_progress,
                                                    0.0..=1.0,
                                                )
                                                .custom_formatter(|v, _| {
                                                    format!("{:.0}%", v * 100.0)
                                                })
                                                .show_value(true),
                                            )
                                            .changed()
                                        {
                                            self.state.sim_playing = false;
                                            self.state.apply_simulation_progress(
                                                kind,
                                                self.state.sim_progress,
                                            );
                                        }
                                        ui.checkbox(&mut self.state.sim_show_3d_roots, "Raíces 3D");
                                        let vlen = self.state.sim_variants(kind).len();
                                        if vlen >= 2 {
                                            let active_vi = self.state.active_sim_variant_idx(kind);
                                            let mut pick_vi = None;
                                            for i in 0..vlen {
                                                if ui
                                                    .selectable_label(
                                                        active_vi == Some(i),
                                                        format!("P{}", i + 1),
                                                    )
                                                    .clicked()
                                                {
                                                    pick_vi = Some(i);
                                                }
                                            }
                                            if let Some(i) = pick_vi {
                                                self.state.activate_sim_variant(kind, i);
                                            }
                                        }
                                    }
                                    if self.state.upper.is_some() && self.state.lower.is_some() {
                                        let mut occ = self.state.occlusogram_enabled;
                                        if ui.checkbox(&mut occ, "Oclusograma").changed() {
                                            self.state.occlusogram_enabled = occ;
                                            self.state.refresh_occlusogram();
                                        }
                                    }
                                }
                                WorkspaceMode::ClinicalPhotos => {
                                    if self.state.photos_ui.compare_texture.is_some() {
                                        ui.separator();
                                        ui.add(
                                            egui::Slider::new(
                                                &mut self.state.photos_ui.compare_curtain_frac,
                                                0.0..=1.0,
                                            )
                                            .text("Antes/Después"),
                                        );
                                    }
                                }
                                WorkspaceMode::Cephalometry2D => {
                                    ui.separator();
                                    use crate::radiographs_ui::RadiographSubView;
                                    for (sv, lbl) in [
                                        (RadiographSubView::OverviewGrid, "Grilla"),
                                        (RadiographSubView::Panoramic, "OPG"),
                                        (RadiographSubView::LateralCeph, "Lateral"),
                                        (RadiographSubView::FrontalPA, "PA"),
                                    ] {
                                        if ui
                                            .selectable_label(
                                                self.state.radiographs_ui.sub_view == sv,
                                                lbl,
                                            )
                                            .clicked()
                                        {
                                            self.state.radiographs_ui.sub_view = sv;
                                        }
                                    }
                                    if self.state.radiographs_ui.sub_view
                                        == RadiographSubView::LateralCeph
                                    {
                                        if self.state.ceph_ui.profile_overlay.texture.is_some() {
                                            ui.checkbox(
                                                &mut self.state.ceph_ui.profile_overlay.enabled,
                                                "Foto Perfil",
                                            );
                                        }
                                        ui.checkbox(&mut self.state.ceph_ui.vto.enabled, "VTO 2D");
                                    }
                                }
                                WorkspaceMode::DicomCbct => {
                                    if self.state.dicom_ui.volume.is_some() {
                                        ui.separator();
                                        let is_3d_full = self.state.dicom_ui.maximized_quadrant
                                            == Some(3)
                                            && self.state.dicom_ui.quadrant4_3d;
                                        if ui.selectable_label(is_3d_full, "3D Completo").clicked()
                                        {
                                            if is_3d_full {
                                                self.state.dicom_ui.maximized_quadrant = None;
                                            } else {
                                                self.state.dicom_ui.quadrant4_3d = true;
                                                self.state.dicom_ui.maximized_quadrant = Some(3);
                                            }
                                        }
                                    }
                                }
                            }

                            ui.separator();
                            if ui
                                .button(RichText::new("Salir (Esc)").strong().color(ACCENT_ROSE))
                                .clicked()
                            {
                                self.state.presentation_mode = false;
                            }
                        });
                    });
            });
    }

    fn active_step_guidance(&self) -> Option<String> {
        match self.state.workspace_mode {
            WorkspaceMode::Models3D => match self.state.tool_mode {
                ToolMode::MeasurePointToPoint => Some(
                    "Paso activo · Regla 3D: haz clic en 2 puntos sobre la malla (Esc para salir)"
                        .into(),
                ),
                ToolMode::MeasureCrownWidth => Some(format!(
                    "Paso activo · Calibre M–D (FDI {}): haz clic en mesial y distal (Esc para salir)",
                    self.state.active_manual_fdi()
                )),
                ToolMode::PickIcpPair => Some(
                    "Paso activo · Pares ICP: alterna clic en modelo Móvil y Referencia (mín. 3 pares)"
                        .into(),
                ),
                ToolMode::PaintToothLabel => Some(
                    "Paso activo · Pincel FDI: arrastra sobre los dientes para corregir la segmentación"
                        .into(),
                ),
                ToolMode::Navigate => None,
            },
            WorkspaceMode::Cephalometry2D
                if self.state.radiographs_ui.sub_view
                    == crate::radiographs_ui::RadiographSubView::LateralCeph =>
            {
                if self.state.ceph_ui.profile_overlay.pick_step == 1 {
                    Some(
                        "Paso activo · Perfil (1/2): haz clic en Pronasal (Prn) sobre la foto"
                            .into(),
                    )
                } else if self.state.ceph_ui.profile_overlay.pick_step == 2 {
                    Some(
                        "Paso activo · Perfil (2/2): haz clic en Pogonion blando (Pog') sobre la foto"
                            .into(),
                    )
                } else if self.state.ceph_ui.tool == crate::ceph_ui::CephTool::CalibrateRuler {
                    Some(
                        "Paso activo · Calibración: marca 2 puntos conocidos en la regla de la Rx"
                            .into(),
                    )
                } else {
                    self.state.ceph_ui.active_landmark.map(|id| {
                        let info = id.info();
                        format!("Paso activo · {}: {}", info.code, info.guide)
                    })
                }
            }
            WorkspaceMode::DicomCbct => match self.state.dicom_ui.tool_mode {
                crate::dicom_ui::DicomToolMode::MeasureMm => Some(
                    "Paso activo · Regla CBCT: haz clic en 2 puntos sobre Axial, Coronal o Sagital"
                        .into(),
                ),
                crate::dicom_ui::DicomToolMode::MeasureAngle => Some(
                    "Paso activo · Ángulo CBCT: marca 3 puntos (el 2.º es el vértice)".into(),
                ),
                crate::dicom_ui::DicomToolMode::Navigate => None,
            },
            _ => None,
        }
    }

    fn draw_status_bar(&self, ui: &mut Ui) {
        let pal = crate::theme::palette(ui.ctx());
        ui.horizontal(|ui| {
            if let Some(step_guide) = self.active_step_guidance() {
                ui.label(
                    RichText::new(step_guide)
                        .strong()
                        .size(11.5)
                        .color(pal.accent_teal),
                );
                ui.separator();
            }
            if self.state.is_any_seg_running() {
                ui.spinner();
                let target = match (self.state.seg_running_upper, self.state.seg_running_lower) {
                    (true, true) => "Superior e Inferior",
                    (true, false) => "Superior",
                    (false, true) => "Inferior",
                    (false, false) => "",
                };
                ui.label(
                    RichText::new(format!("IA iMeshSegNet segmentando {target}…"))
                        .size(11.5)
                        .color(ACCENT_TEAL),
                );
                ui.separator();
            }
            let default_msg = match self.state.workspace_mode {
                WorkspaceMode::DicomCbct => {
                    "Procesamiento 100% local · Arrastra un .dcm o carpeta CBCT al visor"
                }
                WorkspaceMode::Models3D => {
                    "Procesamiento 100% local · Arrastra archivos .STL, .PLY o .OBJ al visor"
                }
                WorkspaceMode::Cephalometry2D => {
                    "Procesamiento 100% local · Arrastra radiografías PNG/JPG"
                }
                WorkspaceMode::ClinicalPhotos => {
                    "Procesamiento 100% local · Arrastra fotografías clínicas"
                }
            };
            let msg = self.state.status_message.as_deref().unwrap_or(default_msg);
            let msg_color = if self.state.status_is_error {
                ACCENT_ROSE
            } else {
                TEXT_MUTED
            };
            ui.label(RichText::new(msg).size(11.5).color(msg_color));

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hints = match self.state.workspace_mode {
                    WorkspaceMode::Models3D => {
                        "M: Regla · F: Encuadrar · ⌘Z: Deshacer · Órbita: 2 dedos/Der/Shift · Zoom: Rueda"
                    }
                    WorkspaceMode::DicomCbct => {
                        "Esc: Salir pantalla completa · Scroll: Corte · Pinch/⌘+Scroll: Zoom · Doble clic: Reset"
                    }
                    _ => "⌘Z: Deshacer · Zoom: Pellizcar/Rueda · Pan: Arrastrar",
                };
                ui.label(RichText::new(hints).size(11.0).color(TEXT_MUTED));
            });
        });
    }

    fn draw_side_panel(&mut self, ui: &mut Ui) {
        // Auto-collapse "Modelos STL" once both arches are loaded (still reopenable on click)
        let both_loaded = self.state.upper.is_some() && self.state.lower.is_some();
        let hold_open =
            self.state.viewing_prev_models_visit.is_some() || self.state.icp_compare_active;
        if both_loaded && !hold_open && !self.state.models_stl_auto_collapsed {
            set_inspector_section_open(ui.ctx(), "m3d_sec_models", false);
            self.state.models_stl_auto_collapsed = true;
        } else if !both_loaded {
            self.state.models_stl_auto_collapsed = false;
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            // 1. Modelos STL
            let (stl_badge, stl_col) =
                match (self.state.upper.is_some(), self.state.lower.is_some()) {
                    (true, true) => ("Sup ✓ · Inf ✓", ACCENT_EMERALD),
                    (true, false) => ("Solo Sup.", ACCENT_TEAL),
                    (false, true) => ("Solo Inf.", ACCENT_TEAL),
                    (false, false) => ("Sin STL", TEXT_MUTED),
                };
            inspector_section(
                ui,
                "m3d_sec_models",
                "Modelos STL",
                Some((stl_badge, stl_col)),
                !both_loaded,
                |ui| {
                    if let Some(vid) = self.state.loaded_visit_id
                        && let Some(v) = self.state.visits_cache.iter().find(|v| v.id == vid)
                    {
                        ui.label(
                            RichText::new(format!("Registro activo: {} · {}", v.label, v.date_iso))
                                .size(11.0)
                                .color(ACCENT_TEAL),
                        );
                    }
                    if let Some(prev_vid) = self.state.viewing_prev_models_visit {
                        let prev_lbl = self
                            .state
                            .visits_cache
                            .iter()
                            .find(|v| v.id == prev_vid)
                            .map(|v| format!("{} · {}", v.label, v.date_iso))
                            .unwrap_or_else(|| format!("#{prev_vid}"));
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("Viendo STL de {prev_lbl} (solo lectura)"))
                                    .size(10.5)
                                    .color(ACCENT_AMBER),
                            );
                            if ui.small_button("Volver al actual").clicked() {
                                self.state.exit_prev_models_preview();
                            }
                        });
                        ui.add_space(4.0);
                    } else if self.state.loaded_visit_id.is_some() {
                        ui.add_space(4.0);
                    }
                    self.draw_arch_card(ui, ArchKind::Upper);
                    ui.add_space(6.0);
                    self.draw_arch_card(ui, ArchKind::Lower);
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("Cargar Demo")
                            .on_hover_text("Genera arcadas de demostración en memoria")
                            .clicked()
                        {
                            self.state.load_demo_arches();
                        }
                        if self.state.active_patient_id.is_some()
                            && !self.state.visits_cache.is_empty()
                        {
                            let mut load_models_vid: Option<i64> = None;
                            ui.menu_button("Ver fechas previas…", |ui| {
                                for v in &self.state.visits_cache {
                                    let is_active = self.state.loaded_visit_id == Some(v.id);
                                    let lbl = if is_active {
                                        format!("{} · {} (actual)", v.label, v.date_iso)
                                    } else {
                                        format!("{} · {}", v.label, v.date_iso)
                                    };
                                    if ui.button(lbl).clicked() {
                                        load_models_vid = Some(v.id);
                                        ui.close();
                                    }
                                }
                            });
                            if let Some(vid) = load_models_vid {
                                self.state.load_visit_models_only(vid);
                            }
                        }
                    });
                },
            );

            // 2. Mediciones 3D (only shown in inspector when there are measurements; toggle button lives in the 3D viewport HUD)
            if !self.state.measurements.is_empty() {
                let ruler_badge = format!("{} med.", self.state.measurements.len());
                inspector_section(
                    ui,
                    "m3d_sec_ruler",
                    "Mediciones 3D",
                    Some((&ruler_badge, ACCENT_TEAL)),
                    true,
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Limpiar todas").clicked() {
                                    let prev = std::mem::take(&mut self.state.measurements);
                                    self.state.clear_all_measurement_links();
                                    self.state
                                        .push_undo_3d(UndoAction3D::MeasurementsCleared(prev));
                                    self.state.pending_point = None;
                                }
                            });
                        });
                        ui.add_space(4.0);
                        self.draw_ruler_measurements_list(ui);
                    },
                );
            }

            // 3. Análisis Ortodóncico
            let bolton_res = self.state.bolton.evaluate();
            let (ortho_badge, ortho_col) = if let Some(ref ant) = bolton_res.anterior_6 {
                (format!("Bolton {:.1}%", ant.ratio_percent), ACCENT_TEAL)
            } else {
                ("6–6".to_string(), TEXT_MUTED)
            };
            inspector_section(
                ui,
                "m3d_sec_ortho",
                "Análisis Ortodóncico",
                Some((&ortho_badge, ortho_col)),
                true,
                |ui| {
                    self.draw_orthodontics_tab(ui);
                },
            );

            // 4. Coronas FDI (IA o Geométrica)
            let (seg_badge, seg_col) = if self.state.is_any_seg_running() {
                ("Segmentando…".to_string(), ACCENT_TEAL)
            } else {
                format_segmentation_badge(
                    self.state.upper.as_ref().and_then(|a| a.seg_source),
                    self.state.lower.as_ref().and_then(|a| a.seg_source),
                )
            };
            inspector_section(
                ui,
                "m3d_sec_crowns",
                "Coronas FDI (IA)",
                Some((&seg_badge, seg_col)),
                false,
                |ui| {
                    self.draw_segmentation_tab(ui);
                },
            );

            // 5. Simulador de Alineamiento
            let has_sim = self.state.sim_upper.is_some() || self.state.sim_lower.is_some();
            let sim_badge = if has_sim {
                format!("{:.0}%", self.state.sim_progress * 100.0)
            } else {
                "Sillón".to_string()
            };
            inspector_section(
                ui,
                "m3d_sec_sim",
                "Simulador de Alineamiento",
                Some((
                    &sim_badge,
                    if has_sim { ACCENT_EMERALD } else { TEXT_MUTED },
                )),
                false,
                |ui| {
                    self.draw_simulator_tab(ui);
                },
            );

            // 6. Oclusograma 3D (Contactos)
            let (occ_badge, occ_col) = if self.state.occlusogram_enabled {
                if let Some(st) = self.state.occlusogram_stats_upper {
                    (format!("mín. {:.2} mm", st.min_distance_mm), ACCENT_EMERALD)
                } else {
                    ("Activo".to_string(), ACCENT_TEAL)
                }
            } else {
                ("Sup↔Inf".to_string(), TEXT_MUTED)
            };
            inspector_section(
                ui,
                "m3d_sec_occluso",
                "Oclusograma 3D (Contactos)",
                Some((&occ_badge, occ_col)),
                false,
                |ui| {
                    self.draw_occlusogram_tab(ui);
                },
            );

            // 7. Registro ICP & Mapa de Calor
            let (icp_badge, icp_col) = if let Some(ref res) = self.state.icp_last_result {
                (format!("RMSE {:.2} mm", res.rmse_mm), ACCENT_EMERALD)
            } else {
                ("—".to_string(), TEXT_MUTED)
            };
            inspector_section(
                ui,
                "m3d_sec_icp",
                "Registro ICP & Mapa de Calor",
                Some((&icp_badge, icp_col)),
                false,
                |ui| {
                    self.draw_registration_icp_tab(ui);
                },
            );

            // 7. Zócalos 3D (Impresión)
            let active_base_rep = match self.state.base_target_arch {
                orthocraft_core::ArchKind::Upper => self.state.base_report_upper.as_ref(),
                orthocraft_core::ArchKind::Lower => self.state.base_report_lower.as_ref(),
            };
            let (base_badge, base_col) = if let Some(rep) = active_base_rep {
                if rep.is_watertight() {
                    (
                        format!("✓ {:.1} mL", rep.estimated_volume_cm3),
                        ACCENT_EMERALD,
                    )
                } else {
                    (format!("{} bordes", rep.open_boundary_edges), ACCENT_AMBER)
                }
            } else {
                ("STL 3D".to_string(), TEXT_MUTED)
            };
            inspector_section(
                ui,
                "m3d_sec_bases",
                "Zócalos 3D (Impresión)",
                Some((&base_badge, base_col)),
                false,
                |ui| {
                    self.draw_base_builder_tab(ui);
                },
            );
        });
    }
}

fn opt_mm_row(ui: &mut Ui, label: &str, value: &mut Option<f64>, linked_id: Option<usize>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let mut val = value.unwrap_or(0.0);
            let resp = ui.add(
                egui::DragValue::new(&mut val)
                    .speed(0.1)
                    .range(0.0..=150.0)
                    .suffix(" mm")
                    .max_decimals(2),
            );
            if resp.changed() {
                *value = if val > 0.0 { Some(val) } else { None };
            }
            if let Some(id) = linked_id {
                ui.label(
                    RichText::new(format!("🔗#{id}"))
                        .size(10.5)
                        .color(ACCENT_TEAL),
                );
            }
        });
    });
}

fn mm_input_row(ui: &mut Ui, label: &str, value: &mut f64) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(
                egui::DragValue::new(value)
                    .speed(0.1)
                    .range(0.0..=200.0)
                    .suffix(" mm")
                    .max_decimals(2),
            );
        });
    });
}

fn draw_discrepancy_block(
    ui: &mut Ui,
    title: &str,
    input: &mut orthocraft_ortho::ArchDiscrepancyInput,
    linked_id: Option<usize>,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).strong().size(12.0));
        if let Some(id) = linked_id {
            ui.label(
                RichText::new(format!("🔗#{id}"))
                    .size(10.5)
                    .color(ACCENT_TEAL),
            );
        }
    });
    mm_input_row(ui, "Espacio disponible:", &mut input.available_space_mm);
    mm_input_row(ui, "Espacio requerido:", &mut input.required_space_mm);

    let res = input.evaluate();
    let color = match res.severity {
        CrowdingSeverity::Balanced => ACCENT_EMERALD,
        CrowdingSeverity::ExcessSpace | CrowdingSeverity::MildCrowding => ACCENT_AMBER,
        CrowdingSeverity::ModerateCrowding | CrowdingSeverity::SevereCrowding => ACCENT_ROSE,
    };
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("Resultado: {:+.2} mm", res.discrepancy_mm))
                .strong()
                .size(12.0)
                .color(color),
        );
        ui.label(
            RichText::new(format!("· {}", res.severity.label()))
                .size(11.5)
                .color(color),
        );
    });
}

fn draw_bolton_result(
    ui: &mut Ui,
    ratio_percent: f64,
    ideal_mean: f64,
    diagnosis: BoltonDiagnosis,
    excess_mm: f64,
) {
    let color = match diagnosis {
        BoltonDiagnosis::Normal => ACCENT_EMERALD,
        BoltonDiagnosis::MandibularExcess | BoltonDiagnosis::MaxillaryExcess => ACCENT_AMBER,
    };
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{ratio_percent:.2}% (ideal {ideal_mean:.1}%)"))
                .strong()
                .size(12.0)
                .color(color),
        );
    });
    if excess_mm > 0.01 {
        ui.label(
            RichText::new(format!("{}: {:.2} mm", diagnosis.label(), excess_mm))
                .size(11.5)
                .color(color),
        );
    } else {
        ui.label(RichText::new(diagnosis.label()).size(11.5).color(color));
    }
}

pub(crate) fn format_segmentation_badge(
    u: Option<SegmentationSource>,
    l: Option<SegmentationSource>,
) -> (String, Color32) {
    let tag = |s: SegmentationSource| match s {
        SegmentationSource::OnnxAi => "IA",
        SegmentationSource::GeometricFallback => "Geom.",
    };
    match (u, l) {
        (Some(SegmentationSource::OnnxAi), Some(SegmentationSource::OnnxAi)) => {
            ("IA Sup + Inf ✓".to_string(), ACCENT_EMERALD)
        }
        (
            Some(SegmentationSource::GeometricFallback),
            Some(SegmentationSource::GeometricFallback),
        ) => ("Geom. Sup + Inf ✓".to_string(), ACCENT_AMBER),
        (Some(su), Some(sl)) => (
            format!("Sup {} · Inf {} ✓", tag(su), tag(sl)),
            ACCENT_EMERALD,
        ),
        (Some(su), None) => (
            format!("{} Sup ✓", tag(su)),
            if su == SegmentationSource::OnnxAi {
                ACCENT_EMERALD
            } else {
                ACCENT_AMBER
            },
        ),
        (None, Some(sl)) => (
            format!("{} Inf ✓", tag(sl)),
            if sl == SegmentationSource::OnnxAi {
                ACCENT_EMERALD
            } else {
                ACCENT_AMBER
            },
        ),
        (None, None) => ("Sin seg.".to_string(), TEXT_MUTED),
    }
}

pub(crate) fn format_case_pipeline_tabs(
    n_photos: usize,
    n_rx: usize,
    has_ceph_trace: bool,
    has_upper: bool,
    has_lower: bool,
    has_cbct: bool,
) -> [(String, bool); 4] {
    let photos = if n_photos > 0 {
        (format!("● Fotografías ({n_photos}/9)"), true)
    } else {
        ("Fotografías".to_string(), false)
    };
    let rx = if n_rx > 0 && has_ceph_trace {
        (format!("● Radiografías ({n_rx}/3 · Traz.)"), true)
    } else if n_rx > 0 {
        (format!("● Radiografías ({n_rx}/3)"), true)
    } else if has_ceph_trace {
        ("● Radiografías (Traz.)".to_string(), true)
    } else {
        ("Radiografías".to_string(), false)
    };
    let models = match (has_upper, has_lower) {
        (true, true) => ("● Modelos 3D (S+I)".to_string(), true),
        (true, false) => ("● Modelos 3D (Sup)".to_string(), true),
        (false, true) => ("● Modelos 3D (Inf)".to_string(), true),
        (false, false) => ("Modelos 3D".to_string(), false),
    };
    let cbct = if has_cbct {
        ("● CBCT / DICOM".to_string(), true)
    } else {
        ("CBCT / DICOM".to_string(), false)
    };
    [photos, rx, models, cbct]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_pipeline_tabs_reflect_loaded_records() {
        let empty = format_case_pipeline_tabs(0, 0, false, false, false, false);
        assert!(empty.iter().all(|(_, ok)| !ok));
        assert_eq!(empty[0].0, "Fotografías");
        assert_eq!(empty[3].0, "CBCT / DICOM");

        let full = format_case_pipeline_tabs(9, 3, true, true, true, true);
        assert!(full.iter().all(|(_, ok)| *ok));
        assert_eq!(full[0].0, "● Fotografías (9/9)");
        assert_eq!(full[1].0, "● Radiografías (3/3 · Traz.)");
        assert_eq!(full[2].0, "● Modelos 3D (S+I)");
        assert_eq!(full[3].0, "● CBCT / DICOM");

        let partial = format_case_pipeline_tabs(0, 1, false, true, false, false);
        assert_eq!(partial[1], ("● Radiografías (1/3)".to_string(), true));
        assert_eq!(partial[2], ("● Modelos 3D (Sup)".to_string(), true));
    }

    #[test]
    fn segmentation_badge_distinguishes_ai_and_geometric() {
        assert_eq!(format_segmentation_badge(None, None).0, "Sin seg.");
        assert_eq!(
            format_segmentation_badge(
                Some(SegmentationSource::OnnxAi),
                Some(SegmentationSource::OnnxAi)
            ),
            ("IA Sup + Inf ✓".to_string(), ACCENT_EMERALD)
        );
        assert_eq!(
            format_segmentation_badge(Some(SegmentationSource::GeometricFallback), None),
            ("Geom. Sup ✓".to_string(), ACCENT_AMBER)
        );
        assert_eq!(
            format_segmentation_badge(None, Some(SegmentationSource::GeometricFallback)),
            ("Geom. Inf ✓".to_string(), ACCENT_AMBER)
        );
        assert_eq!(
            format_segmentation_badge(
                Some(SegmentationSource::OnnxAi),
                Some(SegmentationSource::GeometricFallback)
            )
            .0,
            "Sup IA · Inf Geom. ✓"
        );
    }
}
