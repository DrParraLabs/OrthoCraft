//! Traceable bibliographic citations for every cephalometric norm in `orthocraft-ceph`.

#[derive(Debug, Clone, Copy)]
pub struct CephEvidence {
    pub group: &'static str,
    pub citation: &'static str,
    pub notes: &'static str,
}

pub const WANG_2023_CL: CephEvidence = CephEvidence {
    group: "Chilean-Latin Norms (CL)",
    citation: "Wang, Quiroz, Velasco, Morales, Vicuna, Concha & Oyonarte. Int J Morphol. 2023;41(4):1020-1026.",
    notes: "n=72 Chilean Latino individuals, Class I normal occlusion, ages 10-20.",
};

pub const STEINER_1953_1959: CephEvidence = CephEvidence {
    group: "Steiner Classical Norms",
    citation: "Steiner CC. Am J Orthod. 1953;39(10):729-755; Angle Orthod. 1959;29(1):8-29.",
    notes: "Classical dental and skeletal reference norms.",
};

pub const RICKETTS_1960_1981: CephEvidence = CephEvidence {
    group: "Ricketts Norms",
    citation: "Ricketts RM. Am J Orthod. 1960;46(5):330-357; Angle Orthod. 1981;51(2):115-150.",
    notes: "Pediatric age-9 baseline norms for convexity & mandibular plane; age adjustment applies in adults.",
};

pub const BJORK_JARABAK_1972: CephEvidence = CephEvidence {
    group: "Bjork-Jarabak Polygon",
    citation: "Jarabak JR, Fizzell JA. Technique and Treatment with Light-Wire Edgewise Appliances (2nd ed.). Mosby; 1972.",
    notes: "Saddle (123±5), Articular (143±6), Gonial (128±7), Posterior Sum (396±6).",
};

pub const ALL_CEPH_EVIDENCE: &[CephEvidence] = &[
    WANG_2023_CL,
    STEINER_1953_1959,
    RICKETTS_1960_1981,
    BJORK_JARABAK_1972,
];
