use orthocraft_ortho::{ArchDiscrepancyInput, BoltonDiagnosis, BoltonInput, CrowdingSeverity};

/// Golden test against Bolton (1958) textbook reference cases.
#[test]
fn golden_bolton_1958_reference_values() {
    // Classic harmonious dentition: Max 6 = 46.0 mm -> Ideal Mand 6 = 35.512 mm
    // Max 12 = 94.0 mm -> Ideal Mand 12 = 85.822 mm
    let harmonious = BoltonInput {
        upper_anterior_6_mm: 46.0,
        lower_anterior_6_mm: 35.5,
        upper_overall_12_mm: 94.0,
        lower_overall_12_mm: 85.8,
    }
    .evaluate();

    let ant = harmonious.anterior_6.unwrap();
    assert!((ant.ratio_percent - 77.1739).abs() < 0.01);
    assert_eq!(ant.diagnosis, BoltonDiagnosis::Normal);
    assert_eq!(ant.excess_mm, 0.0);

    let ov = harmonious.overall_12.unwrap();
    assert!((ov.ratio_percent - 91.2766).abs() < 0.01);
    assert_eq!(ov.diagnosis, BoltonDiagnosis::Normal);

    // Maxillary anterior excess: Max 6 = 50.0, Mand 6 = 35.0 -> 70.0%
    // Ideal Max 6 for 35.0 Mand = 35.0 / 0.772 = 45.3368 -> Max excess = 4.6632 mm
    let max_excess = BoltonInput {
        upper_anterior_6_mm: 50.0,
        lower_anterior_6_mm: 35.0,
        upper_overall_12_mm: 98.0,
        lower_overall_12_mm: 84.0, // 85.71% -> max overall excess
    }
    .evaluate();

    let ant_m = max_excess.anterior_6.unwrap();
    assert_eq!(ant_m.diagnosis, BoltonDiagnosis::MaxillaryExcess);
    assert!((ant_m.excess_mm - 4.663).abs() < 0.01);

    let ov_m = max_excess.overall_12.unwrap();
    assert_eq!(ov_m.diagnosis, BoltonDiagnosis::MaxillaryExcess);
    assert!((ov_m.excess_mm - (98.0 - 84.0 / 0.913)).abs() < 0.01);
}

#[test]
fn golden_arch_discrepancy_thresholds() {
    assert_eq!(
        ArchDiscrepancyInput {
            available_space_mm: 72.0,
            required_space_mm: 70.0
        }
        .evaluate()
        .severity,
        CrowdingSeverity::ExcessSpace
    );
    assert_eq!(
        ArchDiscrepancyInput {
            available_space_mm: 70.0,
            required_space_mm: 73.0
        }
        .evaluate()
        .severity,
        CrowdingSeverity::MildCrowding
    );
    assert_eq!(
        ArchDiscrepancyInput {
            available_space_mm: 65.0,
            required_space_mm: 70.5
        }
        .evaluate()
        .severity,
        CrowdingSeverity::ModerateCrowding
    );
    assert_eq!(
        ArchDiscrepancyInput {
            available_space_mm: 60.0,
            required_space_mm: 70.0
        }
        .evaluate()
        .severity,
        CrowdingSeverity::SevereCrowding
    );
}
