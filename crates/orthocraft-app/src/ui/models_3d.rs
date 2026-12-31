use eframe::egui::{self, Align, Color32, FontId, Layout, RichText, Ui};
use orthocraft_core::{
    ArchForm, ArchKind, BaseStyle, IntermolarCriterion, LABEL_GINGIVA, LOWER_FDI_14, UPPER_FDI_14,
};
use orthocraft_ortho::MeasurementLinkTarget;

use crate::state::{
    LOWER_BOLTON_12, MissingToothPolicy, OrthoMeasureMode, SegmentationSource, ToolMode,
    UPPER_BOLTON_12, UndoAction3D,
};
use crate::theme::{ACCENT_AMBER, ACCENT_EMERALD, ACCENT_ROSE, ACCENT_TEAL, TEXT_MUTED};

use super::{
    OrthoCraftApp, card_frame, draw_bolton_result, draw_discrepancy_block, mm_input_row, opt_mm_row,
};

impl OrthoCraftApp {
    fn export_crown_dataset_dialog(&mut self) {
        let mut exported = 0usize;
        let mut last_err: Option<String> = None;
        for kind in [ArchKind::Upper, ArchKind::Lower] {
            let crowns: Vec<(u8, glam::DVec3, glam::DVec3)> = self
                .state
                .manual_crowns
                .iter()
                .filter(|(a, _, _, _)| *a == kind)
                .map(|(_, f, a, b)| (*f, *a, *b))
                .collect();
            if crowns.is_empty() {
                continue;
            }
            let json_opt = self.state.arch(kind).and_then(|arch| {
                arch.segmentation.as_ref().and_then(|seg| {
                    orthocraft_core::export_crown_md_dataset_json(&arch.mesh, seg, kind, &crowns)
                })
            });
            let Some(json_str) = json_opt else {
                continue;
            };
            let default_name = match kind {
                ArchKind::Upper => "dataset_sup_md.json",
                ArchKind::Lower => "dataset_inf_md.json",
            };
            if let Some(dest) = rfd::FileDialog::new()
                .set_title(format!("Exportar dataset M–D anónimo — {}", kind.label()))
                .set_file_name(default_name)
                .add_filter("JSON", &["json"])
                .save_file()
            {
                match std::fs::write(&dest, json_str) {
                    Ok(()) => exported += 1,
                    Err(e) => last_err = Some(e.to_string()),
                }
            }
        }
        if let Some(e) = last_err {
            self.state
                .set_status_error(format!("Error exportando dataset: {e}"));
        } else if exported > 0 {
            self.state.set_status_ok(format!(
                "Dataset M–D anónimo exportado ({exported} arcada(s)). Listo para Google Colab."
            ));
        }
    }

