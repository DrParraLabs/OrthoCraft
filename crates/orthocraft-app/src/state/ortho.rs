use glam::DVec3;
use orthocraft_core::ArchKind;
use orthocraft_ortho::{MeasurementLinkTarget, PointMeasurement};

use super::{AppState, LOWER_BOLTON_12, SegmentationSource, UPPER_BOLTON_12, UndoAction3D};

impl AppState {
    pub fn send_segmentation_to_bolton(&mut self, kind: ArchKind) {
        let Some(arch) = self.arch(kind) else {
            return;
        };
        let Some(ref seg) = arch.segmentation else {
            return;
        };
        let ant6 = seg.anterior_6_sum_mm(kind);
        let ov12 = seg.overall_12_sum_mm(kind);
        match kind {
            ArchKind::Upper => {
                if ant6 > 0.0 {
                    self.bolton.upper_anterior_6_mm = ant6;
                }
                if ov12 > 0.0 {
                    self.bolton.upper_overall_12_mm = ov12;
                }
            }
            ArchKind::Lower => {
                if ant6 > 0.0 {
                    self.bolton.lower_anterior_6_mm = ant6;
                }
                if ov12 > 0.0 {
                    self.bolton.lower_overall_12_mm = ov12;
                }
            }
        }
        self.status_message = Some(format!(
            "Bolton actualizado ({}): Ant. 6 = {ant6:.1} mm · Total 12 = {ov12:.1} mm",
            kind.label()
        ));
    }

    /// Runs crown segmentation (if needed, asynchronously via iMeshSegNet ONNX) on all loaded arches,
    /// computes 3D reference lines (crown mesiodistal chords, arch perimeter, intercanine/intermolar chords),
    /// and fills Transverse Widths, Arch Discrepancy, and Bolton 6 & 12 automatically.
    pub fn compute_auto_orthodontic_analysis(&mut self) {
        let prev_crowns = self.manual_crowns.clone();
        let has_onnx = self.has_valid_onnx_model();
        let mut updated = 0usize;
        let mut started_bg = 0usize;

        for kind in [ArchKind::Upper, ArchKind::Lower] {
            let Some(arch) = self.arch(kind) else {
                continue;
            };
            let needs_onnx = has_onnx && arch.seg_source != Some(SegmentationSource::OnnxAi);
            if needs_onnx {
                // Clear stale geometric crowns so background ONNX populates fresh AI endpoints
                self.manual_crowns.retain(|(a, _, _, _)| *a != kind);
                self.start_onnx_segmentation_bg(kind, false);
                started_bg += 1;
                continue;
            }
            if arch.segmentation.is_none() {
                self.run_heuristic_segmentation(kind);
            }
            let overlay = {
                let Some(arch) = self.arch(kind) else {
                    continue;
                };
                let Some(ref seg) = arch.segmentation else {
                    continue;
                };
                seg.compute_arch_analysis(&arch.mesh, kind)
            };

            // Populate unified editable crown endpoints so the clinician can drag/adjust any point in 3D!
            self.manual_crowns.retain(|(a, _, _, _)| *a != kind);
            for &(fdi, p_a, p_b, _) in &overlay.crown_chords {
                self.manual_crowns.push((kind, fdi, p_a, p_b));
            }

            match kind {
                ArchKind::Upper => {
                    self.upper_discrepancy.available_space_mm = overlay.available_space_mm;
                }
                ArchKind::Lower => {
                    self.lower_discrepancy.available_space_mm = overlay.available_space_mm;
                }
            }

            if let Some(arch) = self.arch_mut(kind) {
                arch.analysis_overlay = Some(overlay);
            }
            updated += 1;
        }

        if updated > 0 {
            self.push_undo_3d(UndoAction3D::CrownsSnapshot(prev_crowns));
            self.recompute_from_manual_crowns();
            self.show_analysis_overlay = true;
            if started_bg > 0 {
                self.status_message = Some(
                    "Segmentando arcada pendiente con iMeshSegNet IA en segundo plano…".into(),
                );
            } else {
                self.status_message = Some(
                    "Cálculo automático listo. Arrastra cualquier punto ámbar sobre el STL para ajustarlo.".into(),
                );
            }
        } else if started_bg > 0 {
            self.show_analysis_overlay = true;
            self.status_message = Some(
                "Segmentando coronas con iMeshSegNet IA en segundo plano… Los resultados aparecerán solos.".into(),
            );
        } else {
            self.status_message =
                Some("Carga al menos un modelo STL para calcular el análisis.".into());
        }
    }

    pub fn active_manual_fdi(&self) -> u8 {
        let list = match self.manual_crown_arch {
            ArchKind::Upper => UPPER_BOLTON_12,
            ArchKind::Lower => LOWER_BOLTON_12,
        };
        list[self.manual_crown_idx.min(list.len() - 1)]
    }

    pub fn add_manual_crown_point(&mut self, point: DVec3) {
        let arch = self.manual_crown_arch;
        let fdi = self.active_manual_fdi();
        if let Some(start) = self.manual_crown_pending.take() {
            self.manual_crowns
                .retain(|(a, f, _, _)| !(*a == arch && *f == fdi));
            self.manual_crowns.push((arch, fdi, start, point));
            self.push_undo_3d(UndoAction3D::ManualCrownAdded { arch, fdi });

            let w = (point - start).length();
            if self.manual_crown_idx + 1 < 12 {
                self.manual_crown_idx += 1;
            }
            let next_fdi = self.active_manual_fdi();
            self.recompute_from_manual_crowns();
            self.status_message = Some(format!(
                "FDI {fdi}: {w:.2} mm registrado. Siguiente: FDI {next_fdi}."
            ));
        } else {
            self.manual_crown_pending = Some(point);
            self.push_undo_3d(UndoAction3D::ManualCrownPending);
            self.status_message = Some(format!(
                "FDI {fdi}: primer contacto fijado. Haz clic en el contacto opuesto."
            ));
        }
    }

