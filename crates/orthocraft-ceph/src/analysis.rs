use std::collections::HashMap;

use crate::CephCalibration;
use crate::landmarks::LandmarkId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CephPanel {
    Steiner,
    Ricketts,
    PalatalAndSoftTissue,
    BjorkJarabak,
    McNamara,
    TweedAndWits,
    DownsAndKim,
}

impl CephPanel {
    pub const ALL: [Self; 7] = [
        Self::Steiner,
        Self::Ricketts,
        Self::PalatalAndSoftTissue,
        Self::BjorkJarabak,
        Self::McNamara,
        Self::TweedAndWits,
        Self::DownsAndKim,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Steiner => "Steiner",
            Self::Ricketts => "Ricketts",
            Self::PalatalAndSoftTissue => "Plano Palatino y Tejido Blando",
            Self::BjorkJarabak => "Björk–Jarabak (referencia)",
            Self::McNamara => "McNamara (1984)",
            Self::TweedAndWits => "Tweed y Wits",
            Self::DownsAndKim => "Downs y Kim (ODI/APDI)",
        }
    }

    pub fn as_id(self) -> &'static str {
        match self {
            Self::Steiner => "steiner",
            Self::Ricketts => "ricketts",
            Self::PalatalAndSoftTissue => "palatal_soft",
            Self::BjorkJarabak => "bjork_jarabak",
            Self::McNamara => "mcnamara",
            Self::TweedAndWits => "tweed_wits",
            Self::DownsAndKim => "downs_kim",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "steiner" => Some(Self::Steiner),
            "ricketts" => Some(Self::Ricketts),
            "palatal_soft" => Some(Self::PalatalAndSoftTissue),
            "bjork_jarabak" => Some(Self::BjorkJarabak),
            "mcnamara" => Some(Self::McNamara),
            "tweed_wits" => Some(Self::TweedAndWits),
            "downs_kim" => Some(Self::DownsAndKim),
            _ => None,
        }
    }

    pub fn required_landmarks(self) -> &'static [LandmarkId] {
        use LandmarkId::*;
        match self {
            Self::Steiner => &[S, N, A, B, Go, Gn, Pog, U1Tip, U1Root, L1Tip, L1Root],
            Self::Ricketts => &[
                N, Ba, Po, Or, A, Pog, Go, Me, ANS, PT, Xi, Pm, Co, Gn, U1Tip, U1Root, L1Tip,
                L1Root,
            ],
            Self::PalatalAndSoftTissue => {
                &[ANS, PNS, Go, Gn, U1Tip, U1Root, Prn, Sn, UL, LL, PogSoft]
            }
            Self::BjorkJarabak => &[N, S, Ar, Go, Me],
            Self::McNamara => &[Po, Or, N, Co, A, Pog, Gn, ANS, Me],
            Self::TweedAndWits => &[Po, Or, Go, Me, A, B, U1Tip, L1Tip, L1Root, U6],
            Self::DownsAndKim => &[Po, Or, S, N, ANS, PNS, A, B, Pog, Gn, Go, Me],
        }
    }
}

/// Geometric formula kind for clinician-defined cephalometric measurements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CustomMetricKind {
    #[default]
    Angle3Pt,
    Angle4Pt,
    PointToLineMm,
    DistanceMm,
}

impl CustomMetricKind {
    pub const ALL: [Self; 4] = [
        Self::Angle3Pt,
        Self::Angle4Pt,
        Self::PointToLineMm,
        Self::DistanceMm,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Angle3Pt => "Ángulo 3 pts (A–V–C, °)",
            Self::Angle4Pt => "Ángulo 2 líneas (A–B / C–D, °)",
            Self::PointToLineMm => "Distancia P a línea A–B (mm)",
            Self::DistanceMm => "Distancia lineal A–B (mm)",
        }
    }

    pub fn as_id(self) -> &'static str {
        match self {
            Self::Angle3Pt => "angle_3pt",
            Self::Angle4Pt => "angle_4pt",
            Self::PointToLineMm => "point_to_line_mm",
            Self::DistanceMm => "distance_mm",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "angle_4pt" => Self::Angle4Pt,
            "point_to_line_mm" => Self::PointToLineMm,
            "distance_mm" => Self::DistanceMm,
            _ => Self::Angle3Pt,
        }
    }

    pub fn arity(self) -> usize {
        match self {
            Self::Angle3Pt => 3,
            Self::Angle4Pt => 4,
            Self::PointToLineMm => 3,
            Self::DistanceMm => 2,
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Self::Angle3Pt | Self::Angle4Pt => "°",
            Self::PointToLineMm | Self::DistanceMm => " mm",
        }
    }
}

/// Clinician-defined custom cephalometric measurement definition.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomCephDef {
    pub name: String,
    pub kind: CustomMetricKind,
    pub landmarks: Vec<LandmarkId>,
    pub norm: Option<(f64, f64)>,
}

