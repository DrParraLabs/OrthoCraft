//! Bolton tooth-size discrepancy analysis (Anterior 6 and Overall 12).

pub const BOLTON_ANTERIOR_MEAN: f64 = 77.2;
pub const BOLTON_ANTERIOR_SD: f64 = 1.65;
pub const BOLTON_OVERALL_MEAN: f64 = 91.3;
pub const BOLTON_OVERALL_SD: f64 = 1.91;

/// Mesiodistal sums (in mm) for Bolton Anterior (6) and Overall (12).
#[derive(Debug, Clone, Copy, Default)]
pub struct BoltonInput {
    /// Sum of mesiodistal widths of maxillary 6 anterior teeth (13..23).
    pub upper_anterior_6_mm: f64,
    /// Sum of mesiodistal widths of mandibular 6 anterior teeth (33..43).
    pub lower_anterior_6_mm: f64,
    /// Sum of mesiodistal widths of maxillary 12 teeth (16..26).
    pub upper_overall_12_mm: f64,
    /// Sum of mesiodistal widths of mandibular 12 teeth (36..46).
    pub lower_overall_12_mm: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoltonDiagnosis {
    Normal,
    MandibularExcess,
    MaxillaryExcess,
}

impl BoltonDiagnosis {
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Dentro de norma (±1 DE)",
            Self::MandibularExcess => "Exceso mandibular",
            Self::MaxillaryExcess => "Exceso maxilar",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BoltonSectionResult {
    pub ratio_percent: f64,
    pub ideal_mean_percent: f64,
    pub diagnosis: BoltonDiagnosis,
    /// Excess tooth mass in mm on the affected arch (0.0 when within normal range).
    pub excess_mm: f64,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BoltonReport {
    pub anterior_6: Option<BoltonSectionResult>,
    pub overall_12: Option<BoltonSectionResult>,
}

impl BoltonInput {
    pub fn evaluate(self) -> BoltonReport {
        let anterior_6 = evaluate_section(
            self.upper_anterior_6_mm,
            self.lower_anterior_6_mm,
            BOLTON_ANTERIOR_MEAN,
            BOLTON_ANTERIOR_SD,
        );
        let overall_12 = evaluate_section(
            self.upper_overall_12_mm,
            self.lower_overall_12_mm,
            BOLTON_OVERALL_MEAN,
            BOLTON_OVERALL_SD,
        );
        BoltonReport {
            anterior_6,
            overall_12,
        }
    }
}

fn evaluate_section(
    upper_sum: f64,
    lower_sum: f64,
    ideal_mean: f64,
    sd: f64,
) -> Option<BoltonSectionResult> {
    if upper_sum <= 0.0 || lower_sum <= 0.0 {
        return None;
    }

    let ratio = (lower_sum / upper_sum) * 100.0;
    let ideal_factor = ideal_mean / 100.0;

    let (diagnosis, excess_mm) = if ratio > ideal_mean + sd {
        let excess = lower_sum - (upper_sum * ideal_factor);
        (BoltonDiagnosis::MandibularExcess, excess.max(0.0))
    } else if ratio < ideal_mean - sd {
        let excess = upper_sum - (lower_sum / ideal_factor);
        (BoltonDiagnosis::MaxillaryExcess, excess.max(0.0))
    } else {
        (BoltonDiagnosis::Normal, 0.0)
    };

    Some(BoltonSectionResult {
        ratio_percent: ratio,
        ideal_mean_percent: ideal_mean,
        diagnosis,
        excess_mm,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bolton_normal_case() {
        let input = BoltonInput {
            upper_anterior_6_mm: 46.0,
            lower_anterior_6_mm: 35.5,
            upper_overall_12_mm: 94.0,
            lower_overall_12_mm: 85.8,
        };
        let report = input.evaluate();
        let ant = report.anterior_6.expect("ant");
        assert_eq!(ant.diagnosis, BoltonDiagnosis::Normal);
        assert!((ant.ratio_percent - 77.1739).abs() < 0.01);

        let ov = report.overall_12.expect("overall");
        assert_eq!(ov.diagnosis, BoltonDiagnosis::Normal);
    }

    #[test]
    fn bolton_mandibular_excess_case() {
        let input = BoltonInput {
            upper_anterior_6_mm: 44.0,
            lower_anterior_6_mm: 38.0, // 86.36% -> mandibular excess
            upper_overall_12_mm: 0.0,
            lower_overall_12_mm: 0.0,
        };
        let report = input.evaluate();
        let ant = report.anterior_6.expect("ant");
        assert_eq!(ant.diagnosis, BoltonDiagnosis::MandibularExcess);
        // 38.0 - 44.0 * 0.772 = 4.032 mm
        assert!((ant.excess_mm - 4.032).abs() < 1e-2);
        assert!(report.overall_12.is_none());
    }
}
