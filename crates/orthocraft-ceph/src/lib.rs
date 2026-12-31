//! `orthocraft-ceph` — 100% in-memory 2D Cephalometry engine for OrthoCraft.
//!
//! Implements Steiner, Ricketts, Palatal/Soft-Tissue, and Björk-Jarabak
//! analyses with Chilean-Latin norms (Wang et al., 2023) and classical norms,
//! `px/mm` ruler calibration, priority manual landmarks (`PT`, `Xi`), and
//! Markdown / PDF report export.

pub mod analysis;
pub mod cepha29;
pub mod detector;
pub mod evidence;
pub mod export;
pub mod landmarks;
pub mod superimposition;

pub use analysis::{
    CephMetric, CephNorm, CephPanel, CephReport, CustomCephDef, CustomMetricKind,
    evaluate_cephalometry, evaluate_custom_metric,
};
pub use cepha29::{
    CEPHA29_ATTRIBUTION, CEPHA29_INT8_FILENAME, CEPHA29_INT8_URL, Cepha29OnnxDetector,
};
pub use detector::{
    DetectorError, LandmarkDetector, PredictedLandmark, decode_heatmaps, landmark_from_code,
};
pub use evidence::{ALL_CEPH_EVIDENCE, CephEvidence};
pub use export::{
    CephReportHeader, ClinicLogoRgb, decode_clinic_logo_rgb, export_markdown,
    export_markdown_with_header, export_pdf_bytes, export_pdf_bytes_with_header,
};
pub use landmarks::{ALL_LANDMARKS, LandmarkId, LandmarkInfo};
pub use superimposition::{SuperimpositionMode, align_trace_to_reference};

/// Pixel-to-millimeter calibration derived from a reference ruler on the radiograph.
#[derive(Debug, Clone, Copy)]
pub struct CephCalibration {
    pub pixels_per_mm: f64,
    pub reference_mm: f64,
}

impl CephCalibration {
    pub fn from_ruler(p1: [f64; 2], p2: [f64; 2], known_mm: f64) -> Option<Self> {
        let dx = p2[0] - p1[0];
        let dy = p2[1] - p1[1];
        let px_dist = (dx * dx + dy * dy).sqrt();
        if px_dist > 1.0 && known_mm > 0.0 {
            Some(Self {
                pixels_per_mm: px_dist / known_mm,
                reference_mm: known_mm,
            })
        } else {
            None
        }
    }

    #[inline]
    pub fn px_to_mm(self, px: f64) -> f64 {
        px / self.pixels_per_mm
    }
}
