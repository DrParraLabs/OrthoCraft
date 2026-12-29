use std::fmt;

use crate::landmarks::{ALL_LANDMARKS, LandmarkId};

/// A predicted 2D cephalometric landmark with model confidence in `[0.0, 1.0]`.
#[derive(Debug, Clone, Copy)]
pub struct PredictedLandmark {
    pub id: LandmarkId,
    pub x_px: f64,
    pub y_px: f64,
    pub confidence: f32,
}

#[derive(Debug, Clone)]
pub enum DetectorError {
    NotConfigured(String),
    InvalidOutput(String),
    ExecutionFailed(String),
}

impl fmt::Display for DetectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConfigured(msg) => write!(f, "Detector no configurado: {msg}"),
            Self::InvalidOutput(msg) => write!(f, "Salida inválida del detector: {msg}"),
            Self::ExecutionFailed(msg) => write!(f, "Error ejecutando detector: {msg}"),
        }
    }
}

impl std::error::Error for DetectorError {}

/// Pluggable 2D landmark detector boundary.
///
/// Keeps `orthocraft-ceph` (MIT) decoupled from model weights or external runtimes.
pub trait LandmarkDetector {
    fn detect(
        &self,
        encoded_image: &[u8],
        image_width: usize,
        image_height: usize,
    ) -> Result<Vec<PredictedLandmark>, DetectorError>;
}

/// Decodes `[num_landmarks, height, width]` Gaussian heatmaps into sub-pixel image coordinates.
///
/// Ready for direct use with `ort` (ONNX Runtime) U-Net / HRNet models.
pub fn decode_heatmaps(
    heatmaps: &[f32],
    num_landmarks: usize,
    hm_height: usize,
    hm_width: usize,
    landmark_order: &[LandmarkId],
    orig_width: usize,
    orig_height: usize,
) -> Result<Vec<PredictedLandmark>, DetectorError> {
    if hm_height == 0 || hm_width == 0 {
        return Err(DetectorError::InvalidOutput(
            "Dimensiones de heatmap inválidas (0)".into(),
        ));
    }
    let expected = num_landmarks * hm_height * hm_width;
    if heatmaps.len() < expected || landmark_order.len() < num_landmarks {
        return Err(DetectorError::InvalidOutput(
            "Dimensiones de heatmap no coinciden con los puntos".into(),
        ));
    }

    let scale_x = orig_width as f64 / hm_width.max(1) as f64;
    let scale_y = orig_height as f64 / hm_height.max(1) as f64;
    let plane_size = hm_height * hm_width;
    let mut results = Vec::with_capacity(num_landmarks);

    for (k, &id) in landmark_order.iter().take(num_landmarks).enumerate() {
        let plane = &heatmaps[k * plane_size..(k + 1) * plane_size];
        let mut best_idx = 0usize;
        let mut best_val = f32::NEG_INFINITY;
        for (idx, &v) in plane.iter().enumerate() {
            if v > best_val {
                best_val = v;
                best_idx = idx;
            }
        }

        let py = best_idx / hm_width;
        let px = best_idx % hm_width;

        // Sub-pixel refinement using 4-neighbors
        let mut dx = 0.0f64;
        let mut dy = 0.0f64;
        if px > 0 && px + 1 < hm_width {
            let left = plane[py * hm_width + px - 1];
            let right = plane[py * hm_width + px + 1];
            if (right - left).abs() > 1e-6 {
                dx = 0.25 * (right - left).signum() as f64;
            }
        }
        if py > 0 && py + 1 < hm_height {
            let up = plane[(py - 1) * hm_width + px];
            let down = plane[(py + 1) * hm_width + px];
            if (down - up).abs() > 1e-6 {
                dy = 0.25 * (down - up).signum() as f64;
            }
        }

        results.push(PredictedLandmark {
            id,
            x_px: (px as f64 + 0.5 + dx) * scale_x,
            y_px: (py as f64 + 0.5 + dy) * scale_y,
            confidence: best_val.clamp(0.0, 1.0),
        });
    }

    Ok(results)
}

/// Maps a standard landmark code string (e.g. `"PT"`, `"U1_tip"`, `"Pog_soft"`) to `LandmarkId`.
pub fn landmark_from_code(code: &str) -> Option<LandmarkId> {
    let normalized = match code.trim() {
        "Pog_soft" => "Pog'",
        other => other,
    };
    ALL_LANDMARKS
        .iter()
        .find(|info| info.code == normalized)
        .map(|info| info.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_heatmap_peak_to_original_pixels() {
        let mut hm = vec![0.0f32; 4 * 4];
        hm[2 * 4 + 1] = 0.92; // (x=1, y=2)
        let res = decode_heatmaps(&hm, 1, 4, 4, &[LandmarkId::S], 400, 400).unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].id, LandmarkId::S);
        assert!((res[0].x_px - 150.0).abs() < 1.0);
        assert!((res[0].y_px - 250.0).abs() < 1.0);
        assert!((res[0].confidence - 0.92).abs() < 1e-5);
    }
}
