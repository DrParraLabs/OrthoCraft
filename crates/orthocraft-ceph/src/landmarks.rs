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
    pub guide: &'static str,
}

pub const ALL_LANDMARKS: &[LandmarkInfo] = &[
    // Priority manual landmarks first for quick clinician access
    LandmarkInfo {
        id: LandmarkId::PT,
        code: "PT",
        name: "Pterigoideo (Ricketts)",
        priority_manual: true,
        guide: "Borde posterosuperior de la fisura pterigomaxilar (intersección con el agujero redondo).",
    },
    LandmarkInfo {
        id: LandmarkId::Xi,
        code: "Xi",
        name: "Centro de rama (Ricketts)",
        priority_manual: true,
        guide: "Centro geométrico de la rama mandibular (equidistante a los 4 bordes R1–R4).",
    },
    // Cranial base & maxilla
    LandmarkInfo {
        id: LandmarkId::S,
        code: "S",
        name: "Silla turca",
        priority_manual: false,
        guide: "Centro geométrico de la fosa hipofisaria (silla turca).",
    },
    LandmarkInfo {
        id: LandmarkId::N,
        code: "N",
        name: "Nasion",
        priority_manual: false,
        guide: "Punto más anterior de la sutura frontonasal en el plano medio.",
    },
    LandmarkInfo {
        id: LandmarkId::Or,
        code: "Or",
        name: "Orbital",
        priority_manual: false,
        guide: "Punto más inferior del reborde orbitario inferior (promediar si es doble).",
    },
    LandmarkInfo {
        id: LandmarkId::Po,
        code: "Po",
        name: "Porion",
        priority_manual: false,
        guide: "Punto más superior del conducto auditivo externo óseo.",
    },
    LandmarkInfo {
        id: LandmarkId::Ba,
        code: "Ba",
        name: "Basion",
        priority_manual: false,
        guide: "Punto más posteroinferior del margen anterior del foramen magno.",
    },
    LandmarkInfo {
        id: LandmarkId::ANS,
        code: "ANS",
        name: "Espina nasal anterior",
        priority_manual: false,
        guide: "Vértice más anterior de la espina nasal anterior del maxilar.",
    },
    LandmarkInfo {
        id: LandmarkId::PNS,
        code: "PNS",
        name: "Espina nasal posterior",
        priority_manual: false,
        guide: "Extremo más posterior del paladar duro (intersección con la fisura pterigomaxilar).",
    },
    LandmarkInfo {
        id: LandmarkId::A,
        code: "A",
        name: "Punto A (Subespinal)",
        priority_manual: false,
        guide: "Punto más profundo de la concavidad anterior maxilar entre ANS y el reborde alveolar.",
    },
    // Mandible
    LandmarkInfo {
        id: LandmarkId::B,
        code: "B",
        name: "Punto B (Supramental)",
        priority_manual: false,
        guide: "Punto más profundo de la concavidad anterior de la sínfisis mandibular.",
    },
    LandmarkInfo {
        id: LandmarkId::Pm,
        code: "Pm",
        name: "Suprapogonion (Pm)",
        priority_manual: false,
        guide: "Punto de inflexión en el borde anterior de la sínfisis (cambia de cóncavo a convexo).",
    },
    LandmarkInfo {
        id: LandmarkId::Pog,
        code: "Pog",
        name: "Pogonion",
        priority_manual: false,
        guide: "Punto más anterior del contorno óseo de la sínfisis mandibular.",
    },
    LandmarkInfo {
        id: LandmarkId::Gn,
        code: "Gn",
        name: "Gnation",
        priority_manual: false,
        guide: "Punto más anteroinferior del contorno de la sínfisis (entre Pog y Me).",
    },
    LandmarkInfo {
        id: LandmarkId::Me,
        code: "Me",
        name: "Menton",
        priority_manual: false,
        guide: "Punto más inferior del contorno óseo de la sínfisis mandibular.",
    },
    LandmarkInfo {
        id: LandmarkId::Go,
        code: "Go",
        name: "Gonion",
        priority_manual: false,
        guide: "Punto más posteroinferior del ángulo mandibular (bisectriz rama–cuerpo).",
    },
    LandmarkInfo {
        id: LandmarkId::Ar,
        code: "Ar",
        name: "Articular",
        priority_manual: false,
        guide: "Intersección del borde posterior de la rama mandibular con la base craneal.",
    },
    LandmarkInfo {
        id: LandmarkId::Co,
        code: "Co",
        name: "Condilion",
        priority_manual: false,
        guide: "Punto más posterosuperior de la cabeza del cóndilo mandibular.",
    },
    // Dental
    LandmarkInfo {
        id: LandmarkId::U1Tip,
        code: "U1_tip",
        name: "Incisal incisivo sup.",
        priority_manual: false,
        guide: "Borde incisal del incisivo central superior más adelantado.",
    },
    LandmarkInfo {
        id: LandmarkId::U1Root,
        code: "U1_root",
        name: "Ápice incisivo sup.",
        priority_manual: false,
        guide: "Extremo apical radicular del incisivo central superior.",
    },
    LandmarkInfo {
        id: LandmarkId::L1Tip,
        code: "L1_tip",
        name: "Incisal incisivo inf.",
        priority_manual: false,
        guide: "Borde incisal del incisivo central inferior más adelantado.",
    },
    LandmarkInfo {
        id: LandmarkId::L1Root,
        code: "L1_root",
        name: "Ápice incisivo inf.",
        priority_manual: false,
        guide: "Extremo apical radicular del incisivo central inferior.",
    },
    LandmarkInfo {
        id: LandmarkId::U6,
        code: "U6",
        name: "Primer molar sup. (distal)",
        priority_manual: false,
        guide: "Cúspide / contacto distal del primer molar superior permanente (plano oclusal).",
    },
    // Soft tissue
    LandmarkInfo {
        id: LandmarkId::Prn,
        code: "Prn",
        name: "Pronasal",
        priority_manual: false,
        guide: "Punto más anterior de la punta nasal en tejido blando.",
    },
    LandmarkInfo {
        id: LandmarkId::Sn,
        code: "Sn",
        name: "Subnasal",
        priority_manual: false,
        guide: "Vértice de unión entre la base nasal (columela) y el labio superior.",
    },
    LandmarkInfo {
        id: LandmarkId::UL,
        code: "UL",
        name: "Labio superior",
        priority_manual: false,
        guide: "Punto más anterior del perfil del labio superior en tejido blando.",
    },
    LandmarkInfo {
        id: LandmarkId::LL,
        code: "LL",
        name: "Labio inferior",
        priority_manual: false,
        guide: "Punto más anterior del perfil del labio inferior en tejido blando.",
    },
    LandmarkInfo {
        id: LandmarkId::PogSoft,
        code: "Pog'",
        name: "Pogonion blando",
        priority_manual: false,
        guide: "Punto más anterior del perfil blando del mentón.",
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
