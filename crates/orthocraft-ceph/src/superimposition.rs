//! Pure 2D American Board of Orthodontics (ABO) longitudinal cephalometric superimposition.

use std::collections::HashMap;

use crate::CephCalibration;
use crate::landmarks::LandmarkId;

/// Anatomical registration plane for longitudinal cephalometric superimposition (`T0` vs `T1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SuperimpositionMode {
    #[default]
    CranialBaseSN,
    CranialBaseBaN,
    MaxillaRegional,
    MandibleRegional,
}

impl SuperimpositionMode {
    pub const ALL: [Self; 4] = [
        Self::CranialBaseSN,
        Self::CranialBaseBaN,
        Self::MaxillaRegional,
        Self::MandibleRegional,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::CranialBaseSN => "Base craneal (S–N)",
            Self::CranialBaseBaN => "Base craneal (Ba–N)",
            Self::MaxillaRegional => "Maxilar (ANS–PNS)",
            Self::MandibleRegional => "Mandíbula (Go–Gn)",
        }
    }

    pub fn anchor_pair(self) -> (LandmarkId, LandmarkId) {
        match self {
            Self::CranialBaseSN => (LandmarkId::S, LandmarkId::N),
            Self::CranialBaseBaN => (LandmarkId::Ba, LandmarkId::N),
            Self::MaxillaRegional => (LandmarkId::ANS, LandmarkId::PNS),
            Self::MandibleRegional => (LandmarkId::Gn, LandmarkId::Go),
        }
    }
}

/// Aligns `mov_pts` (`T0`) into `ref_pts` (`T1`) pixel coordinates using the selected ABO
/// anatomical plane. Preserves true millimeter dimensions when both traces are calibrated.
pub fn align_trace_to_reference(
    ref_pts: &HashMap<LandmarkId, [f64; 2]>,
    ref_cal: Option<CephCalibration>,
    mov_pts: &HashMap<LandmarkId, [f64; 2]>,
    mov_cal: Option<CephCalibration>,
    mode: SuperimpositionMode,
) -> Option<HashMap<LandmarkId, [f64; 2]>> {
    let (origin_id, dir_id) = mode.anchor_pair();
    let r0 = *ref_pts.get(&origin_id)?;
    let r1 = *ref_pts.get(&dir_id)?;
    let m0 = *mov_pts.get(&origin_id)?;
    let m1 = *mov_pts.get(&dir_id)?;

    let r_dx = r1[0] - r0[0];
    let r_dy = r1[1] - r0[1];
    let m_dx = m1[0] - m0[0];
    let m_dy = m1[1] - m0[1];
    if (r_dx * r_dx + r_dy * r_dy) < 1e-6 || (m_dx * m_dx + m_dy * m_dy) < 1e-6 {
        return None;
    }

    let scale = match (ref_cal, mov_cal) {
        (Some(rc), Some(mc)) if mc.pixels_per_mm > 1e-6 && rc.pixels_per_mm > 1e-6 => {
            rc.pixels_per_mm / mc.pixels_per_mm
        }
        _ => 1.0,
    };

    let theta = r_dy.atan2(r_dx) - m_dy.atan2(m_dx);
    let (s_t, c_t) = theta.sin_cos();

    let mut out = HashMap::with_capacity(mov_pts.len());
    for (&id, &p) in mov_pts {
        let vx = p[0] - m0[0];
        let vy = p[1] - m0[1];
        out.insert(
            id,
            [
                r0[0] + (vx * c_t - vy * s_t) * scale,
                r0[1] + (vx * s_t + vy * c_t) * scale,
            ],
        );
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abo_superimposition_locks_origin_and_plane_angle() {
        let mut r_pts = HashMap::new();
        r_pts.insert(LandmarkId::S, [100.0, 100.0]);
        r_pts.insert(LandmarkId::N, [240.0, 100.0]);
        r_pts.insert(LandmarkId::A, [230.0, 190.0]);

        let mut m_pts = HashMap::new();
        let angle = 12.0_f64.to_radians();
        let (sa, ca) = angle.sin_cos();
        let scale_inv = 0.5; // mov has half px/mm of ref
        let rot = |dx: f64, dy: f64| -> [f64; 2] {
            [
                50.0 + (dx * ca - dy * sa) * scale_inv,
                60.0 + (dx * sa + dy * ca) * scale_inv,
            ]
        };
        m_pts.insert(LandmarkId::S, rot(0.0, 0.0));
        m_pts.insert(LandmarkId::N, rot(140.0, 0.0));
        m_pts.insert(LandmarkId::A, rot(130.0, 90.0));

        let r_cal = Some(CephCalibration {
            pixels_per_mm: 4.0,
            reference_mm: 10.0,
        });
        let m_cal = Some(CephCalibration {
            pixels_per_mm: 2.0,
            reference_mm: 10.0,
        });

        let aligned = align_trace_to_reference(
            &r_pts,
            r_cal,
            &m_pts,
            m_cal,
            SuperimpositionMode::CranialBaseSN,
        )
        .expect("aligned trace");
        let a_s = aligned[&LandmarkId::S];
        let a_n = aligned[&LandmarkId::N];
        let a_a = aligned[&LandmarkId::A];
        assert!((a_s[0] - 100.0).abs() < 1e-6 && (a_s[1] - 100.0).abs() < 1e-6);
        assert!((a_n[0] - 240.0).abs() < 1e-6 && (a_n[1] - 100.0).abs() < 1e-6);
        assert!((a_a[0] - 230.0).abs() < 1e-6 && (a_a[1] - 190.0).abs() < 1e-6);
    }
}