/// Evaluates a single clinician-defined cephalometric measurement from placed landmarks.
pub fn evaluate_custom_metric(
    def: &CustomCephDef,
    points: &HashMap<LandmarkId, [f64; 2]>,
    calibration: Option<CephCalibration>,
) -> Option<f64> {
    let pt = |idx: usize| -> Option<[f64; 2]> {
        let id = def.landmarks.get(idx)?;
        points.get(id).copied()
    };
    match def.kind {
        CustomMetricKind::Angle3Pt => {
            if def.landmarks.len() < 3 {
                return None;
            }
            angle_at(pt(0)?, pt(1)?, pt(2)?)
        }
        CustomMetricKind::Angle4Pt => {
            if def.landmarks.len() < 4 {
                return None;
            }
            Some(acute_line_angle(pt(0)?, pt(1)?, pt(2)?, pt(3)?))
        }
        CustomMetricKind::PointToLineMm => {
            if def.landmarks.len() < 3 {
                return None;
            }
            let px = signed_to_line(pt(0)?, pt(1)?, pt(2)?, face_direction(points))?;
            Some(calibration?.px_to_mm(px))
        }
        CustomMetricKind::DistanceMm => {
            if def.landmarks.len() < 2 {
                return None;
            }
            Some(calibration?.px_to_mm(dist(pt(0)?, pt(1)?)))
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CephNorm {
    pub mean: f64,
    pub sd: f64,
    pub label: &'static str,
}

#[derive(Debug, Clone)]
pub struct CephMetric {
    pub panel: CephPanel,
    pub name: &'static str,
    pub value: Option<f64>,
    pub unit: &'static str,
    pub norm: Option<CephNorm>,
    pub requires_calibration: bool,
}

impl CephMetric {
    pub fn is_within_norm(&self) -> Option<bool> {
        let val = self.value?;
        let norm = self.norm?;
        Some((val - norm.mean).abs() <= norm.sd)
    }
}

#[derive(Debug, Clone, Default)]
pub struct CephReport {
    pub metrics: Vec<CephMetric>,
}

impl CephReport {
    pub fn by_panel(&self, panel: CephPanel) -> impl Iterator<Item = &CephMetric> {
        self.metrics.iter().filter(move |m| m.panel == panel)
    }
}

/// Evaluates Steiner, Ricketts, Palatal/Soft-Tissue, and Björk-Jarabak measurements.
/// Uses Wang et al. (2023) Chilean-Latin norms (`CL`) where available, and classical norms otherwise.
pub fn evaluate_cephalometry(
    points: &HashMap<LandmarkId, [f64; 2]>,
    calibration: Option<CephCalibration>,
) -> CephReport {
    let pt = |id: LandmarkId| points.get(&id).copied();
    let face_dir = face_direction(points);

    let to_mm = |px: Option<f64>| -> Option<f64> {
        let px_val = px?;
        let cal = calibration?;
        Some(cal.px_to_mm(px_val))
    };

    let sna = match (pt(LandmarkId::S), pt(LandmarkId::N), pt(LandmarkId::A)) {
        (Some(s), Some(n), Some(a)) => angle_at(s, n, a),
        _ => None,
    };
    let snb = match (pt(LandmarkId::S), pt(LandmarkId::N), pt(LandmarkId::B)) {
        (Some(s), Some(n), Some(b)) => angle_at(s, n, b),
        _ => None,
    };
    let anb = sna.zip(snb).map(|(a, b)| a - b);

    let sn_gogn = match (
        pt(LandmarkId::S),
        pt(LandmarkId::N),
        pt(LandmarkId::Go),
        pt(LandmarkId::Gn),
    ) {
        (Some(s), Some(n), Some(go), Some(gn)) => Some(acute_line_angle(s, n, go, gn)),
        _ => None,
    };
    let u1_na_ang = match (
        pt(LandmarkId::U1Root),
        pt(LandmarkId::U1Tip),
        pt(LandmarkId::N),
        pt(LandmarkId::A),
    ) {
        (Some(r), Some(t), Some(n), Some(a)) => {
            signed_incisor_inclination(n, a, r, t, face_dir, false)
        }
        _ => None,
    };
    let u1_na_mm = to_mm(
        match (pt(LandmarkId::U1Tip), pt(LandmarkId::N), pt(LandmarkId::A)) {
            (Some(t), Some(n), Some(a)) => signed_to_line(t, n, a, face_dir),
            _ => None,
        },
    );
    let l1_nb_ang = match (
        pt(LandmarkId::L1Root),
        pt(LandmarkId::L1Tip),
        pt(LandmarkId::N),
        pt(LandmarkId::B),
    ) {
        (Some(r), Some(t), Some(n), Some(b)) => {
            signed_incisor_inclination(b, n, r, t, face_dir, true)
        }
        _ => None,
    };
    let l1_nb_mm = to_mm(
        match (pt(LandmarkId::L1Tip), pt(LandmarkId::N), pt(LandmarkId::B)) {
            (Some(t), Some(n), Some(b)) => signed_to_line(t, n, b, face_dir),
            _ => None,
        },
    );
    let interincisal = match (
        pt(LandmarkId::U1Root),
        pt(LandmarkId::U1Tip),
        pt(LandmarkId::L1Root),
        pt(LandmarkId::L1Tip),
    ) {
        (Some(ur), Some(ut), Some(lr), Some(lt)) => angle_between_vectors(ut, ur, lt, lr),
        _ => None,
    };
    let pg_nb_mm = to_mm(
        match (pt(LandmarkId::Pog), pt(LandmarkId::N), pt(LandmarkId::B)) {
            (Some(pog), Some(n), Some(b)) => signed_to_line(pog, n, b, face_dir),
            _ => None,
        },
    );

    // Ricketts
    let conv_mm = to_mm(
        match (pt(LandmarkId::A), pt(LandmarkId::N), pt(LandmarkId::Pog)) {
            (Some(a), Some(n), Some(pog)) => signed_to_line(a, n, pog, face_dir),
            _ => None,
        },
    );
    let r_mp = match (
        pt(LandmarkId::Po),
        pt(LandmarkId::Or),
        pt(LandmarkId::Go),
        pt(LandmarkId::Me),
    ) {
        (Some(po), Some(or), Some(go), Some(me)) => Some(acute_line_angle(po, or, go, me)),
        _ => None,
    };
    let l1_apo_ang = match (
        pt(LandmarkId::L1Root),
        pt(LandmarkId::L1Tip),
        pt(LandmarkId::A),
        pt(LandmarkId::Pog),
    ) {
        (Some(r), Some(t), Some(a), Some(pog)) => {
            signed_incisor_inclination(pog, a, r, t, face_dir, true)
        }
        _ => None,
    };
    let l1_apo_mm = to_mm(
        match (
            pt(LandmarkId::L1Tip),
            pt(LandmarkId::A),
            pt(LandmarkId::Pog),
        ) {
            (Some(t), Some(a), Some(pog)) => signed_to_line(t, a, pog, face_dir),
            _ => None,
        },
    );
    let u1_fh = match (
        pt(LandmarkId::Po),
        pt(LandmarkId::Or),
        pt(LandmarkId::U1Root),
        pt(LandmarkId::U1Tip),
    ) {
        (Some(po), Some(or), Some(r), Some(t)) => angle_between_vectors(or, po, r, t),
        _ => None,
    };
    let facial_axis = match (
        pt(LandmarkId::N),
        pt(LandmarkId::Ba),
        pt(LandmarkId::PT),
        pt(LandmarkId::Gn),
    ) {
        (Some(n), Some(ba), Some(p_t), Some(gn)) => angle_between_vectors(n, ba, p_t, gn),
        _ => None,
    };
    let lfh = match (pt(LandmarkId::ANS), pt(LandmarkId::Xi), pt(LandmarkId::Pm)) {
        (Some(ans), Some(xi), Some(pm)) => angle_at(ans, xi, pm),
        _ => None,
    };
    let mand_arc = match (pt(LandmarkId::Pm), pt(LandmarkId::Xi), pt(LandmarkId::Co)) {
        (Some(pm), Some(xi), Some(co)) => angle_at(pm, xi, co),
        _ => None,
    };

    // Palatal & Soft Tissue
    let u1_pp = match (
        pt(LandmarkId::PNS),
        pt(LandmarkId::ANS),
        pt(LandmarkId::U1Root),
        pt(LandmarkId::U1Tip),
    ) {
        (Some(pns), Some(ans), Some(r), Some(t)) => angle_between_vectors(ans, pns, r, t),
        _ => None,
    };
    let pp_gogn = match (
        pt(LandmarkId::PNS),
        pt(LandmarkId::ANS),
        pt(LandmarkId::Go),
        pt(LandmarkId::Gn),
    ) {
        (Some(pns), Some(ans), Some(go), Some(gn)) => Some(acute_line_angle(pns, ans, go, gn)),
        _ => None,
    };
    let ul_e = to_mm(
        match (
            pt(LandmarkId::UL),
            pt(LandmarkId::Prn),
            pt(LandmarkId::PogSoft),
        ) {
            (Some(ul), Some(prn), Some(pogs)) => signed_to_line(ul, prn, pogs, face_dir),
            _ => None,
        },
    );
    let ll_e = to_mm(
        match (
            pt(LandmarkId::LL),
            pt(LandmarkId::Prn),
            pt(LandmarkId::PogSoft),
        ) {
            (Some(ll), Some(prn), Some(pogs)) => signed_to_line(ll, prn, pogs, face_dir),
            _ => None,
        },
    );
    let nla = match (pt(LandmarkId::Prn), pt(LandmarkId::Sn), pt(LandmarkId::UL)) {
        (Some(prn), Some(sn), Some(ul)) => angle_at(prn, sn, ul),
        _ => None,
    };

    // Björk-Jarabak
    let saddle = match (pt(LandmarkId::N), pt(LandmarkId::S), pt(LandmarkId::Ar)) {
        (Some(n), Some(s), Some(ar)) => angle_at(n, s, ar),
        _ => None,
    };
    let artic = match (pt(LandmarkId::S), pt(LandmarkId::Ar), pt(LandmarkId::Go)) {
        (Some(s), Some(ar), Some(go)) => angle_at(s, ar, go),
        _ => None,
    };
    let gonial = match (pt(LandmarkId::Ar), pt(LandmarkId::Go), pt(LandmarkId::Me)) {
        (Some(ar), Some(go), Some(me)) => angle_at(ar, go, me),
        _ => None,
    };
    let bjork_sum = match (saddle, artic, gonial) {
        (Some(a), Some(b), Some(c)) => Some(a + b + c),
        _ => None,
    };

    // McNamara (1984)
    let n_perp_signed_mm = |p: [f64; 2]| -> Option<f64> {
        let po = pt(LandmarkId::Po)?;
        let or = pt(LandmarkId::Or)?;
        let n = pt(LandmarkId::N)?;
        let dx = or[0] - po[0];
        let dy = or[1] - po[1];
        let len = (dx * dx + dy * dy).sqrt();
        if len <= 1e-9 {
            return None;
        }
        // Unit vector along FH pointing anteriorly (Po -> Or)
        let ux = dx / len;
        let uy = dy / len;
        let px_proj = (p[0] - n[0]) * ux + (p[1] - n[1]) * uy;
        to_mm(Some(px_proj))
    };
    let a_n_perp = pt(LandmarkId::A).and_then(n_perp_signed_mm);
    let pog_n_perp = pt(LandmarkId::Pog).and_then(n_perp_signed_mm);
    let co_a = to_mm(match (pt(LandmarkId::Co), pt(LandmarkId::A)) {
        (Some(co), Some(a)) => Some(dist(co, a)),
        _ => None,
    });
    let co_gn = to_mm(match (pt(LandmarkId::Co), pt(LandmarkId::Gn)) {
        (Some(co), Some(gn)) => Some(dist(co, gn)),
        _ => None,
    });
    let max_mand_diff = co_gn.zip(co_a).map(|(g, a)| g - a);
    let ans_me = to_mm(match (pt(LandmarkId::ANS), pt(LandmarkId::Me)) {
        (Some(ans), Some(me)) => Some(dist(ans, me)),
        _ => None,
    });

    // Tweed (1954) & Wits Appraisal (Jacobson, 1975)
    let fma = r_mp;
    let impa = match (
        pt(LandmarkId::Go),
        pt(LandmarkId::Me),
        pt(LandmarkId::L1Root),
        pt(LandmarkId::L1Tip),
    ) {
        (Some(go), Some(me), Some(lr), Some(lt)) => angle_between_vectors(me, go, lr, lt),
        _ => None,
    };
    let fmia = fma.zip(impa).map(|(f, i)| 180.0 - f - i);
    let wits_ao_bo = match (
        pt(LandmarkId::A),
        pt(LandmarkId::B),
        pt(LandmarkId::U1Tip),
        pt(LandmarkId::L1Tip),
        pt(LandmarkId::U6),
    ) {
        (Some(a), Some(b), Some(u1), Some(l1), Some(u6)) => {
            let ant = [(u1[0] + l1[0]) * 0.5, (u1[1] + l1[1]) * 0.5];
            let dx = ant[0] - u6[0];
            let dy = ant[1] - u6[1];
            let len = (dx * dx + dy * dy).sqrt();
            if len > 1e-9 {
                let ux = dx / len;
                let uy = dy / len;
                let ao_minus_bo = (a[0] - b[0]) * ux + (a[1] - b[1]) * uy;
                to_mm(Some(ao_minus_bo))
            } else {
                None
            }
        }
        _ => None,
    };

    // Downs (1948) & Kim (1974 / 1978)
    let facial_angle = match (
        pt(LandmarkId::Po),
        pt(LandmarkId::Or),
        pt(LandmarkId::N),
        pt(LandmarkId::Pog),
    ) {
        (Some(po), Some(or), Some(n), Some(pog)) => angle_between_vectors(or, po, n, pog),
        _ => None,
    };
    let y_axis = match (
        pt(LandmarkId::Po),
        pt(LandmarkId::Or),
        pt(LandmarkId::S),
        pt(LandmarkId::Gn),
    ) {
        (Some(po), Some(or), Some(s), Some(gn)) => angle_between_vectors(po, or, s, gn),
        _ => None,
    };
    let pp_fh_signed = match (
        pt(LandmarkId::Po),
        pt(LandmarkId::Or),
        pt(LandmarkId::PNS),
        pt(LandmarkId::ANS),
    ) {
        (Some(po), Some(or), Some(pns), Some(ans)) => {
            let mag = acute_line_angle(po, or, pns, ans);
            let fh_dir_y = or[1] - po[1];
            let pp_dir_y = ans[1] - pns[1];
            let fh_len = (or[0] - po[0]).hypot(or[1] - po[1]);
            let pp_len = (ans[0] - pns[0]).hypot(ans[1] - pns[1]);
            if fh_len > 1e-9 && pp_len > 1e-9 {
                // Tipped down anteriorly relative to FH => positive (deep-bite tendency)
                let tip_down = (pp_dir_y / pp_len) >= (fh_dir_y / fh_len);
                Some(if tip_down { mag } else { -mag })
            } else {
                None
            }
        }
        _ => None,
    };
    let odi = match (
        pt(LandmarkId::A),
        pt(LandmarkId::B),
        pt(LandmarkId::Go),
        pt(LandmarkId::Me),
        pp_fh_signed,
    ) {
        (Some(a), Some(b), Some(go), Some(me), Some(pp_fh)) => {
            angle_between_vectors(a, b, go, me).map(|ab_mp| ab_mp + pp_fh)
        }
        _ => None,
    };
    let apdi = match (
        facial_angle,
        pt(LandmarkId::A),
        pt(LandmarkId::B),
        pt(LandmarkId::N),
        pt(LandmarkId::Pog),
        pp_fh_signed,
    ) {
        (Some(fa), Some(a), Some(b), Some(n), Some(pog), Some(pp_fh)) => {
            let mag = acute_line_angle(a, b, n, pog);
            let a_dist = signed_to_line(a, n, pog, face_dir).unwrap_or(0.0);
            let b_dist = signed_to_line(b, n, pog, face_dir).unwrap_or(0.0);
            // Class II (A anterior to B relative to N-Pog) => subtract; Class III => add
            let signed_ab_fp = if a_dist >= b_dist { -mag } else { mag };
            Some(fa + signed_ab_fp + pp_fh)
        }
        _ => None,
    };

    let metrics = vec![
        // Steiner
        metric_deg(
            CephPanel::Steiner,
            "SNA",
            sna,
            Some(CephNorm {
                mean: 81.6,
                sd: 3.6,
                label: "81,6 ± 3,6° CL",
            }),
        ),
        metric_deg(
            CephPanel::Steiner,
            "SNB",
            snb,
            Some(CephNorm {
                mean: 79.0,
                sd: 3.4,
                label: "79,0 ± 3,4° CL",
            }),
        ),
        metric_deg(
            CephPanel::Steiner,
            "ANB",
            anb,
            Some(CephNorm {
                mean: 2.7,
                sd: 1.9,
                label: "2,7 ± 1,9° CL",
            }),
        ),
        metric_deg(
            CephPanel::Steiner,
            "SN–GoGn",
            sn_gogn,
            Some(CephNorm {
                mean: 32.3,
                sd: 4.4,
                label: "32,3 ± 4,4° CL",
            }),
        ),
        metric_deg(
            CephPanel::Steiner,
            "U1–NA (°)",
            u1_na_ang,
            Some(CephNorm {
                mean: 22.0,
                sd: 2.0,
                label: "22 ± 2°",
            }),
        ),
        metric_mm(
            CephPanel::Steiner,
            "U1–NA (mm)",
            u1_na_mm,
            Some(CephNorm {
                mean: 4.0,
                sd: 2.0,
                label: "4 ± 2 mm",
            }),
        ),
        metric_deg(
            CephPanel::Steiner,
            "L1–NB (°)",
            l1_nb_ang,
            Some(CephNorm {
                mean: 25.0,
                sd: 2.0,
                label: "25 ± 2°",
            }),
        ),
        metric_mm(
            CephPanel::Steiner,
            "L1–NB (mm)",
            l1_nb_mm,
            Some(CephNorm {
                mean: 4.0,
                sd: 2.0,
                label: "4 ± 2 mm",
            }),
        ),
        metric_deg(
            CephPanel::Steiner,
            "Interincisal",
            interincisal,
            Some(CephNorm {
                mean: 131.0,
                sd: 6.0,
                label: "131 ± 6°",
            }),
        ),
        metric_mm(
            CephPanel::Steiner,
            "Pg–NB (mm)",
            pg_nb_mm,
            Some(CephNorm {
                mean: 4.0,
                sd: 3.0,
                label: "4 mm (1–4)",
            }),
        ),
        // Ricketts
        metric_mm(
            CephPanel::Ricketts,
            "Convexidad A–N-Pog",
            conv_mm,
            Some(CephNorm {
                mean: 2.0,
                sd: 2.0,
                label: "2 ± 2 mm (9 a.)",
            }),
        ),
        metric_deg(
            CephPanel::Ricketts,
            "Plano mandibular FH–GoMe",
            r_mp,
            Some(CephNorm {
                mean: 26.0,
                sd: 4.0,
                label: "26 ± 4° (9 a.)",
            }),
        ),
        metric_deg(
            CephPanel::Ricketts,
            "L1–A-Pog (°)",
            l1_apo_ang,
            Some(CephNorm {
                mean: 22.0,
                sd: 4.0,
                label: "22 ± 4°",
            }),
        ),
        metric_mm(
            CephPanel::Ricketts,
            "L1–A-Pog (mm)",
            l1_apo_mm,
            Some(CephNorm {
                mean: 3.8,
                sd: 1.8,
                label: "3,8 ± 1,8 mm CL",
            }),
        ),
        metric_deg(
            CephPanel::Ricketts,
            "U1–FH",
            u1_fh,
            Some(CephNorm {
                mean: 111.0,
                sd: 6.0,
                label: "111 ± 6°",
            }),
        ),
        metric_deg(
            CephPanel::Ricketts,
            "Interincisal",
            interincisal,
            Some(CephNorm {
                mean: 130.0,
                sd: 10.0,
                label: "130 ± 10°",
            }),
        ),
        metric_deg(
            CephPanel::Ricketts,
            "Eje facial (N–Ba / PT–Gn)",
            facial_axis,
            Some(CephNorm {
                mean: 90.7,
                sd: 3.8,
                label: "90,7 ± 3,8° CL",
            }),
        ),
        metric_deg(
            CephPanel::Ricketts,
            "Altura facial inf. (ANS–Xi–Pm)",
            lfh,
            Some(CephNorm {
                mean: 47.0,
                sd: 4.0,
                label: "47 ± 4°",
            }),
        ),
        metric_deg(
            CephPanel::Ricketts,
            "Arco mandibular (Pm–Xi–Co)",
            mand_arc,
            Some(CephNorm {
                mean: 26.0,
                sd: 4.0,
                label: "26 ± 4°",
            }),
        ),
        // Palatal & Soft Tissue
        metric_deg(
            CephPanel::PalatalAndSoftTissue,
            "U1–PP (ANS–PNS)",
            u1_pp,
            Some(CephNorm {
                mean: 112.9,
                sd: 4.4,
                label: "112,9 ± 4,4° CL",
            }),
        ),
        metric_deg(
            CephPanel::PalatalAndSoftTissue,
            "PP–GoGn (ángulo basal)",
            pp_gogn,
            None,
        ),
        metric_mm(
            CephPanel::PalatalAndSoftTissue,
            "Labio sup. – Línea E",
            ul_e,
            Some(CephNorm {
                mean: -4.0,
                sd: 2.0,
                label: "-4 ± 2 mm",
            }),
        ),
        metric_mm(
            CephPanel::PalatalAndSoftTissue,
            "Labio inf. – Línea E",
            ll_e,
            Some(CephNorm {
                mean: -2.0,
                sd: 2.0,
                label: "-2 ± 2 mm",
            }),
        ),
        metric_deg(
            CephPanel::PalatalAndSoftTissue,
            "Ángulo nasolabial",
            nla,
            None,
        ),
        // Björk-Jarabak
        metric_deg(
            CephPanel::BjorkJarabak,
            "Silla (N–S–Ar)",
            saddle,
            Some(CephNorm {
                mean: 123.0,
                sd: 5.0,
                label: "123 ± 5°",
            }),
        ),
        metric_deg(
            CephPanel::BjorkJarabak,
            "Articular (S–Ar–Go)",
            artic,
            Some(CephNorm {
                mean: 143.0,
                sd: 6.0,
                label: "143 ± 6°",
            }),
        ),
        metric_deg(
            CephPanel::BjorkJarabak,
            "Gonial (Ar–Go–Me)",
            gonial,
            Some(CephNorm {
                mean: 128.0,
                sd: 7.0,
                label: "128 ± 7°",
            }),
        ),
        metric_deg(
            CephPanel::BjorkJarabak,
            "Suma posterior (Björk)",
            bjork_sum,
            Some(CephNorm {
                mean: 396.0,
                sd: 6.0,
                label: "396 ± 6°",
            }),
        ),
        // McNamara (1984)
        metric_mm(
            CephPanel::McNamara,
            "A–N perp. (FH)",
            a_n_perp,
            Some(CephNorm {
                mean: 0.0,
                sd: 2.0,
                label: "0 ± 2 mm",
            }),
        ),
        metric_mm(
            CephPanel::McNamara,
            "Pog–N perp. (FH)",
            pog_n_perp,
            Some(CephNorm {
                mean: -2.0,
                sd: 4.0,
                label: "-2 ± 4 mm",
            }),
        ),
        metric_mm(CephPanel::McNamara, "Long. maxilar (Co–A)", co_a, None),
        metric_mm(CephPanel::McNamara, "Long. mandibular (Co–Gn)", co_gn, None),
        metric_mm(
            CephPanel::McNamara,
            "Diferencia max–mand (CoGn–CoA)",
            max_mand_diff,
            Some(CephNorm {
                mean: 25.0,
                sd: 5.0,
                label: "25 ± 5 mm (ad.)",
            }),
        ),
        metric_mm(
            CephPanel::McNamara,
            "Alt. facial ant. inf. (ANS–Me)",
            ans_me,
            Some(CephNorm {
                mean: 65.0,
                sd: 5.0,
                label: "65 ± 5 mm",
            }),
        ),
        // Tweed & Wits
        metric_deg(
            CephPanel::TweedAndWits,
            "FMA (FH–GoMe)",
            fma,
            Some(CephNorm {
                mean: 25.0,
                sd: 5.0,
                label: "25 ± 5°",
            }),
        ),
        metric_deg(
            CephPanel::TweedAndWits,
            "IMPA (L1–GoMe)",
            impa,
            Some(CephNorm {
                mean: 90.0,
                sd: 5.0,
                label: "90 ± 5°",
            }),
        ),
        metric_deg(
            CephPanel::TweedAndWits,
            "FMIA (180 − FMA − IMPA)",
            fmia,
            Some(CephNorm {
                mean: 65.0,
                sd: 5.0,
                label: "65 ± 5°",
            }),
        ),
        metric_mm(
            CephPanel::TweedAndWits,
            "Wits (AO–BO)",
            wits_ao_bo,
            Some(CephNorm {
                mean: 0.0,
                sd: 2.0,
                label: "0 ± 2 mm",
            }),
        ),
        // Downs & Kim
        metric_deg(
            CephPanel::DownsAndKim,
            "Ángulo facial (FH/N–Pog)",
            facial_angle,
            Some(CephNorm {
                mean: 87.8,
                sd: 3.6,
                label: "87,8 ± 3,6°",
            }),
        ),
        metric_deg(
            CephPanel::DownsAndKim,
            "Eje Y (FH/S–Gn)",
            y_axis,
            Some(CephNorm {
                mean: 59.4,
                sd: 3.8,
                label: "59,4 ± 3,8°",
            }),
        ),
        metric_deg(
            CephPanel::DownsAndKim,
            "ODI (Kim)",
            odi,
            Some(CephNorm {
                mean: 74.5,
                sd: 6.0,
                label: "74,5 ± 6,0°",
            }),
        ),
        metric_deg(
            CephPanel::DownsAndKim,
            "APDI (Kim)",
            apdi,
            Some(CephNorm {
                mean: 81.4,
                sd: 3.8,
                label: "81,4 ± 3,8°",
            }),
        ),
    ];

    CephReport { metrics }
}

fn metric_deg(
    panel: CephPanel,
    name: &'static str,
    value: Option<f64>,
    norm: Option<CephNorm>,
) -> CephMetric {
    CephMetric {
        panel,
        name,
        value,
        unit: "°",
        norm,
        requires_calibration: false,
    }
}

fn metric_mm(
    panel: CephPanel,
    name: &'static str,
    value: Option<f64>,
    norm: Option<CephNorm>,
) -> CephMetric {
    CephMetric {
        panel,
        name,
        value,
        unit: " mm",
        norm,
        requires_calibration: true,
    }
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

fn angle_at(a: [f64; 2], v: [f64; 2], c: [f64; 2]) -> Option<f64> {
    let v1 = [a[0] - v[0], a[1] - v[1]];
    let v2 = [c[0] - v[0], c[1] - v[1]];
    let d = (v1[0] * v1[0] + v1[1] * v1[1]).sqrt() * (v2[0] * v2[0] + v2[1] * v2[1]).sqrt();
    if d <= 1e-9 {
        return None;
    }
    let cos_theta = ((v1[0] * v2[0] + v1[1] * v2[1]) / d).clamp(-1.0, 1.0);
    Some(cos_theta.acos().to_degrees())
}

/// Computes the full `[0.0, 180.0]` angle in degrees between directed vectors `a0 -> a1` and `b0 -> b1`.
fn angle_between_vectors(a0: [f64; 2], a1: [f64; 2], b0: [f64; 2], b1: [f64; 2]) -> Option<f64> {
    let v1 = [a1[0] - a0[0], a1[1] - a0[1]];
    let v2 = [b1[0] - b0[0], b1[1] - b0[1]];
    let d = (v1[0] * v1[0] + v1[1] * v1[1]).sqrt() * (v2[0] * v2[0] + v2[1] * v2[1]).sqrt();
    if d <= 1e-9 {
        return None;
    }
    let cos_theta = ((v1[0] * v2[0] + v1[1] * v2[1]) / d).clamp(-1.0, 1.0);
    Some(cos_theta.acos().to_degrees())
}

/// Computes the signed inclination angle `(-180.0, 180.0]` of an incisor axis (`root -> tip`)
/// relative to a reference vector (`ref_from -> ref_to`) pointing in the same vertical direction
/// (downward `N -> A` for upper incisors; upward `B -> N` or `Pog -> A` for lower incisors).
/// Positive values indicate labial proclination; negative values indicate lingual retroclination.
fn signed_incisor_inclination(
    ref_from: [f64; 2],
    ref_to: [f64; 2],
    root: [f64; 2],
    tip: [f64; 2],
    face_dir: f64,
    is_lower: bool,
) -> Option<f64> {
    let v_ref = [ref_to[0] - ref_from[0], ref_to[1] - ref_from[1]];
    let v_inc = [tip[0] - root[0], tip[1] - root[1]];
    let d = (v_ref[0] * v_ref[0] + v_ref[1] * v_ref[1]).sqrt()
        * (v_inc[0] * v_inc[0] + v_inc[1] * v_inc[1]).sqrt();
    if d <= 1e-9 {
        return None;
    }
    let dot = v_ref[0] * v_inc[0] + v_ref[1] * v_inc[1];
    let cross = v_ref[0] * v_inc[1] - v_ref[1] * v_inc[0];
    let signed_cross = if is_lower {
        face_dir * cross
    } else {
        -face_dir * cross
    };
    Some(signed_cross.atan2(dot).to_degrees())
}

fn line_angle_deg(a: [f64; 2], b: [f64; 2]) -> f64 {
    (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees()
}

fn acute_line_angle(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> f64 {
    let mut diff = (line_angle_deg(a, b) - line_angle_deg(c, d)).abs() % 180.0;
    if diff > 90.0 {
        diff = 180.0 - diff;
    }
    diff
}

fn face_direction(points: &HashMap<LandmarkId, [f64; 2]>) -> f64 {
    if let (Some(prn), Some(n)) = (points.get(&LandmarkId::Prn), points.get(&LandmarkId::N)) {
        return if prn[0] < n[0] { -1.0 } else { 1.0 };
    }
    if let (Some(u1), Some(go)) = (points.get(&LandmarkId::U1Tip), points.get(&LandmarkId::Go)) {
        return if u1[0] < go[0] { -1.0 } else { 1.0 };
    }
    if let (Some(n), Some(s)) = (points.get(&LandmarkId::N), points.get(&LandmarkId::S)) {
        return if n[0] < s[0] { -1.0 } else { 1.0 };
    }
    if let (Some(ans), Some(pns)) = (points.get(&LandmarkId::ANS), points.get(&LandmarkId::PNS)) {
        return if ans[0] < pns[0] { -1.0 } else { 1.0 };
    }
    if let (Some(or), Some(po)) = (points.get(&LandmarkId::Or), points.get(&LandmarkId::Po)) {
        return if or[0] < po[0] { -1.0 } else { 1.0 };
    }
    1.0
}

fn signed_to_line(p: [f64; 2], a: [f64; 2], b: [f64; 2], face_dir: f64) -> Option<f64> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len <= 1e-9 {
        return None;
    }
    Some(-face_dir * (dx * (p[1] - a[1]) - dy * (p[0] - a[0])) / len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_steiner_and_ricketts_metrics() {
        let mut pts = HashMap::new();
        pts.insert(LandmarkId::S, [100.0, 100.0]);
        pts.insert(LandmarkId::N, [200.0, 100.0]);
        pts.insert(LandmarkId::A, [200.0, 160.0]);
        pts.insert(LandmarkId::B, [195.0, 210.0]);
        pts.insert(LandmarkId::Ba, [60.0, 140.0]);
        pts.insert(LandmarkId::PT, [110.0, 120.0]);
        pts.insert(LandmarkId::Gn, [190.0, 230.0]);

        let cal = CephCalibration {
            pixels_per_mm: 5.0,
            reference_mm: 10.0,
        };
        let report = evaluate_cephalometry(&pts, Some(cal));

        let sna = report
            .metrics
            .iter()
            .find(|m| m.name == "SNA")
            .and_then(|m| m.value);
        assert!(sna.is_some());
        assert!((sna.unwrap() - 90.0).abs() < 1e-6);

        let facial_axis = report
            .metrics
            .iter()
            .find(|m| m.name == "Eje facial (N–Ba / PT–Gn)")
            .and_then(|m| m.value);
        assert!(facial_axis.is_some());
    }

    #[test]
    fn computes_mcnamara_tweed_and_wits_mirror_invariant() {
        let mut pts = HashMap::new();
        pts.insert(LandmarkId::Po, [80.0, 120.0]);
        pts.insert(LandmarkId::Or, [180.0, 120.0]);
        pts.insert(LandmarkId::N, [180.0, 100.0]);
        pts.insert(LandmarkId::Co, [85.0, 130.0]);
        pts.insert(LandmarkId::A, [190.0, 160.0]);
        pts.insert(LandmarkId::B, [175.0, 210.0]);
        pts.insert(LandmarkId::Pog, [170.0, 235.0]);
        pts.insert(LandmarkId::Gn, [165.0, 240.0]);
        pts.insert(LandmarkId::ANS, [192.0, 155.0]);
        pts.insert(LandmarkId::PNS, [120.0, 155.0]);
        pts.insert(LandmarkId::Go, [95.0, 200.0]);
        pts.insert(LandmarkId::Me, [165.0, 235.0]);
        pts.insert(LandmarkId::U1Tip, [195.0, 190.0]);
        pts.insert(LandmarkId::L1Tip, [190.0, 190.0]);
        pts.insert(LandmarkId::L1Root, [178.0, 222.0]);
        pts.insert(LandmarkId::U6, [145.0, 190.0]);
        pts.insert(LandmarkId::S, [100.0, 100.0]);

        let cal = CephCalibration {
            pixels_per_mm: 5.0,
            reference_mm: 10.0,
        };
        let get = |r: &CephReport, name: &str| {
            r.metrics
                .iter()
                .find(|m| m.name == name)
                .and_then(|m| m.value)
                .unwrap()
        };

        let rep = evaluate_cephalometry(&pts, Some(cal));
        // A is 10 px (2 mm) anterior to N perp; Pog is 10 px (-2 mm) posterior
        assert!((get(&rep, "A–N perp. (FH)") - 2.0).abs() < 1e-6);
        assert!((get(&rep, "Pog–N perp. (FH)") + 2.0).abs() < 1e-6);
        // Tweed triangle closes to 180°
        let sum = get(&rep, "FMA (FH–GoMe)")
            + get(&rep, "IMPA (L1–GoMe)")
            + get(&rep, "FMIA (180 − FMA − IMPA)");
        assert!((sum - 180.0).abs() < 1e-6);
        // Class II: A anterior to B along occlusal plane => Wits > 0 (+3 mm)
        let wits_ii = get(&rep, "Wits (AO–BO)");
        assert!((wits_ii - 3.0).abs() < 1e-6);

        // Mirror horizontally across x=200 => Wits and Tweed remain invariant
        let mirrored: HashMap<LandmarkId, [f64; 2]> = pts
            .iter()
            .map(|(&k, &[x, y])| (k, [400.0 - x, y]))
            .collect();
        let rep_m = evaluate_cephalometry(&mirrored, Some(cal));
        assert!((get(&rep_m, "Wits (AO–BO)") - wits_ii).abs() < 1e-6);
        assert!((get(&rep_m, "A–N perp. (FH)") - 2.0).abs() < 1e-6);
        assert!((get(&rep_m, "IMPA (L1–GoMe)") - get(&rep, "IMPA (L1–GoMe)")).abs() < 1e-6);

        // Class III check: B anterior to A => Wits < 0
        pts.insert(LandmarkId::B, [205.0, 210.0]);
        let rep_iii = evaluate_cephalometry(&pts, Some(cal));
        assert!(get(&rep_iii, "Wits (AO–BO)") < 0.0);
    }

    #[test]
    fn panel_required_landmarks_cover_all_panel_metrics() {
        let cal = CephCalibration {
            pixels_per_mm: 5.0,
            reference_mm: 10.0,
        };
        for panel in CephPanel::ALL {
            let mut pts = HashMap::new();
            for (i, &id) in panel.required_landmarks().iter().enumerate() {
                let x = 80.0 + (i as f64) * 11.0;
                let y = 100.0 + ((i * 7) % 13) as f64 * 12.0;
                pts.insert(id, [x, y]);
            }
            let report = evaluate_cephalometry(&pts, Some(cal));
            for m in report.by_panel(panel) {
                assert!(
                    m.value.is_some(),
                    "panel {panel:?} missing metric '{}' with required_landmarks()",
                    m.name
                );
            }
        }
    }

    #[test]
    fn evaluates_all_four_custom_ceph_metric_kinds() {
        let mut pts = HashMap::new();
        pts.insert(LandmarkId::S, [100.0, 100.0]);
        pts.insert(LandmarkId::N, [200.0, 100.0]);
        pts.insert(LandmarkId::A, [200.0, 160.0]);
        pts.insert(LandmarkId::B, [200.0, 200.0]);
        pts.insert(LandmarkId::PNS, [100.0, 160.0]);
        pts.insert(LandmarkId::ANS, [200.0, 160.0]);
        let cal = Some(CephCalibration {
            pixels_per_mm: 5.0,
            reference_mm: 10.0,
        });

        let ang3 = CustomCephDef {
            name: "SNA custom".into(),
            kind: CustomMetricKind::Angle3Pt,
            landmarks: vec![LandmarkId::S, LandmarkId::N, LandmarkId::A],
            norm: Some((82.0, 2.0)),
        };
        assert!((evaluate_custom_metric(&ang3, &pts, cal).unwrap() - 90.0).abs() < 1e-6);

        let ang4 = CustomCephDef {
            name: "SN/PP".into(),
            kind: CustomMetricKind::Angle4Pt,
            landmarks: vec![
                LandmarkId::S,
                LandmarkId::N,
                LandmarkId::PNS,
                LandmarkId::ANS,
            ],
            norm: None,
        };
        assert!(evaluate_custom_metric(&ang4, &pts, cal).unwrap().abs() < 1e-6);

        let dline = CustomCephDef {
            name: "A to SN".into(),
            kind: CustomMetricKind::PointToLineMm,
            landmarks: vec![LandmarkId::A, LandmarkId::S, LandmarkId::N],
            norm: None,
        };
        assert!((evaluate_custom_metric(&dline, &pts, cal).unwrap().abs() - 12.0).abs() < 1e-6);
        assert!(evaluate_custom_metric(&dline, &pts, None).is_none());

        let dlin = CustomCephDef {
            name: "S-N mm".into(),
            kind: CustomMetricKind::DistanceMm,
            landmarks: vec![LandmarkId::S, LandmarkId::N],
            norm: Some((70.0, 3.0)),
        };
        assert!((evaluate_custom_metric(&dlin, &pts, cal).unwrap() - 20.0).abs() < 1e-6);
    }
}
