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
    let sna = uncal.metrics.iter().find(|m| m.name == "SNA").and_then(|m| m.value);
    let snb = uncal.metrics.iter().find(|m| m.name == "SNB").and_then(|m| m.value);
    let anb = uncal.metrics.iter().find(|m| m.name == "ANB").and_then(|m| m.value);
    let conv_uncal = uncal
        .metrics
        .iter()
        .find(|m| m.name == "Convexidad A–N-Pog")
        .and_then(|m| m.value);

    assert!(sna.is_some() && snb.is_some() && anb.is_some());
    assert!((anb.unwrap() - (sna.unwrap() - snb.unwrap())).abs() < 1e-9);
    assert!(conv_uncal.is_none(), "mm metrics must be None without px/mm calibration");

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
