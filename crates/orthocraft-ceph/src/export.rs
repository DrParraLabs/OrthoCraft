use image::GenericImageView;

use crate::CephCalibration;
use crate::analysis::{CephPanel, CephReport};

/// Evaluated custom cephalometric row `(name, value, unit, optional (mean, sd) norm)`.
pub type CustomMetricRow = (String, Option<f64>, &'static str, Option<(f64, f64)>);

/// Decoded RGB8 clinic logo thumbnail embedded as a PDF Image XObject (`/Im1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClinicLogoRgb {
    pub width: u32,
    pub height: u32,
    /// Raw RGB8 pixels (`width * height * 3` bytes).
    pub rgb: Vec<u8>,
}

/// Decodes a PNG/JPEG clinic logo into a compact RGB8 thumbnail (`<= 160×64 px`),
/// compositing any alpha channel over a crisp white PDF background.
pub fn decode_clinic_logo_rgb(encoded_bytes: &[u8]) -> Option<ClinicLogoRgb> {
    let img = image::load_from_memory(encoded_bytes).ok()?;
    let thumb = img.thumbnail(160, 64);
    let (w, h) = thumb.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let rgba = thumb.to_rgba8();
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for px in rgba.pixels() {
        let a = px[3] as f32 / 255.0;
        let inv = 1.0 - a;
        let blend = |c: u8| ((c as f32 * a + 255.0 * inv).round().clamp(0.0, 255.0)) as u8;
        rgb.push(blend(px[0]));
        rgb.push(blend(px[1]));
        rgb.push(blend(px[2]));
    }
    Some(ClinicLogoRgb {
        width: w,
        height: h,
        rgb,
    })
}

/// Optional clinic and patient letterhead and composable blocks for exported Markdown/PDF reports.
#[derive(Debug, Clone, Default)]
pub struct CephReportHeader {
    pub clinic_name: String,
    pub doctor_name: String,
    pub patient_name: String,
    pub visit_label: String,
    pub date_iso: String,
    pub custom_metrics: Vec<CustomMetricRow>,
    /// When `Some`, exports only the listed panels in the exact order given.
    /// When `None`, exports all `CephPanel::ALL`.
    pub enabled_panels: Option<Vec<CephPanel>>,
    /// When `true`, appends an SD Profilogram (`-3..+3 DE`) table (MD) and vector page (PDF).
    pub include_profilogram: bool,
    /// Optional clinician narrative / diagnostic notes appended to the report.
    pub clinical_notes: String,
    /// Optional clinic logo thumbnail embedded at top-right of PDF Page 1.
    pub clinic_logo: Option<ClinicLogoRgb>,
    /// Optional relative/local logo path note for Markdown exports.
    pub clinic_logo_markdown_path: Option<String>,
}

impl CephReportHeader {
    pub fn has_any(&self) -> bool {
        !self.clinic_name.trim().is_empty()
            || !self.doctor_name.trim().is_empty()
            || !self.patient_name.trim().is_empty()
            || !self.visit_label.trim().is_empty()
            || !self.date_iso.trim().is_empty()
    }

    fn resolved_panels(&self) -> Vec<CephPanel> {
        self.enabled_panels
            .clone()
            .unwrap_or_else(|| CephPanel::ALL.to_vec())
    }
}

fn collect_profilogram_rows(report: &CephReport, panels: &[CephPanel]) -> Vec<(String, f64)> {
    let mut rows = Vec::new();
    for &panel in panels {
        for m in report.by_panel(panel) {
            if let (Some(val), Some(norm)) = (m.value, m.norm)
                && norm.sd.abs() > 1e-6
            {
                let z = (val - norm.mean) / norm.sd;
                if z.is_finite() {
                    rows.push((m.name.to_string(), z));
                }
            }
        }
    }
    rows
}

