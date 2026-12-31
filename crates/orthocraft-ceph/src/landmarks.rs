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
    /// Normalized `[u, v]` coordinates (`0.0..=1.0`, facing right) on the 2D craniofacial schematic.
    pub schematic_uv: [f32; 2],
}

pub const ALL_LANDMARKS: &[LandmarkInfo] = &[
    // Priority manual landmarks first for quick clinician access
    LandmarkInfo {
        id: LandmarkId::PT,
        code: "PT",
        name: "Pterigoideo (Ricketts)",
        priority_manual: true,
        guide: "Borde posterosuperior de la fisura pterigomaxilar (intersección con el agujero redondo).",
        schematic_uv: [0.45, 0.46],
    },
    LandmarkInfo {
        id: LandmarkId::Xi,
        code: "Xi",
        name: "Centro de rama (Ricketts)",
        priority_manual: true,
        guide: "Centro geométrico de la rama mandibular (equidistante a los 4 bordes R1–R4).",
        schematic_uv: [0.36, 0.62],
    },
    // Cranial base & maxilla
    LandmarkInfo {
        id: LandmarkId::S,
        code: "S",
        name: "Silla turca",
        priority_manual: false,
        guide: "Centro geométrico de la fosa hipofisaria (silla turca).",
        schematic_uv: [0.38, 0.36],
    },
    LandmarkInfo {
        id: LandmarkId::N,
        code: "N",
        name: "Nasion",
        priority_manual: false,
        guide: "Punto más anterior de la sutura frontonasal en el plano medio.",
        schematic_uv: [0.74, 0.28],
    },
    LandmarkInfo {
        id: LandmarkId::Or,
        code: "Or",
        name: "Orbital",
        priority_manual: false,
        guide: "Punto más inferior del reborde orbitario inferior (promediar si es doble).",
        schematic_uv: [0.66, 0.39],
    },
    LandmarkInfo {
        id: LandmarkId::Po,
        code: "Po",
        name: "Porion",
        priority_manual: false,
        guide: "Punto más superior del conducto auditivo externo óseo.",
        schematic_uv: [0.20, 0.43],
    },
    LandmarkInfo {
        id: LandmarkId::Ba,
        code: "Ba",
        name: "Basion",
        priority_manual: false,
        guide: "Punto más posteroinferior del margen anterior del foramen magno.",
        schematic_uv: [0.23, 0.54],
    },
    LandmarkInfo {
        id: LandmarkId::ANS,
        code: "ANS",
        name: "Espina nasal anterior",
        priority_manual: false,
        guide: "Vértice más anterior de la espina nasal anterior del maxilar.",
        schematic_uv: [0.77, 0.56],
    },
    LandmarkInfo {
        id: LandmarkId::PNS,
        code: "PNS",
        name: "Espina nasal posterior",
        priority_manual: false,
        guide: "Extremo más posterior del paladar duro (intersección con la fisura pterigomaxilar).",
        schematic_uv: [0.47, 0.56],
    },
    LandmarkInfo {
        id: LandmarkId::A,
        code: "A",
        name: "Punto A (Subespinal)",
        priority_manual: false,
        guide: "Punto más profundo de la concavidad anterior maxilar entre ANS y el reborde alveolar.",
        schematic_uv: [0.74, 0.60],
    },
    // Mandible
    LandmarkInfo {
        id: LandmarkId::B,
        code: "B",
        name: "Punto B (Supramental)",
        priority_manual: false,
        guide: "Punto más profundo de la concavidad anterior de la sínfisis mandibular.",
        schematic_uv: [0.71, 0.77],
    },
    LandmarkInfo {
        id: LandmarkId::Pm,
        code: "Pm",
        name: "Suprapogonion (Pm)",
        priority_manual: false,
        guide: "Punto de inflexión en el borde anterior de la sínfisis (cambia de cóncavo a convexo).",
        schematic_uv: [0.72, 0.81],
    },
    LandmarkInfo {
        id: LandmarkId::Pog,
        code: "Pog",
        name: "Pogonion",
        priority_manual: false,
        guide: "Punto más anterior del contorno óseo de la sínfisis mandibular.",
        schematic_uv: [0.73, 0.85],
    },
    LandmarkInfo {
        id: LandmarkId::Gn,
        code: "Gn",
        name: "Gnation",
        priority_manual: false,
        guide: "Punto más anteroinferior del contorno de la sínfisis (entre Pog y Me).",
        schematic_uv: [0.71, 0.89],
    },
    LandmarkInfo {
        id: LandmarkId::Me,
        code: "Me",
        name: "Menton",
        priority_manual: false,
        guide: "Punto más inferior del contorno óseo de la sínfisis mandibular.",
        schematic_uv: [0.66, 0.90],
    },
    LandmarkInfo {
        id: LandmarkId::Go,
        code: "Go",
        name: "Gonion",
        priority_manual: false,
        guide: "Punto más posteroinferior del ángulo mandibular (bisectriz rama–cuerpo).",
        schematic_uv: [0.31, 0.74],
    },
    LandmarkInfo {
        id: LandmarkId::Ar,
        code: "Ar",
        name: "Articular",
        priority_manual: false,
        guide: "Intersección del borde posterior de la rama mandibular con la base craneal.",
        schematic_uv: [0.27, 0.51],
    },
    LandmarkInfo {
        id: LandmarkId::Co,
        code: "Co",
        name: "Condilion",
        priority_manual: false,
        guide: "Punto más posterosuperior de la cabeza del cóndilo mandibular.",
        schematic_uv: [0.28, 0.46],
    },
    // Dental
    LandmarkInfo {
        id: LandmarkId::U1Tip,
        code: "U1_tip",
        name: "Incisal incisivo sup.",
        priority_manual: false,
        guide: "Borde incisal del incisivo central superior más adelantado.",
        schematic_uv: [0.76, 0.68],
    },
    LandmarkInfo {
        id: LandmarkId::U1Root,
        code: "U1_root",
        name: "Ápice incisivo sup.",
        priority_manual: false,
        guide: "Extremo apical radicular del incisivo central superior.",
        schematic_uv: [0.69, 0.59],
    },
    LandmarkInfo {
        id: LandmarkId::L1Tip,
        code: "L1_tip",
        name: "Incisal incisivo inf.",
        priority_manual: false,
        guide: "Borde incisal del incisivo central inferior más adelantado.",
        schematic_uv: [0.74, 0.67],
    },
    LandmarkInfo {
        id: LandmarkId::L1Root,
        code: "L1_root",
        name: "Ápice incisivo inf.",
        priority_manual: false,
        guide: "Extremo apical radicular del incisivo central inferior.",
        schematic_uv: [0.68, 0.77],
    },
    LandmarkInfo {
        id: LandmarkId::U6,
        code: "U6",
        name: "Primer molar sup. (distal)",
        priority_manual: false,
        guide: "Cúspide / contacto distal del primer molar superior permanente (plano oclusal).",
        schematic_uv: [0.55, 0.64],
    },
    // Soft tissue
    LandmarkInfo {
        id: LandmarkId::Prn,
        code: "Prn",
        name: "Pronasal",
        priority_manual: false,
        guide: "Punto más anterior de la punta nasal en tejido blando.",
        schematic_uv: [0.90, 0.51],
    },
    LandmarkInfo {
        id: LandmarkId::Sn,
        code: "Sn",
        name: "Subnasal",
        priority_manual: false,
        guide: "Vértice de unión entre la base nasal (columela) y el labio superior.",
        schematic_uv: [0.82, 0.57],
    },
    LandmarkInfo {
        id: LandmarkId::UL,
        code: "UL",
        name: "Labio superior",
        priority_manual: false,
        guide: "Punto más anterior del perfil del labio superior en tejido blando.",
        schematic_uv: [0.85, 0.64],
    },
    LandmarkInfo {
        id: LandmarkId::LL,
        code: "LL",
        name: "Labio inferior",
        priority_manual: false,
        guide: "Punto más anterior del perfil del labio inferior en tejido blando.",
        schematic_uv: [0.83, 0.72],
    },
    LandmarkInfo {
        id: LandmarkId::PogSoft,
        code: "Pog'",
        name: "Pogonion blando",
        priority_manual: false,
        guide: "Punto más anterior del perfil blando del mentón.",
        schematic_uv: [0.81, 0.85],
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_landmarks_have_normalized_schematic_uv() {
        assert_eq!(ALL_LANDMARKS.len(), 28);
        for info in ALL_LANDMARKS {
            let [u, v] = info.schematic_uv;
            assert!(
                (0.05..=0.95).contains(&u) && (0.05..=0.95).contains(&v),
                "landmark {} out of bounds: {:?}",
                info.code,
                info.schematic_uv
            );
        }
    }
}
