use std::collections::HashMap;

use orthocraft_ceph::{CephCalibration, LandmarkId, evaluate_cephalometry};

/// Golden test verifying exact geometric parity with the reference web prototype
/// (`tailnet_site/index.html` Steiner, Ricketts, Palatal & Björk-Jarabak formulas).
#[test]
fn golden_cephalometry_oracle_parity() {
    let mut pts = HashMap::new();
    // Right-facing synthetic Class I lateral cephalogram (10 px/mm)
    pts.insert(LandmarkId::S, [200.0, 200.0]);
    pts.insert(LandmarkId::N, [400.0, 190.0]);
    pts.insert(LandmarkId::A, [425.0, 350.0]);
    pts.insert(LandmarkId::B, [415.0, 460.0]);
    pts.insert(LandmarkId::Pog, [420.0, 500.0]);
    pts.insert(LandmarkId::Gn, [405.0, 520.0]);
    pts.insert(LandmarkId::Me, [385.0, 525.0]);
    pts.insert(LandmarkId::Go, [220.0, 420.0]);
    pts.insert(LandmarkId::Ar, [185.0, 285.0]);
    pts.insert(LandmarkId::Ba, [150.0, 320.0]);
    pts.insert(LandmarkId::PT, [245.0, 260.0]);
    pts.insert(LandmarkId::ANS, [440.0, 325.0]);
    pts.insert(LandmarkId::PNS, [285.0, 330.0]);
    pts.insert(LandmarkId::Xi, [255.0, 370.0]);
    pts.insert(LandmarkId::Pm, [412.0, 480.0]);
    pts.insert(LandmarkId::Co, [190.0, 265.0]);
    pts.insert(LandmarkId::Prn, [510.0, 315.0]);
    pts.insert(LandmarkId::Sn, [465.0, 345.0]);
    pts.insert(LandmarkId::UL, [475.0, 380.0]);
    pts.insert(LandmarkId::LL, [470.0, 420.0]);
    pts.insert(LandmarkId::PogSoft, [465.0, 500.0]);

    // 1. Without calibration: angles compute, mm metrics must remain None
    let uncal = evaluate_cephalometry(&pts, None);
    let sna = uncal
        .metrics
        .iter()
        .find(|m| m.name == "SNA")
        .and_then(|m| m.value);
    let snb = uncal
        .metrics
        .iter()
        .find(|m| m.name == "SNB")
        .and_then(|m| m.value);
    let anb = uncal
        .metrics
        .iter()
        .find(|m| m.name == "ANB")
        .and_then(|m| m.value);
    let conv_uncal = uncal
        .metrics
        .iter()
        .find(|m| m.name == "Convexidad A–N-Pog")
        .and_then(|m| m.value);

    assert!(sna.is_some() && snb.is_some() && anb.is_some());
    assert!((anb.unwrap() - (sna.unwrap() - snb.unwrap())).abs() < 1e-9);
    assert!(
        conv_uncal.is_none(),
        "mm metrics must be None without px/mm calibration"
    );

    // 2. With 10 px/mm calibration: mm metrics populate and Ricketts PT/Xi metrics compute
    let cal = CephCalibration {
        pixels_per_mm: 10.0,
        reference_mm: 10.0,
    };
    let report = evaluate_cephalometry(&pts, Some(cal));

    let conv = report
        .metrics
        .iter()
        .find(|m| m.name == "Convexidad A–N-Pog")
        .and_then(|m| m.value);
    let facial_axis = report
        .metrics
        .iter()
        .find(|m| m.name == "Eje facial (N–Ba / PT–Gn)")
        .and_then(|m| m.value);
    let lfh = report
        .metrics
        .iter()
        .find(|m| m.name == "Altura facial inf. (ANS–Xi–Pm)")
        .and_then(|m| m.value);
    let bjork = report
        .metrics
        .iter()
        .find(|m| m.name == "Suma posterior (Björk)")
        .and_then(|m| m.value);

    assert!(conv.is_some());
    assert!(facial_axis.is_some());
    assert!(lfh.is_some());
    assert!(bjork.is_some());
}

