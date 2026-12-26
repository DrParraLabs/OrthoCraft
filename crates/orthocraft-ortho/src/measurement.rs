/// A 3D point-to-point distance measurement on the dental models (in mm).
#[derive(Debug, Clone)]
pub struct PointMeasurement {
    pub id: usize,
    pub label: String,
    pub start: [f64; 3],
    pub end: [f64; 3],
}

impl PointMeasurement {
    pub fn distance_mm(&self) -> f64 {
        let dx = self.end[0] - self.start[0];
        let dy = self.end[1] - self.start[1];
        let dz = self.end[2] - self.start[2];
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    pub fn midpoint(&self) -> [f64; 3] {
        [
            (self.start[0] + self.end[0]) * 0.5,
            (self.start[1] + self.end[1]) * 0.5,
            (self.start[2] + self.end[2]) * 0.5,
        ]
    }
}

/// Orthodontic fields that can be linked directly to a 3D measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasurementLinkTarget {
    UpperIntercanine,
    LowerIntercanine,
    UpperIntermolar,
    LowerIntermolar,
    UpperAvailableSpace,
    LowerAvailableSpace,
}

impl MeasurementLinkTarget {
    pub fn label(self) -> &'static str {
        match self {
            Self::UpperIntercanine => "Intercanina Superior",
            Self::LowerIntercanine => "Intercanina Inferior",
            Self::UpperIntermolar => "Intermolar Superior",
            Self::LowerIntermolar => "Intermolar Inferior",
            Self::UpperAvailableSpace => "Espacio Disp. Superior",
            Self::LowerAvailableSpace => "Espacio Disp. Inferior",
        }
    }
}
