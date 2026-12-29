use std::collections::HashMap;

use glam::DVec3;
use orthocraft_core::{ArchKind, estimate_arch_perimeter_from_crowns};
use orthocraft_ortho::{MeasurementLinkTarget, PointMeasurement};

use super::{
    AppState, LOWER_BOLTON_12, MissingToothPolicy, SegmentationSource, UPPER_BOLTON_12,
    UndoAction3D,
};

fn contralateral_fdi(fdi: u8) -> u8 {
    let quad = fdi / 10;
    let num = fdi % 10;
    let opp_quad = match quad {
        1 => 2,
        2 => 1,
        3 => 4,
        4 => 3,
        other => other,
    };
    opp_quad * 10 + num
}

/// Population mean permanent tooth mesiodistal widths (mm, Proffit/Moyers averages).
/// Used ONLY as a patient-scaled secondary fallback under `MissingToothPolicy::EstimateContralateral`
/// when both a tooth and its contralateral homologue are missing.
fn ref_mean_width_mm(fdi: u8) -> Option<f64> {
    let w = match fdi {
        11 | 21 => 8.5,
        12 | 22 => 6.5,
        13 | 23 => 7.6,
        14 | 24 => 7.0,
        15 | 25 => 6.6,
        16 | 26 => 10.3,
        41 | 31 => 5.4,
        42 | 32 => 5.9,
        43 | 33 => 6.8,
        44 | 34 => 7.0,
        45 | 35 => 7.1,
        46 | 36 => 11.1,
        _ => return None,
    };
    Some(w)
}

fn horizontal_dist_for_arch(a: DVec3, b: DVec3, arch_size: Option<DVec3>) -> f64 {
    let d = b - a;
    if let Some(sz) = arch_size {
        if sz.y < sz.z && sz.y < sz.x {
            DVec3::new(d.x, 0.0, d.z).length()
        } else {
            DVec3::new(d.x, d.y, 0.0).length()
        }
    } else {
        d.length()
    }
}

