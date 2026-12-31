use crate::CephCalibration;
use crate::analysis::{CephPanel, CephReport};

/// Evaluated custom cephalometric row `(name, value, unit, optional (mean, sd) norm)`.
pub type CustomMetricRow = (String, Option<f64>, &'static str, Option<(f64, f64)>);

/// Optional clinic and patient letterhead printed on exported Markdown/PDF reports.
#[derive(Debug, Clone, Default)]
pub struct CephReportHeader {
    pub clinic_name: String,
    pub doctor_name: String,
    pub patient_name: String,
    pub visit_label: String,
    pub date_iso: String,
    pub custom_metrics: Vec<CustomMetricRow>,
}

impl CephReportHeader {
    pub fn has_any(&self) -> bool {
        !self.clinic_name.trim().is_empty()
            || !self.doctor_name.trim().is_empty()
            || !self.patient_name.trim().is_empty()
            || !self.visit_label.trim().is_empty()
            || !self.date_iso.trim().is_empty()
    }
}

/// Exports a clean Markdown clinical report for the cephalometric session.
pub fn export_markdown(report: &CephReport, calibration: Option<CephCalibration>) -> String {
    export_markdown_with_header(report, calibration, None)
}

/// Exports a Markdown clinical report with optional clinic, doctor, and patient letterhead.
pub fn export_markdown_with_header(
    report: &CephReport,
    calibration: Option<CephCalibration>,
    header: Option<&CephReportHeader>,
) -> String {
    let mut out = String::from("# Informe Cefalométrico — OrthoCraft\n\n");
    if let Some(h) = header.filter(|h| h.has_any()) {
        if !h.clinic_name.trim().is_empty() {
            out.push_str(&format!("- **Clínica**: {}\n", h.clinic_name.trim()));
        }
        if !h.doctor_name.trim().is_empty() {
            out.push_str(&format!("- **Profesional**: {}\n", h.doctor_name.trim()));
        }
        if !h.patient_name.trim().is_empty() {
            out.push_str(&format!("- **Paciente**: {}\n", h.patient_name.trim()));
        }
        if !h.visit_label.trim().is_empty() {
            out.push_str(&format!("- **Visita**: {}\n", h.visit_label.trim()));
        }
        if !h.date_iso.trim().is_empty() {
            out.push_str(&format!("- **Fecha**: {}\n", h.date_iso.trim()));
        }
        out.push('\n');
    }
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

    for panel in CephPanel::ALL {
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

    if let Some(h) = header
        && !h.custom_metrics.is_empty()
    {
        out.push_str("## Mi Análisis Personalizado\n\n");
        out.push_str("| Medida | Valor | Norma |\n|---|---|---|\n");
        for (name, val, unit, norm) in &h.custom_metrics {
            let val_str = val.map_or_else(|| "—".to_string(), |v| format!("{v:.1}{unit}"));
            let norm_str = norm.map_or_else(
                || "referencia".to_string(),
                |(m, s)| format!("{m:.1} ± {s:.1}{unit}"),
            );
            out.push_str(&format!("| {name} | {val_str} | {norm_str} |\n"));
        }
        out.push('\n');
    }

    out
}

/// Generates a minimal, valid multi-page PDF 1.4 clinical report in memory.
pub fn export_pdf_bytes(report: &CephReport, calibration: Option<CephCalibration>) -> Vec<u8> {
    export_pdf_bytes_with_header(report, calibration, None)
}

/// Generates a multi-page PDF 1.4 clinical report with optional clinic/doctor/patient letterhead.
pub fn export_pdf_bytes_with_header(
    report: &CephReport,
    calibration: Option<CephCalibration>,
    header: Option<&CephReportHeader>,
) -> Vec<u8> {
    let mut lines = Vec::new();
    lines.push("OrthoCraft - Informe Cefalometrico (100% Local)".to_string());
    if let Some(h) = header.filter(|h| h.has_any()) {
        if !h.clinic_name.trim().is_empty() {
            lines.push(format!("Clinica: {}", ascii_sanitize(h.clinic_name.trim())));
        }
        if !h.doctor_name.trim().is_empty() {
            lines.push(format!(
                "Profesional: {}",
                ascii_sanitize(h.doctor_name.trim())
            ));
        }
        let mut meta = Vec::new();
        if !h.patient_name.trim().is_empty() {
            meta.push(format!(
                "Paciente: {}",
                ascii_sanitize(h.patient_name.trim())
            ));
        }
        if !h.visit_label.trim().is_empty() {
            meta.push(format!("Visita: {}", ascii_sanitize(h.visit_label.trim())));
        }
        if !h.date_iso.trim().is_empty() {
            meta.push(format!("Fecha: {}", ascii_sanitize(h.date_iso.trim())));
        }
        if !meta.is_empty() {
            lines.push(meta.join(" | "));
        }
        lines.push("----------------------------------------------------------------".to_string());
    }
    lines.push("Normas CL: Wang et al. (2023) | Clasicas: Steiner / Ricketts".to_string());
    match calibration {
        Some(cal) => lines.push(format!(
            "Escala: {:.2} px/mm (regla {:.1} mm)",
            cal.pixels_per_mm, cal.reference_mm
        )),
        None => lines.push("Escala: Sin calibrar (solo angulos)".to_string()),
    }
    lines.push(String::new());

    for panel in CephPanel::ALL {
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

    if let Some(h) = header
        && !h.custom_metrics.is_empty()
    {
        lines.push("=== Mi Analisis Personalizado ===".to_string());
        for (name, val, unit, norm) in &h.custom_metrics {
            let val_str = val.map_or_else(
                || "-".to_string(),
                |v| format!("{v:.1}{}", ascii_sanitize(unit)),
            );
            let norm_str = norm.map_or_else(
                || "referencia".to_string(),
                |(m, s)| format!("{m:.1} +/- {s:.1}{}", ascii_sanitize(unit)),
            );
            lines.push(format!(
                "{:<34} {:>10}   [{}]",
                ascii_sanitize(name),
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
    const LINES_PER_PAGE: usize = 50;
    let chunks: Vec<&[String]> = if lines.is_empty() {
        vec![&[]]
    } else {
        lines.chunks(LINES_PER_PAGE).collect()
    };
    let num_pages = chunks.len();

    // Object numbering:
    // 1 = Catalog, 2 = Pages, 3 = Font (/Courier)
    // For each page i in 0..num_pages:
    //   page_id    = 4 + i * 2
    //   content_id = 5 + i * 2
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");

    let mut offsets = Vec::new();
    let push_obj = |pdf: &mut Vec<u8>, offsets: &mut Vec<usize>, id: usize, body: &str| {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{id} 0 obj\n{body}\nendobj\n").as_bytes());
    };

    let kids: String = (0..num_pages)
        .map(|i| format!("{} 0 R", 4 + i * 2))
        .collect::<Vec<_>>()
        .join(" ");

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
        &format!("<< /Type /Pages /Kids [{kids}] /Count {num_pages} >>"),
    );
    push_obj(
        &mut pdf,
        &mut offsets,
        3,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>",
    );

    for (i, page_lines) in chunks.iter().enumerate() {
        let page_id = 4 + i * 2;
        let content_id = 5 + i * 2;
        let mut stream = String::from("BT\n/F1 9.5 Tf\n48 760 Td\n13 TL\n");
        for line in *page_lines {
            let escaped = line
                .replace('\\', "\\\\")
                .replace('(', "\\(")
                .replace(')', "\\)");
            stream.push_str(&format!("({escaped}) Tj T*\n"));
        }
        stream.push_str("ET\n");

        push_obj(
            &mut pdf,
            &mut offsets,
            page_id,
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {content_id} 0 R /Resources << /Font << /F1 3 0 R >> >> >>"
            ),
        );
        push_obj(
            &mut pdf,
            &mut offsets,
            content_id,
            &format!("<< /Length {} >>\nstream\n{stream}endstream", stream.len()),
        );
    }

    let xref_pos = pdf.len();
    let total_objs = offsets.len() + 1;
    pdf.extend_from_slice(format!("xref\n0 {total_objs}\n0000000000 65535 f \n").as_bytes());
    for off in offsets {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!("trailer\n<< /Size {total_objs} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n")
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

    #[test]
    fn exports_markdown_and_pdf_with_clinical_header() {
        let report = evaluate_cephalometry(&HashMap::new(), None);
        let header = CephReportHeader {
            clinic_name: "Clínica Dr. Parra".into(),
            doctor_name: "Dr. Alfonso Parra".into(),
            patient_name: "Paciente Demo".into(),
            visit_label: "Inicial".into(),
            date_iso: "2026-12-31".into(),
            custom_metrics: Vec::new(),
        };
        let md = export_markdown_with_header(&report, None, Some(&header));
        assert!(md.contains("**Clínica**: Clínica Dr. Parra"));
        assert!(md.contains("**Profesional**: Dr. Alfonso Parra"));
        assert!(md.contains("**Paciente**: Paciente Demo"));
        assert!(md.contains("**Fecha**: 2026-12-31"));

        let pdf = export_pdf_bytes_with_header(&report, None, Some(&header));
        let pdf_str = String::from_utf8_lossy(&pdf);
        assert!(pdf_str.contains("Clinica: Clinica Dr. Parra"));
        assert!(pdf_str.contains("Profesional: Dr. Alfonso Parra"));
        assert!(pdf_str.contains("Paciente: Paciente Demo | Visita: Inicial | Fecha: 2026-12-31"));
    }
}
