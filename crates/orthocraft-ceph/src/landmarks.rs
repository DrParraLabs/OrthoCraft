/// Anatomical 2D cephalometric landmarks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LandmarkId {
    S,
    N,
    Or,
    Po,
    ANS,
    PNS,
    A,
    B,
    Pog,
    Gn,
    Me,
    Go,
    Ar,
    Co,
    Ba,
    Pm,
    U1Tip,
    U1Root,
    L1Tip,
    L1Root,
    UL,
    LL,
    PogSoft,
    Sn,
    Prn,
    PT,
    Xi,
    U6,
}

pub struct LandmarkInfo {
    pub id: LandmarkId,
    pub code: &'static str,
    pub name: &'static str,
    pub priority_manual: bool,
}

pub const ALL_LANDMARKS: &[LandmarkInfo] = &[
    // Priority manual landmarks first for quick clinician access
    LandmarkInfo {
        id: LandmarkId::PT,
        code: "PT",
        name: "Pterigoideo (Ricketts)",
        priority_manual: true,
    },
    LandmarkInfo {
        id: LandmarkId::Xi,
        code: "Xi",
        name: "Centro de rama (Ricketts)",
        priority_manual: true,
    },
    // Cranial base & maxilla
    LandmarkInfo {
        id: LandmarkId::S,
        code: "S",
        name: "Silla turca",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::N,
        code: "N",
        name: "Nasion",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::Or,
        code: "Or",
        name: "Orbital",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::Po,
        code: "Po",
        name: "Porion",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::Ba,
        code: "Ba",
        name: "Basion",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::ANS,
        code: "ANS",
        name: "Espina nasal anterior",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::PNS,
        code: "PNS",
        name: "Espina nasal posterior",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::A,
        code: "A",
        name: "Punto A (Subespinal)",
        priority_manual: false,
    },
    // Mandible
    LandmarkInfo {
        id: LandmarkId::B,
        code: "B",
        name: "Punto B (Supramental)",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::Pm,
        code: "Pm",
        name: "Suprapogonion (Pm)",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::Pog,
        code: "Pog",
        name: "Pogonion",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::Gn,
        code: "Gn",
        name: "Gnation",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::Me,
        code: "Me",
        name: "Menton",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::Go,
        code: "Go",
        name: "Gonion",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::Ar,
        code: "Ar",
        name: "Articular",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::Co,
        code: "Co",
        name: "Condilion",
        priority_manual: false,
    },
    // Dental
    LandmarkInfo {
        id: LandmarkId::U1Tip,
        code: "U1_tip",
        name: "Incisal incisivo sup.",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::U1Root,
        code: "U1_root",
        name: "Ápice incisivo sup.",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::L1Tip,
        code: "L1_tip",
        name: "Incisal incisivo inf.",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::L1Root,
        code: "L1_root",
        name: "Ápice incisivo inf.",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::U6,
        code: "U6",
        name: "Primer molar sup. (distal)",
        priority_manual: false,
    },
    // Soft tissue
    LandmarkInfo {
        id: LandmarkId::Prn,
        code: "Prn",
        name: "Pronasal",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::Sn,
        code: "Sn",
        name: "Subnasal",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::UL,
        code: "UL",
        name: "Labio superior",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::LL,
        code: "LL",
        name: "Labio inferior",
        priority_manual: false,
    },
    LandmarkInfo {
        id: LandmarkId::PogSoft,
        code: "Pog'",
        name: "Pogonion blando",
        priority_manual: false,
    },
];

impl LandmarkId {
    pub fn info(self) -> &'static LandmarkInfo {
        ALL_LANDMARKS
            .iter()
            .find(|l| l.id == self)
            .expect("all landmarks registered")
    }
}
