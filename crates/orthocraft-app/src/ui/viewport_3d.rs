use eframe::egui::{
    self, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2,
};
use egui_wgpu::Callback;
use glam::DVec3;
use orthocraft_core::ArchKind;
use orthocraft_render::{CameraPreset, UpAxis, ViewportCallback, ViewportScene};

use crate::state::{ActiveToolDrawer, ToolMode, UndoAction3D};
use crate::theme::{ACCENT_AMBER, ACCENT_EMERALD, ACCENT_ROSE, ACCENT_TEAL};

use super::OrthoCraftApp;

impl OrthoCraftApp {
    pub(super) fn draw_viewport(&mut self, ui: &mut Ui) {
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
                    if let Some([x, y]) =
                        self.state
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

        let hovered_arch_hit: Option<(ArchKind, usize)> = if hovered_crown_hit.is_none()
            && self.state.show_analysis_overlay
            && self.state.tool_mode == ToolMode::Navigate
            && response.hovered()
            && let Some(screen_pos) = pointer_pos
        {
            let mut best: Option<(ArchKind, usize, f32)> = None;
            for kind in [ArchKind::Upper, ArchKind::Lower] {
                if !self.state.arch(kind).is_some_and(|a| a.visible) {
                    continue;
                }
                for (idx, &pt) in self.state.arch_curve_pts(kind).iter().enumerate() {
                    if let Some([x, y]) =
                        self.state
                            .camera
                            .project_to_viewport(pt, rect.width(), rect.height())
                    {
                        let sp = Pos2::new(rect.min.x + x, rect.min.y + y);
                        let d = sp.distance(screen_pos);
                        if d <= 10.0 && best.is_none_or(|b| d < b.2) {
                            best = Some((kind, idx, d));
                        }
                    }
                }
            }
            best.map(|(k, i, _)| (k, i))
        } else {
            None
        };

        if primary_pressed && let Some(hit) = hovered_crown_hit {
            let prev = self.state.manual_crowns.clone();
            self.state.push_undo_3d(UndoAction3D::CrownsSnapshot(prev));
            self.state.dragging_crown_pt = Some(hit);
        } else if primary_pressed && let Some(hit) = hovered_arch_hit {
            self.state.dragging_arch_pt = Some(hit);
        }
        if !primary_down {
            self.state.dragging_crown_pt = None;
            self.state.dragging_arch_pt = None;
        }

        if let Some((idx, is_end)) = self.state.dragging_crown_pt {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if let Some(pos) = pointer_pos {
                let ndc_x = ((pos.x - rect.min.x) / rect.width().max(1.0)) * 2.0 - 1.0;
                let ndc_y = 1.0 - ((pos.y - rect.min.y) / rect.height().max(1.0)) * 2.0;
                let aspect = (rect.width() / rect.height().max(1.0)) as f64;
                let ray = self
                    .state
                    .camera
                    .ndc_to_ray(ndc_x as f64, ndc_y as f64, aspect);
                self.state.ensure_bvh_fresh();
                let target_arch = self.state.manual_crowns.get(idx).map(|e| e.0);
                let hit = target_arch
                    .and_then(|kind| self.state.raycast_arch(kind, ray))
                    .or_else(|| self.state.raycast_visible(ray));
                if let Some(hit) = hit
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
        } else if let Some((kind, idx)) = self.state.dragging_arch_pt {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if let Some(pos) = pointer_pos {
                let ndc_x = ((pos.x - rect.min.x) / rect.width().max(1.0)) * 2.0 - 1.0;
                let ndc_y = 1.0 - ((pos.y - rect.min.y) / rect.height().max(1.0)) * 2.0;
                let aspect = (rect.width() / rect.height().max(1.0)) as f64;
                let ray = self
                    .state
                    .camera
                    .ndc_to_ray(ndc_x as f64, ndc_y as f64, aspect);
                self.state.ensure_bvh_fresh();
                let hit = self
                    .state
                    .raycast_arch(kind, ray)
                    .or_else(|| self.state.raycast_visible(ray));
                if let Some(hit) = hit
                    && let Some(pt) = self.state.arch_curve_pts_mut(kind).get_mut(idx)
                {
                    *pt = hit.point;
                    self.state.recompute_arch_curve_from_ctrl_pts(kind);
                    let avail = match kind {
                        ArchKind::Upper => self.state.upper_discrepancy.available_space_mm,
                        ArchKind::Lower => self.state.lower_discrepancy.available_space_mm,
                    };
                    self.state.status_message = Some(format!(
                        "Ajustando perímetro ({}): {avail:.1} mm disponible",
                        kind.label()
                    ));
                }
            }
        } else {
            if hovered_crown_hit.is_some() || hovered_arch_hit.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }

            // Handle 3D camera interaction (macOS trackpad ergonomics):
            // - Left-click / 3-finger drag: Pan (arrastrar modelo)
            // - 2-finger slide / Right-click / Middle-click / Shift+drag: Orbit (rotar modelo)
            if response.dragged_by(egui::PointerButton::Primary) && !shift {
                let delta = response.drag_delta();
                self.state.camera.pan(delta.x as f64, delta.y as f64);
            } else if response.dragged_by(egui::PointerButton::Secondary)
                || response.dragged_by(egui::PointerButton::Middle)
                || (response.dragged_by(egui::PointerButton::Primary) && shift)
            {
                let delta = response.drag_delta();
                self.state
                    .camera
                    .orbit(-delta.x as f64 * 0.0075, delta.y as f64 * 0.0075);
            }
        }

        if response.hovered() {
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
                self.state.camera.zoom((1.0 / pinch) as f64);
            } else if scroll_delta.length_sq() > 0.0 {
                // Physical mouse wheel (Line units) or Cmd/Ctrl+scroll -> Zoom
                // Trackpad 2-finger slide (Point units) -> Orbit (rotar modelo)
                if has_line_wheel || modifiers.command || modifiers.ctrl {
                    let factor = (-scroll_delta.y * 0.0025).exp() as f64;
                    self.state.camera.zoom(factor);
                } else {
                    self.state.camera.orbit(
                        -scroll_delta.x as f64 * 0.0075,
                        -scroll_delta.y as f64 * 0.0075,
                    );
                }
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
            let ray = self
                .state
                .camera
                .ndc_to_ray(ndc_x as f64, ndc_y as f64, aspect);
            self.state.ensure_bvh_fresh();
            let hit = match self.state.tool_mode {
                ToolMode::MeasurePointToPoint => self.state.raycast_visible(ray),
                ToolMode::PickIcpPair => {
                    let target =
                        if self.state.icp_pairs_moving.len() == self.state.icp_pairs_fixed.len() {
                            self.state.icp_moving_arch
                        } else {
                            match self.state.icp_moving_arch {
                                ArchKind::Upper => ArchKind::Lower,
                                ArchKind::Lower => ArchKind::Upper,
                            }
                        };
                    self.state.raycast_arch(target, ray)
                }
                ToolMode::PaintToothLabel => {
                    self.state.raycast_arch(self.state.seg_target_arch, ray)
                }
                ToolMode::MeasureCrownWidth => {
                    self.state.raycast_arch(self.state.manual_crown_arch, ray)
                }
                ToolMode::Navigate => None,
            };
            if let Some(hit) = hit {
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
                clear_color: crate::theme::viewport_3d_clear_color(self.state.clinical_theme),
            },
            viewport_size_px: viewport_px,
        };
        ui.painter()
            .add(Callback::new_paint_callback(rect, callback));

        // Draw crisp 2D overlays for 3D measurements
        self.draw_measurement_overlays(ui, rect);

        // Medit-style floating HUD overlays (hidden automatically in Chairside Presentation mode)
        if !self.state.presentation_mode {
            self.draw_medit_guide_banner(ui, rect);
            self.draw_medit_data_tree(ui, rect);
            self.draw_medit_side_views_rail(ui, rect);
            self.draw_medit_bottom_dock(ui, rect);
            self.draw_medit_tool_drawer(ui, rect);
        }

        // Empty-state prompt when no STL is loaded and no drawer is open
        if self.state.upper.is_none()
            && self.state.lower.is_none()
            && self.state.active_3d_drawer.is_none()
        {
            let pal = crate::theme::palette(ui.ctx());
            let center = rect.center();
            egui::Area::new(egui::Id::unique("empty_viewport_prompt"))
                .fixed_pos(center - Vec2::new(185.0, 95.0))
                .show(ui.ctx(), |ui| {
                    crate::theme::floating_hud_frame(ui.ctx())
                        .inner_margin(egui::Margin::same(22))
                        .show(ui, |ui| {
                            ui.set_width(340.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("Escenario 3D listo")
                                        .strong()
                                        .size(16.5)
                                        .color(pal.text_strong),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(
                                        "Arrastra tus archivos .STL, .PLY o .OBJ directamente al lienzo, o abre una arcada.",
                                    )
                                    .size(12.2)
                                    .color(pal.text_muted),
                                );
                                ui.add_space(14.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(28.0);
                                    if crate::theme::primary_pill_button(ui, "Abrir modelos…")
                                        .clicked()
                                    {
                                        self.state.active_3d_drawer =
                                            Some(ActiveToolDrawer::Models);
                                    }
                                    if ui.button("Cargar Demo").clicked() {
                                        self.state.load_demo_arches();
                                    }
                                });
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

    /// Medit-style contextual 1-line Guide Message Box at top-center (only when a tool is active).
    fn draw_medit_guide_banner(&mut self, ui: &Ui, rect: Rect) {
        let Some(guide) = self.active_step_guidance() else {
            return;
        };
        let pal = crate::theme::palette(ui.ctx());
        egui::Area::new(egui::Id::unique("medit_guide_banner"))
            .pivot(egui::Align2::CENTER_TOP)
            .fixed_pos(Pos2::new(rect.center().x, rect.top() + 14.0))
            .show(ui.ctx(), |ui| {
                crate::theme::floating_hud_frame(ui.ctx())
                    .stroke(Stroke::new(1.2, pal.accent_teal))
                    .corner_radius(CornerRadius::same(18))
                    .inner_margin(egui::Margin::symmetric(14, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("●").size(10.0).color(pal.accent_teal));
                            ui.label(
                                RichText::new(guide)
                                    .strong()
                                    .size(11.8)
                                    .color(pal.text_strong),
                            );
                            if ui.small_button("Listo (Esc)").clicked() {
                                self.state.tool_mode = ToolMode::Navigate;
                                self.state.pending_point = None;
                            }
                        });
                    });
            });
    }

    /// Medit-style collapsible left Data Tree for arches, transparency, display layers, and quick KPIs.
    fn draw_medit_data_tree(&mut self, ui: &Ui, rect: Rect) {
        let pal = crate::theme::palette(ui.ctx());
        egui::Area::new(egui::Id::unique("medit_data_tree"))
            .pivot(egui::Align2::LEFT_TOP)
            .fixed_pos(Pos2::new(rect.left() + 14.0, rect.top() + 14.0))
            .show(ui.ctx(), |ui| {
                if !self.state.show_data_tree {
                    crate::theme::floating_hud_frame(ui.ctx())
                        .corner_radius(CornerRadius::same(18))
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Capas ›")
                                            .strong()
                                            .size(11.5)
                                            .color(pal.text_strong),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                self.state.show_data_tree = true;
                            }
                        });
                    return;
                }

                crate::theme::floating_hud_frame(ui.ctx())
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(216.0);
                        ui.spacing_mut().slider_width = 86.0;
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Capas")
                                    .strong()
                                    .size(12.5)
                                    .color(pal.text_strong),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .small_button("‹")
                                        .on_hover_text("Plegar árbol de datos")
                                        .clicked()
                                    {
                                        self.state.show_data_tree = false;
                                    }
                                    if ui
                                        .small_button("+")
                                        .on_hover_text("Cargar / gestionar archivos 3D")
                                        .clicked()
                                    {
                                        self.state.active_3d_drawer =
                                            Some(ActiveToolDrawer::Models);
                                    }
                                },
                            );
                        });

                        ui.separator();

                        let (upper_lbl, lower_lbl) = if self.state.icp_compare_active {
                            ("Antes", "Después")
                        } else {
                            ("Superior", "Inferior")
                        };

                        if let Some(ref mut upper) = self.state.upper {
                            ui.horizontal(|ui| {
                                ui.checkbox(
                                    &mut upper.visible,
                                    RichText::new(upper_lbl).size(11.5).strong(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Slider::new(&mut upper.alpha, 0.15..=1.0)
                                                .show_value(false),
                                        );
                                    },
                                );
                            });
                        } else if ui.small_button(format!("+ Cargar {upper_lbl}…")).clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .set_title("Seleccionar modelo 3D Superior")
                                .add_filter(
                                    "Modelos 3D",
                                    &["stl", "STL", "ply", "PLY", "obj", "OBJ"],
                                )
                                .pick_file()
                        {
                            self.state.load_arch_from_path(ArchKind::Upper, &path);
                        }

                        if let Some(ref mut lower) = self.state.lower {
                            ui.horizontal(|ui| {
                                ui.checkbox(
                                    &mut lower.visible,
                                    RichText::new(lower_lbl).size(11.5).strong(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Slider::new(&mut lower.alpha, 0.15..=1.0)
                                                .show_value(false),
                                        );
                                    },
                                );
                            });
                        } else if ui.small_button(format!("+ Cargar {lower_lbl}…")).clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .set_title("Seleccionar modelo 3D Inferior")
                                .add_filter(
                                    "Modelos 3D",
                                    &["stl", "STL", "ply", "PLY", "obj", "OBJ"],
                                )
                                .pick_file()
                        {
                            self.state.load_arch_from_path(ArchKind::Lower, &path);
                        }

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
                            .is_some_and(|a| a.showing_fdi_colors)
                            || self
                                .state
                                .lower
                                .as_ref()
                                .is_some_and(|a| a.showing_fdi_colors);

                        if has_any_seg || (self.state.upper.is_some() && self.state.lower.is_some())
                        {
                            ui.separator();
                            ui.horizontal_wrapped(|ui| {
                                if has_any_seg {
                                    if ui
                                        .selectable_label(
                                            any_colored,
                                            RichText::new("FDI").size(11.0),
                                        )
                                        .on_hover_text("Colores de segmentación por diente FDI")
                                        .clicked()
                                    {
                                        let next = !any_colored;
                                        self.state
                                            .set_segmentation_colors_visible(ArchKind::Upper, next);
                                        self.state
                                            .set_segmentation_colors_visible(ArchKind::Lower, next);
                                    }
                                    if ui
                                        .selectable_label(
                                            self.state.show_analysis_overlay,
                                            RichText::new("Medidas").size(11.0),
                                        )
                                        .on_hover_text(
                                            "Overlay 3D de coronas, perímetro y anchuras",
                                        )
                                        .clicked()
                                    {
                                        self.state.show_analysis_overlay =
                                            !self.state.show_analysis_overlay;
                                        self.state.save_user_preferences();
                                    }
                                }
                                if self.state.upper.is_some() && self.state.lower.is_some() {
                                    let occ = self.state.occlusogram_enabled;
                                    if ui
                                        .selectable_label(
                                            occ,
                                            RichText::new("Contactos").size(11.0),
                                        )
                                        .on_hover_text("Oclusograma 3D de contactos oclusales")
                                        .clicked()
                                    {
                                        self.state.occlusogram_enabled = !occ;
                                        self.state.refresh_occlusogram();
                                    }
                                }
                            });
                        }

                        // Compact live KPI footer inside Data Tree when metrics exist
                        let bolton_res = self.state.bolton.evaluate();
                        let has_disc = self.state.upper_discrepancy.required_space_mm > 0.0;
                        if bolton_res.anterior_6.is_some() || has_disc {
                            ui.separator();
                            ui.horizontal(|ui| {
                                if let Some(ref ant) = bolton_res.anterior_6 {
                                    ui.label(
                                        RichText::new(format!("Bolton {:.1}%", ant.ratio_percent))
                                            .strong()
                                            .size(10.8)
                                            .color(pal.accent_teal),
                                    );
                                }
                                if has_disc {
                                    let d = self.state.upper_discrepancy.evaluate().discrepancy_mm;
                                    let col = if d >= -1.0 {
                                        pal.accent_emerald
                                    } else {
                                        pal.accent_rose
                                    };
                                    ui.label(
                                        RichText::new(format!("Δ {d:+.1} mm"))
                                            .strong()
                                            .size(10.8)
                                            .color(col),
                                    );
                                }
                            });
                        }
                    });
            });
    }

    /// Medit-style slim vertical right Side Toolbar for instant 3D view presets & framing.
    fn draw_medit_side_views_rail(&mut self, ui: &Ui, rect: Rect) {
        let pal = crate::theme::palette(ui.ctx());
        egui::Area::new(egui::Id::unique("medit_side_views_rail"))
            .pivot(egui::Align2::RIGHT_CENTER)
            .fixed_pos(Pos2::new(rect.right() - 14.0, rect.center().y - 16.0))
            .show(ui.ctx(), |ui| {
                crate::theme::floating_hud_frame(ui.ctx())
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::symmetric(5, 8))
                    .show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(0.0, 4.0);
                            let views = [
                                (CameraPreset::Perspective, "3D", "Vista perspectiva 3D"),
                                (CameraPreset::Frontal, "Fren", "Vista frontal"),
                                (CameraPreset::UpperOcclusal, "Sup", "Oclusal superior"),
                                (CameraPreset::LowerOcclusal, "Inf", "Oclusal inferior"),
                                (CameraPreset::RightLateral, "Der", "Lateral derecha"),
                                (CameraPreset::LeftLateral, "Izq", "Lateral izquierda"),
                            ];
                            for (preset, short, tip) in views {
                                if ui
                                    .add_sized(
                                        [38.0, 24.0],
                                        egui::Button::new(
                                            RichText::new(short).size(10.5).color(pal.text_strong),
                                        )
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(7)),
                                    )
                                    .on_hover_text(tip)
                                    .clicked()
                                {
                                    self.state.camera.set_preset(preset);
                                    self.state.fit_camera();
                                }
                            }
                            ui.separator();
                            if ui
                                .add_sized(
                                    [38.0, 24.0],
                                    egui::Button::new(
                                        RichText::new("Fit")
                                            .strong()
                                            .size(10.5)
                                            .color(pal.accent_teal),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(7)),
                                )
                                .on_hover_text("Encuadrar modelos (F)")
                                .clicked()
                            {
                                self.state.fit_camera();
                            }
                            let axis_short = match self.state.camera.up_axis {
                                UpAxis::YUp => "Y↑",
                                UpAxis::ZUp => "Z↑",
                            };
                            if ui
                                .add_sized(
                                    [38.0, 24.0],
                                    egui::Button::new(
                                        RichText::new(axis_short).size(10.5).color(pal.text_muted),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(7)),
                                )
                                .on_hover_text(
                                    "Cambiar eje vertical (Y-Up: Medit/iTero · Z-Up: 3Shape/CAD)",
                                )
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

    /// Medit-style floating Bottom Contextual Dock + bottom-left Undo pill.
    fn draw_medit_bottom_dock(&mut self, ui: &Ui, rect: Rect) {
        let pal = crate::theme::palette(ui.ctx());

        // Bottom-left Undo control (Medit Action Control Button)
        if self.state.can_undo_3d() {
            egui::Area::new(egui::Id::unique("medit_undo_pill"))
                .pivot(egui::Align2::LEFT_BOTTOM)
                .fixed_pos(Pos2::new(rect.left() + 14.0, rect.bottom() - 14.0))
                .show(ui.ctx(), |ui| {
                    crate::theme::floating_hud_frame(ui.ctx())
                        .corner_radius(CornerRadius::same(18))
                        .inner_margin(egui::Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Deshacer").size(11.5).color(pal.text_strong),
                                    )
                                    .frame(false),
                                )
                                .on_hover_text("Deshacer última acción 3D (⌘Z)")
                                .clicked()
                            {
                                self.state.undo_3d();
                            }
                        });
                });
        }

        // Bottom-center Tool Dock
        egui::Area::new(egui::Id::unique("medit_bottom_dock"))
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(Pos2::new(rect.center().x, rect.bottom() - 14.0))
            .show(ui.ctx(), |ui| {
                crate::theme::floating_hud_frame(ui.ctx())
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);

                            let dock_btn = |ui: &mut Ui, label: &str, active: bool| -> bool {
                                let text = if active {
                                    RichText::new(label)
                                        .strong()
                                        .size(11.8)
                                        .color(pal.accent_teal)
                                } else {
                                    RichText::new(label).size(11.8).color(pal.text_strong)
                                };
                                ui.add(
                                    egui::Button::new(text)
                                        .fill(if active {
                                            pal.accent_tonal
                                        } else {
                                            Color32::TRANSPARENT
                                        })
                                        .stroke(if active {
                                            Stroke::new(1.0, pal.accent_teal)
                                        } else {
                                            Stroke::NONE
                                        })
                                        .corner_radius(CornerRadius::same(14))
                                        .min_size(Vec2::new(0.0, 28.0)),
                                )
                                .clicked()
                            };

                            if dock_btn(
                                ui,
                                ActiveToolDrawer::Models.dock_label(),
                                self.state.active_3d_drawer == Some(ActiveToolDrawer::Models),
                            ) {
                                self.state.active_3d_drawer = if self.state.active_3d_drawer
                                    == Some(ActiveToolDrawer::Models)
                                {
                                    None
                                } else {
                                    Some(ActiveToolDrawer::Models)
                                };
                            }

                            let ruler_on = self.state.tool_mode == ToolMode::MeasurePointToPoint;
                            if dock_btn(ui, "Regla", ruler_on) {
                                self.state.tool_mode = if ruler_on {
                                    self.state.pending_point = None;
                                    ToolMode::Navigate
                                } else {
                                    ToolMode::MeasurePointToPoint
                                };
                            }

                            ui.separator();

                            for drawer in [
                                ActiveToolDrawer::OrthoAnalysis,
                                ActiveToolDrawer::CrownsAi,
                                ActiveToolDrawer::Simulator,
                                ActiveToolDrawer::Occlusogram,
                                ActiveToolDrawer::IcpHeatmap,
                                ActiveToolDrawer::Bases3D,
                            ] {
                                let active = self.state.active_3d_drawer == Some(drawer);
                                if dock_btn(ui, drawer.dock_label(), active) {
                                    self.state.active_3d_drawer =
                                        if active { None } else { Some(drawer) };
                                }
                            }
                        });
                    });
            });
    }

    /// Medit-style single on-demand floating tool drawer (appears beside the right view rail only when needed).
    fn draw_medit_tool_drawer(&mut self, ui: &Ui, rect: Rect) {
        let Some(drawer) = self.state.active_3d_drawer else {
            return;
        };
        let pal = crate::theme::palette(ui.ctx());
        let max_h = (rect.height() - 104.0).clamp(240.0, 660.0);
        let mut close_drawer = false;
        egui::Area::new(egui::Id::unique("medit_tool_drawer"))
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(Pos2::new(rect.right() - 72.0, rect.top() + 14.0))
            .show(ui.ctx(), |ui| {
                crate::theme::floating_hud_frame(ui.ctx())
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(342.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(drawer.title())
                                    .strong()
                                    .size(13.5)
                                    .color(pal.text_strong),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .small_button("×")
                                        .on_hover_text("Cerrar panel y despejar visor")
                                        .clicked()
                                    {
                                        close_drawer = true;
                                    }
                                },
                            );
                        });
                        ui.separator();
                        egui::ScrollArea::vertical()
                            .max_height(max_h)
                            .show(ui, |ui| {
                                self.draw_models_3d_drawer_body(ui, drawer);
                            });
                    });
            });
        if close_drawer {
            self.state.active_3d_drawer = None;
        }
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
            let mut placed_labels: Vec<Rect> = Vec::new();
            let active_drag_idx = self.state.dragging_crown_pt.map(|(i, _)| i);
            let mut label_candidates: Vec<(usize, Pos2, String)> = Vec::new();
            for (idx, &(arch_kind, fdi, p_a, p_b)) in self.state.manual_crowns.iter().enumerate() {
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
                    let mid = Pos2::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5 - 10.0);
                    label_candidates.push((idx, mid, format!("{fdi}: {width:.1} mm")));
                }
            }
            // Prioritize actively dragged crown label, then declutter overlapping labels (B6)
            label_candidates
                .sort_by_key(|(idx, _, _)| if active_drag_idx == Some(*idx) { 0 } else { 1 });
            for (_, mid, text) in label_candidates {
                let galley = painter.layout_no_wrap(text, FontId::proportional(10.0), ACCENT_AMBER);
                let bg = Rect::from_center_size(mid, galley.size() + Vec2::new(6.0, 2.0));
                if !rect.contains(bg.center()) {
                    continue;
                }
                let padded = bg.expand2(Vec2::new(4.0, 2.0));
                if placed_labels.iter().any(|r| r.intersects(padded)) {
                    continue;
                }
                placed_labels.push(padded);
                painter.rect_filled(
                    bg,
                    CornerRadius::same(3),
                    Color32::from_rgba_unmultiplied(15, 20, 28, 210),
                );
                painter.galley(bg.min + Vec2::new(3.0, 1.0), galley, ACCENT_AMBER);
            }
        }

        // Draw 3D orthodontic arch perimeter & transverse widths (crown chords are drawn above from unified list)
        if self.state.show_analysis_overlay {
            for kind in [ArchKind::Upper, ArchKind::Lower] {
                let Some(arch) = self.state.arch(kind) else {
                    continue;
                };
                if !arch.visible {
                    continue;
                }
                let Some(ref ov) = arch.analysis_overlay else {
                    continue;
                };

                // 1. Arch perimeter curve (Espacio Disponible — Emerald, editable via 7 control points)
                for seg in ov.arch_perimeter_curve.windows(2) {
                    if let (Some(a), Some(b)) = (project(seg[0]), project(seg[1])) {
                        painter.line_segment([a, b], Stroke::new(2.2, ACCENT_EMERALD));
                    }
                }
                for &cp in self.state.arch_curve_pts(kind) {
                    if let Some(sp) = project(cp) {
                        painter.circle_filled(sp, 4.5, ACCENT_EMERALD);
                        painter.circle_stroke(sp, 5.5, Stroke::new(1.1, Color32::WHITE));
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

        // Draw ideal arch curve & per-tooth vertical axes when Simulator is active
        {
            let kind = self.state.sim_arch;
            let visible = self.state.arch(kind).is_some_and(|a| a.visible);
            if visible && let Some(sim) = self.state.active_simulation(kind) {
                if self.state.sim_show_ideal_curve {
                    for seg in sim.ideal_arch_curve.windows(2) {
                        if let (Some(a), Some(b)) = (project(seg[0]), project(seg[1])) {
                            painter.line_segment([a, b], Stroke::new(2.2, ACCENT_EMERALD));
                        }
                    }
                }
                if self.state.sim_show_vertical_axes {
                    let t = (self.state.sim_progress as f64).clamp(0.0, 1.0);
                    let smooth_t = t * t * (3.0 - 2.0 * t);
                    let purple = Color32::from_rgb(192, 132, 252);
                    for plan in &sim.plans {
                        let rot = glam::DQuat::IDENTITY.slerp(plan.target_rotation, smooth_t);
                        let trans = plan.target_translation * smooth_t;
                        let xform = |pt: DVec3| plan.pivot + rot * (pt - plan.pivot) + trans;

                        let pm = xform(plan.contact_m);
                        let pd = xform(plan.contact_d);
                        let pb = xform(plan.buccal_pt);
                        let pl = xform(plan.lingual_pt);
                        let center = xform(plan.pivot);
                        let root = xform(plan.root_apex_est);
                        let axis = (rot * plan.vertical_axis).normalize_or_zero();
                        let occ_tip = center + axis * 4.0;

                        // 1. Mesial–Distal contact chord (amber)
                        if let (Some(a), Some(b)) = (project(pm), project(pd)) {
                            painter.line_segment([a, b], Stroke::new(1.5, ACCENT_AMBER));
                            painter.circle_filled(a, 2.5, ACCENT_AMBER);
                            painter.circle_filled(b, 2.5, ACCENT_AMBER);
                        }
                        // 2. Vestibular–Palatal/Lingual chord (purple)
                        if let (Some(a), Some(b)) = (project(pb), project(pl)) {
                            painter.line_segment([a, b], Stroke::new(1.5, purple));
                            painter.circle_filled(a, 2.5, purple);
                            painter.circle_filled(b, 2.5, purple);
                        }
                        // 3. Long axis from estimated root apex through intersection center to occlusal tip
                        if let (Some(r), Some(c), Some(o)) =
                            (project(root), project(center), project(occ_tip))
                        {
                            painter.line_segment([r, o], Stroke::new(2.0, ACCENT_TEAL));
                            // Intersection center (crown / root reference)
                            painter.circle_filled(c, 3.2, Color32::WHITE);
                            // Estimated root apex
                            painter.circle_filled(r, 3.4, ACCENT_ROSE);
                            painter.circle_stroke(r, 4.8, Stroke::new(1.0, Color32::WHITE));
                            painter.circle_filled(o, 2.6, ACCENT_TEAL);
                        }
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
                let galley =
                    painter.layout_no_wrap(label, FontId::proportional(11.5), Color32::WHITE);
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
