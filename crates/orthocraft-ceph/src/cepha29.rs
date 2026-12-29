use std::path::Path;
use std::sync::{Mutex, OnceLock};

use image::imageops::FilterType;
use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;

use crate::detector::{DetectorError, LandmarkDetector, PredictedLandmark};
use crate::landmarks::LandmarkId;

/// Official Hugging Face URL for the quantized INT8 CEPHA29 ONNX model (CC-BY-4.0).
pub const CEPHA29_INT8_URL: &str = "https://huggingface.co/MuhammadNabeelSh/cephalometry-landmarks/resolve/main/landmarks-cepha29.int8.onnx";
pub const CEPHA29_INT8_FILENAME: &str = "landmarks-cepha29.int8.onnx";
pub const CEPHA29_ATTRIBUTION: &str = "Modelo CEPHA29 (HRNet-W32) por MuhammadNabeelSh (Hugging Face) · Dataset Aariz · Licencia CC-BY-4.0";

const INPUT_SIZE: u32 = 768;
const IMAGENET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const IMAGENET_STD: [f32; 3] = [0.229, 0.224, 0.225];

/// Exact 29-channel output order of `MuhammadNabeelSh/cephalometry-landmarks` (CEPHA29).
const CEPHA29_CHANNELS: [Option<LandmarkId>; 29] = [
    Some(LandmarkId::A),       // 0: A
    Some(LandmarkId::ANS),     // 1: ANS
    Some(LandmarkId::Ar),      // 2: Ar
    Some(LandmarkId::B),       // 3: B
    Some(LandmarkId::Co),      // 4: Co
    Some(LandmarkId::Gn),      // 5: Gn
    Some(LandmarkId::Go),      // 6: Go
    Some(LandmarkId::L1Root),  // 7: LIA (Lower Incisor Apex)
    Some(LandmarkId::L1Tip),   // 8: LIT (Lower Incisor Tip)
    None,                      // 9: LMT (Lower Molar Tip)
    None,                      // 10: LPM (Lower Premolar)
    Some(LandmarkId::LL),      // 11: Li (Labium Inferius)
    Some(LandmarkId::UL),      // 12: Ls (Labium Superius)
    Some(LandmarkId::Me),      // 13: Me
    Some(LandmarkId::N),       // 14: N
    None,                      // 15: N' (Soft-tissue Nasion)
    Some(LandmarkId::Or),      // 16: Or
    Some(LandmarkId::PNS),     // 17: PNS
    Some(LandmarkId::Prn),     // 18: Pn (Pronasale)
    Some(LandmarkId::Po),      // 19: Po
    Some(LandmarkId::Pog),     // 20: Pog
    Some(LandmarkId::PogSoft), // 21: Pog'
    None,                      // 22: R (Ramus)
    Some(LandmarkId::S),       // 23: S
    Some(LandmarkId::Sn),      // 24: Sn
    Some(LandmarkId::U1Root),  // 25: UIA (Upper Incisor Apex)
    Some(LandmarkId::U1Tip),   // 26: UIT (Upper Incisor Tip)
    Some(LandmarkId::U6),      // 27: UMT (Upper 1st Molar)
    None,                      // 28: UPM (Upper Premolar)
];

/// Native ONNX Runtime detector for the CEPHA29 29-landmark HRNet-W32 model.
pub struct Cepha29OnnxDetector {
    session: Mutex<Session>,
}

static CEPH_ORT_ENV: OnceLock<Environment> = OnceLock::new();
static CEPH_ORT_LOCK: Mutex<()> = Mutex::new(());

impl Cepha29OnnxDetector {
    pub fn from_file(path: &Path) -> Result<Self, DetectorError> {
        let env = if let Some(e) = CEPH_ORT_ENV.get() {
            e
        } else {
            let _guard = CEPH_ORT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(e) = CEPH_ORT_ENV.get() {
                e
            } else {
                let created = ort::init()
                    .with_name("OrthoCraft")
                    .build()
                    .map_err(|e| DetectorError::ExecutionFailed(e.to_string()))?;
                CEPH_ORT_ENV.get_or_init(|| created)
            }
        };
        Self::from_file_with_env(path, env)
    }

    pub fn from_file_with_env(path: &Path, env: &Environment) -> Result<Self, DetectorError> {
        let session = Session::builder(env)
            .map_err(|e| DetectorError::ExecutionFailed(e.to_string()))?
            .with_intra_threads(4)
            .map_err(|e| DetectorError::ExecutionFailed(e.to_string()))?
            .commit_from_file(path)
            .map_err(|e| DetectorError::ExecutionFailed(e.to_string()))?;

        Ok(Self {
            session: Mutex::new(session),
        })
    }
}

