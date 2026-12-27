use std::path::{Path, PathBuf};
use std::time::Duration;

use glam::{DMat4, DVec3};
use orthocraft_core::{
    AlignmentSimulation, ArchKind, IcpConfig, MeshBvh, compute_vertex_distances_mm, demo,
    distance_to_heatmap_rgb, heuristic_arch_segmentation, kabsch_rigid_transform,
    paint_segmentation_brush, segment_mesh_onnx, trimmed_icp,
};
use orthocraft_render::renderer::{remove_mesh, update_mesh_vertices, upload_mesh};
use orthocraft_vault::save_arch_segmentation_cache;

use super::{AppState, BgSegResult, SegmentationSource, UndoAction3D};

impl AppState {
    pub fn load_icp_demo_pair(&mut self) {
        let reference = demo::generate_demo_arch(ArchKind::Upper);
        let mut moving = reference.clone();
        moving.name = "Demo_Despues_Desfasado.stl".to_string();
        let perturb = DMat4::from_translation(DVec3::new(3.5, -2.2, 1.6))
            * DMat4::from_rotation_z(9.0_f64.to_radians())
            * DMat4::from_rotation_x(3.0_f64.to_radians());
        moving.transform_in_place(perturb);

        self.set_arch_mesh(ArchKind::Upper, reference);
        self.set_arch_mesh(ArchKind::Lower, moving);
        self.icp_moving_arch = ArchKind::Lower;
        self.icp_pairs_moving.clear();
        self.icp_pairs_fixed.clear();
        self.icp_last_result = None;
        self.heatmap_enabled = false;
        self.last_vertex_distances = None;
        self.status_message = Some(
            "Par demo ICP cargado (Superior = Referencia, Inferior = Móvil desfasado).".into(),
        );
    }

    pub fn add_icp_pick(&mut self, point: DVec3) {
        if self.icp_pairs_moving.len() == self.icp_pairs_fixed.len() {
            self.icp_pairs_moving.push(point);
            self.push_undo_3d(UndoAction3D::IcpPairAdded { is_moving: true });
            let n = self.icp_pairs_moving.len();
            self.status_message = Some(format!(
                "Par #{n}: punto en móvil marcado. Ahora marca el punto homólogo en la referencia."
            ));
        } else {
            self.icp_pairs_fixed.push(point);
            self.push_undo_3d(UndoAction3D::IcpPairAdded { is_moving: false });
            let n = self.icp_pairs_fixed.len();
            self.status_message =
                Some(format!("Par #{n} completo ({n} pares listos para Kabsch)."));
        }
    }

    pub fn apply_kabsch_alignment(&mut self) {
        let pairs = self.icp_pairs_moving.len().min(self.icp_pairs_fixed.len());
        if pairs < 3 {
            self.status_message =
                Some("Marca al menos 3 pares de puntos homólogos para Kabsch.".into());
            return;
        }
        let Some(mat) = kabsch_rigid_transform(
            &self.icp_pairs_moving[..pairs],
            &self.icp_pairs_fixed[..pairs],
        ) else {
            self.status_message = Some("No se pudo calcular la transformación Kabsch.".into());
            return;
        };
        self.apply_transform_to_moving_arch(mat);
        self.icp_pairs_moving.clear();
        self.icp_pairs_fixed.clear();
        self.status_message = Some(format!(
            "Alineación inicial Kabsch ({pairs} pares) aplicada."
        ));
    }

    pub fn run_trimmed_icp(&mut self) {
        let moving_kind = self.icp_moving_arch;
        let fixed_kind = match moving_kind {
            ArchKind::Upper => ArchKind::Lower,
            ArchKind::Lower => ArchKind::Upper,
        };
        let (Some(moving), Some(fixed)) = (self.arch(moving_kind), self.arch(fixed_kind)) else {
            self.status_message =
                Some("Carga ambos modelos (Superior e Inferior) para ejecutar ICP.".into());
            return;
        };

        let config = IcpConfig {
            trim_ratio: self.icp_trim_ratio,
            ..Default::default()
        };
        let res = trimmed_icp(
            &moving.mesh,
            &fixed.mesh,
            &fixed.bvh,
            DMat4::IDENTITY,
            config,
        );
        match res {
            Some(icp) => {
                self.apply_transform_to_moving_arch(icp.transform);
                self.icp_last_result = Some(icp);
                self.status_message = Some(format!(
                    "Trimmed ICP ({} iter.): RMSE {:.3} mm · Media inliers {:.3} mm",
                    icp.iterations, icp.rmse_mm, icp.mean_inlier_mm
                ));
                if self.heatmap_enabled {
                    self.refresh_heatmap();
                }
            }
            None => {
                self.status_message = Some("No se pudo converger ICP sobre estos modelos.".into());
            }
        }
    }