fn format_ascii_z_bar(z: f64) -> String {
    const SLOTS: usize = 21;
    let center = SLOTS / 2;
    let clamped = z.clamp(-3.0, 3.0);
    let pos = (((clamped + 3.0) / 6.0) * (SLOTS - 1) as f64)
        .round()
        .clamp(0.0, (SLOTS - 1) as f64) as usize;
    let mut buf = vec!['·'; SLOTS];
    buf[center] = '│';
    buf[pos] = '●';
    buf.into_iter().collect()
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
    if let Some(h) = header {
        if let Some(ref logo_path) = h.clinic_logo_markdown_path
            && !logo_path.trim().is_empty()
        {
            out.push_str(&format!("![Logo clínica]({})\n\n", logo_path.trim()));
        }
        if h.has_any() {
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

    let panels = header.map_or_else(
        || CephPanel::ALL.to_vec(),
        CephReportHeader::resolved_panels,
    );
    for panel in &panels {
        out.push_str(&format!("## {}\n\n", panel.title()));
        out.push_str("| Medida | Valor | Norma |\n|---|---|---|\n");
        for m in report.by_panel(*panel) {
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

    if let Some(h) = header
        && h.include_profilogram
    {
        let prof_rows = collect_profilogram_rows(report, &panels);
        if !prof_rows.is_empty() {
            out.push_str("## Profilograma de Desviación Estándar (DE)\n\n");
            out.push_str("| Medida | Z (DE) | Gráfica (−3 … 0 … +3) |\n|---|---|---|\n");
            for (name, z) in prof_rows {
                out.push_str(&format!(
                    "| {name} | {z:+.2} | `{}` |\n",
                    format_ascii_z_bar(z)
                ));
            }
            out.push('\n');
        }
    }

    if let Some(h) = header
        && !h.clinical_notes.trim().is_empty()
    {
        out.push_str("## Notas Clínicas\n\n");
        out.push_str(h.clinical_notes.trim());
        out.push_str("\n\n");
    }

    out
}

/// Generates a minimal, valid multi-page PDF 1.4 clinical report in memory.
pub fn export_pdf_bytes(report: &CephReport, calibration: Option<CephCalibration>) -> Vec<u8> {
    export_pdf_bytes_with_header(report, calibration, None)
}

/// Generates a multi-page PDF 1.4 clinical report with optional clinic/doctor/patient letterhead,
/// embedded clinic logo XObject, composable panel ordering, clinical notes, and vector SD Profilogram.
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

    let panels = header.map_or_else(
        || CephPanel::ALL.to_vec(),
        CephReportHeader::resolved_panels,
    );
    for panel in &panels {
        lines.push(format!("=== {} ===", ascii_sanitize(panel.title())));
        for m in report.by_panel(*panel) {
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

    if let Some(h) = header
        && !h.clinical_notes.trim().is_empty()
    {
        lines.push("=== Notas Clinicas ===".to_string());
        for raw_line in h.clinical_notes.trim().lines() {
            let clean = ascii_sanitize(raw_line.trim());
            if clean.is_empty() {
                lines.push(String::new());
            } else {
                for chunk in wrap_ascii_line(&clean, 80) {
                    lines.push(chunk);
                }
            }
        }
        lines.push(String::new());
    }

    let profilogram_rows = header
        .filter(|h| h.include_profilogram)
        .map(|_| collect_profilogram_rows(report, &panels))
        .unwrap_or_default();
    let logo = header.and_then(|h| h.clinic_logo.as_ref());

    build_clinical_pdf(&lines, logo, &profilogram_rows)
}

fn wrap_ascii_line(line: &str, max_chars: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in line.split_whitespace() {
        if cur.is_empty() {
            cur.push_str(word);
        } else if cur.len() + 1 + word.len() <= max_chars {
            cur.push(' ');
            cur.push_str(word);
        } else {
            out.push(cur);
            cur = word.to_string();
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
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

fn escape_pdf_text(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

fn build_profilogram_stream(rows: &[(String, f64)]) -> String {
    let mut s = String::new();
    let chart_x0: f32 = 240.0;
    let chart_w: f32 = 300.0;
    let x_for_z = |z: f64| -> f32 {
        let clamped = z.clamp(-3.2, 3.2) as f32;
        chart_x0 + ((clamped + 3.0) / 6.0) * chart_w
    };
    let top_y: f32 = 718.0;
    let row_h = (640.0 / rows.len().max(1) as f32).clamp(11.5, 20.0);
    let chart_h = row_h * rows.len().max(1) as f32;
    let bottom_y = top_y - chart_h;

    // Header
    s.push_str("0.12 0.16 0.22 rg\n");
    s.push_str("BT /F1 11 Tf 48 754 Td (Profilograma Cefalometrico (Desviacion Estandar -3 a +3 DE)) Tj ET\n");
    s.push_str("0.38 0.43 0.50 rg\n");
    s.push_str("BT /F1 7.5 Tf 48 739 Td (Zona verde: +/-1 DE (dentro de norma) | Ambar: 1..2 DE | Rojo: >2 DE) Tj ET\n");

    // Shaded +/-1 SD norm band
    let x_m1 = x_for_z(-1.0);
    let x_p1 = x_for_z(1.0);
    s.push_str("0.88 0.96 0.92 rg\n");
    s.push_str(&format!(
        "{x_m1:.2} {bottom_y:.2} {:.2} {chart_h:.2} re f\n",
        x_p1 - x_m1
    ));

    // Vertical grid lines at -3..+3 DE
    for z_int in -3..=3 {
        let gx = x_for_z(z_int as f64);
        if z_int == 0 {
            s.push_str("0.30 0.36 0.44 RG 1.0 w\n");
        } else {
            s.push_str("0.78 0.82 0.86 RG 0.5 w\n");
        }
        s.push_str(&format!("{gx:.2} {bottom_y:.2} m {gx:.2} {top_y:.2} l S\n"));
        s.push_str("0.28 0.33 0.40 rg\n");
        s.push_str(&format!(
            "BT /F1 7.5 Tf {:.2} {:.2} Td ({z_int:+}) Tj ET\n",
            gx - 5.0,
            top_y + 5.0
        ));
    }

    // Horizontal row guides and labels
    let mut poly_pts = Vec::with_capacity(rows.len());
    for (idx, (name, z)) in rows.iter().enumerate() {
        let cy = top_y - (idx as f32 + 0.5) * row_h;
        s.push_str("0.91 0.93 0.95 RG 0.35 w\n");
        s.push_str(&format!(
            "{chart_x0:.2} {cy:.2} m {:.2} {cy:.2} l S\n",
            chart_x0 + chart_w
        ));
        let clean_name: String = ascii_sanitize(name).chars().take(28).collect();
        let label = format!("{clean_name:<28} {z:+5.2}");
        s.push_str("0.15 0.19 0.25 rg\n");
        s.push_str(&format!(
            "BT /F1 7.0 Tf 48 {:.2} Td ({}) Tj ET\n",
            cy - 2.5,
            escape_pdf_text(&label)
        ));
        poly_pts.push((x_for_z(*z), cy, *z));
    }

    // Connecting polyline
    if poly_pts.len() >= 2 {
        s.push_str("0.10 0.46 0.72 RG 1.3 w\n");
        s.push_str(&format!("{:.2} {:.2} m\n", poly_pts[0].0, poly_pts[0].1));
        for &(px, py, _) in &poly_pts[1..] {
            s.push_str(&format!("{px:.2} {py:.2} l\n"));
        }
        s.push_str("S\n");
    }

    // Severity-colored point markers
    for (px, py, z) in poly_pts {
        let az = z.abs();
        if az <= 1.0 {
            s.push_str("0.12 0.62 0.36 rg\n");
        } else if az <= 2.0 {
            s.push_str("0.85 0.55 0.10 rg\n");
        } else {
            s.push_str("0.82 0.20 0.24 rg\n");
        }
        s.push_str(&format!("{:.2} {:.2} 4.6 4.6 re f\n", px - 2.3, py - 2.3));
    }

    s
}

fn build_clinical_pdf(
    lines: &[String],
    logo: Option<&ClinicLogoRgb>,
    profilogram_rows: &[(String, f64)],
) -> Vec<u8> {
    const LINES_PER_PAGE: usize = 50;
    let text_chunks: Vec<&[String]> = if lines.is_empty() {
        vec![&[]]
    } else {
        lines.chunks(LINES_PER_PAGE).collect()
    };

    // Split profilogram into pages of at most 36 rows so labels stay legible.
    let prof_chunks: Vec<&[(String, f64)]> = if profilogram_rows.is_empty() {
        Vec::new()
    } else {
        profilogram_rows.chunks(36).collect()
    };

    let num_pages = text_chunks.len() + prof_chunks.len();
    let logo_obj_id = logo.map(|_| 4usize);
    let first_page_obj_id = if logo_obj_id.is_some() {
        5usize
    } else {
        4usize
    };

    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");

    let mut offsets = Vec::new();
    let push_obj_str = |pdf: &mut Vec<u8>, offsets: &mut Vec<usize>, id: usize, body: &str| {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{id} 0 obj\n{body}\nendobj\n").as_bytes());
    };

    let kids: String = (0..num_pages)
        .map(|i| format!("{} 0 R", first_page_obj_id + i * 2))
        .collect::<Vec<_>>()
        .join(" ");

    push_obj_str(
        &mut pdf,
        &mut offsets,
        1,
        "<< /Type /Catalog /Pages 2 0 R >>",
    );
    push_obj_str(
        &mut pdf,
        &mut offsets,
        2,
        &format!("<< /Type /Pages /Kids [{kids}] /Count {num_pages} >>"),
    );
    push_obj_str(
        &mut pdf,
        &mut offsets,
        3,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>",
    );

    if let (Some(im_id), Some(l)) = (logo_obj_id, logo) {
        offsets.push(pdf.len());
        let header = format!(
            "{im_id} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length {} >>\nstream\n",
            l.width,
            l.height,
            l.rgb.len()
        );
        pdf.extend_from_slice(header.as_bytes());
        pdf.extend_from_slice(&l.rgb);
        pdf.extend_from_slice(b"\nendstream\nendobj\n");
    }

    for (i, page_lines) in text_chunks.iter().enumerate() {
        let page_id = first_page_obj_id + i * 2;
        let content_id = page_id + 1;
        let mut stream = String::new();
        let mut resources = String::from("<< /Font << /F1 3 0 R >>");
        if i == 0
            && let (Some(im_id), Some(l)) = (logo_obj_id, logo)
        {
            let max_w = 110.0f32;
            let max_h = 42.0f32;
            let scale = (max_w / l.width.max(1) as f32).min(max_h / l.height.max(1) as f32);
            let draw_w = l.width as f32 * scale;
            let draw_h = l.height as f32 * scale;
            let x = 564.0 - draw_w;
            let y = 782.0 - draw_h;
            stream.push_str(&format!(
                "q {draw_w:.2} 0 0 {draw_h:.2} {x:.2} {y:.2} cm /Im1 Do Q\n"
            ));
            resources.push_str(&format!(" /XObject << /Im1 {im_id} 0 R >>"));
        }
        resources.push_str(" >>");

        stream.push_str("BT\n/F1 9.5 Tf\n48 760 Td\n13 TL\n");
        for line in *page_lines {
            let escaped = escape_pdf_text(line);
            stream.push_str(&format!("({escaped}) Tj T*\n"));
        }
        stream.push_str("ET\n");

        push_obj_str(
            &mut pdf,
            &mut offsets,
            page_id,
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {content_id} 0 R /Resources {resources} >>"
            ),
        );
        push_obj_str(
            &mut pdf,
            &mut offsets,
            content_id,
            &format!("<< /Length {} >>\nstream\n{stream}endstream", stream.len()),
        );
    }

    for (j, prof_slice) in prof_chunks.iter().enumerate() {
        let page_idx = text_chunks.len() + j;
        let page_id = first_page_obj_id + page_idx * 2;
        let content_id = page_id + 1;
        let stream = build_profilogram_stream(prof_slice);
        push_obj_str(
            &mut pdf,
            &mut offsets,
            page_id,
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {content_id} 0 R /Resources << /Font << /F1 3 0 R >> >> >>"
            ),
        );
        push_obj_str(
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
    use crate::landmarks::LandmarkId;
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
            ..Default::default()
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

    #[test]
    fn composable_report_orders_panels_embeds_logo_and_profilogram_pdf() {
        let mut pts = HashMap::new();
        pts.insert(LandmarkId::S, [100.0, 100.0]);
        pts.insert(LandmarkId::N, [220.0, 95.0]);
        pts.insert(LandmarkId::A, [215.0, 165.0]);
        pts.insert(LandmarkId::B, [205.0, 220.0]);
        pts.insert(LandmarkId::Go, [105.0, 200.0]);
        pts.insert(LandmarkId::Gn, [208.0, 250.0]);
        pts.insert(LandmarkId::Po, [70.0, 120.0]);
        pts.insert(LandmarkId::Or, [185.0, 125.0]);
        pts.insert(LandmarkId::Ba, [80.0, 150.0]);
        pts.insert(LandmarkId::PT, [120.0, 130.0]);
        pts.insert(LandmarkId::Me, [195.0, 255.0]);
        pts.insert(LandmarkId::Pog, [212.0, 240.0]);
        let report = evaluate_cephalometry(&pts, None);

        let logo = ClinicLogoRgb {
            width: 2,
            height: 2,
            rgb: vec![20, 120, 180, 255, 255, 255, 20, 120, 180, 255, 255, 255],
        };
        let header = CephReportHeader {
            clinic_name: "Clinica Test".into(),
            enabled_panels: Some(vec![CephPanel::Ricketts, CephPanel::Steiner]),
            include_profilogram: true,
            clinical_notes: "Control bimestral sugerido.".into(),
            clinic_logo: Some(logo),
            ..Default::default()
        };

        let md = export_markdown_with_header(&report, None, Some(&header));
        let idx_r = md.find("## Ricketts").expect("Ricketts present");
        let idx_s = md.find("## Steiner").expect("Steiner present");
        assert!(idx_r < idx_s, "Ricketts must precede Steiner");
        assert!(!md.contains("## McNamara"));
        assert!(md.contains("## Profilograma de Desviación Estándar"));
        assert!(md.contains("Control bimestral sugerido."));

        let pdf = export_pdf_bytes_with_header(&report, None, Some(&header));
        let pdf_str = String::from_utf8_lossy(&pdf);
        assert!(pdf_str.contains("/Subtype /Image"));
        assert!(pdf_str.contains("/Im1 Do"));
        assert!(pdf_str.contains("Profilograma Cefalometrico"));
        assert!(pdf_str.contains("Control bimestral sugerido."));
    }
}