fn eval_catmull_rom_polyline(ctrl: &[DVec3], samples_per_seg: usize) -> Vec<DVec3> {
    let n = ctrl.len();
    if n < 2 {
        return ctrl.to_vec();
    }
    let steps = samples_per_seg.max(4);
    let mut out = Vec::with_capacity((n - 1) * steps + 1);
    for i in 0..(n - 1) {
        let p0 = if i == 0 {
            ctrl[0] * 2.0 - ctrl[1]
        } else {
            ctrl[i - 1]
        };
        let p1 = ctrl[i];
        let p2 = ctrl[i + 1];
        let p3 = if i + 2 < n {
            ctrl[i + 2]
        } else {
            ctrl[n - 1] * 2.0 - ctrl[n - 2]
        };
        for s in 0..steps {
            let t = (s as f64) / (steps as f64);
            let t2 = t * t;
            let t3 = t2 * t;
            let pt = 0.5
                * (2.0 * p1
                    + (-p0 + p2) * t
                    + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
                    + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
            out.push(pt);
        }
    }
    out.push(ctrl[n - 1]);
    out
}

fn compute_set_sum_with_policy(
    widths: &HashMap<u8, f64>,
    targets: &[u8],
    policy: MissingToothPolicy,
    noted_missing: &mut Vec<u8>,
    notes: &mut Vec<String>,
) -> f64 {
    let missing: Vec<u8> = targets
        .iter()
        .copied()
        .filter(|fdi| !widths.contains_key(fdi))
        .collect();
    if missing.is_empty() {
        return targets.iter().filter_map(|f| widths.get(f)).sum();
    }
    if policy == MissingToothPolicy::BlockUntilComplete {
        return 0.0;
    }

    // EstimateContralateral: compute patient-specific scale factor from measured teeth
    let mut ref_sum = 0.0;
    let mut obs_sum = 0.0;
    for (&fdi, &w) in widths {
        if let Some(rw) = ref_mean_width_mm(fdi) {
            ref_sum += rw;
            obs_sum += w;
        }
    }
    let scale = if ref_sum > 0.0 && widths.len() >= 3 {
        (obs_sum / ref_sum).clamp(0.75, 1.30)
    } else {
        0.0
    };

    let mut total = 0.0;
    for &fdi in targets {
        if let Some(&w) = widths.get(&fdi) {
            total += w;
            continue;
        }
        let contra = contralateral_fdi(fdi);
        if let Some(&cw) = widths.get(&contra) {
            total += cw;
            if !noted_missing.contains(&fdi) {
                noted_missing.push(fdi);
                notes.push(format!(
                    "FDI {fdi} estimado desde homólogo {contra} ({cw:.1} mm)"
                ));
            }
        } else if scale > 0.0
            && let Some(rw) = ref_mean_width_mm(fdi)
        {
            let est = rw * scale;
            total += est;
            if !noted_missing.contains(&fdi) {
                noted_missing.push(fdi);
                notes.push(format!("FDI {fdi} estimado por proporción ({est:.1} mm)"));
            }
        } else {
            // Cannot estimate reliably with fewer than 3 teeth
            return 0.0;
        }
    }
    total
}

impl AppState {
    pub fn arch_curve_pts(&self, kind: ArchKind) -> &[DVec3] {
        match kind {
            ArchKind::Upper => &self.arch_curve_pts_upper,
            ArchKind::Lower => &self.arch_curve_pts_lower,
        }
    }

    pub fn arch_curve_pts_mut(&mut self, kind: ArchKind) -> &mut Vec<DVec3> {
        match kind {
            ArchKind::Upper => &mut self.arch_curve_pts_upper,
            ArchKind::Lower => &mut self.arch_curve_pts_lower,
        }
    }

    /// Samples 7 draggable control points evenly along `arch.analysis_overlay.arch_perimeter_curve`.
    pub fn seed_arch_curve_pts_from_overlay(&mut self, kind: ArchKind) {
        const NUM_CTRL: usize = 7;
        let sampled = {
            let Some(ov) = self.arch(kind).and_then(|a| a.analysis_overlay.as_ref()) else {
                return;
            };
            let poly = &ov.arch_perimeter_curve;
            if poly.len() < 2 {
                Vec::new()
            } else {
                let mut pts = Vec::with_capacity(NUM_CTRL);
                for i in 0..NUM_CTRL {
                    let t = (i as f64) / ((NUM_CTRL - 1) as f64);
                    let idx = (t * ((poly.len() - 1) as f64)).round() as usize;
                    pts.push(poly[idx.min(poly.len() - 1)]);
                }
                pts
            }
        };
        *self.arch_curve_pts_mut(kind) = sampled;
    }

    /// Rebuilds the smooth green perimeter polyline and updates `available_space_mm` from the
    /// user-editable control points (using centripetal-style Catmull-Rom interpolation).
    pub fn recompute_arch_curve_from_ctrl_pts(&mut self, kind: ArchKind) {
        let ctrl = self.arch_curve_pts(kind).to_vec();
        if ctrl.len() < 2 {
            return;
        }
        let poly = eval_catmull_rom_polyline(&ctrl, 10);
        let avail_mm: f64 = poly.windows(2).map(|w| (w[1] - w[0]).length()).sum();
        if let Some(arch) = self.arch_mut(kind)
            && let Some(ref mut ov) = arch.analysis_overlay
        {
            ov.arch_perimeter_curve = poly;
            ov.available_space_mm = avail_mm;
        }
        match kind {
            ArchKind::Upper if self.upper_avail_link.is_none() => {
                self.upper_discrepancy.available_space_mm = avail_mm;
            }
            ArchKind::Lower if self.lower_avail_link.is_none() => {
                self.lower_discrepancy.available_space_mm = avail_mm;
            }
            _ => {}
        }
    }

    /// Returns the list of FDI tooth numbers from `targets` currently missing in `manual_crowns`.
    pub fn missing_fdi_for(&self, kind: ArchKind, targets: &[u8]) -> Vec<u8> {
        targets
            .iter()
            .copied()
            .filter(|&fdi| {
                !self
                    .manual_crowns
                    .iter()
                    .any(|(a, f, _, _)| *a == kind && *f == fdi)
            })
            .collect()
    }

    /// Recomputes 3D analysis overlays using the active `intermolar_criterion` without
    /// overwriting user-dragged `manual_crowns`, updates transverse widths, and persists preferences.
    pub fn refresh_intermolar_criterion(&mut self) {
        let criterion = self.intermolar_criterion;
        for kind in [ArchKind::Upper, ArchKind::Lower] {
            let new_overlay = self.arch(kind).and_then(|arch| {
                arch.segmentation
                    .as_ref()
                    .map(|seg| seg.compute_arch_analysis_with_criterion(&arch.mesh, kind, criterion))
            });
            if let Some(ov) = new_overlay
                && let Some(arch) = self.arch_mut(kind)
            {
                arch.analysis_overlay = Some(ov);
            }
        }
        self.recompute_from_manual_crowns();
        self.save_user_preferences();
    }

    pub fn send_segmentation_to_bolton(&mut self, kind: ArchKind) {
        let widths: HashMap<u8, f64> = {
            let Some(arch) = self.arch(kind) else {
                return;
            };
            let Some(ref seg) = arch.segmentation else {
                return;
            };
            seg.tooth_widths_mm.iter().copied().collect()
        };
        let (ant6_ids, ov12_ids): (&[u8], &[u8]) = match kind {
            ArchKind::Upper => (&[13, 12, 11, 21, 22, 23], &UPPER_BOLTON_12),
            ArchKind::Lower => (&[43, 42, 41, 31, 32, 33], &LOWER_BOLTON_12),
        };
        let mut noted = Vec::new();
        let mut notes = Vec::new();
        let ant6 = compute_set_sum_with_policy(
            &widths,
            ant6_ids,
            self.missing_tooth_policy,
            &mut noted,
            &mut notes,
        );
        let ov12 = compute_set_sum_with_policy(
            &widths,
            ov12_ids,
            self.missing_tooth_policy,
            &mut noted,
            &mut notes,
        );
        self.bolton_est_notes = notes;
        match kind {
            ArchKind::Upper => {
                self.bolton.upper_anterior_6_mm = ant6;
                self.bolton.upper_overall_12_mm = ov12;
            }
            ArchKind::Lower => {
                self.bolton.lower_anterior_6_mm = ant6;
                self.bolton.lower_overall_12_mm = ov12;
            }
        }
        if self.missing_tooth_policy == MissingToothPolicy::BlockUntilComplete
            && (ant6 == 0.0 || ov12 == 0.0)
        {
            let missing_12: Vec<String> = ov12_ids
                .iter()
                .filter(|f| !widths.contains_key(f))
                .map(|f| f.to_string())
                .collect();
            self.status_message = Some(format!(
                "Bolton ({}): faltan piezas FDI [{}] — bloqueado según preferencia.",
                kind.label(),
                missing_12.join(", ")
            ));
        } else {
            self.status_message = Some(format!(
                "Bolton actualizado ({}): Ant. 6 = {ant6:.1} mm · Total 12 = {ov12:.1} mm",
                kind.label()
            ));
        }
    }

    /// Runs crown segmentation (if needed, asynchronously via iMeshSegNet ONNX) on all loaded arches,
    /// computes 3D reference lines (crown mesiodistal chords, arch perimeter, intercanine/intermolar chords),
    /// and fills Transverse Widths, Arch Discrepancy, and Bolton 6 & 12 automatically.
    pub fn compute_auto_orthodontic_analysis(&mut self) {
        let prev_crowns = self.manual_crowns.clone();
        let has_onnx = self.has_valid_onnx_model();
        let criterion = self.intermolar_criterion;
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
                seg.compute_arch_analysis_with_criterion(&arch.mesh, kind, criterion)
            };

            // Populate unified editable crown endpoints so the clinician can drag/adjust any point in 3D!
            self.manual_crowns.retain(|(a, _, _, _)| *a != kind);
            for &(fdi, p_a, p_b, _) in &overlay.crown_chords {
                self.manual_crowns.push((kind, fdi, p_a, p_b));
            }

            match kind {
                ArchKind::Upper => {
                    if self.upper_avail_link.is_none() {
                        self.upper_discrepancy.available_space_mm = overlay.available_space_mm;
                    }
                }
                ArchKind::Lower => {
                    if self.lower_avail_link.is_none() {
                        self.lower_discrepancy.available_space_mm = overlay.available_space_mm;
                    }
                }
            }

            if let Some(arch) = self.arch_mut(kind) {
                arch.analysis_overlay = Some(overlay);
            }
            self.seed_arch_curve_pts_from_overlay(kind);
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
        self.bolton_est_notes.clear();
        let policy = self.missing_tooth_policy;

        for kind in [ArchKind::Upper, ArchKind::Lower] {
            let crowns: Vec<(u8, DVec3, DVec3, f64)> = self
                .manual_crowns
                .iter()
                .filter(|(a, _, _, _)| *a == kind)
                .map(|(_, fdi, a, b)| (*fdi, *a, *b, (*b - *a).length()))
                .collect();

            let (ic_link, im_link, avail_link) = match kind {
                ArchKind::Upper => (
                    self.upper_intercanine_link,
                    self.upper_intermolar_link,
                    self.upper_avail_link,
                ),
                ArchKind::Lower => (
                    self.lower_intercanine_link,
                    self.lower_intermolar_link,
                    self.lower_avail_link,
                ),
            };
            let overlay_chords = self
                .arch(kind)
                .and_then(|a| a.analysis_overlay.as_ref())
                .map(|ov| (ov.intercanine_chord, ov.intermolar_chord));

            if crowns.is_empty() {
                match kind {
                    ArchKind::Upper => {
                        self.bolton.upper_anterior_6_mm = 0.0;
                        self.bolton.upper_overall_12_mm = 0.0;
                        self.upper_discrepancy.required_space_mm = 0.0;
                        if ic_link.is_none() {
                            self.transverse.upper_intercanine_mm =
                                overlay_chords.and_then(|(ic, _)| ic.map(|(_, _, w)| w));
                        }
                        if im_link.is_none() {
                            self.transverse.upper_intermolar_mm =
                                overlay_chords.and_then(|(_, im)| im.map(|(_, _, w)| w));
                        }
                    }
                    ArchKind::Lower => {
                        self.bolton.lower_anterior_6_mm = 0.0;
                        self.bolton.lower_overall_12_mm = 0.0;
                        self.lower_discrepancy.required_space_mm = 0.0;
                        if ic_link.is_none() {
                            self.transverse.lower_intercanine_mm =
                                overlay_chords.and_then(|(ic, _)| ic.map(|(_, _, w)| w));
                        }
                        if im_link.is_none() {
                            self.transverse.lower_intermolar_mm =
                                overlay_chords.and_then(|(_, im)| im.map(|(_, _, w)| w));
                        }
                    }
                }
                continue;
            }

            let widths: HashMap<u8, f64> = crowns.iter().map(|&(f, _, _, w)| (f, w)).collect();
            let (ant6_ids, req10_ids, ov12_ids): (&[u8], &[u8], &[u8]) = match kind {
                ArchKind::Upper => (
                    &[13, 12, 11, 21, 22, 23],
                    &[15, 14, 13, 12, 11, 21, 22, 23, 24, 25],
                    &UPPER_BOLTON_12,
                ),
                ArchKind::Lower => (
                    &[43, 42, 41, 31, 32, 33],
                    &[45, 44, 43, 42, 41, 31, 32, 33, 34, 35],
                    &LOWER_BOLTON_12,
                ),
            };
            let (c_r, c_l, m_r, m_l) = match kind {
                ArchKind::Upper => (13u8, 23u8, 16u8, 26u8),
                ArchKind::Lower => (43u8, 33u8, 46u8, 36u8),
            };

            let mut noted_missing = Vec::new();
            let ant6 = compute_set_sum_with_policy(
                &widths,
                ant6_ids,
                policy,
                &mut noted_missing,
                &mut self.bolton_est_notes,
            );
            let ov12 = compute_set_sum_with_policy(
                &widths,
                ov12_ids,
                policy,
                &mut noted_missing,
                &mut self.bolton_est_notes,
            );
            let req10 = compute_set_sum_with_policy(
                &widths,
                req10_ids,
                policy,
                &mut noted_missing,
                &mut self.bolton_est_notes,
            );

            // Preserve surface-snapped overlay transverse chords when available;
            // only fall back to horizontal (M+D)/2 midpoint distance in pure manual mode.
            let arch_size = self.arch(kind).map(|a| a.mesh.aabb.size());
            let mid_of = |target_fdi: u8| -> Option<DVec3> {
                crowns
                    .iter()
                    .find(|(f, _, _, _)| *f == target_fdi)
                    .map(|(_, a, b, _)| (*a + *b) * 0.5)
            };
            let ic = if let Some((Some((_, _, w)), _)) = overlay_chords {
                Some(w)
            } else {
                mid_of(c_r)
                    .zip(mid_of(c_l))
                    .map(|(a, b)| horizontal_dist_for_arch(a, b, arch_size))
            };
            let im = if let Some((_, Some((_, _, w)))) = overlay_chords {
                Some(w)
            } else {
                mid_of(m_r)
                    .zip(mid_of(m_l))
                    .map(|(a, b)| horizontal_dist_for_arch(a, b, arch_size))
            };

            // In pure manual mode (no analysis_overlay), estimate smooth available arch perimeter
            let manual_avail = if overlay_chords.is_none() && avail_link.is_none() {
                let pts: Vec<(u8, DVec3, DVec3)> =
                    crowns.iter().map(|&(f, a, b, _)| (f, a, b)).collect();
                estimate_arch_perimeter_from_crowns(kind, &pts).map(|(len, _)| len)
            } else {
                None
            };

            match kind {
                ArchKind::Upper => {
                    self.bolton.upper_anterior_6_mm = ant6;
                    self.bolton.upper_overall_12_mm = ov12;
                    self.upper_discrepancy.required_space_mm = req10;
                    if let Some(av) = manual_avail {
                        self.upper_discrepancy.available_space_mm = av;
                    }
                    if ic_link.is_none()
                        && let Some(w) = ic
                    {
                        self.transverse.upper_intercanine_mm = Some(w);
                    }
                    if im_link.is_none()
                        && let Some(w) = im
                    {
                        self.transverse.upper_intermolar_mm = Some(w);
                    }
                }
                ArchKind::Lower => {
                    self.bolton.lower_anterior_6_mm = ant6;
                    self.bolton.lower_overall_12_mm = ov12;
                    self.lower_discrepancy.required_space_mm = req10;
                    if let Some(av) = manual_avail {
                        self.lower_discrepancy.available_space_mm = av;
                    }
                    if ic_link.is_none()
                        && let Some(w) = ic
                    {
                        self.transverse.lower_intercanine_mm = Some(w);
                    }
                    if im_link.is_none()
                        && let Some(w) = im
                    {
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
