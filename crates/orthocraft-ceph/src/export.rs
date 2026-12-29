use crate::CephCalibration;
use crate::analysis::{CephPanel, CephReport};

/// Exports a clean Markdown clinical report for the cephalometric session.
pub fn export_markdown(report: &CephReport, calibration: Option<CephCalibration>) -> String {
    let mut out = String::from("# Informe Cefalométrico — OrthoCraft\n\n");
    out.push_str("> Procesamiento 100% local en memoria. Normas **CL**: Wang et al. (2023; muestra chileno-latina, 10–20 años). Resto: normas clásicas.\n\n");

    match calibration {
        Some(cal) => out.push_str(&format!(
            "- **Escala calibrada**: {:.2} px/mm (regla de {:.1} mm)\n\n",
            cal.pixels_per_mm, cal.reference_mm
        )),
        None => {
            out.push_str("- **Escala**: Sin calibrar (solo ángulos; distancias en mm omitidas)\n\n")
        }
    }

    for panel in [
        CephPanel::Steiner,
        CephPanel::Ricketts,
        CephPanel::PalatalAndSoftTissue,
        CephPanel::BjorkJarabak,
    ] {
        out.push_str(&format!("## {}\n\n", panel.title()));
        out.push_str("| Medida | Valor | Norma |\n|---|---|---|\n");
        for m in report.by_panel(panel) {
            let val_str = m
                .value
                .map_or_else(|| "—".to_string(), |v| format!("{v:.1}{}", m.unit));
            let norm_str = m.norm.map_or("referencia", |n| n.label);
            out.push_str(&format!("| {} | {} | {} |\n", m.name, val_str, norm_str));
        }
        out.push('\n');
    }

    out
}

/// Generates a minimal, valid single-page PDF 1.4 clinical report in memory.
pub fn export_pdf_bytes(report: &CephReport, calibration: Option<CephCalibration>) -> Vec<u8> {
    let mut lines = Vec::new();
    lines.push("OrthoCraft - Informe Cefalometrico (100% Local)".to_string());
    lines.push("Normas CL: Wang et al. (2023) | Clasicas: Steiner / Ricketts".to_string());
    match calibration {
        Some(cal) => lines.push(format!(
            "Escala: {:.2} px/mm (regla {:.1} mm)",
            cal.pixels_per_mm, cal.reference_mm
        )),
        None => lines.push("Escala: Sin calibrar (solo angulos)".to_string()),
    }
    lines.push(String::new());

    for panel in [
        CephPanel::Steiner,
        CephPanel::Ricketts,
        CephPanel::PalatalAndSoftTissue,
        CephPanel::BjorkJarabak,
    ] {
        lines.push(format!("=== {} ===", ascii_sanitize(panel.title())));
        for m in report.by_panel(panel) {
            let val_str = m.value.map_or_else(
                || "-".to_string(),
                |v| format!("{v:.1}{}", ascii_sanitize(m.unit)),
            );
            let norm_str = m
                .norm
                .map_or("referencia".to_string(), |n| ascii_sanitize(n.label));
            lines.push(format!(
                "{:<34} {:>10}   [{}]",
                ascii_sanitize(m.name),
                val_str,
                norm_str
            ));
        }
        lines.push(String::new());
    }

    build_simple_pdf(&lines)
}

fn ascii_sanitize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'á' | 'Á' => out.push('a'),
            'é' | 'É' => out.push('e'),
            'í' | 'Í' => out.push('i'),
            'ó' | 'Ó' => out.push('o'),
            'ú' | 'Ú' => out.push('u'),
            'ñ' | 'Ñ' => out.push('n'),
            'ö' | 'Ö' => out.push('o'),
            '±' => out.push_str("+/-"),
            '°' => out.push_str(" deg"),
            '–' | '—' => out.push('-'),
            c if c.is_ascii() => out.push(c),
            _ => out.push(' '),
        }
    }
    out
}

fn build_simple_pdf(lines: &[String]) -> Vec<u8> {
    let mut stream = String::from("BT\n/F1 9.5 Tf\n48 760 Td\n13 TL\n");
    for line in lines.iter().take(52) {
        let escaped = line
            .replace('\\', "\\\\")
            .replace('(', "\\(")
            .replace(')', "\\)");
        stream.push_str(&format!("({escaped}) Tj T*\n"));
    }
    stream.push_str("ET\n");

    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");

    let mut offsets = Vec::new();
    let push_obj = |pdf: &mut Vec<u8>, offsets: &mut Vec<usize>, id: usize, body: &str| {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{id} 0 obj\n{body}\nendobj\n").as_bytes());
    };

    push_obj(
        &mut pdf,
        &mut offsets,
        1,
        "<< /Type /Catalog /Pages 2 0 R >>",
    );
    push_obj(
        &mut pdf,
        &mut offsets,
        2,
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    );
    push_obj(
        &mut pdf,
        &mut offsets,
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
    );
    push_obj(
        &mut pdf,
        &mut offsets,
        4,
        &format!("<< /Length {} >>\nstream\n{stream}endstream", stream.len()),
    );
    push_obj(
        &mut pdf,
        &mut offsets,
        5,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>",
    );

    let xref_pos = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes(),
    );
    for off in offsets {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
            6
        )
        .as_bytes(),
    );
    pdf
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::evaluate_cephalometry;
    use std::collections::HashMap;

    #[test]
    fn exports_markdown_and_pdf() {
        let report = evaluate_cephalometry(&HashMap::new(), None);
        let md = export_markdown(&report, None);
        assert!(md.contains("Wang et al. (2023"));
        let pdf = export_pdf_bytes(&report, None);
        assert!(pdf.starts_with(b"%PDF-1.4"));
    }
}
