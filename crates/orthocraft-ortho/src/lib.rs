//! `orthocraft-ortho` — Pure orthodontic analysis & clinical calculations.
//!
//! No UI or rendering dependencies; designed for deterministic, testable
//! clinical computations (Bolton ratios, arch discrepancy, transverse widths).

pub mod arch_analysis;
pub mod bolton;
pub mod evidence;
pub mod measurement;
pub mod mixed_dentition;

pub use arch_analysis::{
    ArchDiscrepancyInput, ArchDiscrepancyResult, CrowdingSeverity, TransverseWidths,
};
pub use bolton::{BoltonDiagnosis, BoltonInput, BoltonReport, BoltonSectionResult};
pub use evidence::{ALL_ORTHO_EVIDENCE, ClinicalEvidence};
pub use measurement::{MeasurementLinkTarget, PointMeasurement};
pub use mixed_dentition::{MixedDentitionInput, MixedDentitionReport, MoyersPercentile};