    pub(super) fn draw_ruler_measurements_list(&mut self, ui: &mut Ui) {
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
            self.state.clear_measurement_links_for(id);
        }
        if let Some((id, target)) = link_request {
            self.state.link_measurement(id, target);
            self.state.status_message = Some(format!("Medición vinculada a {}", target.label()));
        }
    }

    pub(super) fn draw_arch_card(&mut self, ui: &mut Ui, kind: ArchKind) {
        let mut open_picker = false;
        let mut clear_arch = false;

        let card_title = if self.state.icp_compare_active {
            match kind {
                ArchKind::Upper => "Antes (Referencia)",
                ArchKind::Lower => "Después (Móvil)",
            }
        } else {
            kind.label()
        };

        card_frame(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(card_title).strong().size(13.5));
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
            if let Some(err) = self.state.arch_load_error(kind) {
                ui.label(RichText::new(err).strong().size(11.0).color(ACCENT_ROSE));
            }
        });

        if clear_arch {
            if self.state.icp_compare_active {
                self.state.exit_icp_compare_mode();
            } else if self.state.viewing_prev_models_visit.is_some() {
                self.state.exit_prev_models_preview();
            } else {
                self.state.clear_arch(kind);
            }
        }
        if open_picker
            && let Some(path) = rfd::FileDialog::new()
                .set_title(format!("Seleccionar modelo 3D — {}", kind.label()))
                .add_filter(
                    "Modelos 3D (STL/PLY/OBJ)",
                    &["stl", "STL", "ply", "PLY", "obj", "OBJ"],
                )
                .pick_file()
        {
            if self.state.icp_compare_active || self.state.viewing_prev_models_visit.is_some() {
                self.state.icp_compare_active = false;
                self.state.viewing_prev_models_visit = None;
                self.state.pre_preview_ortho_backup = None;
            }
            self.state.load_arch_from_path(kind, &path);
        }
    }

    pub(super) fn draw_orthodontics_tab(&mut self, ui: &mut Ui) {
        // Unified Automatic / Manual crown measurement card (like 2D Cephalometry: auto-trace + drag to refine)
        card_frame(ui, |ui| {
            let has_model = self.state.upper.is_some() || self.state.lower.is_some();
            ui.label(
                RichText::new("Medición de Coronas (6–6)")
                    .strong()
                    .size(12.0),
            );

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
                                RichText::new(
                                    "Segmentando coronas con iMeshSegNet IA en segundo plano…",
                                )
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
                    if !self.state.manual_crowns.is_empty()
                        && ui
                            .small_button("Exportar dataset M–D…")
                            .on_hover_text(
                                "Guarda un JSON anónimo (512 puntos por corona + tus puntos M–D finales, sin datos del paciente) para entrenar modelos en Google Colab.",
                            )
                            .clicked()
                    {
                        self.export_crown_dataset_dialog();
                    }
                    ui.label(
                        RichText::new("Auto-calcula al cargar el STL si iMeshSegNet está instalado. Arrastra cualquier punto ámbar sobre el STL para afinarlo.")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                }
                OrthoMeasureMode::Manual => {
                    ui.horizontal(|ui| {
                        if ui
                            .radio_value(
                                &mut self.state.manual_crown_arch,
                                ArchKind::Upper,
                                "Sup. (16–26)",
                            )
                            .changed()
                        {
                            self.state.manual_crown_idx = 0;
                            self.state.manual_crown_pending = None;
                        }
                        if ui
                            .radio_value(
                                &mut self.state.manual_crown_arch,
                                ArchKind::Lower,
                                "Inf. (46–36)",
                            )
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
                                    let done =
                                        self.state.manual_crowns.iter().any(|(a, f, _, _)| {
                                            *a == self.state.manual_crown_arch && *f == fdi
                                        });
                                    let lbl = if done {
                                        format!("FDI {fdi} ✓")
                                    } else {
                                        format!("FDI {fdi}")
                                    };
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
                                egui::Button::new(if measuring {
                                    "Detener"
                                } else {
                                    "Medir M–D"
                                }),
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
                        ui.label(
                            RichText::new(format!("{measured_count}/12"))
                                .size(11.0)
                                .color(ACCENT_TEAL),
                        );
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
                    RichText::new(
                        "■ Verde: perímetro  ■ Ámbar: coronas (editables)  ■ Celeste: anchuras",
                    )
                    .size(10.0)
                    .color(TEXT_MUTED),
                );
            }
            ui.label(
                RichText::new(
                    "⚠ Valores automáticos orientativos: pueden diferir de la realidad anatómica. Se recomienda revisar y ajustar manualmente los puntos antes de usarlos clínicamente.",
                )
                .size(10.0)
                .color(ACCENT_AMBER),
            );
        });

        ui.add_space(8.0);

        // 1. Anchura Intercanina e Intermolar
        ui.label(
            RichText::new("Anchura Transversal (mm)")
                .strong()
                .size(13.5),
        );
        card_frame(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Criterio Intermolar:")
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
                let prev_crit = self.state.intermolar_criterion;
                egui::ComboBox::from_id_salt("im_criterion_combo")
                    .selected_text(self.state.intermolar_criterion.label())
                    .width(175.0)
                    .show_ui(ui, |ui| {
                        for crit in IntermolarCriterion::ALL {
                            ui.selectable_value(
                                &mut self.state.intermolar_criterion,
                                crit,
                                crit.label(),
                            );
                        }
                    });
                if self.state.intermolar_criterion != prev_crit {
                    self.state.refresh_intermolar_criterion();
                }
            });
            ui.label(
                RichText::new(
                    "Intercanina: punta cuspídea (3–3) · Medición horizontal en plano oclusal",
                )
                .size(10.0)
                .color(TEXT_MUTED),
            );
            ui.separator();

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
        ui.label(
            RichText::new("Discrepancia de Arco (mm)")
                .strong()
                .size(13.5),
        );
        card_frame(ui, |ui| {
            draw_discrepancy_block(
                ui,
                "Maxilar Superior",
                &mut self.state.upper_discrepancy,
                self.state.upper_avail_link,
            );
            let has_u_crowns = self
                .state
                .manual_crowns
                .iter()
                .any(|(a, _, _, _)| *a == ArchKind::Upper);
            if has_u_crowns {
                let miss_u10 = self
                    .state
                    .missing_fdi_for(ArchKind::Upper, &[15, 14, 13, 12, 11, 21, 22, 23, 24, 25]);
                if !miss_u10.is_empty() {
                    let list = miss_u10
                        .iter()
                        .map(|f| f.to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    match self.state.missing_tooth_policy {
                        MissingToothPolicy::BlockUntilComplete => {
                            ui.label(
                                RichText::new(format!(
                                    "⚠ Faltan piezas 5–5 sup.: {list} (bloqueado)"
                                ))
                                .size(10.5)
                                .color(ACCENT_AMBER),
                            );
                        }
                        MissingToothPolicy::EstimateContralateral => {
                            ui.label(
                                RichText::new(format!(
                                    "ℹ Estimado 5–5 sup. con piezas faltantes: {list}"
                                ))
                                .size(10.5)
                                .color(ACCENT_TEAL),
                            );
                        }
                    }
                }
            }

            ui.separator();

            draw_discrepancy_block(
                ui,
                "Maxilar Inferior",
                &mut self.state.lower_discrepancy,
                self.state.lower_avail_link,
            );
            let has_l_crowns = self
                .state
                .manual_crowns
                .iter()
                .any(|(a, _, _, _)| *a == ArchKind::Lower);
            if has_l_crowns {
                let miss_l10 = self
                    .state
                    .missing_fdi_for(ArchKind::Lower, &[45, 44, 43, 42, 41, 31, 32, 33, 34, 35]);
                if !miss_l10.is_empty() {
                    let list = miss_l10
                        .iter()
                        .map(|f| f.to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    match self.state.missing_tooth_policy {
                        MissingToothPolicy::BlockUntilComplete => {
                            ui.label(
                                RichText::new(format!(
                                    "⚠ Faltan piezas 5–5 inf.: {list} (bloqueado)"
                                ))
                                .size(10.5)
                                .color(ACCENT_AMBER),
                            );
                        }
                        MissingToothPolicy::EstimateContralateral => {
                            ui.label(
                                RichText::new(format!(
                                    "ℹ Estimado 5–5 inf. con piezas faltantes: {list}"
                                ))
                                .size(10.5)
                                .color(ACCENT_TEAL),
                            );
                        }
                    }
                }
            }
        });

        ui.add_space(10.0);

        // 3. Índice de Bolton
        ui.label(RichText::new("Índice de Bolton").strong().size(13.5));
        card_frame(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Si faltan piezas:")
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
                let prev_policy = self.state.missing_tooth_policy;
                egui::ComboBox::from_id_salt("missing_tooth_policy_combo")
                    .selected_text(self.state.missing_tooth_policy.label())
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        for policy in MissingToothPolicy::ALL {
                            ui.selectable_value(
                                &mut self.state.missing_tooth_policy,
                                policy,
                                policy.label(),
                            );
                        }
                    });
                if self.state.missing_tooth_policy != prev_policy {
                    self.state.recompute_from_manual_crowns();
                    self.state.save_user_preferences();
                }
            });
            ui.separator();

            ui.label(
                RichText::new("Anterior (6 dientes: 3 a 3)")
                    .strong()
                    .size(12.0),
            );
            mm_input_row(
                ui,
                "Suma Sup. 6 (mm):",
                &mut self.state.bolton.upper_anterior_6_mm,
            );
            mm_input_row(
                ui,
                "Suma Inf. 6 (mm):",
                &mut self.state.bolton.lower_anterior_6_mm,
            );

            let report = self.state.bolton.evaluate();
            if let Some(ant) = report.anterior_6 {
                draw_bolton_result(
                    ui,
                    ant.ratio_percent,
                    ant.ideal_mean_percent,
                    ant.diagnosis,
                    ant.excess_mm,
                );
            } else if self.state.missing_tooth_policy == MissingToothPolicy::BlockUntilComplete {
                let mut missing = Vec::new();
                if self
                    .state
                    .manual_crowns
                    .iter()
                    .any(|(a, _, _, _)| *a == ArchKind::Upper)
                {
                    missing.extend(
                        self.state
                            .missing_fdi_for(ArchKind::Upper, &[13, 12, 11, 21, 22, 23]),
                    );
                }
                if self
                    .state
                    .manual_crowns
                    .iter()
                    .any(|(a, _, _, _)| *a == ArchKind::Lower)
                {
                    missing.extend(
                        self.state
                            .missing_fdi_for(ArchKind::Lower, &[43, 42, 41, 31, 32, 33]),
                    );
                }
                if !missing.is_empty() {
                    let list = missing
                        .iter()
                        .map(|f| f.to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    ui.label(
                        RichText::new(format!("⚠ Bolton anterior bloqueado: faltan FDI [{list}]"))
                            .size(10.5)
                            .color(ACCENT_AMBER),
                    );
                }
            }

            ui.separator();

            ui.label(
                RichText::new("Total (12 dientes: 6 a 6)")
                    .strong()
                    .size(12.0),
            );
            mm_input_row(
                ui,
                "Suma Sup. 12 (mm):",
                &mut self.state.bolton.upper_overall_12_mm,
            );
            mm_input_row(
                ui,
                "Suma Inf. 12 (mm):",
                &mut self.state.bolton.lower_overall_12_mm,
            );

            if let Some(ov) = report.overall_12 {
                draw_bolton_result(
                    ui,
                    ov.ratio_percent,
                    ov.ideal_mean_percent,
                    ov.diagnosis,
                    ov.excess_mm,
                );
            } else if self.state.missing_tooth_policy == MissingToothPolicy::BlockUntilComplete {
                let mut missing = Vec::new();
                if self
                    .state
                    .manual_crowns
                    .iter()
                    .any(|(a, _, _, _)| *a == ArchKind::Upper)
                {
                    missing.extend(
                        self.state
                            .missing_fdi_for(ArchKind::Upper, &UPPER_BOLTON_12),
                    );
                }
                if self
                    .state
                    .manual_crowns
                    .iter()
                    .any(|(a, _, _, _)| *a == ArchKind::Lower)
                {
                    missing.extend(
                        self.state
                            .missing_fdi_for(ArchKind::Lower, &LOWER_BOLTON_12),
                    );
                }
                if !missing.is_empty() {
                    let list = missing
                        .iter()
                        .map(|f| f.to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    ui.label(
                        RichText::new(format!("⚠ Bolton total bloqueado: faltan FDI [{list}]"))
                            .size(10.5)
                            .color(ACCENT_AMBER),
                    );
                }
            }

            if self.state.missing_tooth_policy == MissingToothPolicy::EstimateContralateral
                && !self.state.bolton_est_notes.is_empty()
            {
                ui.add_space(4.0);
                for note in &self.state.bolton_est_notes {
                    ui.label(
                        RichText::new(format!("ℹ {note}"))
                            .size(10.0)
                            .color(ACCENT_TEAL),
                    );
                }
            }
        });

        ui.add_space(10.0);

        // 4. Dentición Mixta (Tanaka–Johnston, Moyers, Nance)
        egui::CollapsingHeader::new(
            RichText::new("Dentición Mixta (Tanaka–Johnston / Moyers / Nance)")
                .strong()
                .size(12.5),
        )
        .id_salt("ortho_mixed_dentition_card")
        .default_open(false)
        .show(ui, |ui| {
            card_frame(ui, |ui| {
                let lower_4_ids: [u8; 4] = [42, 41, 31, 32];
                let lower_4_sum: Option<f64> = {
                    let mut sum = 0.0;
                    let mut found = 0usize;
                    for &fdi in &lower_4_ids {
                        if let Some((_, _, a, b)) = self
                            .state
                            .manual_crowns
                            .iter()
                            .find(|(arch, f, _, _)| *arch == ArchKind::Lower && *f == fdi)
                        {
                            sum += (*b - *a).length();
                            found += 1;
                        }
                    }
                    if found == 4 { Some(sum) } else { None }
                };
                if ui
                    .add_enabled(
                        lower_4_sum.is_some(),
                        egui::Button::new("Tomar Σ 4 incisivos inf. (32–42) del modelo").small(),
                    )
                    .clicked()
                    && let Some(s) = lower_4_sum
                {
                    self.state.mixed_dentition.lower_incisors_sum_mm = s;
                }
                mm_input_row(
                    ui,
                    "Σ 4 incisivos inf. (mm):",
                    &mut self.state.mixed_dentition.lower_incisors_sum_mm,
                );
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Percentil Moyers:")
                            .size(11.5)
                            .color(TEXT_MUTED),
                    );
                    egui::ComboBox::from_id_salt("moyers_pct_combo")
                        .selected_text(self.state.mixed_dentition.percentile.label())
                        .width(150.0)
                        .show_ui(ui, |ui| {
                            for p in orthocraft_ortho::MoyersPercentile::ALL {
                                ui.selectable_value(
                                    &mut self.state.mixed_dentition.percentile,
                                    p,
                                    p.label(),
                                );
                            }
                        });
                });

                let rep = self.state.mixed_dentition.evaluate();
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "Tanaka–Johnston (3+4+5 / cuadrante): Sup. {:.2} mm · Inf. {:.2} mm",
                        rep.tanaka_upper_per_quadrant_mm, rep.tanaka_lower_per_quadrant_mm
                    ))
                    .size(11.5)
                    .color(ACCENT_TEAL),
                );
                match (
                    rep.moyers_upper_per_quadrant_mm,
                    rep.moyers_lower_per_quadrant_mm,
                ) {
                    (Some(mu), Some(ml)) => {
                        ui.label(
                            RichText::new(format!(
                                "Moyers {} (3+4+5 / cuadrante): Sup. {:.2} mm · Inf. {:.2} mm",
                                self.state.mixed_dentition.percentile.label(),
                                mu,
                                ml
                            ))
                            .size(11.5)
                            .color(ACCENT_EMERALD),
                        );
                    }
                    _ => {
                        ui.label(
                            RichText::new("Moyers disponible entre 19,5 y 25,5 mm.")
                                .size(10.5)
                                .color(ACCENT_AMBER),
                        );
                    }
                }
                ui.label(
                    RichText::new(format!(
                        "Espacio de deriva Nance (por lado): Sup. +{:.1} mm · Inf. +{:.1} mm",
                        rep.leeway_upper_per_side_mm, rep.leeway_lower_per_side_mm
                    ))
                    .size(11.0)
                    .color(TEXT_MUTED),
                );

                ui.separator();
                ui.label(
                    RichText::new("Espacio disponible por cuadrante (opcional)")
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
                let pred_u = rep
                    .moyers_upper_per_quadrant_mm
                    .unwrap_or(rep.tanaka_upper_per_quadrant_mm);
                let pred_l = rep
                    .moyers_lower_per_quadrant_mm
                    .unwrap_or(rep.tanaka_lower_per_quadrant_mm);
                for (lbl, slot, pred) in [
                    (
                        "Cuad. Sup. Der. (1):",
                        &mut self.state.mixed_dentition.upper_available_quadrant_right_mm,
                        pred_u,
                    ),
                    (
                        "Cuad. Sup. Izq. (2):",
                        &mut self.state.mixed_dentition.upper_available_quadrant_left_mm,
                        pred_u,
                    ),
                    (
                        "Cuad. Inf. Izq. (3):",
                        &mut self.state.mixed_dentition.lower_available_quadrant_left_mm,
                        pred_l,
                    ),
                    (
                        "Cuad. Inf. Der. (4):",
                        &mut self.state.mixed_dentition.lower_available_quadrant_right_mm,
                        pred_l,
                    ),
                ] {
                    opt_mm_row(ui, lbl, slot, None);
                    if let Some(avail) = *slot {
                        let diff = avail - pred;
                        let col = if diff >= 0.0 {
                            ACCENT_EMERALD
                        } else {
                            ACCENT_ROSE
                        };
                        ui.label(
                            RichText::new(format!("   Balance (Disp − Pred): {diff:+.2} mm"))
                                .size(10.5)
                                .color(col),
                        );
                    }
                }
            });
        });
    }

    pub(super) fn draw_occlusogram_tab(&mut self, ui: &mut Ui) {
        let both_loaded = self.state.upper.is_some() && self.state.lower.is_some();
        card_frame(ui, |ui| {
            let mut toggled = self.state.occlusogram_enabled;
            if ui
                .add_enabled(
                    both_loaded,
                    egui::Checkbox::new(&mut toggled, "Mostrar mapa de contactos oclusales"),
                )
                .changed()
            {
                self.state.occlusogram_enabled = toggled;
                self.state.refresh_occlusogram();
            }
            if !both_loaded {
                ui.label(
                    RichText::new(
                        "Carga ambas arcadas (Sup. e Inf.) en oclusión para calcular contactos.",
                    )
                    .size(11.0)
                    .color(TEXT_MUTED),
                );
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("Rango máx.:").size(11.5).color(TEXT_MUTED));
                let slider = ui.add(
                    egui::Slider::new(&mut self.state.occlusogram_max_mm, 0.5..=5.0)
                        .step_by(0.1)
                        .suffix(" mm"),
                );
                if slider.changed() && self.state.occlusogram_enabled {
                    self.state.refresh_occlusogram();
                }
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "■ Rojo <0,2 mm (fuerte)  ■ Ámbar 0,2–0,5  ■ Verde 0,5–1,0  ■ Azul >1,0 mm",
                )
                .size(10.0)
                .color(TEXT_MUTED),
            );

            for (label, stats_opt) in [
                ("Superior", self.state.occlusogram_stats_upper),
                ("Inferior", self.state.occlusogram_stats_lower),
            ] {
                if let Some(st) = stats_opt {
                    ui.separator();
                    let denom = st.vertex_count.max(1) as f64;
                    ui.label(
                        RichText::new(format!(
                            "{label}: mín. {:.2} mm · <0,2 mm: {:.1}% · 0,2–0,5: {:.1}% · 0,5–1,0: {:.1}%",
                            st.min_distance_mm,
                            st.contacts_heavy_lt_0_2mm as f64 * 100.0 / denom,
                            st.contacts_light_0_2_to_0_5mm as f64 * 100.0 / denom,
                            st.close_0_5_to_1_0mm as f64 * 100.0 / denom,
                        ))
                        .size(11.0)
                        .color(ACCENT_TEAL),
                    );
                }
            }
            ui.add_space(2.0);
            ui.label(
                RichText::new(
                    "⚠ Referencia geométrica entre mallas STL; depende de la fidelidad del registro de mordida del escáner.",
                )
                .size(10.0)
                .color(ACCENT_AMBER),
            );
        });
    }

    pub(super) fn draw_registration_icp_tab(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Registro 3D (Kabsch + ICP)")
                    .strong()
                    .size(13.5),
            );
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
            ui.label(
                RichText::new("Comparar 2 fechas (misma arcada)")
                    .strong()
                    .size(12.5),
            );
            if self.state.visits_cache.len() >= 2 {
                ui.horizontal(|ui| {
                    ui.radio_value(
                        &mut self.state.icp_compare_arch,
                        ArchKind::Upper,
                        "Superior",
                    );
                    ui.radio_value(
                        &mut self.state.icp_compare_arch,
                        ArchKind::Lower,
                        "Inferior",
                    );
                });

                // Default selection: oldest -> reference, newest -> moving
                if self.state.icp_ref_visit_id.is_none()
                    && let Some(oldest) = self.state.visits_cache.last()
                {
                    self.state.icp_ref_visit_id = Some(oldest.id);
                }
                if self.state.icp_mov_visit_id.is_none()
                    && let Some(newest) = self.state.visits_cache.first()
                {
                    self.state.icp_mov_visit_id = Some(newest.id);
                }

                let ref_lbl = self
                    .state
                    .icp_ref_visit_id
                    .and_then(|id| self.state.visits_cache.iter().find(|v| v.id == id))
                    .map(|v| format!("{} · {}", v.label, v.date_iso))
                    .unwrap_or_else(|| "Elegir fecha…".to_string());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Antes (Ref.):").size(11.0).color(TEXT_MUTED));
                    egui::ComboBox::from_id_salt("icp_ref_visit")
                        .selected_text(ref_lbl)
                        .width(190.0)
                        .show_ui(ui, |ui| {
                            for v in &self.state.visits_cache {
                                ui.selectable_value(
                                    &mut self.state.icp_ref_visit_id,
                                    Some(v.id),
                                    format!("{} · {}", v.label, v.date_iso),
                                );
                            }
                        });
                });

                let mov_lbl = self
                    .state
                    .icp_mov_visit_id
                    .and_then(|id| self.state.visits_cache.iter().find(|v| v.id == id))
                    .map(|v| format!("{} · {}", v.label, v.date_iso))
                    .unwrap_or_else(|| "Elegir fecha…".to_string());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Después (Móvil):")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                    egui::ComboBox::from_id_salt("icp_mov_visit")
                        .selected_text(mov_lbl)
                        .width(190.0)
                        .show_ui(ui, |ui| {
                            for v in &self.state.visits_cache {
                                ui.selectable_value(
                                    &mut self.state.icp_mov_visit_id,
                                    Some(v.id),
                                    format!("{} · {}", v.label, v.date_iso),
                                );
                            }
                        });
                });

                ui.horizontal(|ui| {
                    if ui
                        .button("Cargar par de fechas")
                        .on_hover_text(
                            "Carga la misma arcada de ambas fechas en el visor (pausa el autoguardado mientras comparas)",
                        )
                        .clicked()
                        && let (Some(r), Some(m)) =
                            (self.state.icp_ref_visit_id, self.state.icp_mov_visit_id)
                    {
                        self.state
                            .load_icp_visit_pair(self.state.icp_compare_arch, r, m);
                    }
                    if self.state.icp_compare_active
                        && ui.small_button("Salir de comparación").clicked()
                    {
                        self.state.exit_icp_compare_mode();
                    }
                });

                if self.state.icp_compare_active {
                    ui.label(
                        RichText::new("● Modo comparación activo (autoguardado en pausa)")
                            .size(10.5)
                            .color(ACCENT_AMBER),
                    );
                }
            } else {
                ui.label(
                    RichText::new(
                        "Guarda al menos 2 visitas con STL en distintas fechas para comparar la misma arcada (Antes vs. Después).",
                    )
                    .size(11.0)
                    .color(TEXT_MUTED),
                );
            }
        });

        ui.add_space(6.0);

        card_frame(ui, |ui| {
            let (lbl_a, lbl_b) = if self.state.icp_compare_active {
                ("Después (sobre Antes)", "Antes (sobre Después)")
            } else {
                ("Inferior (sobre Sup.)", "Superior (sobre Inf.)")
            };
            ui.label(RichText::new("Modelo móvil a alinear:").size(12.0));
            let prev_moving = self.state.icp_moving_arch;
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.state.icp_moving_arch, ArchKind::Lower, lbl_a);
                ui.radio_value(&mut self.state.icp_moving_arch, ArchKind::Upper, lbl_b);
            });
            if self.state.icp_moving_arch != prev_moving {
                std::mem::swap(
                    &mut self.state.icp_pairs_moving,
                    &mut self.state.icp_pairs_fixed,
                );
                self.state.last_vertex_distances = None;
                if self.state.heatmap_enabled {
                    if let Some(wgpu) = self.state.wgpu_state.clone()
                        && let Some(old_arch) = self.state.arch_mut(prev_moving)
                        && old_arch.using_vertex_colors
                    {
                        old_arch.refresh_natural_vertices(&wgpu);
                    }
                    self.state.refresh_heatmap();
                }
            }
            ui.label(
                RichText::new(
                    "El modelo seleccionado se moverá hasta calzar sobre el modelo fijo.",
                )
                .size(11.0)
                .color(TEXT_MUTED),
            );
        });

        ui.add_space(8.0);

        // Step 1: Optional 3-point Kabsch
        card_frame(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("1. Alineación inicial (Kabsch)")
                        .strong()
                        .size(12.5),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let picking = self.state.tool_mode == ToolMode::PickIcpPair;
                    if ui
                        .selectable_label(picking, "Marcar pares")
                        .on_hover_text(
                            "Alterna clic en Móvil (M) y luego el mismo punto en Referencia (R)",
                        )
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
            ui.label(RichText::new(next_prompt).size(11.5).color(
                if self.state.tool_mode == ToolMode::PickIcpPair {
                    ACCENT_AMBER
                } else {
                    TEXT_MUTED
                },
            ));
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(complete_pairs >= 3, egui::Button::new("Aplicar Kabsch"))
                    .clicked()
                {
                    self.state.apply_kabsch_alignment();
                    self.state.tool_mode = ToolMode::Navigate;
                }
                if (!self.state.icp_pairs_moving.is_empty()
                    || !self.state.icp_pairs_fixed.is_empty())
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
            ui.label(
                RichText::new("2. Refinamiento Trimmed ICP")
                    .strong()
                    .size(12.5),
            );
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
                    RichText::new(
                        "Referencia clínica: RMSE < 0.30 mm indica buen calce en zonas estables.",
                    )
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
            ui.checkbox(
                &mut self.state.heatmap_enabled,
                "Mostrar mapa de diferencias",
            );
            let slider_changed = ui
                .horizontal(|ui| {
                    ui.label(RichText::new("Escala máx.:").size(11.5).color(TEXT_MUTED));
                    ui.add(
                        egui::Slider::new(&mut self.state.heatmap_max_mm, 0.5..=8.0).suffix(" mm"),
                    )
                    .changed()
                })
                .inner;

            if self.state.heatmap_enabled != prev || (self.state.heatmap_enabled && slider_changed)
            {
                self.state.refresh_heatmap();
            }

            if self.state.heatmap_enabled {
                if let Some(ref dists) = self.state.last_vertex_distances
                    && !dists.is_empty()
                {
                    let mut sum = 0.0_f64;
                    let mut max_d = 0.0_f32;
                    for &d in dists {
                        sum += d as f64;
                        if d > max_d {
                            max_d = d;
                        }
                    }
                    let mean_d = sum / dists.len() as f64;
                    ui.label(
                        RichText::new(format!(
                            "Media: {mean_d:.2} mm · Máx.: {max_d:.2} mm ({} vért.)",
                            dists.len()
                        ))
                        .size(11.0)
                        .color(ACCENT_TEAL),
                    );
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("0 mm")
                            .size(10.5)
                            .color(Color32::from_rgb(56, 150, 248)),
                    );
                    ui.label(
                        RichText::new("■ Azul = sin cambio  ■ Verde  ■ Rojo = máx.")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                });
            }
        });
    }

    pub(super) fn draw_segmentation_tab(&mut self, ui: &mut Ui) {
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
                        let count = self
                            .state
                            .arch(kind)
                            .and_then(|a| a.segmentation.as_ref())
                            .map_or(0, |s| s.tooth_widths_mm.len());
                        if count == 0 {
                            ui.label(
                                RichText::new(
                                    "⚠ Segmentación geométrica: 0 coronas detectadas (revisa orientación o usa iMeshSegNet IA)",
                                )
                                .size(11.0)
                                .color(ACCENT_ROSE),
                            );
                        } else {
                            ui.label(
                                RichText::new(format!(
                                    "✓ Segmentación geométrica (sin IA): {count} coronas FDI detectadas"
                                ))
                                .size(11.0)
                                .color(ACCENT_AMBER),
                            );
                        }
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
                            RichText::new(
                                "Sin modelo ONNX configurado (configúralo abajo o en 'Modelos IA')",
                            )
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

            // Detected tooth widths, ONNX softmax confidence, fragmentation QA & send to Bolton
            let Some((widths, conf_map, face_map, ant6, ov12)) = self
                .state
                .arch(kind)
                .and_then(|a| a.segmentation.as_ref())
                .map(|seg| {
                    let cmap: std::collections::HashMap<u8, f32> =
                        seg.tooth_confidences.iter().copied().collect();
                    let fmap: std::collections::HashMap<u8, usize> =
                        seg.tooth_face_counts.iter().copied().collect();
                    (
                        seg.tooth_widths_mm.clone(),
                        cmap,
                        fmap,
                        seg.anterior_6_sum_mm(kind),
                        seg.overall_12_sum_mm(kind),
                    )
                })
            else {
                return;
            };
            let review_items: Vec<(u8, String)> = widths
                .iter()
                .filter_map(|&(fdi, w)| {
                    let mut reasons = Vec::new();
                    if !(4.0..=13.5).contains(&w) {
                        reasons.push("ancho M–D atípico".to_string());
                    }
                    if let Some(&c) = conf_map.get(&fdi)
                        && c < 0.58
                    {
                        reasons.push(format!("confianza {:.0}%", c * 100.0));
                    }
                    if let Some(&fc) = face_map.get(&fdi)
                        && fc < 30
                    {
                        reasons.push(format!("fragmento {fc} caras"));
                    }
                    if reasons.is_empty() {
                        None
                    } else {
                        Some((fdi, reasons.join(", ")))
                    }
                })
                .collect();

            card_frame(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Anchos mesiodistales (mm)")
                            .strong()
                            .size(12.0),
                    );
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
                if widths.len() < 10 {
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(format!(
                            "⚠ Arcada incompleta ({} coronas detectadas; esperado ≥ 10–12).",
                            widths.len()
                        ))
                        .size(10.5)
                        .color(ACCENT_AMBER),
                    );
                }
                if !review_items.is_empty() {
                    ui.add_space(3.0);
                    ui.label(
                        RichText::new("⚠ Coronas por revisar (clic para activar Pincel FDI):")
                            .size(10.5)
                            .color(ACCENT_AMBER),
                    );
                    ui.horizontal_wrapped(|ui| {
                        for (fdi, reason) in &review_items {
                            if ui
                                .small_button(
                                    RichText::new(format!("Revisar FDI {fdi}")).color(ACCENT_AMBER),
                                )
                                .on_hover_text(reason)
                                .clicked()
                            {
                                self.state.seg_brush_label = *fdi;
                                self.state.tool_mode = ToolMode::PaintToothLabel;
                            }
                        }
                    });
                }
                ui.separator();
                egui::Grid::new("fdi_widths_grid")
                    .num_columns(2)
                    .spacing([14.0, 2.0])
                    .show(ui, |ui| {
                        for chunk in widths.chunks(2) {
                            for &(fdi, w) in chunk {
                                let conf = conf_map.get(&fdi).copied();
                                let faces = face_map.get(&fdi).copied().unwrap_or(usize::MAX);
                                let flagged = !(4.0..=13.5).contains(&w)
                                    || conf.is_some_and(|c| c < 0.58)
                                    || faces < 30;
                                let conf_str = conf
                                    .map(|c| format!(" ({:.0}%)", c * 100.0))
                                    .unwrap_or_default();
                                let text = format!(
                                    "FDI {fdi}: {w:.1} mm{conf_str}{}",
                                    if flagged { " ⚠" } else { "" }
                                );
                                let lbl = if flagged {
                                    RichText::new(text).size(10.8).color(ACCENT_AMBER)
                                } else {
                                    RichText::new(text).size(10.8)
                                };
                                ui.label(lbl);
                            }
                            ui.end_row();
                        }
                    });
            });
        }
    }

    pub(super) fn draw_simulator_tab(&mut self, ui: &mut Ui) {
        card_frame(ui, |ui| {
            ui.label(RichText::new("Arcada a simular:").size(12.0));
            ui.horizontal(|ui| {
                ui.radio_value(
                    &mut self.state.sim_arch,
                    ArchKind::Upper,
                    "Maxilar Superior",
                );
                ui.radio_value(
                    &mut self.state.sim_arch,
                    ArchKind::Lower,
                    "Maxilar Inferior",
                );
            });

            ui.label(RichText::new("Forma de arco ideal:").size(12.0));
            ui.horizontal(|ui| {
                for form in [ArchForm::Ovoid, ArchForm::Square, ArchForm::Tapered] {
                    if ui
                        .radio_value(&mut self.state.sim_arch_form, form, form.label())
                        .changed()
                    {
                        self.state.save_user_preferences();
                    }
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
                .on_hover_text("Usa la segmentación de coronas iMeshSegNet IA (y Atlas 3D de raíces si está instalado) para calcular el alineamiento ideal")
                .clicked()
            {
                self.state.build_alignment_simulation(kind);
            }

            ui.separator();
            let tpl_dir = crate::state::AppState::default_templates_dir();
            let tpl_count = orthocraft_core::count_installed_templates(&tpl_dir);
            let tpl_dl = self.state.templates_dl_rx.is_some();
            ui.horizontal(|ui| {
                if tpl_count == 14 {
                    ui.label(
                        RichText::new("✓ Atlas 3D Raíces (14/14 · Dundee CC-BY)")
                            .size(11.0)
                            .color(ACCENT_EMERALD),
                    );
                } else {
                    let btn_lbl = if tpl_dl {
                        "Descargando Atlas 3D…"
                    } else if tpl_count > 0 {
                        "Completar Atlas 3D Raíces"
                    } else {
                        "Descargar Atlas 3D Raíces (CC-BY)"
                    };
                    if ui
                        .add_enabled(!tpl_dl, egui::Button::new(btn_lbl).small())
                        .on_hover_text(
                            "Descarga 14 piezas permanentes corona+raíz de University of Dundee (CC BY) para ajuste ICP 3D y visualización de raíces reales.",
                        )
                        .clicked()
                    {
                        self.state.start_templates_download(ui.ctx());
                    }
                    if tpl_dl {
                        ui.spinner();
                    }
                }
            });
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
                self.state
                    .apply_simulation_progress(kind, self.state.sim_progress);
                ui.ctx().request_repaint();
            }

            card_frame(ui, |ui| {
                let stage = ((self.state.sim_progress * self.state.sim_stages as f32).round()
                    as usize)
                    .min(self.state.sim_stages);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Etapa {stage} / {}", self.state.sim_stages))
                            .strong()
                            .size(13.0)
                            .color(ACCENT_TEAL),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let play_lbl = if self.state.sim_playing {
                            "⏸ Pausar"
                        } else {
                            "▶ Reproducir"
                        };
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
                    self.state
                        .apply_simulation_progress(kind, self.state.sim_progress);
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
                if ui
                    .checkbox(
                        &mut self.state.sim_natural_color,
                        "Color dental natural (presentación)",
                    )
                    .changed()
                {
                    self.state.save_user_preferences();
                }
                if self.state.sim_natural_color != prev_nat {
                    self.state
                        .apply_simulation_progress(kind, self.state.sim_progress);
                }
                if ui
                    .checkbox(
                        &mut self.state.sim_show_ideal_curve,
                        "Mostrar curva de arco ideal",
                    )
                    .changed()
                {
                    self.state.save_user_preferences();
                }
                if ui
                    .checkbox(
                        &mut self.state.sim_show_vertical_axes,
                        "Mostrar ejes verticales por diente",
                    )
                    .changed()
                {
                    self.state.save_user_preferences();
                }
                if sim.used_3d_templates {
                    if ui
                        .checkbox(
                            &mut self.state.sim_show_3d_roots,
                            format!(
                                "Mostrar raíces 3D anatómicas ({} ajustadas)",
                                sim.fitted_template_count
                            ),
                        )
                        .changed()
                    {
                        self.state.save_user_preferences();
                    }
                    ui.label(
                        RichText::new(orthocraft_core::DUNDEE_ATLAS_ATTRIBUTION)
                            .size(9.5)
                            .color(TEXT_MUTED),
                    );
                }

                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "Coronas rígidas: {} · Σ M–D: {:.1} mm · Expansión arco: +{:.1} mm",
                        sim.plans.len(),
                        sim.required_arch_length_mm,
                        sim.arch_expansion_mm
                    ))
                    .size(11.0)
                    .color(ACCENT_EMERALD),
                );
                ui.label(
                    RichText::new(format!(
                        "Máx. traslación: {:.1} mm · Rotación axial: {:.0}° · Eje vertical: {:.0}°",
                        sim.max_displacement_mm(),
                        sim.max_rotation_deg(),
                        sim.max_upright_deg()
                    ))
                    .size(10.5)
                    .color(TEXT_MUTED),
                );
            });

            ui.add_space(6.0);
            card_frame(ui, |ui| {
                ui.label(
                    RichText::new("Planes Alternativos (Comparar Variantes)")
                        .strong()
                        .size(12.0),
                );
                ui.horizontal_wrapped(|ui| {
                    let can_save = self.state.sim_variants(kind).len() < 4;
                    if ui
                        .add_enabled(
                            can_save,
                            egui::Button::new("+ Guardar variante (máx. 4)").small(),
                        )
                        .clicked()
                    {
                        self.state.save_current_sim_variant(kind);
                    }
                    if ui
                        .small_button("Comparar 3 formas")
                        .on_hover_text("Genera variantes Ovoide, Cuadrada y Triangular sin duplicar el STL ni las raíces")
                        .clicked()
                    {
                        self.state.generate_all_arch_form_variants(kind);
                    }
                });
                let variants = self.state.sim_variants(kind).to_vec();
                let active_idx = self.state.active_sim_variant_idx(kind);
                if !variants.is_empty() {
                    let mut pick = None;
                    let mut remove = None;
                    ui.separator();
                    egui::Grid::new(("sim_variants_grid", kind))
                        .num_columns(6)
                        .spacing([8.0, 3.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Plan").strong().size(10.0).color(TEXT_MUTED));
                            ui.label(RichText::new("+Exp.").strong().size(10.0).color(TEXT_MUTED));
                            ui.label(RichText::new("Máx.").strong().size(10.0).color(TEXT_MUTED));
                            ui.label(RichText::new("Media").strong().size(10.0).color(TEXT_MUTED));
                            ui.label(RichText::new("Rot.").strong().size(10.0).color(TEXT_MUTED));
                            ui.label("");
                            ui.end_row();
                            for (i, v) in variants.iter().enumerate() {
                                if ui
                                    .selectable_label(
                                        active_idx == Some(i),
                                        RichText::new(&v.name).size(10.5),
                                    )
                                    .clicked()
                                {
                                    pick = Some(i);
                                }
                                ui.label(
                                    RichText::new(format!("+{:.1}", v.arch_expansion_mm))
                                        .size(10.5),
                                );
                                ui.label(
                                    RichText::new(format!("{:.1}", v.max_displacement_mm))
                                        .size(10.5),
                                );
                                ui.label(
                                    RichText::new(format!("{:.1}", v.mean_displacement_mm))
                                        .size(10.5),
                                );
                                ui.label(
                                    RichText::new(format!("{:.0}°", v.max_rotation_deg)).size(10.5),
                                );
                                if ui
                                    .small_button(RichText::new("×").color(ACCENT_ROSE))
                                    .clicked()
                                {
                                    remove = Some(i);
                                }
                                ui.end_row();
                            }
                        });
                    if let Some(i) = pick {
                        self.state.activate_sim_variant(kind, i);
                    }
                    if let Some(i) = remove {
                        self.state.remove_sim_variant(kind, i);
                    }
                }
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

    pub(super) fn draw_base_builder_tab(&mut self, ui: &mut Ui) {
        let kind = self.state.base_target_arch;
        let has_arch = self.state.arch(kind).is_some();
        let has_original_backup = self
            .state
            .arch(kind)
            .is_some_and(|a| a.original_mesh_before_base.is_some());

        card_frame(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Arcada:").size(11.5).color(TEXT_MUTED));
                ui.radio_value(
                    &mut self.state.base_target_arch,
                    ArchKind::Upper,
                    "Superior",
                );
                ui.radio_value(
                    &mut self.state.base_target_arch,
                    ArchKind::Lower,
                    "Inferior",
                );
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Estilo:").size(11.5).color(TEXT_MUTED));
                egui::ComboBox::from_id_salt("base_style_combo")
                    .selected_text(self.state.base_style.label())
                    .width(185.0)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_value(
                                &mut self.state.base_style,
                                BaseStyle::Horseshoe,
                                BaseStyle::Horseshoe.label(),
                            )
                            .clicked()
                        {
                            self.state.base_height_mm = 5.0;
                            self.state.save_user_preferences();
                        }
                        if ui
                            .selectable_value(
                                &mut self.state.base_style,
                                BaseStyle::Study,
                                BaseStyle::Study.label(),
                            )
                            .clicked()
                        {
                            self.state.base_height_mm = 12.0;
                            self.state.save_user_preferences();
                        }
                    });
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Altura base:").size(11.5));
                if ui
                    .add(
                        egui::Slider::new(&mut self.state.base_height_mm, 2.0..=25.0)
                            .suffix(" mm")
                            .step_by(0.5),
                    )
                    .drag_stopped()
                {
                    self.state.save_user_preferences();
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Recorte gingival:").size(11.5));
                ui.add(
                    egui::Slider::new(&mut self.state.base_gingival_trim_mm, 0.0..=10.0)
                        .suffix(" mm")
                        .step_by(0.5),
                );
            });
            if self.state.base_style == BaseStyle::Study {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Recorte posterior:").size(11.5));
                    ui.add(
                        egui::Slider::new(&mut self.state.base_posterior_trim_mm, 0.5..=12.0)
                            .suffix(" mm")
                            .step_by(0.5),
                    );
                });
            }

            ui.checkbox(
                &mut self.state.base_flip_side,
                "Invertir lado de extrusión (si el STL está invertido)",
            );

            ui.separator();

            if ui
                .checkbox(
                    &mut self.state.base_hollow,
                    "Vaciado interno (ahorro de resina SLA/DLP)",
                )
                .changed()
            {
                self.state.save_user_preferences();
            }
            if self.state.base_hollow {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Espesor pared:").size(11.5).color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::Slider::new(&mut self.state.base_wall_mm, 1.5..=4.5)
                                .suffix(" mm")
                                .step_by(0.1),
                        )
                        .drag_stopped()
                    {
                        self.state.save_user_preferences();
                    }
                });
            }

            ui.separator();

            ui.horizontal(|ui| {
                ui.label(RichText::new("Grabado 3D:").size(11.5));
                ui.add(
                    egui::TextEdit::singleline(&mut self.state.base_emboss_text)
                        .hint_text("Ej. P01 SUP (opcional)")
                        .desired_width(145.0),
                );
                if let Some(pid) = self.state.active_patient_id
                    && let Some(p) = self.state.patients_cache.iter().find(|p| p.id == pid)
                    && ui
                        .small_button("Auto")
                        .on_hover_text("Rellena con código de paciente + SUP/INF")
                        .clicked()
                {
                    let tag = match kind {
                        ArchKind::Upper => "SUP",
                        ArchKind::Lower => "INF",
                    };
                    let short: String = p.code_or_name.chars().take(12).collect();
                    self.state.base_emboss_text = format!("{short} {tag}");
                }
            });
            if !self.state.base_emboss_text.trim().is_empty() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Relieve texto:").size(11.5).color(TEXT_MUTED));
                    ui.add(
                        egui::Slider::new(&mut self.state.base_emboss_depth_mm, 0.3..=1.5)
                            .suffix(" mm")
                            .step_by(0.1),
                    );
                });
            }

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(has_arch, egui::Button::new("Generar Zócalo 3D"))
                    .clicked()
                {
                    self.state.generate_printable_base(kind);
                }
                if has_original_backup && ui.small_button("Restaurar STL").clicked() {
                    self.state.restore_original_mesh_before_base(kind);
                }
            });

            let report = match kind {
                ArchKind::Upper => self.state.base_report_upper.clone(),
                ArchKind::Lower => self.state.base_report_lower.clone(),
            };
            if let Some(rep) = report {
                ui.add_space(6.0);
                let (wt_txt, wt_col) = if rep.is_watertight() {
                    (
                        "✓ Malla estanca (0 bordes abiertos · lista para laminar)",
                        ACCENT_EMERALD,
                    )
                } else {
                    (
                        "⚠ Bordes abiertos detectados (revisar en slicer)",
                        ACCENT_AMBER,
                    )
                };
                ui.label(RichText::new(wt_txt).size(11.0).color(wt_col));
                ui.label(
                    RichText::new(format!(
                        "Dim: {:.1} × {:.1} × {:.1} mm · Vol: {:.1} mL · {}",
                        rep.dimensions_mm[0],
                        rep.dimensions_mm[1],
                        rep.dimensions_mm[2],
                        rep.estimated_volume_cm3,
                        if rep.is_hollow {
                            "Hueco (resina)"
                        } else {
                            "Sólido"
                        }
                    ))
                    .size(10.5)
                    .color(TEXT_MUTED),
                );
                if rep.removed_island_triangles > 0 {
                    ui.label(
                        RichText::new(format!(
                            "Limpieza: {} triángulos flotantes descartados.",
                            rep.removed_island_triangles
                        ))
                        .size(10.5)
                        .color(TEXT_MUTED),
                    );
                }
                ui.add_space(4.0);
                let default_name = match kind {
                    ArchKind::Upper => "Modelo_Superior_Zocalo.stl",
                    ArchKind::Lower => "Modelo_Inferior_Zocalo.stl",
                };
                if ui.button("Exportar STL imprimible…").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name(default_name)
                        .add_filter("STL Binario", &["stl"])
                        .save_file()
                {
                    self.state.export_arch_stl(kind, &path);
                }
            }
        });
    }
}
