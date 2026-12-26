use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Layout, Pos2, Rect, RichText, Sense, Stroke, Ui,
    Vec2,
};
use egui_wgpu::{Callback, RenderState};
use glam::DVec3;
use orthocraft_core::{ArchForm, ArchKind, LABEL_GINGIVA, LOWER_FDI_14, UPPER_FDI_14};
use orthocraft_ortho::{BoltonDiagnosis, CrowdingSeverity, MeasurementLinkTarget};
use orthocraft_render::{CameraPreset, UpAxis, ViewportCallback, ViewportScene};

use crate::ceph_ui::{draw_ceph_side_panel, draw_ceph_workspace};
use crate::photos_ui::{draw_photos_side_panel, draw_photos_workspace};
use crate::state::{
    AppState, LOWER_BOLTON_12, OrthoMeasureMode, SegmentationSource, ToolMode,
    UPPER_BOLTON_12, UndoAction3D, WorkspaceMode,
};
use crate::theme::{
    ACCENT_AMBER, ACCENT_EMERALD, ACCENT_ROSE, ACCENT_TEAL, BG_CARD, BG_VIEWPORT, BORDER_SUBTLE,
    TEXT_MUTED, inspector_section, set_inspector_section_open,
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
        self.state.ceph_ui.poll_background_tasks();
        self.state.photos_ui.poll_background_tasks(&ctx);
        self.state.poll_background_segmentation(&ctx);
        self.state.sync_active_patient_media_and_autosave();
        self.handle_shortcuts(&ctx);
        self.handle_dropped_files(&ctx);

        if self.state.show_welcome {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(Color32::from_rgb(17, 19, 24)))
                .show(ui, |ui| {
                    self.draw_welcome_screen(ui);
                });
            if self.state.show_model_setup {
                self.draw_model_setup_window(&ctx);
            }
            if self.state.show_patients_window {
                self.draw_patients_window(&ctx);
            }
            return;
        }

        let panel_style = ui.style().clone();

        egui::Panel::top("top_bar")
            .frame(egui::Frame::side_top_panel(&panel_style).inner_margin(egui::Margin::symmetric(12, 8)))
            .show(ui, |ui| {
                self.draw_top_bar(ui);
            });

        egui::Panel::bottom("status_bar")
            .frame(egui::Frame::side_top_panel(&panel_style).inner_margin(egui::Margin::symmetric(12, 5)))
            .show(ui, |ui| {
                self.draw_status_bar(ui);
            });

        egui::Panel::right("clinical_panel")
            .resizable(true)
            .default_size(350.0)
            .size_range(300.0..=480.0)
            .frame(egui::Frame::side_top_panel(&panel_style).inner_margin(egui::Margin::same(12)))
            .show(ui, |ui| {
                match self.state.workspace_mode {
                    WorkspaceMode::Models3D => self.draw_side_panel(ui),
                    WorkspaceMode::Cephalometry2D => draw_ceph_side_panel(ui, &mut self.state.ceph_ui),
                    WorkspaceMode::ClinicalPhotos => draw_photos_side_panel(ui, &mut self.state.photos_ui),
                }
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::from_rgb(17, 19, 24)))
            .show(ui, |ui| {
                match self.state.workspace_mode {
                    WorkspaceMode::Models3D => self.draw_viewport(ui),
                    WorkspaceMode::Cephalometry2D => draw_ceph_workspace(ui, &mut self.state.ceph_ui),
                    WorkspaceMode::ClinicalPhotos => draw_photos_workspace(ui, &mut self.state.photos_ui),
                }
            });

        if self.state.show_model_setup {
            self.draw_model_setup_window(&ctx);
        }
        if self.state.show_patients_window {
            self.draw_patients_window(&ctx);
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
                    WorkspaceMode::ClinicalPhotos => {}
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
            if i.key_pressed(egui::Key::Escape) {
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
                let is_stl = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("stl"));
                if is_stl {
                    let kind = self.state.infer_drop_arch(path);
                    self.state.load_arch_from_path(kind, path);
                } else {
                    self.state.status_message =
                        Some("Formato no soportado aún. Arrastra un archivo .STL".into());
                }
            }
        }
    }

    fn draw_patients_window(&mut self, ctx: &egui::Context) {
        let mut open = self.state.show_patients_window;
        let mut close_window = false;
        let mut load_visit_id: Option<i64> = None;

        egui::Window::new("Registro local de Pacientes (SQLite · Opt-in)")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_size(Vec2::new(740.0, 450.0))
            .min_size(Vec2::new(680.0, 380.0))
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Base de datos 100% local en tu Mac (nunca sube datos a la nube). Al trabajar con un paciente activo, sus archivos y avances se guardan automáticamente en disco; sin paciente seleccionado (Análisis Rápido), todo queda en memoria.",
                    )
                    .size(11.5)
                    .color(TEXT_MUTED),
                );
                ui.separator();

                ui.columns(2, |cols| {
                    // Left column: Patients
                    cols[0].label(RichText::new("Pacientes").strong().size(13.0));
                    card_frame(&mut cols[0], |ui| {
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.state.new_patient_name)
                                    .hint_text("Nombre o código…")
                                    .desired_width(165.0),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.state.new_patient_age)
                                    .hint_text("Edad")
                                    .desired_width(60.0),
                            );
                            if ui.button("Crear").clicked() && !self.state.new_patient_name.trim().is_empty() {
                                let age = self.state.new_patient_age.trim().parse::<u8>().ok();
                                let name = self.state.new_patient_name.clone();
                                let notes = self.state.new_patient_notes.clone();
                                if let Some(ref vault) = self.state.vault
                                    && let Ok(pid) = vault.create_patient(&name, age, &notes)
                                {
                                    self.state.active_patient_id = Some(pid);
                                    self.state.active_visit_id = None;
                                    self.state.new_patient_name.clear();
                                    self.state.new_patient_age.clear();
                                    self.state.new_patient_notes.clear();
                                    self.state.refresh_patients_list();
                                }
                            }
                        });
                        ui.add(
                            egui::TextEdit::singleline(&mut self.state.new_patient_notes)
                                .hint_text("Notas breves (opcional)")
                                .desired_width(f32::INFINITY),
                        );
                    });

                    cols[0].add_space(6.0);
                    let mut select_pid: Option<i64> = None;
                    let mut delete_pid: Option<i64> = None;
                    egui::ScrollArea::vertical().id_salt("patients_scroll").show(&mut cols[0], |ui| {
                        for p in &self.state.patients_cache {
                            let selected = self.state.active_patient_id == Some(p.id);
                            ui.horizontal(|ui| {
                                let age_txt = p.age_years.map_or(String::new(), |a| format!(" ({a} a.)"));
                                if ui
                                    .selectable_label(selected, format!("{}{age_txt}", p.code_or_name))
                                    .clicked()
                                {
                                    select_pid = Some(p.id);
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("✕").on_hover_text("Eliminar paciente").clicked() {
                                        delete_pid = Some(p.id);
                                    }
                                });
                            });
                        }
                    });

                    if let Some(pid) = select_pid {
                        self.state.active_patient_id = Some(pid);
                        self.state.active_visit_id = None;
                        self.state.refresh_patients_list();
                    }
                    if let Some(pid) = delete_pid {
                        self.state.delete_patient_and_media(pid);
                    }

                    // Right column: Visits for selected patient
                    cols[1].horizontal(|ui| {
                        ui.label(RichText::new("Visitas / Etapas").strong().size(13.0));
                        if self.state.active_patient_id.is_some() {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Trabajar con paciente →").clicked() {
                                    self.state.show_welcome = false;
                                    close_window = true;
                                }
                            });
                        }
                    });
                    if let Some(pid) = self.state.active_patient_id {
                        card_frame(&mut cols[1], |ui| {
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.state.new_visit_label)
                                        .hint_text("Ej. Inicial / Control 6m")
                                        .desired_width(175.0),
                                );
                                if ui.button("Guardar nueva").clicked() {
                                    self.state.sync_active_patient_media_and_autosave();
                                    let snap = self.state.build_visit_snapshot();
                                    let label = if self.state.new_visit_label.trim().is_empty() {
                                        "Visita"
                                    } else {
                                        self.state.new_visit_label.trim()
                                    };
                                    if let Some(ref vault) = self.state.vault
                                        && let Ok(vid) = vault.create_visit(pid, label, "2026-12-26", &snap)
                                    {
                                        self.state.active_visit_id = Some(vid);
                                        self.state.status_message = Some(format!("Visita '{label}' guardada localmente."));
                                        self.state.refresh_patients_list();
                                    }
                                }
                            });
                            if let Some(vid) = self.state.active_visit_id
                                && ui.small_button("Sobrescribir visita activa con estado actual").clicked()
                            {
                                let snap = self.state.build_visit_snapshot();
                                if let Some(ref vault) = self.state.vault
                                    && vault.save_visit_snapshot(vid, &snap).is_ok()
                                {
                                    self.state.status_message = Some("Visita activa actualizada.".into());
                                }
                            }
                        });

                        cols[1].add_space(6.0);
                        egui::ScrollArea::vertical().id_salt("visits_scroll").show(&mut cols[1], |ui| {
                            for v in &self.state.visits_cache {
                                let is_active = self.state.active_visit_id == Some(v.id);
                                ui.horizontal(|ui| {
                                    if ui
                                        .selectable_label(is_active, format!("{} · {}", v.label, v.date_iso))
                                        .clicked()
                                    {
                                        self.state.active_visit_id = Some(v.id);
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.small_button("Cargar").clicked() {
                                            load_visit_id = Some(v.id);
                                        }
                                    });
                                });
                            }
                        });
                    } else {
                        cols[1].label(
                            RichText::new("Selecciona o crea un paciente a la izquierda para guardar/cargar sus visitas (STL + Cefalometría + 8 Fotos).")
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    }
                });
            });

        if let Some(vid) = load_visit_id {
            let snap_opt = self
                .state
                .vault
                .as_ref()
                .and_then(|v| v.load_visit_snapshot(vid).ok());
            if let Some(snap) = snap_opt {
                self.state.active_visit_id = Some(vid);
                self.state.restore_visit_snapshot(ctx, snap);
                self.state.show_welcome = false;
                open = false;
            }
        }
        if close_window {
            open = false;
        }
        self.state.show_patients_window = open;
    }

    fn draw_model_setup_window(&mut self, ctx: &egui::Context) {
        let mut open = self.state.show_model_setup;
        egui::Window::new("Configuración inicial — Modelos IA locales")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(470.0, 360.0))
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "OrthoCraft corre 100% local en tu equipo (nunca se suben imágenes ni STL a la nube). Los modelos IA son opcionales y se guardan en tu carpeta local de aplicación.",
                    )
                    .size(11.5)
                    .color(TEXT_MUTED),
                );
                ui.add_space(8.0);

                // 1. CEPHA29 (2D Cephalometry)
                let cepha_ready = !self.state.ceph_ui.onnx_model_path.trim().is_empty()
                    && std::path::Path::new(self.state.ceph_ui.onnx_model_path.trim()).exists();
                let cepha_dl = self.state.ceph_ui.download_rx.is_some();
                card_frame(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("1. Cefalometría 2D — CEPHA29 (~28 MB)").strong().size(12.5));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if cepha_ready {
                                if ui.small_button("Cambiar…").clicked()
                                    && let Some(path) = rfd::FileDialog::new()
                                        .add_filter("ONNX", &["onnx"])
                                        .pick_file()
                                {
                                    self.state.ceph_ui.onnx_model_path = path.display().to_string();
                                }
                                ui.label(RichText::new("✓ Instalado").strong().color(ACCENT_EMERALD));
                            } else if ui
                                .add_enabled(!cepha_dl, egui::Button::new(if cepha_dl { "Descargando…" } else { "Descargar" }))
                                .clicked()
                            {
                                self.state.ceph_ui.start_cepha29_download(ctx);
                            }
                        });
                    });
                    ui.label(
                        RichText::new("Auto-trazado de 29 puntos (HRNet-W32) · Autor: MuhammadNabeelSh / Aariz (CC-BY-4.0)")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                });

                ui.add_space(6.0);

                // 2. iMeshSegNet (3D Crown Segmentation)
                let imesh_ready = !self.state.seg_onnx_path.trim().is_empty()
                    && std::path::Path::new(self.state.seg_onnx_path.trim()).exists();
                card_frame(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("2. Coronas 3D — iMeshSegNet 17 clases (ONNX)").strong().size(12.5));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if imesh_ready {
                                if ui.small_button("Cambiar…").clicked()
                                    && let Some(path) = rfd::FileDialog::new()
                                        .add_filter("ONNX", &["onnx"])
                                        .pick_file()
                                {
                                    self.state.seg_onnx_path = path.display().to_string();
                                }
                                ui.label(RichText::new("✓ Instalado").strong().color(ACCENT_EMERALD));
                            } else if ui.button("Seleccionar .onnx…").clicked()
                                && let Some(path) = rfd::FileDialog::new()
                                    .add_filter("ONNX", &["onnx"])
                                    .pick_file()
                            {
                                self.state.seg_onnx_path = path.display().to_string();
                            }
                        });
                    });
                    ui.label(
                        RichText::new("Segmentación FDI de coronas STL · Tai-Hsien/MeshSegNet (MIT) · Exportable con scripts/export_imeshsegnet_onnx.py")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                });

                ui.add_space(6.0);

                // 3. Clinical Photos AI (YuNet + CLIP ViT-B/32)
                let photos_ready = self.state.photos_ui.are_ai_models_ready();
                let photos_dl = self.state.photos_ui.model_dl_rx.is_some();
                card_frame(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("3. Fotografías Clínicas — YuNet + CLIP (~85 MB)").strong().size(12.5));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if photos_ready {
                                ui.label(RichText::new("✓ Instalado").strong().color(ACCENT_EMERALD));
                            } else if ui
                                .add_enabled(!photos_dl, egui::Button::new(if photos_dl { "Descargando…" } else { "Descargar" }))
                                .clicked()
                            {
                                self.state.photos_ui.start_photo_models_download(ctx);
                            }
                        });
                    });
                    ui.label(
                        RichText::new("Selección de 8 vistas, nivelación de ojos y recorte · OpenCV YuNet + OpenAI CLIP (MIT)")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Continuar a OrthoCraft").clicked() {
                            self.state.show_model_setup = false;
                        }
                    });
                });
            });
        self.state.show_model_setup = open;
    }

    fn draw_welcome_screen(&mut self, ui: &mut Ui) {
        if self.state.logo_texture.is_none()
            && let Ok(img) = image::load_from_memory(include_bytes!("../../../assets/icons/icon-rounded-512.png"))
        {
            let rgba = img
                .resize_exact(128, 128, image::imageops::FilterType::Lanczos3)
                .to_rgba8();
            let color_img = egui::ColorImage::from_rgba_unmultiplied([128, 128], rgba.as_raw());
            self.state.logo_texture = Some(ui.ctx().load_texture(
                "orthocraft_welcome_logo",
                color_img,
                egui::TextureOptions::LINEAR,
            ));
        }

        let rect = ui.available_rect_before_wrap();
        let center = rect.center();
        let card_w = 560.0;
        let card_h = 440.0;

        egui::Area::new(egui::Id::unique("welcome_screen_area"))
            .fixed_pos(center - Vec2::new(card_w * 0.5, card_h * 0.5))
            .show(ui.ctx(), |ui| {
                ui.set_width(card_w);
                ui.vertical_centered(|ui| {
                    if let Some(ref tex) = self.state.logo_texture {
                        ui.add(egui::Image::new((tex.id(), Vec2::splat(78.0))));
                        ui.add_space(8.0);
                    }
                    ui.label(
                        RichText::new("OrthoCraft")
                            .strong()
                            .size(26.0)
                            .color(Color32::WHITE),
                    );
                    ui.label(
                        RichText::new("Ortodoncia Digital · 100% Local y Privado")
                            .size(13.0)
                            .color(ACCENT_EMERALD),
                    );
                });

                ui.add_space(20.0);

                ui.columns(2, |cols| {
                    // Option 1: Ver Pacientes
                    card_frame(&mut cols[0], |ui| {
                        ui.set_min_height(165.0);
                        ui.label(
                            RichText::new("Ver Pacientes")
                                .strong()
                                .size(16.0)
                                .color(Color32::WHITE),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(
                                "Abre el registro local (SQLite) para gestionar pacientes, visitas y retomar STL, cefalometrías y fotografías clínicas.",
                            )
                            .size(12.0)
                            .color(TEXT_MUTED),
                        );
                        ui.add_space(16.0);
                        if ui
                            .add_sized([230.0, 34.0], egui::Button::new(RichText::new("Abrir Pacientes").strong()))
                            .clicked()
                        {
                            self.state.ensure_vault_open();
                            self.state.show_patients_window = true;
                        }
                    });

                    // Option 2: Análisis Rápido (En memoria)
                    card_frame(&mut cols[1], |ui| {
                        ui.set_min_height(165.0);
                        ui.label(
                            RichText::new("Análisis Rápido")
                                .strong()
                                .size(16.0)
                                .color(Color32::WHITE),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(
                                "Trabaja 100% en memoria sin guardar datos en disco. Elige el módulo:",
                            )
                            .size(12.0)
                            .color(TEXT_MUTED),
                        );
                        ui.add_space(10.0);
                        if ui
                            .add_sized([230.0, 28.0], egui::Button::new("1. Cefalometría 2D"))
                            .clicked()
                        {
                            self.state.workspace_mode = WorkspaceMode::Cephalometry2D;
                            self.state.show_welcome = false;
                        }
                        if ui
                            .add_sized([230.0, 28.0], egui::Button::new("2. Fotografías Clínicas"))
                            .clicked()
                        {
                            self.state.workspace_mode = WorkspaceMode::ClinicalPhotos;
                            self.state.show_welcome = false;
                        }
                        if ui
                            .add_sized([230.0, 28.0], egui::Button::new("3. Modelos 3D (STL)"))
                            .clicked()
                        {
                            self.state.workspace_mode = WorkspaceMode::Models3D;
                            self.state.show_welcome = false;
                        }
                    });
                });

                ui.add_space(14.0);

                // AI Models status bar
                let cepha_ok = !self.state.ceph_ui.onnx_model_path.trim().is_empty()
                    && std::path::Path::new(self.state.ceph_ui.onnx_model_path.trim()).exists();
                let imesh_ok = !self.state.seg_onnx_path.trim().is_empty()
                    && std::path::Path::new(self.state.seg_onnx_path.trim()).exists();

                card_frame(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Modelos IA locales:").size(11.5).color(TEXT_MUTED));
                        ui.label(
                            RichText::new(if cepha_ok { "CEPHA29 ✓" } else { "CEPHA29 (pendiente)" })
                                .size(11.5)
                                .color(if cepha_ok { ACCENT_EMERALD } else { ACCENT_AMBER }),
                        );
                        ui.label(RichText::new("·").color(TEXT_MUTED));
                        ui.label(
                            RichText::new(if imesh_ok { "iMeshSegNet ✓" } else { "iMeshSegNet (opcional)" })
                                .size(11.5)
                                .color(if imesh_ok { ACCENT_EMERALD } else { TEXT_MUTED }),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Configurar Modelos IA").clicked() {
                                self.state.show_model_setup = true;
                            }
                        });
                    });
                });

                ui.add_space(10.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(
                            "Uso educativo y de investigación (PolyForm Noncommercial) · No es un dispositivo médico certificado.",
                        )
                        .size(10.5)
                        .color(TEXT_MUTED),
                    );
                });
            });
    }

    fn draw_top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui
                .button(RichText::new("OrthoCraft").strong().size(14.5).color(Color32::WHITE))
                .on_hover_text("Volver a la pantalla de inicio")
                .clicked()
            {
                self.state.show_welcome = true;
            }
            ui.label(
                RichText::new("v0.1 · Local")
                    .size(11.0)
                    .color(ACCENT_EMERALD),
            );

            ui.separator();

            // Workspace mode switcher in clinical diagnostic order: Ceph -> Photos -> 3D Models
            if ui
                .selectable_label(
                    self.state.workspace_mode == WorkspaceMode::Cephalometry2D,
                    "Cefalometría 2D",
                )
                .clicked()
            {
                self.state.workspace_mode = WorkspaceMode::Cephalometry2D;
            }
            if ui
                .selectable_label(
                    self.state.workspace_mode == WorkspaceMode::ClinicalPhotos,
                    "Fotografías",
                )
                .clicked()
            {
                self.state.workspace_mode = WorkspaceMode::ClinicalPhotos;
            }
            if ui
                .selectable_label(
                    self.state.workspace_mode == WorkspaceMode::Models3D,
                    "Modelos 3D",
                )
                .clicked()
            {
                self.state.workspace_mode = WorkspaceMode::Models3D;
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
                WorkspaceMode::ClinicalPhotos => false,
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
                    WorkspaceMode::ClinicalPhotos => {}
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("Modelos IA")
                    .on_hover_text("Configuración y descarga de modelos ONNX locales (CEPHA29 / iMeshSegNet)")
                    .clicked()
                {
                    self.state.show_model_setup = !self.state.show_model_setup;
                }
            });
        });
    }

    fn draw_status_bar(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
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
            let msg = self
                .state
                .status_message
                .as_deref()
                .unwrap_or("Procesamiento 100% local · Arrastra archivos .STL al visor");
            ui.label(RichText::new(msg).size(11.5).color(TEXT_MUTED));

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("Órbita: Arrastrar Izq · Pan: Der/Shift · Zoom: Rueda")
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
            });
        });
    }

    fn draw_side_panel(&mut self, ui: &mut Ui) {
        // Auto-collapse "Modelos STL" once both arches are loaded (still reopenable on click)
        let both_loaded = self.state.upper.is_some() && self.state.lower.is_some();
        if both_loaded && !self.state.models_stl_auto_collapsed {
            set_inspector_section_open(ui.ctx(), "m3d_sec_models", false);
            self.state.models_stl_auto_collapsed = true;
        } else if !both_loaded {
            self.state.models_stl_auto_collapsed = false;
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            // 1. Modelos STL
            let (stl_badge, stl_col) = match (self.state.upper.is_some(), self.state.lower.is_some()) {
                (true, true) => ("Sup ✓ · Inf ✓", ACCENT_EMERALD),
                (true, false) => ("Solo Sup.", ACCENT_TEAL),
                (false, true) => ("Solo Inf.", ACCENT_TEAL),
                (false, false) => ("Sin STL", TEXT_MUTED),
            };
            inspector_section(ui, "m3d_sec_models", "Modelos STL", Some((stl_badge, stl_col)), !both_loaded, |ui| {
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
                });
            });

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
                                    self.state.push_undo_3d(UndoAction3D::MeasurementsCleared(prev));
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

            // 4. Coronas FDI (IA)
            let (seg_badge, seg_col) = if self.state.is_any_seg_running() {
                ("Segmentando…", ACCENT_TEAL)
            } else {
                let u_ai = self
                    .state
                    .upper
                    .as_ref()
                    .is_some_and(|a| a.seg_source == Some(SegmentationSource::OnnxAi));
                let l_ai = self
                    .state
                    .lower
                    .as_ref()
                    .is_some_and(|a| a.seg_source == Some(SegmentationSource::OnnxAi));
                match (u_ai, l_ai) {
                    (true, true) => ("IA Sup + Inf ✓", ACCENT_EMERALD),
                    (true, false) => ("IA Sup ✓", ACCENT_EMERALD),
                    (false, true) => ("IA Inf ✓", ACCENT_EMERALD),
                    (false, false) => ("Sin seg.", TEXT_MUTED),
                }
            };
            inspector_section(
                ui,
                "m3d_sec_crowns",
                "Coronas FDI (IA)",
                Some((seg_badge, seg_col)),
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
                Some((&sim_badge, if has_sim { ACCENT_EMERALD } else { TEXT_MUTED })),
                false,
                |ui| {
                    self.draw_simulator_tab(ui);
                },
            );

            // 6. Registro ICP & Mapa de Calor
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
        });
    }

    fn draw_ruler_measurements_list(&mut self, ui: &mut Ui) {
        if self.state.measurements.is_empty() {
            ui.label(
                RichText::new(
                    "Activa 'Regla 3D (M)' y haz clic en dos puntos sobre cualquier modelo para medir en mm.",
                )
                .size(11.0)
                .color(TEXT_MUTED),
            );
            return;
        }

        let mut delete_id: Option<usize> = None;
        let mut link_request: Option<(usize, MeasurementLinkTarget)> = None;

        for m in &mut self.state.measurements {
            let dist = m.distance_mm();
            card_frame(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut m.label)
                            .desired_width(135.0)
                            .font(FontId::proportional(12.5)),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("✕").on_hover_text("Eliminar").clicked() {
                            delete_id = Some(m.id);
                        }
                        ui.label(
                            RichText::new(format!("{dist:.2} mm"))
                                .strong()
                                .color(ACCENT_TEAL),
                        );
                    });
                });

                ui.horizontal(|ui| {
                    ui.label(RichText::new("Vincular a:").size(11.0).color(TEXT_MUTED));
                    egui::ComboBox::from_id_salt(format!("link_m_{}", m.id))
                        .selected_text("Seleccionar campo...")
                        .width(175.0)
                        .show_ui(ui, |ui| {
                            for target in [
                                MeasurementLinkTarget::UpperIntercanine,
                                MeasurementLinkTarget::LowerIntercanine,
                                MeasurementLinkTarget::UpperIntermolar,
                                MeasurementLinkTarget::LowerIntermolar,
                                MeasurementLinkTarget::UpperAvailableSpace,
                                MeasurementLinkTarget::LowerAvailableSpace,
                            ] {
                                if ui.selectable_label(false, target.label()).clicked() {
                                    link_request = Some((m.id, target));
                                }
                            }
                        });
                });
            });
            ui.add_space(4.0);
        }

        if let Some(id) = delete_id {
            self.state.measurements.retain(|m| m.id != id);
        }
        if let Some((id, target)) = link_request {
            self.state.link_measurement(id, target);
            self.state.status_message = Some(format!("Medición vinculada a {}", target.label()));
        }
    }

    fn draw_arch_card(&mut self, ui: &mut Ui, kind: ArchKind) {
        let mut open_picker = false;
        let mut clear_arch = false;

        card_frame(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(kind.label()).strong().size(13.5));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.state.arch(kind).is_some() && ui.small_button("Quitar").clicked() {
                        clear_arch = true;
                    }
                    if ui.small_button("Abrir STL…").clicked() {
                        open_picker = true;
                    }
                });
            });

            if let Some(arch) = self.state.arch(kind) {
                ui.label(
                    RichText::new(format!(
                        "{} · {} triángulos",
                        arch.mesh.name,
                        arch.mesh.triangle_count()
                    ))
                    .size(11.0)
                    .color(TEXT_MUTED),
                );
            } else {
                ui.label(
                    RichText::new("Sin modelo cargado (arrastra un .STL o pulsa Abrir)")
                        .size(11.5)
                        .color(TEXT_MUTED),
                );
            }
        });

        if clear_arch {
            self.state.clear_arch(kind);
        }
        if open_picker
            && let Some(path) = rfd::FileDialog::new()
                .set_title(format!("Seleccionar STL — {}", kind.label()))
                .add_filter("Modelos STL", &["stl", "STL"])
                .pick_file()
        {
            self.state.load_arch_from_path(kind, &path);
        }
    }

    fn draw_orthodontics_tab(&mut self, ui: &mut Ui) {
        // Unified Automatic / Manual crown measurement card (like 2D Cephalometry: auto-trace + drag to refine)
        card_frame(ui, |ui| {
            let has_model = self.state.upper.is_some() || self.state.lower.is_some();
            ui.label(RichText::new("Medición de Coronas (6–6)").strong().size(12.0));

            ui.horizontal(|ui| {
                if ui
                    .selectable_label(
                        self.state.ortho_measure_mode == OrthoMeasureMode::Automatic,
                        "Automático",
                    )
                    .clicked()
                {
                    self.state.ortho_measure_mode = OrthoMeasureMode::Automatic;
                    if self.state.tool_mode == ToolMode::MeasureCrownWidth {
                        self.state.tool_mode = ToolMode::Navigate;
                        self.state.manual_crown_pending = None;
                    }
                }
                if ui
                    .selectable_label(
                        self.state.ortho_measure_mode == OrthoMeasureMode::Manual,
                        "Manual",
                    )
                    .clicked()
                {
                    self.state.ortho_measure_mode = OrthoMeasureMode::Manual;
                }
            });

            ui.separator();

            match self.state.ortho_measure_mode {
                OrthoMeasureMode::Automatic => {
                    let running = self.state.is_any_seg_running();
                    if running {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new("Segmentando coronas con iMeshSegNet IA en segundo plano…")
                                    .size(11.0)
                                    .color(ACCENT_TEAL),
                            );
                        });
                    }
                    ui.horizontal(|ui| {
                        let btn_lbl = if self.state.has_valid_onnx_model() {
                            "Recalcular automático (IA)"
                        } else {
                            "Calcular automático (3D)"
                        };
                        if ui
                            .add_enabled(has_model && !running, egui::Button::new(btn_lbl))
                            .on_hover_text(
                                "Usa iMeshSegNet ONNX en segundo plano para proponer los puntos M–D de cada corona. Luego puedes arrastrar cualquier punto ámbar sobre el STL para ajustarlo.",
                            )
                            .clicked()
                        {
                            self.state.compute_auto_orthodontic_analysis();
                        }
                        if !self.state.manual_crowns.is_empty() && ui.small_button("Limpiar").clicked() {
                            let prev = std::mem::take(&mut self.state.manual_crowns);
                            self.state.push_undo_3d(UndoAction3D::CrownsSnapshot(prev));
                            self.state.recompute_from_manual_crowns();
                        }
                    });
                    ui.label(
                        RichText::new("Auto-calcula al cargar el STL si iMeshSegNet está instalado. Arrastra cualquier punto ámbar sobre el STL para afinarlo.")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                }
                OrthoMeasureMode::Manual => {
                    ui.horizontal(|ui| {
                        if ui
                            .radio_value(&mut self.state.manual_crown_arch, ArchKind::Upper, "Sup. (16–26)")
                            .changed()
                        {
                            self.state.manual_crown_idx = 0;
                            self.state.manual_crown_pending = None;
                        }
                        if ui
                            .radio_value(&mut self.state.manual_crown_arch, ArchKind::Lower, "Inf. (46–36)")
                            .changed()
                        {
                            self.state.manual_crown_idx = 0;
                            self.state.manual_crown_pending = None;
                        }
                    });

                    let fdi_list = match self.state.manual_crown_arch {
                        ArchKind::Upper => UPPER_BOLTON_12,
                        ArchKind::Lower => LOWER_BOLTON_12,
                    };
                    let current_fdi = self.state.active_manual_fdi();
                    let measured_count = self
                        .state
                        .manual_crowns
                        .iter()
                        .filter(|(a, _, _, _)| *a == self.state.manual_crown_arch)
                        .count();

                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("manual_fdi_combo")
                            .selected_text(format!("FDI {current_fdi}"))
                            .width(86.0)
                            .show_ui(ui, |ui| {
                                for (idx, &fdi) in fdi_list.iter().enumerate() {
                                    let done = self
                                        .state
                                        .manual_crowns
                                        .iter()
                                        .any(|(a, f, _, _)| *a == self.state.manual_crown_arch && *f == fdi);
                                    let lbl = if done { format!("FDI {fdi} ✓") } else { format!("FDI {fdi}") };
                                    if ui
                                        .selectable_label(self.state.manual_crown_idx == idx, lbl)
                                        .clicked()
                                    {
                                        self.state.manual_crown_idx = idx;
                                        self.state.manual_crown_pending = None;
                                    }
                                }
                            });

                        let measuring = self.state.tool_mode == ToolMode::MeasureCrownWidth;
                        if ui
                            .add_enabled(
                                has_model,
                                egui::Button::new(if measuring { "Detener" } else { "Medir M–D" }),
                            )
                            .clicked()
                        {
                            self.state.tool_mode = if measuring {
                                self.state.manual_crown_pending = None;
                                ToolMode::Navigate
                            } else {
                                ToolMode::MeasureCrownWidth
                            };
                        }
                        ui.label(RichText::new(format!("{measured_count}/12")).size(11.0).color(ACCENT_TEAL));
                    });

                    if self.state.tool_mode == ToolMode::MeasureCrownWidth {
                        let step = if self.state.manual_crown_pending.is_some() {
                            format!("FDI {current_fdi}: haz clic en Distal")
                        } else {
                            format!("FDI {current_fdi}: haz clic en Mesial")
                        };
                        ui.label(RichText::new(step).size(11.0).color(ACCENT_AMBER));
                    }
                }
            }

            if self.state.show_analysis_overlay {
                ui.label(
                    RichText::new("■ Verde: perímetro  ■ Ámbar: coronas (editables)  ■ Celeste: anchuras")
                        .size(10.0)
                        .color(TEXT_MUTED),
                );
            }
        });

        ui.add_space(8.0);

        // 1. Anchura Intercanina e Intermolar
        ui.label(RichText::new("Anchura Transversal (mm)").strong().size(13.5));
        card_frame(ui, |ui| {
            opt_mm_row(
                ui,
                "Intercanina Superior:",
                &mut self.state.transverse.upper_intercanine_mm,
                self.state.upper_intercanine_link,
            );
            opt_mm_row(
                ui,
                "Intercanina Inferior:",
                &mut self.state.transverse.lower_intercanine_mm,
                self.state.lower_intercanine_link,
            );
            if let Some(diff) = self.state.transverse.intercanine_diff_mm() {
                ui.label(
                    RichText::new(format!("Δ Intercanina (Sup - Inf): {diff:+.2} mm"))
                        .size(11.5)
                        .color(ACCENT_TEAL),
                );
            }

            ui.separator();

            opt_mm_row(
                ui,
                "Intermolar Superior:",
                &mut self.state.transverse.upper_intermolar_mm,
                self.state.upper_intermolar_link,
            );
            opt_mm_row(
                ui,
                "Intermolar Inferior:",
                &mut self.state.transverse.lower_intermolar_mm,
                self.state.lower_intermolar_link,
            );
            if let Some(diff) = self.state.transverse.intermolar_diff_mm() {
                ui.label(
                    RichText::new(format!("Δ Intermolar (Sup - Inf): {diff:+.2} mm"))
                        .size(11.5)
                        .color(ACCENT_TEAL),
                );
            }
        });

        ui.add_space(10.0);

        // 2. Discrepancia de Arco
        ui.label(RichText::new("Discrepancia de Arco (mm)").strong().size(13.5));
        card_frame(ui, |ui| {
            draw_discrepancy_block(
                ui,
                "Maxilar Superior",
                &mut self.state.upper_discrepancy,
                self.state.upper_avail_link,
            );
            ui.separator();
            draw_discrepancy_block(
                ui,
                "Maxilar Inferior",
                &mut self.state.lower_discrepancy,
                self.state.lower_avail_link,
            );
        });

        ui.add_space(10.0);

        // 3. Índice de Bolton
        ui.label(RichText::new("Índice de Bolton").strong().size(13.5));
        card_frame(ui, |ui| {
            ui.label(RichText::new("Anterior (6 dientes: 3 a 3)").strong().size(12.0));
            mm_input_row(ui, "Suma Sup. 6 (mm):", &mut self.state.bolton.upper_anterior_6_mm);
            mm_input_row(ui, "Suma Inf. 6 (mm):", &mut self.state.bolton.lower_anterior_6_mm);

            let report = self.state.bolton.evaluate();
            if let Some(ant) = report.anterior_6 {
                draw_bolton_result(ui, ant.ratio_percent, ant.ideal_mean_percent, ant.diagnosis, ant.excess_mm);
            }

            ui.separator();

            ui.label(RichText::new("Total (12 dientes: 6 a 6)").strong().size(12.0));
            mm_input_row(ui, "Suma Sup. 12 (mm):", &mut self.state.bolton.upper_overall_12_mm);
            mm_input_row(ui, "Suma Inf. 12 (mm):", &mut self.state.bolton.lower_overall_12_mm);

            if let Some(ov) = report.overall_12 {
                draw_bolton_result(ui, ov.ratio_percent, ov.ideal_mean_percent, ov.diagnosis, ov.excess_mm);
            }
        });
    }

    fn draw_registration_icp_tab(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Registro 3D (Kabsch + ICP)").strong().size(13.5));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("Demo desfasado").clicked() {
                    self.state.load_icp_demo_pair();
                }
            });
        });

        card_frame(ui, |ui| {
            egui::CollapsingHeader::new(
                RichText::new("¿Cómo usar este módulo?")
                    .strong()
                    .size(12.0)
                    .color(ACCENT_TEAL),
            )
            .default_open(true)
            .show(ui, |ui| {
                ui.label(
                    RichText::new(
                        "Sirve para superponer dos escaneos de la misma arcada (ej. Antes vs. Después) y medir movimientos reales en mm:\n\
                         1. Carga el modelo Referencia (Antes) en una ranura y el Móvil (Después) en la otra.\n\
                         2. Si llegan muy desplazados, activa 'Marcar pares' y haz clic alternando: punto en Móvil (M1) → mismo punto en Referencia (R1), mínimo 3 pares (ej. cúspides/rugas), y pulsa 'Aplicar Kabsch'.\n\
                         3. Pulsa 'Alinear (Trimmed ICP)' para el calce fino. Un 80% de Inliers ignora el 20% con más cambio (encía/brackets).\n\
                         4. Activa 'Mapa de diferencias' para ver el desplazamiento en mm (azul = sin cambio, rojo = máximo).",
                    )
                    .size(11.0)
                    .color(TEXT_MUTED),
                );
            });
        });

        ui.add_space(6.0);

        card_frame(ui, |ui| {
            ui.label(RichText::new("Modelo móvil a alinear:").size(12.0));
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.state.icp_moving_arch, ArchKind::Lower, "Inferior (sobre Sup.)");
                ui.radio_value(&mut self.state.icp_moving_arch, ArchKind::Upper, "Superior (sobre Inf.)");
            });
            ui.label(
                RichText::new("El modelo seleccionado se moverá hasta calzar sobre el modelo fijo.")
                    .size(11.0)
                    .color(TEXT_MUTED),
            );
        });

        ui.add_space(8.0);

        // Step 1: Optional 3-point Kabsch
        card_frame(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("1. Alineación inicial (Kabsch)").strong().size(12.5));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let picking = self.state.tool_mode == ToolMode::PickIcpPair;
                    if ui
                        .selectable_label(picking, "Marcar pares")
                        .on_hover_text("Alterna clic en Móvil (M) y luego el mismo punto en Referencia (R)")
                        .clicked()
                    {
                        self.state.tool_mode = if picking {
                            ToolMode::Navigate
                        } else {
                            ToolMode::PickIcpPair
                        };
                    }
                });
            });
            let complete_pairs = self
                .state
                .icp_pairs_moving
                .len()
                .min(self.state.icp_pairs_fixed.len());
            let next_prompt = if self.state.tool_mode == ToolMode::PickIcpPair {
                if self.state.icp_pairs_moving.len() == self.state.icp_pairs_fixed.len() {
                    format!(
                        "Siguiente clic: M{} en modelo Móvil",
                        self.state.icp_pairs_moving.len() + 1
                    )
                } else {
                    format!(
                        "Siguiente clic: R{} en modelo Referencia",
                        self.state.icp_pairs_fixed.len() + 1
                    )
                }
            } else {
                format!("Pares homólogos marcados: {complete_pairs} (mín. 3, opcional)")
            };
            ui.label(
                RichText::new(next_prompt)
                    .size(11.5)
                    .color(if self.state.tool_mode == ToolMode::PickIcpPair {
                        ACCENT_AMBER
                    } else {
                        TEXT_MUTED
                    }),
            );
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(complete_pairs >= 3, egui::Button::new("Aplicar Kabsch"))
                    .clicked()
                {
                    self.state.apply_kabsch_alignment();
                    self.state.tool_mode = ToolMode::Navigate;
                }
                if (!self.state.icp_pairs_moving.is_empty() || !self.state.icp_pairs_fixed.is_empty())
                    && ui.small_button("Limpiar pares").clicked()
                {
                    self.state.icp_pairs_moving.clear();
                    self.state.icp_pairs_fixed.clear();
                }
            });
        });

        ui.add_space(8.0);

        // Step 2: Trimmed ICP refinement
        card_frame(ui, |ui| {
            ui.label(RichText::new("2. Refinamiento Trimmed ICP").strong().size(12.5));
            ui.horizontal(|ui| {
                ui.label(RichText::new("Inliers:").size(11.5).color(TEXT_MUTED))
                    .on_hover_text("Porcentaje de puntos más cercanos usados para el calce (descarta encía/brackets)");
                ui.add(
                    egui::Slider::new(&mut self.state.icp_trim_ratio, 0.50..=1.0)
                        .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                );
            });
            let both_loaded = self.state.upper.is_some() && self.state.lower.is_some();
            if ui
                .add_enabled(both_loaded, egui::Button::new("Alinear (Trimmed ICP)"))
                .clicked()
            {
                self.state.run_trimmed_icp();
            }

            if let Some(res) = self.state.icp_last_result {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "✓ RMSE: {:.3} mm · Media inliers: {:.3} mm ({} iter.)",
                        res.rmse_mm, res.mean_inlier_mm, res.iterations
                    ))
                    .size(11.5)
                    .color(ACCENT_EMERALD),
                );
                ui.label(
                    RichText::new("Referencia clínica: RMSE < 0.30 mm indica buen calce en zonas estables.")
                        .size(10.5)
                        .color(TEXT_MUTED),
                );
            }
        });

        ui.add_space(8.0);

        // Step 3: Distance Heatmap (mm)
        card_frame(ui, |ui| {
            ui.label(RichText::new("3. Mapa de calor (mm)").strong().size(12.5));
            let prev = self.state.heatmap_enabled;
            ui.checkbox(&mut self.state.heatmap_enabled, "Mostrar mapa de diferencias");
            let slider_changed = ui
                .horizontal(|ui| {
                    ui.label(RichText::new("Escala máx.:").size(11.5).color(TEXT_MUTED));
                    ui.add(
                        egui::Slider::new(&mut self.state.heatmap_max_mm, 0.5..=8.0)
                            .suffix(" mm"),
                    )
                    .changed()
                })
                .inner;

            if self.state.heatmap_enabled != prev || (self.state.heatmap_enabled && slider_changed) {
                self.state.refresh_heatmap();
            }

            if self.state.heatmap_enabled {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("0 mm").size(10.5).color(Color32::from_rgb(56, 150, 248)));
                    ui.label(RichText::new("■ Azul = sin cambio  ■ Verde  ■ Rojo = máx.").size(10.5).color(TEXT_MUTED));
                });
            }
        });
    }

    fn draw_segmentation_tab(&mut self, ui: &mut Ui) {
        card_frame(ui, |ui| {
            ui.label(RichText::new("Arcada objetivo:").size(12.0));
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.state.seg_target_arch, ArchKind::Upper, "Superior");
                ui.radio_value(&mut self.state.seg_target_arch, ArchKind::Lower, "Inferior");
            });

            let kind = self.state.seg_target_arch;
            let loaded = self.state.arch(kind).is_some();
            let has_onnx = self.state.has_valid_onnx_model();
            let running = self.state.is_seg_running(kind);
            let seg_source = self.state.arch(kind).and_then(|a| a.seg_source);

            ui.add_space(4.0);
            if running {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("Segmentando con iMeshSegNet IA en segundo plano…")
                            .size(11.5)
                            .color(ACCENT_TEAL),
                    );
                });
            } else {
                match seg_source {
                    Some(SegmentationSource::OnnxAi) => {
                        ui.label(
                            RichText::new("✓ Segmentación activa: iMeshSegNet IA (ONNX)")
                                .size(11.5)
                                .color(ACCENT_EMERALD),
                        );
                    }
                    Some(SegmentationSource::GeometricFallback) => {
                        ui.label(
                            RichText::new("⚠ Segmentación geométrica (sin IA) — recomendada solo sin modelo")
                                .size(11.0)
                                .color(ACCENT_AMBER),
                        );
                    }
                    None if has_onnx => {
                        ui.label(
                            RichText::new("✓ Modelo iMeshSegNet ONNX listo (100% local)")
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    }
                    None => {
                        ui.label(
                            RichText::new("Sin modelo ONNX configurado (configúralo abajo o en 'Modelos IA')")
                                .size(11.0)
                                .color(ACCENT_AMBER),
                        );
                    }
                }
            }

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if has_onnx {
                    let lbl = if seg_source == Some(SegmentationSource::OnnxAi) {
                        "Re-segmentar arcada"
                    } else {
                        "Segmentar arcada (IA)"
                    };
                    if ui
                        .add_enabled(loaded && !running, egui::Button::new(lbl))
                        .on_hover_text("Ejecuta iMeshSegNet ONNX en segundo plano sin congelar el visor 3D")
                        .clicked()
                    {
                        self.state.start_onnx_segmentation_bg(kind, true);
                    }
                    let both_loaded = self.state.upper.is_some() && self.state.lower.is_some();
                    if both_loaded
                        && ui
                            .add_enabled(!self.state.is_any_seg_running(), egui::Button::new("Ambas (IA)"))
                            .on_hover_text("Segmenta Maxilar Superior e Inferior en segundo plano con iMeshSegNet IA")
                            .clicked()
                    {
                        self.state.start_onnx_segmentation_bg(ArchKind::Upper, true);
                        self.state.start_onnx_segmentation_bg(ArchKind::Lower, true);
                    }
                } else if ui
                    .add_enabled(loaded, egui::Button::new("Segmentar (Geométrica)"))
                    .on_hover_text("Aproximación local sin modelo IA")
                    .clicked()
                {
                    self.state.run_heuristic_segmentation(kind);
                }
            });
        });

        ui.add_space(8.0);

        // Manual correction brush + Automatic Bolton widths
        let kind = self.state.seg_target_arch;
        let has_seg = self
            .state
            .arch(kind)
            .and_then(|a| a.segmentation.as_ref())
            .is_some();

        if has_seg {
            card_frame(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Corrección manual 3D").strong().size(12.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let painting = self.state.tool_mode == ToolMode::PaintToothLabel;
                        if ui.selectable_label(painting, "Pincel FDI").clicked() {
                            self.state.tool_mode = if painting {
                                ToolMode::Navigate
                            } else {
                                ToolMode::PaintToothLabel
                            };
                        }
                    });
                });

                let fdi_list = match kind {
                    ArchKind::Upper => UPPER_FDI_14,
                    ArchKind::Lower => LOWER_FDI_14,
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Etiqueta:").size(11.5).color(TEXT_MUTED));
                    let sel_text = if self.state.seg_brush_label == LABEL_GINGIVA {
                        "Encía (0)".to_string()
                    } else {
                        format!("Diente {}", self.state.seg_brush_label)
                    };
                    egui::ComboBox::from_id_salt("seg_brush_fdi")
                        .selected_text(sel_text)
                        .width(120.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.state.seg_brush_label,
                                LABEL_GINGIVA,
                                "Encía (0)",
                            );
                            for fdi in fdi_list {
                                ui.selectable_value(
                                    &mut self.state.seg_brush_label,
                                    fdi,
                                    format!("Diente {fdi}"),
                                );
                            }
                        });
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Radio:").size(11.5).color(TEXT_MUTED));
                    ui.add(
                        egui::Slider::new(&mut self.state.seg_brush_radius_mm, 1.0..=6.0)
                            .suffix(" mm"),
                    );
                });
            });

            ui.add_space(8.0);

            // Detected tooth widths & send to Bolton
            let (widths, ant6, ov12) = {
                let seg = self
                    .state
                    .arch(kind)
                    .and_then(|a| a.segmentation.as_ref())
                    .unwrap();
                (
                    seg.tooth_widths_mm.clone(),
                    seg.anterior_6_sum_mm(kind),
                    seg.overall_12_sum_mm(kind),
                )
            };

            card_frame(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Anchos mesiodistales (mm)").strong().size(12.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Enviar a Bolton").clicked() {
                            self.state.send_segmentation_to_bolton(kind);
                        }
                    });
                });
                ui.label(
                    RichText::new(format!("Ant. 6: {ant6:.1} mm  ·  Total 12: {ov12:.1} mm"))
                        .size(11.5)
                        .color(ACCENT_TEAL),
                );
                ui.separator();
                egui::Grid::new("fdi_widths_grid").num_columns(2).spacing([16.0, 2.0]).show(ui, |ui| {
                    for chunk in widths.chunks(2) {
                        for &(fdi, w) in chunk {
                            ui.label(RichText::new(format!("FDI {fdi}: {w:.1} mm")).size(11.0));
                        }
                        ui.end_row();
                    }
                });
            });
        }
    }

    fn draw_simulator_tab(&mut self, ui: &mut Ui) {
        card_frame(ui, |ui| {
            ui.label(RichText::new("Arcada a simular:").size(12.0));
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.state.sim_arch, ArchKind::Upper, "Maxilar Superior");
                ui.radio_value(&mut self.state.sim_arch, ArchKind::Lower, "Maxilar Inferior");
            });

            ui.label(RichText::new("Forma de arco ideal:").size(12.0));
            ui.horizontal(|ui| {
                for form in [ArchForm::Ovoid, ArchForm::Square, ArchForm::Tapered] {
                    ui.radio_value(&mut self.state.sim_arch_form, form, form.label());
                }
            });

            ui.add_space(4.0);
            let kind = self.state.sim_arch;
            let loaded = self.state.arch(kind).is_some();
            let running = self.state.is_seg_running(kind);
            if running {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("Esperando segmentación iMeshSegNet IA…")
                            .size(11.5)
                            .color(ACCENT_TEAL),
                    );
                });
            }
            if ui
                .add_enabled(loaded && !running, egui::Button::new("Generar simulación"))
                .on_hover_text("Usa la segmentación de coronas iMeshSegNet IA para calcular el alineamiento ideal")
                .clicked()
            {
                self.state.build_alignment_simulation(kind);
            }
        });

        ui.add_space(8.0);

        let kind = self.state.sim_arch;
        if let Some(sim) = self.state.active_simulation(kind).cloned() {
            // Live animation step
            if self.state.sim_playing {
                let dt = ui.input(|i| i.unstable_dt).min(0.05);
                self.state.sim_progress += dt * 0.28;
                if self.state.sim_progress >= 1.0 {
                    self.state.sim_progress = 1.0;
                    self.state.sim_playing = false;
                }
                self.state.apply_simulation_progress(kind, self.state.sim_progress);
                ui.ctx().request_repaint();
            }

            card_frame(ui, |ui| {
                let stage = ((self.state.sim_progress * self.state.sim_stages as f32).round() as usize)
                    .min(self.state.sim_stages);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Etapa {stage} / {}", self.state.sim_stages))
                            .strong()
                            .size(13.0)
                            .color(ACCENT_TEAL),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let play_lbl = if self.state.sim_playing { "⏸ Pausar" } else { "▶ Reproducir" };
                        if ui.button(play_lbl).clicked() {
                            if !self.state.sim_playing && self.state.sim_progress >= 0.99 {
                                self.state.sim_progress = 0.0;
                            }
                            self.state.sim_playing = !self.state.sim_playing;
                        }
                    });
                });

                ui.add_space(4.0);
                let changed = ui
                    .add(
                        egui::Slider::new(&mut self.state.sim_progress, 0.0..=1.0)
                            .text("Antes ↔ Después")
                            .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                    )
                    .changed();
                if changed {
                    self.state.sim_playing = false;
                    self.state.apply_simulation_progress(kind, self.state.sim_progress);
                }

                ui.horizontal(|ui| {
                    if ui.small_button("Antes (0%)").clicked() {
                        self.state.sim_playing = false;
                        self.state.sim_progress = 0.0;
                        self.state.apply_simulation_progress(kind, 0.0);
                    }
                    if ui.small_button("Después (100%)").clicked() {
                        self.state.sim_playing = false;
                        self.state.sim_progress = 1.0;
                        self.state.apply_simulation_progress(kind, 1.0);
                    }
                });

                ui.separator();

                let prev_nat = self.state.sim_natural_color;
                ui.checkbox(&mut self.state.sim_natural_color, "Color dental natural (presentación)");
                if self.state.sim_natural_color != prev_nat {
                    self.state.apply_simulation_progress(kind, self.state.sim_progress);
                }
                ui.checkbox(&mut self.state.sim_show_ideal_curve, "Mostrar curva de arco ideal");

                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "Coronas alineadas: {} · Máx. traslación: {:.1} mm · Máx. rotación: {:.0}°",
                        sim.plans.len(),
                        sim.max_displacement_mm(),
                        sim.max_rotation_deg()
                    ))
                    .size(11.0)
                    .color(TEXT_MUTED),
                );
            });

            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Aviso: simulación visual educativa para demostración en sillón. No constituye plan biomecánico ni prescripción de alineadores.",
                )
                .size(10.5)
                .color(ACCENT_AMBER),
            );
        } else {
            card_frame(ui, |ui| {
                ui.label(
                    RichText::new(
                        "Carga un STL, segmenta las coronas (recomendado con iMeshSegNet ONNX en la pestaña 'Coronas') y pulsa 'Generar simulación' para mostrar Antes ↔ Después al paciente.",
                    )
                    .size(11.5)
                    .color(TEXT_MUTED),
                );
            });
        }
    }

    fn draw_viewport(&mut self, ui: &mut Ui) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());

        // Interactive 3D dragging of editable crown M-D endpoints (like 2D cephalometry!)
        let (shift, pointer_pos, primary_down, primary_pressed) = ui.input(|i| {
            (
                i.modifiers.shift,
                i.pointer.hover_pos(),
                i.pointer.primary_down(),
                i.pointer.primary_pressed(),
            )
        });

        let hovered_crown_hit: Option<(usize, bool)> = if self.state.show_analysis_overlay
            && self.state.tool_mode == ToolMode::Navigate
            && response.hovered()
            && let Some(screen_pos) = pointer_pos
        {
            let mut best: Option<(usize, bool, f32)> = None;
            for (idx, &(arch_kind, _, p_a, p_b)) in self.state.manual_crowns.iter().enumerate() {
                if !self.state.arch(arch_kind).is_some_and(|a| a.visible) {
                    continue;
                }
                for (is_end, pt) in [(false, p_a), (true, p_b)] {
                    if let Some([x, y]) = self
                        .state
                        .camera
                        .project_to_viewport(pt, rect.width(), rect.height())
                    {
                        let sp = Pos2::new(rect.min.x + x, rect.min.y + y);
                        let d = sp.distance(screen_pos);
                        if d <= 10.0 && best.is_none_or(|b| d < b.2) {
                            best = Some((idx, is_end, d));
                        }
                    }
                }
            }
            best.map(|(i, e, _)| (i, e))
        } else {
            None
        };

        if primary_pressed && let Some(hit) = hovered_crown_hit {
            let prev = self.state.manual_crowns.clone();
            self.state.push_undo_3d(UndoAction3D::CrownsSnapshot(prev));
            self.state.dragging_crown_pt = Some(hit);
        }
        if !primary_down {
            self.state.dragging_crown_pt = None;
        }

        if let Some((idx, is_end)) = self.state.dragging_crown_pt {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if let Some(pos) = pointer_pos {
                let ndc_x = ((pos.x - rect.min.x) / rect.width().max(1.0)) * 2.0 - 1.0;
                let ndc_y = 1.0 - ((pos.y - rect.min.y) / rect.height().max(1.0)) * 2.0;
                let aspect = (rect.width() / rect.height().max(1.0)) as f64;
                let ray = self.state.camera.ndc_to_ray(ndc_x as f64, ndc_y as f64, aspect);
                if let Some(hit) = self.state.raycast_visible(ray)
                    && let Some(entry) = self.state.manual_crowns.get_mut(idx)
                {
                    if is_end {
                        entry.3 = hit.point;
                    } else {
                        entry.2 = hit.point;
                    }
                    let fdi = entry.1;
                    let w = (entry.3 - entry.2).length();
                    self.state.recompute_from_manual_crowns();
                    self.state.status_message = Some(format!("Ajustando FDI {fdi}: {w:.2} mm"));
                }
            }
        } else {
            if hovered_crown_hit.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }

            // Handle 3D camera interaction
            if response.dragged_by(egui::PointerButton::Primary) && !shift {
                let delta = response.drag_delta();
                self.state
                    .camera
                    .orbit(-delta.x as f64 * 0.0075, delta.y as f64 * 0.0075);
            } else if response.dragged_by(egui::PointerButton::Secondary)
                || (response.dragged_by(egui::PointerButton::Primary) && shift)
            {
                let delta = response.drag_delta();
                self.state.camera.pan(delta.x as f64, delta.y as f64);
            }
        }

        if response.hovered() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            if scroll.abs() > 0.0 {
                let factor = (-scroll * 0.0025).exp() as f64;
                self.state.camera.zoom(factor);
            }
            if (pinch - 1.0).abs() > 1e-4 {
                self.state.camera.zoom((1.0 / pinch) as f64);
            }
        }

        // Handle surface picking (Regla 3D, Kabsch ICP pairs, FDI Brush, or Manual Crown M-D)
        if matches!(
            self.state.tool_mode,
            ToolMode::MeasurePointToPoint
                | ToolMode::PickIcpPair
                | ToolMode::PaintToothLabel
                | ToolMode::MeasureCrownWidth
        ) && response.clicked_by(egui::PointerButton::Primary)
            && let Some(pos) = response.interact_pointer_pos()
        {
            let ndc_x = ((pos.x - rect.min.x) / rect.width().max(1.0)) * 2.0 - 1.0;
            let ndc_y = 1.0 - ((pos.y - rect.min.y) / rect.height().max(1.0)) * 2.0;
            let aspect = (rect.width() / rect.height().max(1.0)) as f64;
            let ray = self.state.camera.ndc_to_ray(ndc_x as f64, ndc_y as f64, aspect);
            if let Some(hit) = self.state.raycast_visible(ray) {
                match self.state.tool_mode {
                    ToolMode::MeasurePointToPoint => self.state.add_measurement_point(hit.point),
                    ToolMode::PickIcpPair => self.state.add_icp_pick(hit.point),
                    ToolMode::PaintToothLabel => self.state.apply_segmentation_brush(hit.point),
                    ToolMode::MeasureCrownWidth => self.state.add_manual_crown_point(hit.point),
                    ToolMode::Navigate => {}
                }
            } else {
                self.state.status_message =
                    Some("Haz clic directamente sobre la superficie del modelo.".into());
            }
        }

        // Render 3D scene via wgpu callback
        let ppp = ui.ctx().pixels_per_point();
        let viewport_px = [
            (rect.width() * ppp).round().max(1.0) as u32,
            (rect.height() * ppp).round().max(1.0) as u32,
        ];

        let callback = ViewportCallback {
            scene: ViewportScene {
                camera: self.state.camera.clone(),
                arches: self.state.render_states(),
                clear_color: BG_VIEWPORT,
            },
            viewport_size_px: viewport_px,
        };
        ui.painter().add(Callback::new_paint_callback(rect, callback));

        // Draw crisp 2D overlays for 3D measurements
        self.draw_measurement_overlays(ui, rect);

        // Always-visible HUD overlays inside the 3D viewport
        if self.state.upper.is_some() || self.state.lower.is_some() {
            self.draw_viewport_arch_hud(ui, rect);
        }
        self.draw_viewport_views_hud(ui, rect);

        // Empty-state prompt when no STL is loaded
        if self.state.upper.is_none() && self.state.lower.is_none() {
            let center = rect.center();
            egui::Area::new(egui::Id::unique("empty_viewport_prompt"))
                .fixed_pos(center - Vec2::new(190.0, 90.0))
                .show(ui.ctx(), |ui| {
                    egui::Frame::NONE
                        .fill(Color32::from_rgba_unmultiplied(20, 23, 29, 230))
                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::same(20))
                        .show(ui, |ui| {
                            ui.set_width(340.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("Sin modelos cargados")
                                        .strong()
                                        .size(16.0)
                                        .color(Color32::WHITE),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(
                                        "Arrastra archivos .STL aquí o selecciona cada arcada desde el panel derecho.",
                                    )
                                    .size(12.5)
                                    .color(TEXT_MUTED),
                                );
                                ui.add_space(12.0);
                                if ui.button("Cargar modelos Demo").clicked() {
                                    self.state.load_demo_arches();
                                }
                            });
                        });
                });
        }

        // Drag-and-drop hover indicator
        let hovering_file = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        if hovering_file {
            ui.painter().rect_stroke(
                rect.shrink(6.0),
                CornerRadius::same(10),
                Stroke::new(2.0, ACCENT_TEAL),
                egui::StrokeKind::Inside,
            );
        }
    }

    fn draw_viewport_arch_hud(&mut self, ui: &Ui, rect: Rect) {
        egui::Area::new(egui::Id::unique("viewport_arch_hud"))
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(Pos2::new(rect.right() - 12.0, rect.top() + 12.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(20, 23, 29, 218))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.spacing_mut().slider_width = 78.0;
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);

                        if let Some(ref mut upper) = self.state.upper {
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut upper.visible, RichText::new("Sup.").size(11.5).strong());
                                ui.add(
                                    egui::Slider::new(&mut upper.alpha, 0.15..=1.0)
                                        .show_value(true)
                                        .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                                );
                            });
                        }

                        if let Some(ref mut lower) = self.state.lower {
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut lower.visible, RichText::new("Inf.").size(11.5).strong());
                                ui.add(
                                    egui::Slider::new(&mut lower.alpha, 0.15..=1.0)
                                        .show_value(true)
                                        .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                                );
                            });
                        }

                        ui.separator();
                        let rule_active = self.state.tool_mode == ToolMode::MeasurePointToPoint;
                        let has_any_seg = self
                            .state
                            .upper
                            .as_ref()
                            .is_some_and(|a| a.segmentation.is_some())
                            || self
                                .state
                                .lower
                                .as_ref()
                                .is_some_and(|a| a.segmentation.is_some());
                        let any_colored = self
                            .state
                            .upper
                            .as_ref()
                            .is_some_and(|a| a.using_vertex_colors)
                            || self
                                .state
                                .lower
                                .as_ref()
                                .is_some_and(|a| a.using_vertex_colors);
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(
                                    rule_active,
                                    RichText::new("Regla 3D (M)").size(11.5),
                                )
                                .on_hover_text("Medir distancia punto a punto en mm sobre el STL (atajo: M)")
                                .clicked()
                            {
                                self.state.tool_mode = if rule_active {
                                    self.state.pending_point = None;
                                    ToolMode::Navigate
                                } else {
                                    ToolMode::MeasurePointToPoint
                                };
                            }
                            if has_any_seg {
                                if ui
                                    .selectable_label(
                                        any_colored,
                                        RichText::new("Colores FDI").size(11.5),
                                    )
                                    .on_hover_text("Mostrar u ocultar los colores de segmentación FDI sobre los modelos 3D")
                                    .clicked()
                                {
                                    let next = !any_colored;
                                    self.state.set_segmentation_colors_visible(ArchKind::Upper, next);
                                    self.state.set_segmentation_colors_visible(ArchKind::Lower, next);
                                }
                                if ui
                                    .selectable_label(
                                        self.state.show_analysis_overlay,
                                        RichText::new("Medidas 3D").size(11.5),
                                    )
                                    .on_hover_text("Mostrar u ocultar las medidas 3D de coronas, perímetro y anchuras")
                                    .clicked()
                                {
                                    self.state.show_analysis_overlay = !self.state.show_analysis_overlay;
                                }
                            }
                        });
                    });
            });
    }

    fn draw_viewport_views_hud(&mut self, ui: &Ui, rect: Rect) {
        egui::Area::new(egui::Id::unique("viewport_views_hud"))
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(Pos2::new(rect.center().x, rect.bottom() - 12.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(20, 23, 29, 218))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                            for preset in [
                                CameraPreset::Perspective,
                                CameraPreset::UpperOcclusal,
                                CameraPreset::LowerOcclusal,
                                CameraPreset::Frontal,
                                CameraPreset::RightLateral,
                                CameraPreset::LeftLateral,
                            ] {
                                if ui.small_button(preset.label()).clicked() {
                                    self.state.camera.set_preset(preset);
                                    self.state.fit_camera();
                                }
                            }
                            ui.separator();
                            if ui
                                .small_button("Encuadrar (F)")
                                .on_hover_text("Ajustar cámara a los modelos visibles")
                                .clicked()
                            {
                                self.state.fit_camera();
                            }
                            ui.separator();
                            if ui
                                .small_button(self.state.camera.up_axis.label())
                                .on_hover_text("Cambiar eje vertical (Y-Up: Medit/iTero · Z-Up: 3Shape/CAD)")
                                .clicked()
                            {
                                self.state.camera.up_axis = match self.state.camera.up_axis {
                                    UpAxis::YUp => UpAxis::ZUp,
                                    UpAxis::ZUp => UpAxis::YUp,
                                };
                                self.state.fit_camera();
                            }
                        });
                    });
            });
    }

    fn draw_measurement_overlays(&self, ui: &Ui, rect: Rect) {
        let painter = ui.painter_at(rect);
        let project = |pt: DVec3| -> Option<Pos2> {
            let [x, y] = self
                .state
                .camera
                .project_to_viewport(pt, rect.width(), rect.height())?;
            Some(Pos2::new(rect.min.x + x, rect.min.y + y))
        };

        if let Some(pending) = self.state.pending_point
            && let Some(p) = project(pending)
        {
            painter.circle_filled(p, 5.0, ACCENT_AMBER);
            painter.circle_stroke(p, 7.0, Stroke::new(1.5, Color32::WHITE));
        }

        // Draw editable mesiodistal crown measurements (populated by Automatic or Manual)
        if self.state.show_analysis_overlay {
            if let Some(pending) = self.state.manual_crown_pending
                && let Some(p) = project(pending)
            {
                painter.circle_filled(p, 4.5, ACCENT_AMBER);
                painter.circle_stroke(p, 6.5, Stroke::new(1.5, Color32::WHITE));
            }
            for &(arch_kind, fdi, p_a, p_b) in &self.state.manual_crowns {
                let visible = self.state.arch(arch_kind).is_some_and(|a| a.visible);
                if !visible {
                    continue;
                }
                if let (Some(a), Some(b)) = (project(p_a), project(p_b)) {
                    let width = (p_b - p_a).length();
                    painter.line_segment([a, b], Stroke::new(2.2, ACCENT_AMBER));
                    painter.circle_filled(a, 4.0, ACCENT_AMBER);
                    painter.circle_filled(b, 4.0, ACCENT_AMBER);
                    painter.circle_stroke(a, 5.0, Stroke::new(1.0, Color32::WHITE));
                    painter.circle_stroke(b, 5.0, Stroke::new(1.0, Color32::WHITE));
                    let mid = Pos2::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5 - 8.0);
                    painter.text(
                        mid,
                        egui::Align2::CENTER_BOTTOM,
                        format!("{fdi}: {width:.1} mm"),
                        FontId::proportional(10.5),
                        ACCENT_AMBER,
                    );
                }
            }
        }

        // Draw 3D orthodontic arch perimeter & transverse widths (crown chords are drawn above from unified list)
        if self.state.show_analysis_overlay {
            for arch in [&self.state.upper, &self.state.lower].into_iter().flatten() {
                if !arch.visible {
                    continue;
                }
                let Some(ref ov) = arch.analysis_overlay else {
                    continue;
                };

                // 1. Arch perimeter curve (Espacio Disponible — Emerald)
                for seg in ov.arch_perimeter_curve.windows(2) {
                    if let (Some(a), Some(b)) = (project(seg[0]), project(seg[1])) {
                        painter.line_segment([a, b], Stroke::new(2.2, ACCENT_EMERALD));
                    }
                }

                // 2. Intercanine & Intermolar chords (Teal)
                for (prefix, chord) in [("IC", ov.intercanine_chord), ("IM", ov.intermolar_chord)] {
                    if let Some((p_a, p_b, dist)) = chord
                        && let (Some(a), Some(b)) = (project(p_a), project(p_b))
                    {
                        painter.line_segment([a, b], Stroke::new(1.8, ACCENT_TEAL));
                        painter.circle_filled(a, 3.5, ACCENT_TEAL);
                        painter.circle_filled(b, 3.5, ACCENT_TEAL);
                        let mid = Pos2::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
                        painter.text(
                            mid,
                            egui::Align2::CENTER_CENTER,
                            format!("{prefix} {dist:.1} mm"),
                            FontId::proportional(10.5),
                            ACCENT_TEAL,
                        );
                    }
                }
            }
        }

        // Draw ideal arch curve when Simulator is active
        if self.state.sim_show_ideal_curve {
            let kind = self.state.sim_arch;
            let visible = self.state.arch(kind).is_some_and(|a| a.visible);
            if visible && let Some(sim) = self.state.active_simulation(kind) {
                for seg in sim.ideal_arch_curve.windows(2) {
                    if let (Some(a), Some(b)) = (project(seg[0]), project(seg[1])) {
                        painter.line_segment([a, b], Stroke::new(2.2, ACCENT_EMERALD));
                    }
                }
            }
        }

        // Draw Kabsch homologous ICP pairs
        for (idx, pt) in self.state.icp_pairs_moving.iter().enumerate() {
            if let Some(p) = project(*pt) {
                painter.circle_filled(p, 5.0, ACCENT_ROSE);
                painter.circle_stroke(p, 6.5, Stroke::new(1.2, Color32::WHITE));
                painter.text(
                    p + Vec2::new(7.0, -7.0),
                    egui::Align2::LEFT_BOTTOM,
                    format!("M{}", idx + 1),
                    FontId::proportional(11.0),
                    ACCENT_ROSE,
                );
            }
        }
        for (idx, pt) in self.state.icp_pairs_fixed.iter().enumerate() {
            if let Some(p) = project(*pt) {
                painter.circle_filled(p, 5.0, ACCENT_EMERALD);
                painter.circle_stroke(p, 6.5, Stroke::new(1.2, Color32::WHITE));
                painter.text(
                    p + Vec2::new(7.0, -7.0),
                    egui::Align2::LEFT_BOTTOM,
                    format!("R{}", idx + 1),
                    FontId::proportional(11.0),
                    ACCENT_EMERALD,
                );
            }
        }

        for m in &self.state.measurements {
            let p1 = project(DVec3::from_array(m.start));
            let p2 = project(DVec3::from_array(m.end));
            if let (Some(a), Some(b)) = (p1, p2) {
                painter.line_segment([a, b], Stroke::new(2.0, ACCENT_TEAL));
                painter.circle_filled(a, 4.5, ACCENT_TEAL);
                painter.circle_filled(b, 4.5, ACCENT_TEAL);
                painter.circle_stroke(a, 5.5, Stroke::new(1.2, Color32::WHITE));
                painter.circle_stroke(b, 5.5, Stroke::new(1.2, Color32::WHITE));

                let mid = Pos2::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5 - 14.0);
                let label = format!("{:.2} mm", m.distance_mm());
                let galley = painter.layout_no_wrap(label, FontId::proportional(11.5), Color32::WHITE);
                let bg_rect = Rect::from_center_size(mid, galley.size() + Vec2::new(10.0, 4.0));
                painter.rect_filled(
                    bg_rect,
                    CornerRadius::same(4),
                    Color32::from_rgba_unmultiplied(15, 23, 42, 220),
                );
                painter.rect_stroke(
                    bg_rect,
                    CornerRadius::same(4),
                    Stroke::new(1.0, ACCENT_TEAL),
                    egui::StrokeKind::Outside,
                );
                painter.galley(bg_rect.min + Vec2::new(5.0, 2.0), galley, Color32::WHITE);
            }
        }
    }
}

fn card_frame(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(10))
        .show(ui, add_contents);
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
                ui.label(RichText::new(format!("🔗#{id}")).size(10.5).color(ACCENT_TEAL));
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
            ui.label(RichText::new(format!("🔗#{id}")).size(10.5).color(ACCENT_TEAL));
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
        ui.label(RichText::new(format!("· {}", res.severity.label())).size(11.5).color(color));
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
