//! Traceable bibliographic citations for every clinical constant in `orthocraft-ortho`.

/// Bibliographic provenance record for a default orthodontic constant or threshold.
#[derive(Debug, Clone, Copy)]
pub struct ClinicalEvidence {
    pub parameter: &'static str,
    pub value: &'static str,
    pub citation: &'static str,
}

pub const BOLTON_ANTERIOR_EVIDENCE: ClinicalEvidence = ClinicalEvidence {
    parameter: "Bolton Anterior 6 Ratio",
    value: "77.2% ± 1.65%",
    citation: "Bolton WA. Angle Orthod. 1958;28(3):113-130.",
};

pub const BOLTON_OVERALL_EVIDENCE: ClinicalEvidence = ClinicalEvidence {
    parameter: "Bolton Overall 12 Ratio",
    value: "91.3% ± 1.91%",
    citation: "Bolton WA. Angle Orthod. 1958;28(3):113-130.",
};

pub const CROWDING_THRESHOLDS_EVIDENCE: ClinicalEvidence = ClinicalEvidence {
    parameter: "Arch Length Discrepancy Severity",
    value: "Balanced: [-1, +1] mm; Mild: [-4, -1) mm; Moderate: [-7, -4) mm; Severe: < -7 mm",
    citation: "Proffit WR, Fields HW, Larson B, Sarver DM. Contemporary Orthodontics (6th ed.). Elsevier; 2019.",
};

pub const ALL_ORTHO_EVIDENCE: &[ClinicalEvidence] = &[
    BOLTON_ANTERIOR_EVIDENCE,
    BOLTON_OVERALL_EVIDENCE,
    CROWDING_THRESHOLDS_EVIDENCE,
];
