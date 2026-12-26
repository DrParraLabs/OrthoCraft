//! Chairside orthodontic outcome simulator (headless, f64).
//!
//! Computes smooth rigid target poses (translation + derotation + occlusal leveling)
//! per segmented FDI crown along an ideal dental arch curve, and interpolates
//! cleanly from `0.0` (Before) to `1.0` (After) for real-time patient visualization.

use std::collections::HashMap;

use glam::{DQuat, DVec3};

use crate::mesh::{ArchKind, TriangleMesh};
use crate::segmentation::{LABEL_GINGIVA, MeshSegmentation};

/// Ideal dental arch form presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArchForm {
    #[default]
    Ovoid,
    Square,
    Tapered,
}

impl ArchForm {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ovoid => "Ovoide",
            Self::Square => "Cuadrada",
            Self::Tapered => "Triangular",
        }
    }

    fn exponent(self) -> f64 {
        match self {
            Self::Ovoid => 2.0,
            Self::Square => 2.8,
            Self::Tapered => 1.55,
        }
    }
}

/// Target alignment movement for a single FDI crown.
#[derive(Debug, Clone)]
pub struct ToothAlignmentPlan {
    pub fdi: u8,
    pub pivot: DVec3,
    pub target_translation: DVec3,
    pub target_rotation: DQuat,
    pub displacement_mm: f64,
    pub rotation_deg: f64,
}

/// Complete chairside alignment simulation for one arch.
#[derive(Debug, Clone)]
pub struct AlignmentSimulation {
    pub arch: ArchKind,
    pub arch_form: ArchForm,
    pub original_positions: Vec<DVec3>,
    pub original_normals: Vec<DVec3>,
    pub plans: Vec<ToothAlignmentPlan>,
    pub ideal_arch_curve: Vec<DVec3>,
}

