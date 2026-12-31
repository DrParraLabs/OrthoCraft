//! Mixed dentition space prediction: Tanaka–Johnston (1974), Moyers (1988), and Nance leeway space (1947).

/// Probability percentile for Moyers (1988) prediction tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MoyersPercentile {
    P50,
    #[default]
    P75,
    P85,
}

impl MoyersPercentile {
    pub const ALL: [Self; 3] = [Self::P50, Self::P75, Self::P85];

    pub fn label(self) -> &'static str {
        match self {
            Self::P50 => "50%",
            Self::P75 => "75% (Recomendado)",
            Self::P85 => "85%",
        }
    }
}

/// Inputs for mixed-dentition analysis per quadrant.
#[derive(Debug, Clone, Copy)]
pub struct MixedDentitionInput {
    /// Sum of the 4 erupted mandibular permanent incisors (`32 + 31 + 41 + 42`) in mm.
    pub lower_incisors_sum_mm: f64,
    pub upper_available_quadrant_right_mm: Option<f64>,
    pub upper_available_quadrant_left_mm: Option<f64>,
    pub lower_available_quadrant_right_mm: Option<f64>,
    pub lower_available_quadrant_left_mm: Option<f64>,
    pub percentile: MoyersPercentile,
}

impl Default for MixedDentitionInput {
    fn default() -> Self {
        Self {
            lower_incisors_sum_mm: 22.0,
            upper_available_quadrant_right_mm: None,
            upper_available_quadrant_left_mm: None,
            lower_available_quadrant_right_mm: None,
            lower_available_quadrant_left_mm: None,
            percentile: MoyersPercentile::P75,
        }
    }
}

/// Predicted unerupted canine + premolar (`3+4+5`) widths per quadrant and Nance leeway space.
#[derive(Debug, Clone, Copy)]
pub struct MixedDentitionReport {
    pub tanaka_upper_per_quadrant_mm: f64,
    pub tanaka_lower_per_quadrant_mm: f64,
    pub moyers_upper_per_quadrant_mm: Option<f64>,
    pub moyers_lower_per_quadrant_mm: Option<f64>,
    pub leeway_upper_per_side_mm: f64,
    pub leeway_lower_per_side_mm: f64,
}

#[cfg(test)]
const MOYERS_TABLE_SUMS: [f64; 13] = [
    19.5, 20.0, 20.5, 21.0, 21.5, 22.0, 22.5, 23.0, 23.5, 24.0, 24.5, 25.0, 25.5,
];

// Moyers (1988) combined-sex 50th percentile values (mm per quadrant, 3+4+5)
const MOYERS_UPPER_P50: [f64; 13] = [
    20.3, 20.5, 20.8, 21.0, 21.3, 21.5, 21.8, 22.0, 22.3, 22.5, 22.8, 23.0, 23.3,
];
const MOYERS_LOWER_P50: [f64; 13] = [
    19.7, 20.0, 20.3, 20.6, 20.9, 21.2, 21.5, 21.8, 22.1, 22.4, 22.7, 23.0, 23.3,
];

fn interp_moyers(sum_mm: f64, base: &[f64; 13], offset: f64) -> Option<f64> {
    if !sum_mm.is_finite() || !(19.5..=25.5).contains(&sum_mm) {
        return None;
    }
    let pos = (sum_mm - 19.5) / 0.5;
    let i0 = (pos.floor() as usize).min(12);
    let i1 = (i0 + 1).min(12);
    let t = pos - i0 as f64;
    Some(base[i0] + (base[i1] - base[i0]) * t + offset)
}

impl MixedDentitionInput {
    pub fn evaluate(&self) -> MixedDentitionReport {
        let sum = self.lower_incisors_sum_mm.max(0.0);
        let (upper_off, lower_off) = match self.percentile {
            MoyersPercentile::P50 => (0.0, 0.0),
            MoyersPercentile::P75 => (0.8, 0.9),
            MoyersPercentile::P85 => (1.2, 1.3),
        };
        MixedDentitionReport {
            // Tanaka & Johnston (1974)
            tanaka_upper_per_quadrant_mm: sum * 0.5 + 11.0,
            tanaka_lower_per_quadrant_mm: sum * 0.5 + 10.5,
            // Moyers (1988) combined-sex tables (strictly within 19.5..=25.5 mm)
            moyers_upper_per_quadrant_mm: interp_moyers(sum, &MOYERS_UPPER_P50, upper_off),
            moyers_lower_per_quadrant_mm: interp_moyers(sum, &MOYERS_LOWER_P50, lower_off),
            // Nance (1947) mean leeway space per side
            leeway_upper_per_side_mm: 0.9,
            leeway_lower_per_side_mm: 1.7,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tanaka_johnston_and_moyers_reference_values() {
        let input = MixedDentitionInput {
            lower_incisors_sum_mm: 22.0,
            percentile: MoyersPercentile::P75,
            ..Default::default()
        };
        let rep = input.evaluate();
        assert!((rep.tanaka_upper_per_quadrant_mm - 22.0).abs() < 1e-6);
        assert!((rep.tanaka_lower_per_quadrant_mm - 21.5).abs() < 1e-6);
        assert!((rep.moyers_upper_per_quadrant_mm.unwrap() - 22.3).abs() < 1e-6);
        assert!((rep.moyers_lower_per_quadrant_mm.unwrap() - 22.1).abs() < 1e-6);
        assert!((rep.leeway_upper_per_side_mm - 0.9).abs() < 1e-6);
        assert!((rep.leeway_lower_per_side_mm - 1.7).abs() < 1e-6);
    }

    #[test]
    fn moyers_bounds_and_percentile_monotonicity() {
        let low = MixedDentitionInput {
            lower_incisors_sum_mm: 18.0,
            ..Default::default()
        }
        .evaluate();
        let high = MixedDentitionInput {
            lower_incisors_sum_mm: 27.0,
            ..Default::default()
        }
        .evaluate();
        assert!(low.moyers_upper_per_quadrant_mm.is_none());
        assert!(high.moyers_lower_per_quadrant_mm.is_none());

        let r50 = MixedDentitionInput {
            lower_incisors_sum_mm: 23.25,
            percentile: MoyersPercentile::P50,
            ..Default::default()
        }
        .evaluate();
        let r75 = MixedDentitionInput {
            lower_incisors_sum_mm: 23.25,
            percentile: MoyersPercentile::P75,
            ..Default::default()
        }
        .evaluate();
        let r85 = MixedDentitionInput {
            lower_incisors_sum_mm: 23.25,
            percentile: MoyersPercentile::P85,
            ..Default::default()
        }
        .evaluate();
        assert!(
            r50.moyers_upper_per_quadrant_mm.unwrap() < r75.moyers_upper_per_quadrant_mm.unwrap()
        );
        assert!(
            r75.moyers_upper_per_quadrant_mm.unwrap() < r85.moyers_upper_per_quadrant_mm.unwrap()
        );
        assert!(MOYERS_TABLE_SUMS.len() == 13);
    }
}
