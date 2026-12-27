use eframe::egui::{self, Align, Color32, FontId, Layout, RichText, Ui};
use orthocraft_core::{ArchForm, ArchKind, BaseStyle, LABEL_GINGIVA, LOWER_FDI_14, UPPER_FDI_14};
use orthocraft_ortho::MeasurementLinkTarget;

use crate::state::{
    LOWER_BOLTON_12, OrthoMeasureMode, SegmentationSource, ToolMode, UPPER_BOLTON_12, UndoAction3D,
};
use crate::theme::{ACCENT_AMBER, ACCENT_EMERALD, ACCENT_ROSE, ACCENT_TEAL, TEXT_MUTED};

use super::{
    OrthoCraftApp, card_frame, draw_bolton_result, draw_discrepancy_block, mm_input_row, opt_mm_row,
};

impl OrthoCraftApp {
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
        }
        if let Some((id, target)) = link_request {
            self.state.link_measurement(id, target);
            self.state.status_message = Some(format!("Medición vinculada a {}", target.label()));
        }
    }

    pub(super) fn draw_arch_card(&mut self, ui: &mut Ui, kind: ArchKind) {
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
            if let Some(err) = self.state.arch_load_error(kind) {
                ui.label(RichText::new(err).strong().size(11.0).color(ACCENT_ROSE));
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
        });

        ui.add_space(8.0);

        // 1. Anchura Intercanina e Intermolar
        ui.label(
            RichText::new("Anchura Transversal (mm)")
                .strong()
                .size(13.5),
        );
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
            }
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
            ui.label(RichText::new("Modelo móvil a alinear:").size(12.0));
            ui.horizontal(|ui| {
                ui.radio_value(
                    &mut self.state.icp_moving_arch,
                    ArchKind::Lower,
                    "Inferior (sobre Sup.)",
                );
                ui.radio_value(
                    &mut self.state.icp_moving_arch,
                    ArchKind::Upper,
                    "Superior (sobre Inf.)",
                );
            });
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
                ui.separator();
                egui::Grid::new("fdi_widths_grid")
                    .num_columns(2)
                    .spacing([16.0, 2.0])
                    .show(ui, |ui| {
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
                ui.checkbox(
                    &mut self.state.sim_natural_color,
                    "Color dental natural (presentación)",
                );
                if self.state.sim_natural_color != prev_nat {
                    self.state
                        .apply_simulation_progress(kind, self.state.sim_progress);
                }
                ui.checkbox(
                    &mut self.state.sim_show_ideal_curve,
                    "Mostrar curva de arco ideal",
                );
                ui.checkbox(
                    &mut self.state.sim_show_vertical_axes,
                    "Mostrar ejes verticales por diente",
                );
                if sim.used_3d_templates {
                    ui.checkbox(
                        &mut self.state.sim_show_3d_roots,
                        format!(
                            "Mostrar raíces 3D anatómicas ({} ajustadas)",
                            sim.fitted_template_count
                        ),
                    );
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
                        }
                    });
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Altura base:").size(11.5));
                ui.add(
                    egui::Slider::new(&mut self.state.base_height_mm, 2.0..=25.0)
                        .suffix(" mm")
                        .step_by(0.5),
                );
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

            ui.checkbox(
                &mut self.state.base_hollow,
                "Vaciado interno (ahorro de resina SLA/DLP)",
            );
            if self.state.base_hollow {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Espesor pared:").size(11.5).color(TEXT_MUTED));
                    ui.add(
                        egui::Slider::new(&mut self.state.base_wall_mm, 1.5..=4.5)
                            .suffix(" mm")
                            .step_by(0.1),
                    );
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