    pub fn recompute_from_manual_crowns(&mut self) {
        for kind in [ArchKind::Upper, ArchKind::Lower] {
            let crowns: Vec<(u8, DVec3, DVec3, f64)> = self
                .manual_crowns
                .iter()
                .filter(|(a, _, _, _)| *a == kind)
                .map(|(_, fdi, a, b)| (*fdi, *a, *b, (*b - *a).length()))
                .collect();
            if crowns.is_empty() {
                continue;
            }

            let ant6_ids: &[u8] = match kind {
                ArchKind::Upper => &[13, 12, 11, 21, 22, 23],
                ArchKind::Lower => &[43, 42, 41, 31, 32, 33],
            };
            let req10_ids: &[u8] = match kind {
                ArchKind::Upper => &[15, 14, 13, 12, 11, 21, 22, 23, 24, 25],
                ArchKind::Lower => &[45, 44, 43, 42, 41, 31, 32, 33, 34, 35],
            };
            let (c_r, c_l, m_r, m_l) = match kind {
                ArchKind::Upper => (13u8, 23u8, 16u8, 26u8),
                ArchKind::Lower => (43u8, 33u8, 46u8, 36u8),
            };

            let ant6: f64 = crowns
                .iter()
                .filter(|(f, _, _, _)| ant6_ids.contains(f))
                .map(|(_, _, _, w)| *w)
                .sum();
            let ov12: f64 = crowns.iter().map(|(_, _, _, w)| *w).sum();
            let req10: f64 = crowns
                .iter()
                .filter(|(f, _, _, _)| req10_ids.contains(f))
                .map(|(_, _, _, w)| *w)
                .sum();

            let mid_of = |target_fdi: u8| -> Option<DVec3> {
                crowns
                    .iter()
                    .find(|(f, _, _, _)| *f == target_fdi)
                    .map(|(_, a, b, _)| (*a + *b) * 0.5)
            };

            let ic = mid_of(c_r).zip(mid_of(c_l)).map(|(a, b)| (b - a).length());
            let im = mid_of(m_r).zip(mid_of(m_l)).map(|(a, b)| (b - a).length());

            match kind {
                ArchKind::Upper => {
                    if ant6 > 0.0 {
                        self.bolton.upper_anterior_6_mm = ant6;
                    }
                    if ov12 > 0.0 {
                        self.bolton.upper_overall_12_mm = ov12;
                    }
                    if req10 > 0.0 {
                        self.upper_discrepancy.required_space_mm = req10;
                    }
                    if let Some(w) = ic {
                        self.transverse.upper_intercanine_mm = Some(w);
                    }
                    if let Some(w) = im {
                        self.transverse.upper_intermolar_mm = Some(w);
                    }
                }
                ArchKind::Lower => {
                    if ant6 > 0.0 {
                        self.bolton.lower_anterior_6_mm = ant6;
                    }
                    if ov12 > 0.0 {
                        self.bolton.lower_overall_12_mm = ov12;
                    }
                    if req10 > 0.0 {
                        self.lower_discrepancy.required_space_mm = req10;
                    }
                    if let Some(w) = ic {
                        self.transverse.lower_intercanine_mm = Some(w);
                    }
                    if let Some(w) = im {
                        self.transverse.lower_intermolar_mm = Some(w);
                    }
                }
            }
        }
    }

    pub fn add_measurement_point(&mut self, point: DVec3) {
        if let Some(start) = self.pending_point.take() {
            let id = self.next_measurement_id;
            self.next_measurement_id += 1;
            let m = PointMeasurement {
                id,
                label: format!("Medición #{id}"),
                start: [start.x, start.y, start.z],
                end: [point.x, point.y, point.z],
            };
            self.status_message = Some(format!("{}: {:.2} mm", m.label, m.distance_mm()));
            self.measurements.push(m);
            self.push_undo_3d(UndoAction3D::MeasurementAdded(id));
        } else {
            self.pending_point = Some(point);
            self.push_undo_3d(UndoAction3D::PendingMeasurementPoint);
            self.status_message =
                Some("Punto inicial fijado. Haz clic en el punto destino.".into());
        }
    }

    pub fn link_measurement(&mut self, measurement_id: usize, target: MeasurementLinkTarget) {
        let Some(m) = self.measurements.iter().find(|m| m.id == measurement_id) else {
            return;
        };
        let dist = m.distance_mm();
        match target {
            MeasurementLinkTarget::UpperIntercanine => {
                self.transverse.upper_intercanine_mm = Some(dist);
                self.upper_intercanine_link = Some(measurement_id);
            }
            MeasurementLinkTarget::LowerIntercanine => {
                self.transverse.lower_intercanine_mm = Some(dist);
                self.lower_intercanine_link = Some(measurement_id);
            }
            MeasurementLinkTarget::UpperIntermolar => {
                self.transverse.upper_intermolar_mm = Some(dist);
                self.upper_intermolar_link = Some(measurement_id);
            }
            MeasurementLinkTarget::LowerIntermolar => {
                self.transverse.lower_intermolar_mm = Some(dist);
                self.lower_intermolar_link = Some(measurement_id);
            }
            MeasurementLinkTarget::UpperAvailableSpace => {
                self.upper_discrepancy.available_space_mm = dist;
                self.upper_avail_link = Some(measurement_id);
            }
            MeasurementLinkTarget::LowerAvailableSpace => {
                self.lower_discrepancy.available_space_mm = dist;
                self.lower_avail_link = Some(measurement_id);
            }
        }
    }
}