impl LandmarkDetector for Cepha29OnnxDetector {
    fn detect(
        &self,
        encoded_image: &[u8],
        _image_width: usize,
        _image_height: usize,
    ) -> Result<Vec<PredictedLandmark>, DetectorError> {
        let img = image::load_from_memory(encoded_image)
            .map_err(|e| DetectorError::InvalidOutput(format!("Imagen inválida: {e}")))?;
        let orig_w = img.width() as f64;
        let orig_h = img.height() as f64;

        let resized = img
            .resize_exact(INPUT_SIZE, INPUT_SIZE, FilterType::Triangle)
            .to_rgb8();

        let plane = (INPUT_SIZE * INPUT_SIZE) as usize;
        let mut nchw = vec![0.0f32; 3 * plane];
        for (i, pixel) in resized.pixels().enumerate() {
            let [r, g, b] = pixel.0;
            nchw[i] = (r as f32 / 255.0 - IMAGENET_MEAN[0]) / IMAGENET_STD[0];
            nchw[plane + i] = (g as f32 / 255.0 - IMAGENET_MEAN[1]) / IMAGENET_STD[1];
            nchw[2 * plane + i] = (b as f32 / 255.0 - IMAGENET_MEAN[2]) / IMAGENET_STD[2];
        }

        let input_tensor =
            Tensor::from_array(([1usize, 3, INPUT_SIZE as usize, INPUT_SIZE as usize], nchw))
                .map_err(|e| DetectorError::ExecutionFailed(e.to_string()))?;

        let mut session = self
            .session
            .lock()
            .map_err(|_| DetectorError::ExecutionFailed("Session lock poisoned".into()))?;
        let outputs = session
            .run(ort::inputs![input_tensor])
            .map_err(|e| DetectorError::ExecutionFailed(e.to_string()))?;

        let (shape, data) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| DetectorError::InvalidOutput(e.to_string()))?;

        let dims: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
        if dims.len() != 4 || dims[1] < 29 {
            return Err(DetectorError::InvalidOutput(format!(
                "Forma de salida inesperada: {dims:?}"
            )));
        }

        let hm_h = dims[2];
        let hm_w = dims[3];
        let Some(hm_plane) = hm_h.checked_mul(hm_w) else {
            return Err(DetectorError::InvalidOutput(
                "Dimensiones de heatmap inválidas (overflow)".into(),
            ));
        };
        let Some(required) = hm_plane.checked_mul(29) else {
            return Err(DetectorError::InvalidOutput(
                "Dimensiones de heatmap inválidas (overflow)".into(),
            ));
        };
        if hm_h == 0 || hm_w == 0 || data.len() < required {
            return Err(DetectorError::InvalidOutput(format!(
                "Heatmap CEPHA29 inválido o truncado: {dims:?}, len={}",
                data.len()
            )));
        }
        let scale_x = orig_w / hm_w as f64;
        let scale_y = orig_h / hm_h as f64;

        let mut predictions = Vec::with_capacity(24);
        for (k, maybe_id) in CEPHA29_CHANNELS.iter().enumerate() {
            let Some(id) = *maybe_id else {
                continue;
            };
            let slice = &data[k * hm_plane..(k + 1) * hm_plane];
            let mut best_idx = 0usize;
            let mut best_val = f32::NEG_INFINITY;
            for (idx, &v) in slice.iter().enumerate() {
                if v > best_val {
                    best_val = v;
                    best_idx = idx;
                }
            }
            let py = best_idx / hm_w;
            let px = best_idx % hm_w;
            let mut dx = 0.0f64;
            let mut dy = 0.0f64;
            if px > 0 && px + 1 < hm_w {
                let left = slice[py * hm_w + px - 1];
                let right = slice[py * hm_w + px + 1];
                if (right - left).abs() > 1e-6 {
                    dx = 0.25 * (right - left).signum() as f64;
                }
            }
            if py > 0 && py + 1 < hm_h {
                let up = slice[(py - 1) * hm_w + px];
                let down = slice[(py + 1) * hm_w + px];
                if (down - up).abs() > 1e-6 {
                    dy = 0.25 * (down - up).signum() as f64;
                }
            }

            predictions.push(PredictedLandmark {
                id,
                x_px: (px as f64 + 0.5 + dx) * scale_x,
                y_px: (py as f64 + 0.5 + dy) * scale_y,
                confidence: best_val.clamp(0.0, 1.0),
            });
        }

        Ok(predictions)
    }
}
