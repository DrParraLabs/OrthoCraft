/// Transverse arch width measurements (in millimeters).
#[derive(Debug, Clone, Default)]
pub struct TransverseWidths {
    pub upper_intercanine_mm: Option<f64>,
    pub lower_intercanine_mm: Option<f64>,
    pub upper_intermolar_mm: Option<f64>,
    pub lower_intermolar_mm: Option<f64>,
}

impl TransverseWidths {
    /// Difference between upper and lower intercanine widths (mm).
    pub fn intercanine_diff_mm(&self) -> Option<f64> {
        Some(self.upper_intercanine_mm? - self.lower_intercanine_mm?)
    }

    /// Difference between upper and lower intermolar widths (mm).
    pub fn intermolar_diff_mm(&self) -> Option<f64> {
        Some(self.upper_intermolar_mm? - self.lower_intermolar_mm?)
    }
}

/// Input for arch length discrepancy (space analysis) in millimeters.
#[derive(Debug, Clone, Copy, Default)]
pub struct ArchDiscrepancyInput {
    pub available_space_mm: f64,
    pub required_space_mm: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrowdingSeverity {
    ExcessSpace,
    Balanced,
    MildCrowding,
    ModerateCrowding,
    SevereCrowding,
}

impl CrowdingSeverity {
    pub fn label(self) -> &'static str {
        match self {
            Self::ExcessSpace => "Exceso de espacio (diastemas)",
            Self::Balanced => "Normoespacio / equilibrado",
            Self::MildCrowding => "Apiñamiento leve",
            Self::ModerateCrowding => "Apiñamiento moderado",
            Self::SevereCrowding => "Apiñamiento severo",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ArchDiscrepancyResult {
    pub discrepancy_mm: f64,
    pub severity: CrowdingSeverity,
}

impl ArchDiscrepancyInput {
    pub fn evaluate(self) -> ArchDiscrepancyResult {
        let diff = self.available_space_mm - self.required_space_mm;
        let severity = if diff > 1.0 {
            CrowdingSeverity::ExcessSpace
        } else if diff >= -1.0 {
            CrowdingSeverity::Balanced
        } else if diff >= -4.0 {
            CrowdingSeverity::MildCrowding
        } else if diff >= -7.0 {
            CrowdingSeverity::ModerateCrowding
        } else {
            CrowdingSeverity::SevereCrowding
        };

        ArchDiscrepancyResult {
            discrepancy_mm: diff,
            severity,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arch_discrepancy_classifications() {
        let severe = ArchDiscrepancyInput {
            available_space_mm: 62.0,
            required_space_mm: 70.5,
        }
        .evaluate();
        assert!((severe.discrepancy_mm - (-8.5)).abs() < 1e-6);
        assert_eq!(severe.severity, CrowdingSeverity::SevereCrowding);

        let balanced = ArchDiscrepancyInput {
            available_space_mm: 70.0,
            required_space_mm: 70.4,
        }
        .evaluate();
        assert_eq!(balanced.severity, CrowdingSeverity::Balanced);
    }
}