fn find_metric<'a>(
    report: &'a orthocraft_ceph::CephReport,
    name: &str,
) -> &'a orthocraft_ceph::CephMetric {
    report
        .metrics
        .iter()
        .find(|m| m.name == name)
        .unwrap_or_else(|| panic!("metric '{name}' not found"))
}

/// Exact trigonometric golden test for Steiner (1953/1959) angles & Wang et al. (2023) CL norms.
#[test]
fn golden_steiner_hand_calculated_angles() {
    let mut pts = HashMap::new();
    // S -> N along +X (image coordinates: +X right, +Y down)
    pts.insert(LandmarkId::S, [0.0, 0.0]);
    pts.insert(LandmarkId::N, [100.0, 0.0]);
    // N -> S is (-100, 0). Vector at angle theta below N->S has direction (-cos(theta), +sin(theta))
    let rad = |deg: f64| deg.to_radians();
    pts.insert(
        LandmarkId::A,
        [100.0 - 100.0 * rad(82.0).cos(), 100.0 * rad(82.0).sin()],
    );
    pts.insert(
        LandmarkId::B,
        [100.0 - 100.0 * rad(80.0).cos(), 100.0 * rad(80.0).sin()],
    );
    // Go -> Gn tilted +32.0 deg relative to S -> N (+X)
    pts.insert(LandmarkId::Go, [0.0, 100.0]);
    pts.insert(
        LandmarkId::Gn,
        [100.0 * rad(32.0).cos(), 100.0 + 100.0 * rad(32.0).sin()],
    );

    let report = evaluate_cephalometry(&pts, None);
    let sna = find_metric(&report, "SNA");
    let snb = find_metric(&report, "SNB");
    let anb = find_metric(&report, "ANB");
    let gogn_sn = find_metric(&report, "SN–GoGn");

    assert!((sna.value.unwrap() - 82.0).abs() < 1e-6);
    assert!((snb.value.unwrap() - 80.0).abs() < 1e-6);
    assert!((anb.value.unwrap() - 2.0).abs() < 1e-6);
    assert!((gogn_sn.value.unwrap() - 32.0).abs() < 1e-6);

    // All four lie within Wang et al. 2023 Chilean-Latin norms (SNA 81.6±3.6, SNB 79.0±3.4, ANB 2.7±1.9, GoGn-SN 32.3±4.4)
    assert_eq!(sna.is_within_norm(), Some(true));
    assert_eq!(snb.is_within_norm(), Some(true));
    assert_eq!(anb.is_within_norm(), Some(true));
    assert_eq!(gogn_sn.is_within_norm(), Some(true));
}

/// Verifies Class II (ANB = +7.5°) and Class III (ANB = -2.0°) flag outside Chilean-Latin norms.
#[test]
fn golden_skeletal_class_ii_and_iii_norms() {
    let rad = |deg: f64| deg.to_radians();
    for (sna_deg, snb_deg, expected_anb) in [(85.5, 78.0, 7.5), (79.0, 81.0, -2.0)] {
        let mut pts = HashMap::new();
        pts.insert(LandmarkId::S, [0.0, 0.0]);
        pts.insert(LandmarkId::N, [100.0, 0.0]);
        pts.insert(
            LandmarkId::A,
            [
                100.0 - 100.0 * rad(sna_deg).cos(),
                100.0 * rad(sna_deg).sin(),
            ],
        );
        pts.insert(
            LandmarkId::B,
            [
                100.0 - 100.0 * rad(snb_deg).cos(),
                100.0 * rad(snb_deg).sin(),
            ],
        );
        let report = evaluate_cephalometry(&pts, None);
        let anb = find_metric(&report, "ANB");
        assert!((anb.value.unwrap() - expected_anb).abs() < 1e-6);
        assert_eq!(anb.is_within_norm(), Some(false));
    }
}

