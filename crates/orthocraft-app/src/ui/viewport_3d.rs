use eframe::egui::{
    self, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2,
};
use egui_wgpu::Callback;
use glam::DVec3;
use orthocraft_core::ArchKind;
use orthocraft_render::{CameraPreset, UpAxis, ViewportCallback, ViewportScene};

use crate::state::{ToolMode, UndoAction3D};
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

        // Always-visible HUD overlays inside the 3D viewport
        if self.state.upper.is_some() || self.state.lower.is_some() {
            self.draw_viewport_arch_hud(ui, rect);
        }
        self.draw_viewport_views_hud(ui, rect);

        // Empty-state prompt when no STL is loaded
        if self.state.upper.is_none() && self.state.lower.is_none() {
            let pal = crate::theme::palette(ui.ctx());
            let center = rect.center();
            egui::Area::new(egui::Id::unique("empty_viewport_prompt"))
                .fixed_pos(center - Vec2::new(190.0, 90.0))
                .show(ui.ctx(), |ui| {
                    crate::theme::floating_hud_frame(ui.ctx())
                        .inner_margin(egui::Margin::same(22))
                        .show(ui, |ui| {
                            ui.set_width(340.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("Sin modelos cargados")
                                        .strong()
                                        .size(16.5)
                                        .color(pal.text_strong),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(
                                        "Arrastra archivos .STL, .PLY o .OBJ aquí o cárgalos desde el inspector.",
                                    )
                                    .size(12.5)
                                    .color(pal.text_muted),
                                );
                                ui.add_space(14.0);
                                if crate::theme::primary_pill_button(ui, "Cargar modelos Demo")
                                    .clicked()
                                {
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
                crate::theme::floating_hud_frame(ui.ctx())
                    .show(ui, |ui| {
                        ui.spacing_mut().slider_width = 78.0;
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);

                        let (upper_lbl, lower_lbl) = if self.state.icp_compare_active {
                            ("Antes", "Después")
                        } else {
                            ("Sup.", "Inf.")
                        };

                        if let Some(ref mut upper) = self.state.upper {
                            ui.horizontal(|ui| {
                                ui.checkbox(
                                    &mut upper.visible,
                                    RichText::new(upper_lbl).size(11.5).strong(),
                                );
                                ui.add(
                                    egui::Slider::new(&mut upper.alpha, 0.15..=1.0)
                                        .show_value(true)
                                        .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                                );
                            });
                        }

                        if let Some(ref mut lower) = self.state.lower {
                            ui.horizontal(|ui| {
                                ui.checkbox(
                                    &mut lower.visible,
                                    RichText::new(lower_lbl).size(11.5).strong(),
                                );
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
                            .is_some_and(|a| a.showing_fdi_colors)
                            || self
                                .state
                                .lower
                                .as_ref()
                                .is_some_and(|a| a.showing_fdi_colors);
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
                                    self.state.save_user_preferences();
                                }
                            }
                            if self.state.upper.is_some() && self.state.lower.is_some() {
                                let occ = self.state.occlusogram_enabled;
                                if ui
                                    .selectable_label(
                                        occ,
                                        RichText::new("Oclusograma").size(11.5),
                                    )
                                    .on_hover_text("Activar/desactivar mapa de contactos oclusales 3D")
                                    .clicked()
                                {
                                    self.state.occlusogram_enabled = !occ;
                                    self.state.refresh_occlusogram();
                                }
                            }
                        });
                    });
            });
    }

    fn draw_viewport_views_hud(&mut self, ui: &Ui, rect: Rect) {
        egui::Area::new(egui::Id::unique("viewport_views_hud"))
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(Pos2::new(rect.center().x, rect.bottom() - 14.0))
            .show(ui.ctx(), |ui| {
                crate::theme::floating_hud_frame(ui.ctx())
                    .inner_margin(egui::Margin::symmetric(10, 6))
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