impl AlignmentSimulation {
    /// Builds an automatic alignment simulation from a segmented arch mesh.
    pub fn build(
        mesh: &TriangleMesh,
        seg: &MeshSegmentation,
        kind: ArchKind,
        arch_form: ArchForm,
    ) -> Option<Self> {
        let sz = mesh.aabb.size();
        let y_up = sz.y < sz.z && sz.y < sz.x;

        let mut grouped: HashMap<u8, Vec<DVec3>> = HashMap::new();
        for (&pos, &lbl) in mesh.positions.iter().zip(seg.vertex_labels.iter()) {
            if lbl != LABEL_GINGIVA {
                grouped.entry(lbl).or_default().push(pos);
            }
        }

        let ordered_fdi: &[u8] = match kind {
            ArchKind::Upper => &[16, 15, 14, 13, 12, 11, 21, 22, 23, 24, 25, 26],
            ArchKind::Lower => &[46, 45, 44, 43, 42, 41, 31, 32, 33, 34, 35, 36],
        };

        let mut centroids: HashMap<u8, DVec3> = HashMap::new();
        for (&fdi, pts) in &grouped {
            if pts.len() >= 4 {
                let mean = pts.iter().copied().sum::<DVec3>() / (pts.len() as f64);
                centroids.insert(fdi, mean);
            }
        }

        let present: Vec<u8> = ordered_fdi
            .iter()
            .copied()
            .filter(|f| centroids.contains_key(f))
            .collect();
        if present.len() < 4 {
            return None;
        }

        // Convert 3D point <-> (x = transverse, ap = anterior-posterior, v = vertical occlusal)
        let to_local = |p: DVec3| -> (f64, f64, f64) {
            if y_up {
                (p.x, p.z, p.y)
            } else {
                (p.x, p.y, p.z)
            }
        };
        let from_local = |x: f64, ap: f64, v: f64| -> DVec3 {
            if y_up {
                DVec3::new(x, v, ap)
            } else {
                DVec3::new(x, ap, v)
            }
        };

        // Fit ideal symmetric arch parameters from present crown centroids
        let mut xs: Vec<f64> = Vec::new();
        let mut aps: Vec<f64> = Vec::new();
        let mut vs: Vec<f64> = Vec::new();
        for &fdi in &present {
            let (x, ap, v) = to_local(centroids[&fdi]);
            xs.push(x);
            aps.push(ap);
            vs.push(v);
        }
        vs.sort_by(|a, b| a.total_cmp(b));
        let occlusal_v = vs[vs.len() / 2]; // Median vertical plane

        let x_min = xs.iter().copied().fold(f64::INFINITY, f64::min);
        let x_max = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let ap_min = aps.iter().copied().fold(f64::INFINITY, f64::min);
        let ap_max = aps.iter().copied().fold(f64::NEG_INFINITY, f64::max);

        let x_mid = (x_min + x_max) * 0.5;
        let half_width = ((x_max - x_min) * 0.5).max(16.0);
        let arch_depth = (ap_max - ap_min).max(18.0);
        let exp = arch_form.exponent();

        // Ideal arch curve: ap(u) = ap_max - arch_depth * |u|^exp for u in [-1, 1]
        let arch_point = |u: f64| -> (f64, f64) {
            let x = x_mid + u * half_width;
            let ap = ap_max - arch_depth * u.abs().powf(exp);
            (x, ap)
        };

        // Dense polyline for curve visualization and arc-length parameterization
        let samples = 120usize;
        let mut curve_2d = Vec::with_capacity(samples + 1);
        let mut cum_len = vec![0.0f64; samples + 1];
        for i in 0..=samples {
            let u = -1.0 + 2.0 * (i as f64) / (samples as f64);
            let pt = arch_point(u);
            curve_2d.push(pt);
            if i > 0 {
                let prev = curve_2d[i - 1];
                let d = ((pt.0 - prev.0).powi(2) + (pt.1 - prev.1).powi(2)).sqrt();
                cum_len[i] = cum_len[i - 1] + d;
            }
        }
        let total_arc_len = cum_len[samples].max(1.0);

        let ideal_arch_curve: Vec<DVec3> = curve_2d
            .iter()
            .map(|&(x, ap)| from_local(x, ap, occlusal_v))
            .collect();

        // Helper: sample ideal curve & unit tangent at arc-length `s`
        let sample_at_s = |s: f64| -> ((f64, f64), (f64, f64)) {
            let s = s.clamp(0.0, total_arc_len);
            let idx = cum_len
                .partition_point(|&l| l < s)
                .clamp(1, samples);
            let l0 = cum_len[idx - 1];
            let l1 = cum_len[idx];
            let frac = if (l1 - l0) > 1e-9 { (s - l0) / (l1 - l0) } else { 0.0 };
            let p0 = curve_2d[idx - 1];
            let p1 = curve_2d[idx];
            let px = p0.0 + (p1.0 - p0.0) * frac;
            let pap = p0.1 + (p1.1 - p0.1) * frac;
            let dx = p1.0 - p0.0;
            let dap = p1.1 - p0.1;
            let len = (dx * dx + dap * dap).sqrt().max(1e-9);
            ((px, pap), (dx / len, dap / len))
        };

        // Compute target arc-length positions proportional to tooth widths
        let width_map: HashMap<u8, f64> = seg.tooth_widths_mm.iter().copied().collect();
        let widths: Vec<f64> = present
            .iter()
            .map(|f| width_map.get(f).copied().unwrap_or(7.5).clamp(4.5, 12.5))
            .collect();
        let total_w: f64 = widths.iter().sum::<f64>().max(1.0);

        // Fit inside 92% of the ideal arch length centered at midline
        let usable_len = total_arc_len * 0.92;
        let start_s = (total_arc_len - usable_len) * 0.5;
        let mut cursor_w = 0.0;

        let mut plans = Vec::with_capacity(present.len());
        let up_vec = if y_up { DVec3::Y } else { DVec3::Z };

        for (i, &fdi) in present.iter().enumerate() {
            let w = widths[i];
            let frac_center = (cursor_w + w * 0.5) / total_w;
            cursor_w += w;

            let target_s = start_s + frac_center * usable_len;
            let ((tx, tap), (tan_x, tan_ap)) = sample_at_s(target_s);

            let pivot = centroids[&fdi];
            let (cx, cap, cv) = to_local(pivot);

            // Clamped realistic translation (keeps crowns attached to alveolar ridge)
            let dx = (tx - cx).clamp(-4.5, 4.5);
            let dap = (tap - cap).clamp(-4.5, 4.5);
            let dv = ((occlusal_v - cv) * 0.65).clamp(-2.0, 2.0);
            let target_translation = from_local(dx, dap, dv);

            // Estimate current crown mesiodistal axis in the horizontal plane via 2D PCA
            let pts = &grouped[&fdi];
            let mut sxx = 0.0;
            let mut sxy = 0.0;
            let mut syy = 0.0;
            for &p in pts {
                let (px, pap, _) = to_local(p);
                let ox = px - cx;
                let oap = pap - cap;
                sxx += ox * ox;
                sxy += ox * oap;
                syy += oap * oap;
            }
            let cur_angle = 0.5 * (2.0 * sxy).atan2(sxx - syy);
            let tgt_angle = tan_ap.atan2(tan_x);

            // Shortest angular delta modulo PI (mesiodistal axis is symmetric 180 deg)
            let mut delta_ang = (tgt_angle - cur_angle) % std::f64::consts::PI;
            if delta_ang > std::f64::consts::FRAC_PI_2 {
                delta_ang -= std::f64::consts::PI;
            } else if delta_ang < -std::f64::consts::FRAC_PI_2 {
                delta_ang += std::f64::consts::PI;
            }
            let clamped_ang = delta_ang.clamp(-30.0_f64.to_radians(), 30.0_f64.to_radians());
            let rot_sign = if y_up { -1.0 } else { 1.0 };
            let target_rotation = DQuat::from_axis_angle(up_vec, rot_sign * clamped_ang);

            plans.push(ToothAlignmentPlan {
                fdi,
                pivot,
                target_translation,
                target_rotation,
                displacement_mm: target_translation.length(),
                rotation_deg: clamped_ang.to_degrees().abs(),
            });
        }

        Some(Self {
            arch: kind,
            arch_form,
            original_positions: mesh.positions.clone(),
            original_normals: mesh.normals.clone(),
            plans,
            ideal_arch_curve,
        })
    }