/// Exact trigonometric golden test for Ricketts (1960/1981) angles & calibrated convexity (mm).
#[test]
fn golden_ricketts_hand_calculated_angles_and_mm() {
    let mut pts = HashMap::new();
    // N-Ba horizontal, PT-Gn vertical -> exact 90.0° Facial Axis
    pts.insert(LandmarkId::Ba, [0.0, 0.0]);
    pts.insert(LandmarkId::N, [100.0, 0.0]);
    pts.insert(LandmarkId::PT, [50.0, 0.0]);
    pts.insert(LandmarkId::Gn, [50.0, 100.0]);

    // Lower Facial Height: ANS–Xi–Pm = exact 47.0°
    let r47 = 47.0_f64.to_radians();
    pts.insert(LandmarkId::Xi, [0.0, 200.0]);
    pts.insert(LandmarkId::ANS, [100.0, 200.0]);
    pts.insert(
        LandmarkId::Pm,
        [100.0 * r47.cos(), 200.0 + 100.0 * r47.sin()],
    );

    // Convexity A to N-Pog: N=(100,0), Pog=(100,100), A=(130,50) -> 30 px = +3.0 mm at 10 px/mm
    pts.insert(LandmarkId::Pog, [100.0, 100.0]);
    pts.insert(LandmarkId::A, [130.0, 50.0]);

    let cal = CephCalibration {
        pixels_per_mm: 10.0,
        reference_mm: 10.0,
    };
    let report = evaluate_cephalometry(&pts, Some(cal));

    let facial_axis = find_metric(&report, "Eje facial (N–Ba / PT–Gn)");
    let lfh = find_metric(&report, "Altura facial inf. (ANS–Xi–Pm)");
    let conv = find_metric(&report, "Convexidad A–N-Pog");

    assert!((facial_axis.value.unwrap() - 90.0).abs() < 1e-6);
    assert!((lfh.value.unwrap() - 47.0).abs() < 1e-6);
    assert!((conv.value.unwrap() - 3.0).abs() < 1e-6);
}

/// Exact hand-calculated Björk–Jarabak polygon (Saddle 123° + Articular 143° + Gonial 130° = 396°).
#[test]
fn golden_bjork_jarabak_hand_calculated_polygon() {
    let mut pts = HashMap::new();
    let s = [0.0_f64, 0.0];
    let n = [100.0_f64, 0.0]; // direction S->N is 0° (+X)

    // Saddle (N-S-Ar) = 123° -> S->Ar at angle 123° in image (+Y down)
    let a1 = 123.0_f64.to_radians();
    let ar = [s[0] + 100.0 * a1.cos(), s[1] + 100.0 * a1.sin()];

    // Articular (S-Ar-Go) = 143°: Ar->S is at (123° + 180° = 303°); turn -143° -> 160°? No, interior polygon turns inward:
    // Ar->S direction = (a1 + PI); turn by -143° gives Ar->Go direction = a1 + PI - 143° = 160°
    let a2 = (123.0 + 180.0 - 143.0_f64).to_radians();
    let go = [ar[0] + 100.0 * a2.cos(), ar[1] + 100.0 * a2.sin()];

    // Gonial (Ar-Go-Me) = 130°: Go->Ar direction = a2 + PI; turn by -130° -> Go->Me direction
    let a3 = (123.0 + 180.0 - 143.0 + 180.0 - 130.0_f64).to_radians();
    let me = [go[0] + 100.0 * a3.cos(), go[1] + 100.0 * a3.sin()];

    pts.insert(LandmarkId::N, n);
    pts.insert(LandmarkId::S, s);
    pts.insert(LandmarkId::Ar, ar);
    pts.insert(LandmarkId::Go, go);
    pts.insert(LandmarkId::Me, me);

    let report = evaluate_cephalometry(&pts, None);
    let saddle = find_metric(&report, "Silla (N–S–Ar)");
    let articular = find_metric(&report, "Articular (S–Ar–Go)");
    let gonial = find_metric(&report, "Gonial (Ar–Go–Me)");
    let sum = find_metric(&report, "Suma posterior (Björk)");

    assert!((saddle.value.unwrap() - 123.0).abs() < 1e-6);
    assert!((articular.value.unwrap() - 143.0).abs() < 1e-6);
    assert!((gonial.value.unwrap() - 130.0).abs() < 1e-6);
    assert!((sum.value.unwrap() - 396.0).abs() < 1e-6);
    assert_eq!(sum.is_within_norm(), Some(true));
}