    fn apply_transform_to_moving_arch(&mut self, mat: DMat4) {
        let kind = self.icp_moving_arch;
        self.push_undo_3d(UndoAction3D::ArchTransformApplied {
            kind,
            inverse_mat: mat.inverse(),
        });
        self.apply_transform_to_arch_raw(kind, mat);
    }

    pub(super) fn apply_transform_to_arch_raw(&mut self, kind: ArchKind, mat: DMat4) {
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };
        if let Some(arch) = self.arch_mut(kind) {
            arch.mesh.transform_in_place(mat);
            arch.bvh = MeshBvh::build(&arch.mesh);
            remove_mesh(&wgpu_state, arch.gpu_handle);
            arch.gpu_handle = upload_mesh(&wgpu_state, &arch.mesh);
            arch.using_vertex_colors = false;
        }
        self.last_vertex_distances = None;
    }

    pub fn refresh_heatmap(&mut self) {
        let moving_kind = self.icp_moving_arch;
        let fixed_kind = match moving_kind {
            ArchKind::Upper => ArchKind::Lower,
            ArchKind::Lower => ArchKind::Upper,
        };
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };

        if !self.heatmap_enabled {
            if let Some(arch) = self.arch_mut(moving_kind)
                && arch.using_vertex_colors
            {
                update_mesh_vertices(&wgpu_state, arch.gpu_handle, &arch.mesh, None);
                arch.using_vertex_colors = false;
            }
            return;
        }

        let distances = match (self.arch(moving_kind), self.arch(fixed_kind)) {
            (Some(moving), Some(fixed)) => {
                if let Some(ref cached) = self.last_vertex_distances
                    && cached.len() == moving.mesh.vertex_count()
                {
                    cached.clone()
                } else {
                    compute_vertex_distances_mm(&moving.mesh, &fixed.mesh, &fixed.bvh)
                }
            }
            _ => return,
        };

        let max_mm = self.heatmap_max_mm;
        let colors: Vec<[f32; 3]> = distances
            .iter()
            .map(|&d| distance_to_heatmap_rgb(d, max_mm))
            .collect();
        self.last_vertex_distances = Some(distances);

        if let Some(arch) = self.arch_mut(moving_kind) {
            update_mesh_vertices(&wgpu_state, arch.gpu_handle, &arch.mesh, Some(&colors));
            arch.using_vertex_colors = true;
        }
    }

    pub fn has_valid_onnx_model(&self) -> bool {
        let trimmed = self.seg_onnx_path.trim();
        !trimmed.is_empty() && Path::new(trimmed).exists()
    }

    pub fn is_seg_running(&self, kind: ArchKind) -> bool {
        match kind {
            ArchKind::Upper => self.seg_running_upper,
            ArchKind::Lower => self.seg_running_lower,
        }
    }

    pub fn is_any_seg_running(&self) -> bool {
        self.seg_running_upper || self.seg_running_lower
    }

    pub fn set_segmentation_colors_visible(&mut self, kind: ArchKind, visible: bool) {
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };
        if let Some(arch) = self.arch_mut(kind) {
            if visible {
                if let Some(ref seg) = arch.segmentation
                    && !arch.using_vertex_colors
                {
                    let colors = seg.vertex_colors();
                    update_mesh_vertices(&wgpu_state, arch.gpu_handle, &arch.mesh, Some(&colors));
                    arch.using_vertex_colors = true;
                }
            } else if arch.using_vertex_colors {
                update_mesh_vertices(&wgpu_state, arch.gpu_handle, &arch.mesh, None);
                arch.using_vertex_colors = false;
            }
        }
    }

    pub fn run_heuristic_segmentation(&mut self, kind: ArchKind) {
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };
        let Some(arch) = self.arch_mut(kind) else {
            self.set_status_error(format!("Carga primero el {}.", kind.label()));
            return;
        };
        let seg = heuristic_arch_segmentation(&arch.mesh, kind);
        let count = seg.tooth_widths_mm.len();
        let colors = seg.vertex_colors();
        update_mesh_vertices(&wgpu_state, arch.gpu_handle, &arch.mesh, Some(&colors));
        arch.using_vertex_colors = true;
        arch.segmentation = Some(seg);
        arch.seg_source = Some(SegmentationSource::GeometricFallback);
        if count == 0 {
            self.set_status_error(format!(
                "Segmentación geométrica ({}): no se detectaron coronas.",
                kind.label()
            ));
        } else {
            self.set_status_ok(format!(
                "Segmentación geométrica ({}): {count} coronas FDI detectadas (sin IA).",
                kind.label()
            ));
        }
    }

    /// Launches `iMeshSegNet` ONNX segmentation on a background thread so the 3D viewport stays 60fps.
    pub fn start_onnx_segmentation_bg(&mut self, kind: ArchKind, apply_colors_immediately: bool) {
        let model_path = PathBuf::from(self.seg_onnx_path.trim());
        if self.seg_onnx_path.trim().is_empty() || !model_path.exists() {
            self.status_message =
                Some("Selecciona primero un modelo .onnx válido (iMeshSegNet).".into());
            return;
        }
        let Some(arch) = self.arch(kind) else {
            self.status_message = Some(format!("Carga primero el {}.", kind.label()));
            return;
        };
        if self.is_seg_running(kind) {
            return;
        }

        let generation = arch.generation;
        let mesh_clone = arch.mesh.clone();
        let tx = self.seg_bg_tx.clone();
        match kind {
            ArchKind::Upper => self.seg_running_upper = true,
            ArchKind::Lower => self.seg_running_lower = true,
        }

        std::thread::spawn(move || {
            let result = segment_mesh_onnx(&model_path, &mesh_clone, kind, 10_000);
            let _ = tx.send(BgSegResult {
                kind,
                generation,
                apply_colors_immediately,
                result,
            });
        });
    }

    /// Polls background `iMeshSegNet` ONNX results and updates segmentation, orthodontic metrics,
    /// editable 3D crown endpoints, and any queued chairside simulation.
    pub fn poll_background_segmentation(&mut self, ctx: &eframe::egui::Context) {
        if self.is_any_seg_running() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        while let Ok(msg) = self.seg_bg_rx.try_recv() {
            match msg.kind {
                ArchKind::Upper => self.seg_running_upper = false,
                ArchKind::Lower => self.seg_running_lower = false,
            }

            // Discard stale result if the user already replaced or cleared the arch
            let current_gen = self.arch(msg.kind).map(|a| a.generation);
            if current_gen != Some(msg.generation) {
                continue;
            }

            match msg.result {
                Ok(seg) => {
                    let count = seg.tooth_widths_mm.len();
                    let overlay = {
                        let Some(arch) = self.arch(msg.kind) else {
                            continue;
                        };
                        seg.compute_arch_analysis(&arch.mesh, msg.kind)
                    };

                    let should_color = msg.apply_colors_immediately
                        || self.arch(msg.kind).is_some_and(|a| a.using_vertex_colors);

                    let active_pid = self.active_patient_id;
                    let crypto = self.vault.as_ref().and_then(|v| v.crypto()).cloned();
                    if let Some(wgpu_state) = self.wgpu_state.clone()
                        && let Some(arch) = self.arch_mut(msg.kind)
                    {
                        if should_color {
                            let colors = seg.vertex_colors();
                            update_mesh_vertices(
                                &wgpu_state,
                                arch.gpu_handle,
                                &arch.mesh,
                                Some(&colors),
                            );
                            arch.using_vertex_colors = true;
                        }
                        if let Some(pid) = active_pid {
                            let arch_key = match msg.kind {
                                ArchKind::Upper => "upper",
                                ArchKind::Lower => "lower",
                            };
                            let _ = save_arch_segmentation_cache(
                                &Self::vault_root_dir(),
                                crypto.as_ref(),
                                pid,
                                arch_key,
                                &seg.triangle_labels,
                            );
                        }
                        arch.segmentation = Some(seg);
                        arch.seg_source = Some(SegmentationSource::OnnxAi);
                        arch.analysis_overlay = Some(overlay.clone());
                    }

                    // Populate editable 3D crown endpoints & orthodontic metrics automatically
                    // if the user hasn't manually placed/edited crowns for this arch yet
                    let has_existing = self.manual_crowns.iter().any(|(a, _, _, _)| *a == msg.kind);
                    if !has_existing {
                        for &(fdi, p_a, p_b, _) in &overlay.crown_chords {
                            self.manual_crowns.push((msg.kind, fdi, p_a, p_b));
                        }
                        match msg.kind {
                            ArchKind::Upper => {
                                self.upper_discrepancy.available_space_mm =
                                    overlay.available_space_mm;
                            }
                            ArchKind::Lower => {
                                self.lower_discrepancy.available_space_mm =
                                    overlay.available_space_mm;
                            }
                        }
                        self.recompute_from_manual_crowns();
                    }

                    self.status_message = Some(format!(
                        "✓ {} segmentado con iMeshSegNet IA ({count} coronas FDI). Análisis y simulador listos.",
                        msg.kind.label()
                    ));

                    // If the user requested a simulation while ONNX was running, build it now!
                    if self.pending_sim_after_seg == Some(msg.kind) {
                        self.pending_sim_after_seg = None;
                        self.build_alignment_simulation(msg.kind);
                    }
                    ctx.request_repaint();
                }
                Err(err) => {
                    if self.pending_sim_after_seg == Some(msg.kind) {
                        self.pending_sim_after_seg = None;
                    }
                    self.status_message = Some(format!("Error iMeshSegNet IA: {err}"));
                }
            }
        }
    }

    pub fn apply_segmentation_brush(&mut self, hit_point: DVec3) {
        let kind = self.seg_target_arch;
        let radius = self.seg_brush_radius_mm;
        let label = self.seg_brush_label;
        let prev_labels = self
            .arch(kind)
            .and_then(|a| a.segmentation.as_ref())
            .map(|s| s.triangle_labels.clone());
        if prev_labels.is_none() {
            return;
        }
        self.push_undo_3d(UndoAction3D::SegmentationChanged { kind, prev_labels });
        let Some(wgpu_state) = self.wgpu_state.clone() else {
            return;
        };
        let active_pid = self.active_patient_id;
        let crypto = self.vault.as_ref().and_then(|v| v.crypto()).cloned();
        let Some(arch) = self.arch_mut(kind) else {
            return;
        };
        let Some(ref mut seg) = arch.segmentation else {
            return;
        };
        paint_segmentation_brush(&arch.mesh, seg, hit_point, radius, label);
        if let Some(pid) = active_pid {
            let arch_key = match kind {
                ArchKind::Upper => "upper",
                ArchKind::Lower => "lower",
            };
            let _ = save_arch_segmentation_cache(
                &Self::vault_root_dir(),
                crypto.as_ref(),
                pid,
                arch_key,
                &seg.triangle_labels,
            );
        }
        let colors = seg.vertex_colors();
        update_mesh_vertices(&wgpu_state, arch.gpu_handle, &arch.mesh, Some(&colors));
        arch.using_vertex_colors = true;
    }

    pub fn build_alignment_simulation(&mut self, kind: ArchKind) {
        if self.arch(kind).is_none() {
            self.status_message = Some(format!("Carga primero el {}.", kind.label()));
            return;
        }
        // Reset previous simulation back to 0% before rebuilding
        self.apply_simulation_progress(kind, 0.0);

        // If ONNX AI is installed and this arch is not yet segmented by ONNX (e.g., still running
        // in background or previously segmented with geometric fallback), run ONNX in background
        // and automatically build the simulation as soon as it finishes!
        let has_onnx = self.has_valid_onnx_model();
        let has_onnx_seg = self
            .arch(kind)
            .is_some_and(|a| a.seg_source == Some(SegmentationSource::OnnxAi));
        if has_onnx && !has_onnx_seg {
            self.pending_sim_after_seg = Some(kind);
            if !self.is_seg_running(kind) {
                self.start_onnx_segmentation_bg(kind, false);
            }
            self.status_message = Some(format!(
                "Segmentando {} con iMeshSegNet IA antes de simular… Se generará automáticamente al terminar.",
                kind.label()
            ));
            return;
        }

        // Fallback if ONNX is not installed
        if self
            .arch(kind)
            .and_then(|a| a.segmentation.as_ref())
            .is_none()
        {
            self.run_heuristic_segmentation(kind);
        }

        let form = self.sim_arch_form;
        let mut md_overrides = std::collections::HashMap::new();
        for &(a, fdi, p_a, p_b) in &self.manual_crowns {
            if a == kind {
                md_overrides.insert(fdi, (p_a, p_b));
            }
        }
        let tpl_dir = Self::default_templates_dir();
        let tpl_dir_opt = if orthocraft_core::count_installed_templates(&tpl_dir) > 0 {
            Some(tpl_dir.as_path())
        } else {
            None
        };
        let sim = {
            let Some(arch) = self.arch(kind) else { return };
            let Some(ref seg) = arch.segmentation else {
                return;
            };
            AlignmentSimulation::build_with_templates(
                &arch.mesh,
                seg,
                kind,
                form,
                &md_overrides,
                tpl_dir_opt,
            )
        };

        match sim {
            Some(s) => {
                let n = s.plans.len();
                let max_d = s.max_displacement_mm();
                let max_r = s.max_rotation_deg();
                let exp_mm = s.arch_expansion_mm;
                let fitted_roots = s.fitted_template_count;

                // Upload fitted 3D roots mesh to GPU if Dundee templates were matched
                if let Some(wgpu_state) = self.wgpu_state.clone()
                    && let Some(arch) = self.arch_mut(kind)
                {
                    if let Some(old_rh) = arch.roots_gpu_handle.take() {
                        orthocraft_render::renderer::remove_mesh(&wgpu_state, old_rh);
                    }
                    if let Some(ref rm) = s.roots_mesh {
                        let rh = orthocraft_render::renderer::upload_mesh(&wgpu_state, rm);
                        arch.roots_mesh = Some(rm.clone());
                        arch.roots_gpu_handle = Some(rh);
                    } else {
                        arch.roots_mesh = None;
                    }
                }

                match kind {
                    ArchKind::Upper => self.sim_upper = Some(s),
                    ArchKind::Lower => self.sim_lower = Some(s),
                }
                self.sim_progress = 0.0;
                self.sim_playing = false;
                self.apply_simulation_progress(kind, 0.0);
                let roots_tag = if fitted_roots > 0 {
                    format!(" · {fitted_roots} raíces 3D Dundee")
                } else {
                    String::new()
                };
                self.status_message = Some(format!(
                    "Simulación rígida lista ({n} coronas{roots_tag} · expansión +{exp_mm:.1} mm · máx. {max_d:.1} mm / {max_r:.0}°)."
                ));
            }
            None => {
                self.status_message =
                    Some("No se detectaron suficientes coronas para simular.".into());
            }
        }
    }

    pub fn apply_simulation_progress(&mut self, kind: ArchKind, progress: f32) {
        let Some(ref wgpu_state) = self.wgpu_state else {
            return;
        };
        let natural = self.sim_natural_color;
        let (sim_opt, arch_opt) = match kind {
            ArchKind::Upper => (self.sim_upper.as_ref(), self.upper.as_mut()),
            ArchKind::Lower => (self.sim_lower.as_ref(), self.lower.as_mut()),
        };
        if let (Some(sim), Some(arch)) = (sim_opt, arch_opt)
            && let Some(ref seg) = arch.segmentation
        {
            sim.apply_at_progress(&mut arch.mesh, &seg.vertex_labels, progress as f64);
            if natural {
                update_mesh_vertices(wgpu_state, arch.gpu_handle, &arch.mesh, None);
                arch.using_vertex_colors = false;
            } else {
                let colors = seg.vertex_colors();
                update_mesh_vertices(wgpu_state, arch.gpu_handle, &arch.mesh, Some(&colors));
                arch.using_vertex_colors = true;
            }
            if let (Some(rm), Some(rh)) = (arch.roots_mesh.as_mut(), arch.roots_gpu_handle) {
                sim.apply_roots_at_progress(rm, progress as f64);
                update_mesh_vertices(wgpu_state, rh, rm, None);
            }
        }
    }

    pub fn active_simulation(&self, kind: ArchKind) -> Option<&AlignmentSimulation> {
        match kind {
            ArchKind::Upper => self.sim_upper.as_ref(),
            ArchKind::Lower => self.sim_lower.as_ref(),
        }
    }
}