    /// Applies interpolated tooth alignment at `progress` in `[0.0, 1.0]` directly onto `mesh`.
    pub fn apply_at_progress(
        &self,
        mesh: &mut TriangleMesh,
        vertex_labels: &[u8],
        progress: f64,
    ) {
        let t = progress.clamp(0.0, 1.0);
        // Smoothstep easing for natural clinical presentation
        let smooth_t = t * t * (3.0 - 2.0 * t);

        if mesh.positions.len() != self.original_positions.len()
            || vertex_labels.len() != mesh.positions.len()
        {
            return;
        }

        let mut plan_lookup: HashMap<u8, (DVec3, DVec3, DQuat)> = HashMap::new();
        for p in &self.plans {
            let trans = p.target_translation * smooth_t;
            let rot = DQuat::IDENTITY.slerp(p.target_rotation, smooth_t);
            plan_lookup.insert(p.fdi, (p.pivot, trans, rot));
        }

        let mut aabb = crate::mesh::Aabb::EMPTY;
        for i in 0..mesh.positions.len() {
            let orig_p = self.original_positions[i];
            let orig_n = self.original_normals[i];
            let lbl = vertex_labels[i];
            if let Some(&(pivot, trans, rot)) = plan_lookup.get(&lbl) {
                let p = pivot + rot * (orig_p - pivot) + trans;
                let n = (rot * orig_n).normalize_or_zero();
                mesh.positions[i] = p;
                mesh.normals[i] = n;
                aabb.expand_point(p);
            } else {
                mesh.positions[i] = orig_p;
                mesh.normals[i] = orig_n;
                aabb.expand_point(orig_p);
            }
        }
        mesh.aabb = aabb;
    }

    pub fn max_displacement_mm(&self) -> f64 {
        self.plans
            .iter()
            .map(|p| p.displacement_mm)
            .fold(0.0, f64::max)
    }

    pub fn max_rotation_deg(&self) -> f64 {
        self.plans
            .iter()
            .map(|p| p.rotation_deg)
            .fold(0.0, f64::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::generate_demo_arch;
    use crate::segmentation::heuristic_arch_segmentation;

    #[test]
    fn simulator_builds_and_restores_exact_original_at_zero() {
        let mut upper = generate_demo_arch(ArchKind::Upper);
        let seg = heuristic_arch_segmentation(&upper, ArchKind::Upper);
        let sim = AlignmentSimulation::build(&upper, &seg, ArchKind::Upper, ArchForm::Ovoid)
            .expect("valid simulation");
        assert!(sim.plans.len() >= 10);
        assert!(sim.max_displacement_mm() <= 7.0);

        let orig_first = upper.positions[0];
        sim.apply_at_progress(&mut upper, &seg.vertex_labels, 1.0);
        sim.apply_at_progress(&mut upper, &seg.vertex_labels, 0.0);
        assert!((upper.positions[0] - orig_first).length() < 1e-9);
    }
}
