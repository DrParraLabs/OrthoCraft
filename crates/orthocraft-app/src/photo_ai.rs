//! Local AI Clinical Photo Studio engine (100% MIT, 100% offline via ONNX Runtime):
//! - `opencv/face_detection_yunet` (MIT, ~230 KB): face bbox + 5 landmarks for extraoral
//!   eye-line straightening, portrait 3:4 clinical cropping, and frontal/profile/smile cues.
//! - `Xenova/clip-vit-base-patch32` (`vision_model_int8.onnx`, MIT, ~85 MB): zero-shot
//!   classification of 20+ folder photos into the 8 standard orthodontic views.
//! - Pure-Rust intraoral dental-arch auto-cropper (4:3) + Laplacian sharpness scoring.

use std::path::{Path, PathBuf};

use image::{DynamicImage, GenericImageView, imageops::FilterType};
use ort::session::Session;
use ort::value::Tensor;
use orthocraft_core::shared_ort_env;
use orthocraft_vault::{ALL_PHOTO_SLOTS, PhotoEditRecord, PhotoSlot};

use crate::clip_prototypes;
use crate::photos_ui::read_image_bytes_supporting_heic;

pub const YUNET_URL: &str = "https://huggingface.co/opencv/face_detection_yunet/resolve/main/face_detection_yunet_2023mar.onnx";
pub const YUNET_FILENAME: &str = "face_detection_yunet_2023mar.onnx";

pub const CLIP_VISION_URL: &str =
    "https://huggingface.co/Xenova/clip-vit-base-patch32/resolve/main/onnx/vision_model_int8.onnx";
pub const CLIP_VISION_FILENAME: &str = "clip_vit_b32_vision_int8.onnx";

pub const MODNET_URL: &str =
    "https://huggingface.co/Xenova/modnet/resolve/main/onnx/model_quantized.onnx";
pub const MODNET_FILENAME: &str = "modnet_portrait_int8.onnx";

pub fn default_modnet_model_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("OrthoCraft")
        .join("models")
        .join(MODNET_FILENAME)
}

/// Runs optional local `Xenova/modnet` portrait matting (`512×512`, mean/std `0.5`, Apache-2.0)
/// and returns an alpha matte (`0..=255`) at the original image resolution.
pub fn compute_portrait_alpha_modnet(img: &DynamicImage) -> Result<image::GrayImage, String> {
    let model_path = default_modnet_model_path();
    if !model_path.exists() {
        return Err("Modelo MODNet no instalado (descárgalo en Configuración → IA).".into());
    }
    let env = shared_ort_env().map_err(|e| format!("ORT env: {e}"))?;
    let mut session = Session::builder(env)
        .map_err(|e| format!("ORT builder: {e}"))?
        .with_intra_threads(2)
        .map_err(|e| format!("ORT threads: {e}"))?
        .commit_from_file(&model_path)
        .map_err(|e| format!("Cargando MODNet: {e}"))?;

    let (orig_w, orig_h) = img.dimensions();
    const SZ: u32 = 512;
    let resized = img.resize_exact(SZ, SZ, FilterType::Triangle).to_rgb8();
    let plane = (SZ * SZ) as usize;
    let mut data = vec![0.0f32; 3 * plane];
    for (idx, px) in resized.pixels().enumerate() {
        data[idx] = (px[0] as f32 / 255.0 - 0.5) / 0.5;
        data[plane + idx] = (px[1] as f32 / 255.0 - 0.5) / 0.5;
        data[2 * plane + idx] = (px[2] as f32 / 255.0 - 0.5) / 0.5;
    }
    let input_tensor = Tensor::from_array(([1usize, 3, SZ as usize, SZ as usize], data))
        .map_err(|e| format!("Tensor MODNet: {e}"))?;
    let outputs = session
        .run(ort::inputs![input_tensor])
        .map_err(|e| format!("Inferencia MODNet: {e}"))?;
    let (_shape, raw) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("Salida MODNet: {e}"))?;
    if raw.len() < plane {
        return Err("Salida de máscara MODNet incompleta.".into());
    }
    let mut matte = image::GrayImage::new(SZ, SZ);
    for (i, p) in matte.pixels_mut().enumerate() {
        p.0[0] = (raw[i].clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    Ok(image::imageops::resize(
        &matte,
        orig_w,
        orig_h,
        FilterType::Triangle,
    ))
}

pub fn default_yunet_model_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("OrthoCraft")
        .join("models")
        .join(YUNET_FILENAME)
}

pub fn default_clip_vision_model_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("OrthoCraft")
        .join("models")
        .join(CLIP_VISION_FILENAME)
}

pub fn download_file_atomic(url: &str, dest: &Path) -> Result<PathBuf, String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut resp = ureq::get(url).call().map_err(|e| e.to_string())?;
    let mut reader = resp.body_mut().as_reader();
    let part = dest.with_extension("onnx.part");
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    std::io::copy(&mut reader, &mut file).map_err(|e| e.to_string())?;
    std::fs::rename(&part, dest).map_err(|e| e.to_string())?;
    Ok(dest.to_path_buf())
}

#[derive(Debug, Clone, Copy)]
pub struct DetectedFace {
    pub score: f32,
    /// Normalized `[x, y, w, h]` in `0.0..=1.0`.
    pub bbox: [f32; 4],
    pub right_eye: [f32; 2],
    pub left_eye: [f32; 2],
    pub nose: [f32; 2],
    pub right_mouth: [f32; 2],
    pub left_mouth: [f32; 2],
}

impl DetectedFace {
    /// Interpupillary straightening angle in degrees (clamped to ±15°).
    pub fn interpupillary_level_deg(&self, img_w: f32, img_h: f32) -> f32 {
        let dx = (self.left_eye[0] - self.right_eye[0]) * img_w;
        let dy = (self.left_eye[1] - self.right_eye[1]) * img_h;
        if dx.abs() < img_w * 0.04 {
            return 0.0;
        }
        (-dy.atan2(dx).to_degrees()).clamp(-15.0, 15.0)
    }

    /// Returns `true` when the face appears to be a side profile rather than frontal.
    pub fn looks_profile(&self) -> bool {
        let eye_dx = (self.left_eye[0] - self.right_eye[0]).abs();
        let eye_mid_x = 0.5 * (self.left_eye[0] + self.right_eye[0]);
        let nose_offset = (self.nose[0] - eye_mid_x).abs();
        eye_dx < self.bbox[2] * 0.28 || nose_offset > eye_dx * 0.65
    }

    /// Returns `true` when eyes are clearly above the mouth (head upright, not sideways/upside-down).
    pub fn is_upright(&self) -> bool {
        let eye_mid_x = 0.5 * (self.left_eye[0] + self.right_eye[0]);
        let eye_mid_y = 0.5 * (self.left_eye[1] + self.right_eye[1]);
        let mouth_mid_x = 0.5 * (self.left_mouth[0] + self.right_mouth[0]);
        let mouth_mid_y = 0.5 * (self.left_mouth[1] + self.right_mouth[1]);
        let dy = mouth_mid_y - eye_mid_y;
        let dx = (mouth_mid_x - eye_mid_x).abs();
        dy > 0.03 && dy > dx * 0.75
    }

    /// Combined confidence favoring upright faces (used when picking best 90° orientation).
    pub fn upright_orientation_score(&self) -> f32 {
        let eye_mid_x = 0.5 * (self.left_eye[0] + self.right_eye[0]);
        let eye_mid_y = 0.5 * (self.left_eye[1] + self.right_eye[1]);
        let mouth_mid_x = 0.5 * (self.left_mouth[0] + self.right_mouth[0]);
        let mouth_mid_y = 0.5 * (self.left_mouth[1] + self.right_mouth[1]);
        let dy = mouth_mid_y - eye_mid_y;
        let dx = (mouth_mid_x - eye_mid_x).abs();
        let upright_bonus = if dy > 0.03 && dy > dx * 0.75 {
            1.0
        } else if dy > 0.0 {
            0.25
        } else {
            -0.5
        };
        // Reward eye-line being roughly horizontal when upright
        let eye_dx = (self.left_eye[0] - self.right_eye[0]).abs();
        let eye_dy = (self.left_eye[1] - self.right_eye[1]).abs();
        let horiz_bonus = if eye_dx > eye_dy { 0.15 } else { -0.15 };
        self.score + upright_bonus + horiz_bonus
    }

    /// Computes a standardized 3:4 clinical portrait crop `[x, y, w, h]` around the face.
    pub fn clinical_portrait_crop(&self, img_w: f32, img_h: f32) -> [f32; 4] {
        let fx = self.bbox[0] * img_w;
        let fy = self.bbox[1] * img_h;
        let fw = self.bbox[2] * img_w;
        let fh = self.bbox[3] * img_h;

        let cx = fx + fw * 0.5;
        let cy = fy + fh * 0.48;

        // Clinical head-and-shoulders height ≈ 2.25 × face height; 3:4 portrait aspect ratio
        let mut crop_h = (fh * 2.25).clamp(img_h * 0.35, img_h);
        let mut crop_w = crop_h * 0.75;
        if crop_w > img_w {
            crop_w = img_w;
            crop_h = (crop_w / 0.75).min(img_h);
        }

        let x0 = (cx - crop_w * 0.5).clamp(0.0, (img_w - crop_w).max(0.0));
        let y0 = (cy - crop_h * 0.46).clamp(0.0, (img_h - crop_h).max(0.0));
        [x0 / img_w, y0 / img_h, crop_w / img_w, crop_h / img_h]
    }
}

/// Rotates an image by `steps` × 90° clockwise (`0`, `1`, `2`, `3`).
fn rotate_90_cw(img: &DynamicImage, steps: u8) -> DynamicImage {
    match steps % 4 {
        1 => img.rotate90(),
        2 => img.rotate180(),
        3 => img.rotate270(),
        _ => img.clone(),
    }
}

/// Detects the primary face across `0°`, `90°`, `270°`, and `180°` orientations, returning
/// `(rotate_90_steps, face_in_rotated_coords, rotated_image)` so sideways or upside-down
/// extraoral photos are automatically oriented vertically (head up).
pub fn detect_upright_face_yunet(
    session: &mut Session,
    img: &DynamicImage,
) -> Option<(u8, DetectedFace, DynamicImage)> {
    // Fast path: check 0° first; accept immediately if face is high-confidence & clearly upright
    let f0 = detect_primary_face_yunet(session, img).ok().flatten();
    if let Some(face) = f0
        && face.score >= 0.80
        && face.is_upright()
    {
        return Some((0, face, img.clone()));
    }

    let mut best: Option<(f32, u8, DetectedFace, DynamicImage)> =
        f0.map(|face| (face.upright_orientation_score(), 0u8, face, img.clone()));

    for rot in [1u8, 3u8, 2u8] {
        let rotated = rotate_90_cw(img, rot);
        if let Ok(Some(face)) = detect_primary_face_yunet(session, &rotated) {
            let sc = face.upright_orientation_score();
            if best.as_ref().is_none_or(|(b, _, _, _)| sc > *b) {
                best = Some((sc, rot, face, rotated));
            }
        }
    }

    best.map(|(_, rot, face, rimg)| (rot, face, rimg))
}

/// Runs YuNet on a single extraoral photo to compute exact `(fine_angle_deg, crop_rect)`
/// for the 3:4 clinical carnet framing (returns `None` if YuNet is not installed or finds no face).
pub fn detect_extraoral_yunet_preset(
    img: &DynamicImage,
    slot: PhotoSlot,
) -> Option<(f32, [f32; 4])> {
    let yunet_path = default_yunet_model_path();
    if !yunet_path.exists() {
        return None;
    }
    let env = shared_ort_env().ok()?;
    let mut session = Session::builder(env)
        .ok()?
        .with_intra_threads(2)
        .ok()?
        .commit_from_file(&yunet_path)
        .ok()?;
    let face = detect_primary_face_yunet(&mut session, img).ok()??;
    let (w, h) = img.dimensions();
    let angle = if matches!(
        slot,
        PhotoSlot::ExtraoralProfile | PhotoSlot::ExtraoralProfile34
    ) {
        0.0
    } else {
        face.interpupillary_level_deg(w as f32, h as f32)
    };
    let crop = face.clinical_portrait_crop(w as f32, h as f32);
    Some((angle, crop))
}

/// Runs `face_detection_yunet_2023mar.onnx` (`[1, 3, 640, 640]` BGR) and returns the primary face.
pub fn detect_primary_face_yunet(
    session: &mut Session,
    img: &DynamicImage,
) -> Result<Option<DetectedFace>, String> {
    const SIZE: u32 = 640;
    let resized = img.resize_exact(SIZE, SIZE, FilterType::Triangle).to_rgb8();
    let plane = (SIZE * SIZE) as usize;
    let mut input = vec![0.0_f32; 3 * plane];
    for (idx, px) in resized.pixels().enumerate() {
        // OpenCV YuNet expects BGR in 0..255
        input[idx] = px[2] as f32;
        input[plane + idx] = px[1] as f32;
        input[2 * plane + idx] = px[0] as f32;
    }

    let tensor = Tensor::from_array(([1usize, 3, SIZE as usize, SIZE as usize], input))
        .map_err(|e| format!("Error creando tensor YuNet: {e}"))?;
    let outputs = session
        .run(ort::inputs!["input" => tensor])
        .map_err(|e| format!("Error ejecutando YuNet: {e}"))?;

    let mut best: Option<DetectedFace> = None;
    for (stride_idx, stride) in [8usize, 16, 32].into_iter().enumerate() {
        let cols = SIZE as usize / stride;
        let rows = SIZE as usize / stride;
        let (_, cls) = outputs[stride_idx]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        let (_, obj) = outputs[3 + stride_idx]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        let (_, bbox) = outputs[6 + stride_idx]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        let (_, kps) = outputs[9 + stride_idx]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;

        for r in 0..rows {
            for c in 0..cols {
                let i = r * cols + c;
                let s_cls = cls[i].clamp(0.0, 1.0);
                let s_obj = obj[i].clamp(0.0, 1.0);
                let score = (s_cls * s_obj).sqrt();
                if score < 0.72 || best.is_some_and(|b| score <= b.score) {
                    continue;
                }
                let sf = stride as f32;
                let inv = 1.0 / SIZE as f32;
                let cx = (c as f32 + bbox[i * 4]) * sf * inv;
                let cy = (r as f32 + bbox[i * 4 + 1]) * sf * inv;
                let bw = (bbox[i * 4 + 2].exp() * sf * inv).clamp(0.01, 1.0);
                let bh = (bbox[i * 4 + 3].exp() * sf * inv).clamp(0.01, 1.0);
                // Reject tiny false positives (e.g. lips/mustache in close-up intraoral photos)
                if bw < 0.14 || bh < 0.16 {
                    continue;
                }
                let x = (cx - bw * 0.5).clamp(0.0, 1.0 - bw);
                let y = (cy - bh * 0.5).clamp(0.0, 1.0 - bh);

                let kp = |k: usize| -> [f32; 2] {
                    [
                        ((c as f32 + kps[i * 10 + k * 2]) * sf * inv).clamp(0.0, 1.0),
                        ((r as f32 + kps[i * 10 + k * 2 + 1]) * sf * inv).clamp(0.0, 1.0),
                    ]
                };

                best = Some(DetectedFace {
                    score,
                    bbox: [x, y, bw, bh],
                    right_eye: kp(0),
                    left_eye: kp(1),
                    nose: kp(2),
                    right_mouth: kp(3),
                    left_mouth: kp(4),
                });
            }
        }
    }

    Ok(best)
}

/// Estimates smile likelihood from teeth luminance between YuNet's mouth corners.
fn estimate_mouth_smile_score(img: &DynamicImage, face: &DetectedFace) -> f32 {
    let (w, h) = img.dimensions();
    let x0 = (face.right_mouth[0].min(face.left_mouth[0]) * w as f32) as u32;
    let x1 =
        ((face.right_mouth[0].max(face.left_mouth[0]) * w as f32) as u32).min(w.saturating_sub(1));
    let ym = (0.5 * (face.right_mouth[1] + face.left_mouth[1]) * h as f32) as u32;
    let pad_y = ((face.bbox[3] * h as f32) * 0.08).max(4.0) as u32;
    let y0 = ym.saturating_sub(pad_y);
    let y1 = (ym + pad_y).min(h.saturating_sub(1));
    if x1 <= x0 + 2 || y1 <= y0 + 2 {
        return 0.0;
    }

    let mut bright_white = 0u32;
    let mut total = 0u32;
    let step_x = ((x1 - x0) / 24).max(1);
    let step_y = ((y1 - y0) / 12).max(1);
    let mut y = y0;
    while y <= y1 {
        let mut x = x0;
        while x <= x1 {
            let px = img.get_pixel(x, y);
            let r = px[0] as f32;
            let g = px[1] as f32;
            let b = px[2] as f32;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let sat = if max_c > 1.0 {
                (max_c - min_c) / max_c
            } else {
                0.0
            };
            if max_c > 165.0 && sat < 0.25 {
                bright_white += 1;
            }
            total += 1;
            x += step_x;
        }
        y += step_y;
    }
    if total == 0 {
        0.0
    } else {
        (bright_white as f32 / total as f32).clamp(0.0, 1.0)
    }
}

/// Encodes an image with `clip_vit_b32_vision_int8.onnx` into an L2-normalized 512-dim embedding.
pub fn encode_clip_vision(session: &mut Session, img: &DynamicImage) -> Result<[f32; 512], String> {
    const SIZE: u32 = 224;
    const MEAN: [f32; 3] = [0.481_454_7, 0.457_827_5, 0.408_210_7];
    const STD: [f32; 3] = [0.268_629_5, 0.261_302_6, 0.275_777_1];

    // Center-crop square then resize to 224x224 (standard CLIP preprocessing)
    let (w, h) = img.dimensions();
    let side = w.min(h);
    let cropped = img.crop_imm((w - side) / 2, (h - side) / 2, side, side);
    let resized = cropped
        .resize_exact(SIZE, SIZE, FilterType::Triangle)
        .to_rgb8();

    let plane = (SIZE * SIZE) as usize;
    let mut input = vec![0.0_f32; 3 * plane];
    for (idx, px) in resized.pixels().enumerate() {
        input[idx] = (px[0] as f32 / 255.0 - MEAN[0]) / STD[0];
        input[plane + idx] = (px[1] as f32 / 255.0 - MEAN[1]) / STD[1];
        input[2 * plane + idx] = (px[2] as f32 / 255.0 - MEAN[2]) / STD[2];
    }

    let tensor = Tensor::from_array(([1usize, 3, SIZE as usize, SIZE as usize], input))
        .map_err(|e| format!("Error creando tensor CLIP: {e}"))?;
    let outputs = session
        .run(ort::inputs!["pixel_values" => tensor])
        .map_err(|e| format!("Error ejecutando CLIP Vision: {e}"))?;

    let (_, embeds) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| e.to_string())?;
    if embeds.len() < 512 {
        return Err(format!("Embedding CLIP inválido (len={})", embeds.len()));
    }

    let mut out = [0.0_f32; 512];
    let mut norm_sq = 0.0_f32;
    for i in 0..512 {
        out[i] = embeds[i];
        norm_sq += embeds[i] * embeds[i];
    }
    let inv_norm = 1.0 / (norm_sq.sqrt() + 1e-8);
    for v in &mut out {
        *v *= inv_norm;
    }
    Ok(out)
}

fn dot_512(a: &[f32; 512], b: &[f32; 512]) -> f32 {
    let mut s = 0.0_f32;
    for i in 0..512 {
        s += a[i] * b[i];
    }
    s
}

fn prototype_for_slot(slot: PhotoSlot) -> &'static [f32; 512] {
    match slot {
        PhotoSlot::ExtraoralFrontalRest => &clip_prototypes::EXTRAORAL_FRONTAL_REST,
        PhotoSlot::ExtraoralFrontalSmile => &clip_prototypes::EXTRAORAL_FRONTAL_SMILE,
        PhotoSlot::ExtraoralProfile34 | PhotoSlot::ExtraoralProfile => {
            &clip_prototypes::EXTRAORAL_PROFILE
        }
        PhotoSlot::IntraoralFrontal => &clip_prototypes::INTRAORAL_FRONTAL,
        PhotoSlot::IntraoralRightLateral => &clip_prototypes::INTRAORAL_RIGHT_LATERAL,
        PhotoSlot::IntraoralLeftLateral => &clip_prototypes::INTRAORAL_LEFT_LATERAL,
        PhotoSlot::IntraoralUpperOcclusal => &clip_prototypes::INTRAORAL_UPPER_OCCLUSAL,
        PhotoSlot::IntraoralLowerOcclusal => &clip_prototypes::INTRAORAL_LOWER_OCCLUSAL,
    }
}

/// Computes normalized sharpness score in `0.0..=1.0` via grayscale Laplacian variance.
pub fn compute_sharpness_score(img: &DynamicImage) -> f32 {
    let gray = img.resize(256, 256, FilterType::Triangle).to_luma8();
    let (w, h) = gray.dimensions();
    if w < 4 || h < 4 {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    let mut sum_sq = 0.0_f64;
    let mut count = 0u64;
    for y in 1..(h - 1) {
        for x in 1..(w - 1) {
            let c = gray.get_pixel(x, y)[0] as f64;
            let lap = 4.0 * c
                - gray.get_pixel(x - 1, y)[0] as f64
                - gray.get_pixel(x + 1, y)[0] as f64
                - gray.get_pixel(x, y - 1)[0] as f64
                - gray.get_pixel(x, y + 1)[0] as f64;
            sum += lap;
            sum_sq += lap * lap;
            count += 1;
        }
    }
    let mean = sum / count as f64;
    let var = (sum_sq / count as f64 - mean * mean).max(0.0);
    (var.sqrt() as f32 / 35.0).clamp(0.0, 1.0)
}

/// Computes a clean 4:3 non-destructive crop around the dental arch (teeth + gingiva)
/// for intraoral clinical photographs, ignoring dark mirror/border margins.
pub fn compute_intraoral_crop_rect(img: &DynamicImage) -> Option<[f32; 4]> {
    let small = img.resize(160, 160, FilterType::Triangle).to_rgb8();
    let (sw, sh) = small.dimensions();
    if sw < 16 || sh < 16 {
        return None;
    }

    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for y in 0..sh {
        for x in 0..sw {
            let px = small.get_pixel(x, y);
            let r = px[0] as f32;
            let g = px[1] as f32;
            let b = px[2] as f32;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let sat = if max_c > 1.0 {
                (max_c - min_c) / max_c
            } else {
                0.0
            };

            // Tooth enamel (warm bright white/ivory) or oral mucosa (red/pink)
            let is_enamel = max_c > 145.0 && sat < 0.30 && r >= b * 0.95;
            let is_mucosa = r > 110.0 && r > g * 1.18 && r > b * 1.15 && max_c < 245.0;
            if is_enamel || is_mucosa {
                xs.push(x as f32 / sw as f32);
                ys.push(y as f32 / sh as f32);
            }
        }
    }

    if xs.len() < (sw * sh) as usize / 20 {
        return None;
    }
    xs.sort_by(|a, b| a.total_cmp(b));
    ys.sort_by(|a, b| a.total_cmp(b));

    let p05 = xs.len() / 20;
    let p95 = (xs.len() * 19 / 20).min(xs.len() - 1);
    let (mut x0, mut x1) = (xs[p05], xs[p95]);
    let (mut y0, mut y1) = (ys[p05], ys[p95]);

    // Expand by 12% clinical margin
    let bw = (x1 - x0).max(0.25);
    let bh = (y1 - y0).max(0.25);
    let cx = 0.5 * (x0 + x1);
    let cy = 0.5 * (y0 + y1);

    let (iw, ih) = img.dimensions();
    let iw = iw as f32;
    let ih = ih as f32;
    let mut crop_w = (bw * 1.24 * iw).clamp(iw * 0.45, iw);
    let mut crop_h = crop_w * 0.75; // 4:3 clinical intraoral aspect ratio
    if crop_h < bh * 1.24 * ih {
        crop_h = (bh * 1.24 * ih).min(ih);
        crop_w = (crop_h / 0.75).min(iw);
    }
    if crop_h > ih {
        crop_h = ih;
        crop_w = (crop_h / 0.75).min(iw);
    }

    x0 = (cx * iw - crop_w * 0.5).clamp(0.0, (iw - crop_w).max(0.0)) / iw;
    y0 = (cy * ih - crop_h * 0.5).clamp(0.0, (ih - crop_h).max(0.0)) / ih;
    x1 = (crop_w / iw).clamp(0.2, 1.0);
    y1 = (crop_h / ih).clamp(0.2, 1.0);

    // Only apply crop if it meaningfully trims at least 6% of the frame
    if x1 > 0.94 && y1 > 0.94 {
        return None;
    }
    Some([x0, y0, x1, y1])
}

/// Optional filename keyword boost (small tie-breaker when clinician named files).
fn filename_slot_boost(path: &Path, slot: PhotoSlot) -> f32 {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let hit = match slot {
        PhotoSlot::ExtraoralFrontalRest => name.contains("reposo") || name.contains("rest"),
        PhotoSlot::ExtraoralFrontalSmile => name.contains("sonrisa") || name.contains("smile"),
        PhotoSlot::ExtraoralProfile34 => {
            name.contains("3_4")
                || name.contains("3-4")
                || name.contains("34")
                || name.contains("oblic")
        }
        PhotoSlot::ExtraoralProfile => name.contains("perfil") || name.contains("profile"),
        PhotoSlot::IntraoralFrontal => {
            name.contains("intra") && (name.contains("front") || name.contains("frente"))
        }
        PhotoSlot::IntraoralRightLateral => name.contains("der") || name.contains("right"),
        PhotoSlot::IntraoralLeftLateral => name.contains("izq") || name.contains("left"),
        PhotoSlot::IntraoralUpperOcclusal => {
            (name.contains("oclus") || name.contains("occl"))
                && (name.contains("sup") || name.contains("upper"))
        }
        PhotoSlot::IntraoralLowerOcclusal => {
            (name.contains("oclus") || name.contains("occl"))
                && (name.contains("inf") || name.contains("lower"))
        }
    };
    if hit { 0.08 } else { 0.0 }
}

/// Picks the 90°-CW rotation (`0..=3`) that orients an occlusal photo vertically according to
/// clinical convention:
/// - **Upper occlusal** (`is_upper = true`): incisors/horseshoe apex point **UP** (`enamel_y` minimum).
/// - **Lower occlusal** (`is_upper = false`): incisors/horseshoe apex point **DOWN** (`enamel_y` maximum).
pub fn choose_occlusal_rotation_steps(enamel_offset: (f32, f32), is_upper: bool) -> u8 {
    let (ox, oy) = enamel_offset;
    let mut best_rot = 0u8;
    let mut best_score = f32::NEG_INFINITY;
    for rot in 0u8..4 {
        // Rotating a vector (ox, oy) clockwise in image coordinates (x right, y down):
        let (_rx, ry) = match rot {
            1 => (-oy, ox),
            2 => (-ox, -oy),
            3 => (oy, -ox),
            _ => (ox, oy),
        };
        let score = if is_upper { -ry } else { ry };
        if score > best_score {
            best_score = score;
            best_rot = rot;
        }
    }
    best_rot
}

/// Computes `(enamel_centroid_x - oral_box_cx, enamel_centroid_y - oral_box_cy)` for an occlusal photo.
fn compute_occlusal_enamel_offset(img: &DynamicImage) -> Option<(f32, f32)> {
    let small = img.resize(160, 160, FilterType::Triangle).to_rgb8();
    let (sw, sh) = small.dimensions();
    let mut ex = 0.0_f64;
    let mut ey = 0.0_f64;
    let mut e_cnt = 0u64;
    let mut mx = 0.0_f64;
    let mut my = 0.0_f64;
    let mut m_cnt = 0u64;
    for y in 0..sh {
        for x in 0..sw {
            let px = small.get_pixel(x, y);
            let r = px[0] as f32;
            let g = px[1] as f32;
            let b = px[2] as f32;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let sat = if max_c > 1.0 {
                (max_c - min_c) / max_c
            } else {
                0.0
            };
            let nx = x as f64 / sw as f64;
            let ny = y as f64 / sh as f64;
            if max_c > 145.0 && sat < 0.30 && r >= b * 0.95 {
                ex += nx;
                ey += ny;
                e_cnt += 1;
                mx += nx;
                my += ny;
                m_cnt += 1;
            } else if r > 110.0 && r > g * 1.18 && r > b * 1.15 && max_c < 245.0 {
                mx += nx;
                my += ny;
                m_cnt += 1;
            }
        }
    }
    if e_cnt < 30 || m_cnt < 60 {
        return None;
    }
    Some((
        (ex / e_cnt as f64 - mx / m_cnt as f64) as f32,
        (ey / e_cnt as f64 - my / m_cnt as f64) as f32,
    ))
}

/// Computes the normalized `(cx, cy)` centroid of bright tooth-enamel pixels
/// to help disambiguate Right vs Left buccal views and Upper vs Lower occlusal views.
fn compute_enamel_centroid(img: &DynamicImage) -> Option<(f32, f32)> {
    let small = img.resize(160, 160, FilterType::Triangle).to_rgb8();
    let (sw, sh) = small.dimensions();
    let mut sum_x = 0.0_f64;
    let mut sum_y = 0.0_f64;
    let mut count = 0u64;
    for y in 0..sh {
        for x in 0..sw {
            let px = small.get_pixel(x, y);
            let r = px[0] as f32;
            let g = px[1] as f32;
            let b = px[2] as f32;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let sat = if max_c > 1.0 {
                (max_c - min_c) / max_c
            } else {
                0.0
            };
            if max_c > 150.0 && sat < 0.28 && r >= b * 0.95 {
                sum_x += x as f64 / sw as f64;
                sum_y += y as f64 / sh as f64;
                count += 1;
            }
        }
    }
    if count < 40 {
        return None;
    }
    Some(((sum_x / count as f64) as f32, (sum_y / count as f64) as f32))
}

pub struct FolderImportResult {
    pub total_scanned: usize,
    pub assignments: Vec<(PhotoSlot, PhotoEditRecord, f32)>,
    /// Top ranked candidate photos from the scanned folder for each of the 8 slots.
    pub candidates_by_slot: Vec<(PhotoSlot, Vec<(PhotoEditRecord, f32)>)>,
}

/// Scans a folder of clinical photos (`.heic/.heif/.jpg/.jpeg/.png`), runs local
/// CLIP ViT-B/32 Vision + YuNet face/landmark detection + sharpness scoring, selects the
/// best photo for each of the 8 orthodontic views, and computes non-destructive crops & leveling.
pub fn analyze_photo_folder(folder: &Path) -> Result<FolderImportResult, String> {
    let mut image_paths = Vec::new();
    let entries = std::fs::read_dir(folder).map_err(|e| format!("Error leyendo carpeta: {e}"))?;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let is_img = p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "heic" | "heif"
            )
        });
        if is_img {
            image_paths.push(p);
        }
    }
    image_paths.sort();

    if image_paths.is_empty() {
        return Err("No se encontraron imágenes (.heic, .jpg, .png) en la carpeta.".into());
    }

    let env = shared_ort_env()?;
    let clip_path = default_clip_vision_model_path();
    let yunet_path = default_yunet_model_path();

    let mut clip_sess = if clip_path.exists() {
        Some(
            Session::builder(env)
                .map_err(|e| e.to_string())?
                .with_intra_threads(4)
                .map_err(|e| e.to_string())?
                .commit_from_file(&clip_path)
                .map_err(|e| format!("Error cargando CLIP Vision ONNX: {e}"))?,
        )
    } else {
        None
    };

    let mut yunet_sess = if yunet_path.exists() {
        Some(
            Session::builder(env)
                .map_err(|e| e.to_string())?
                .with_intra_threads(4)
                .map_err(|e| e.to_string())?
                .commit_from_file(&yunet_path)
                .map_err(|e| format!("Error cargando YuNet ONNX: {e}"))?,
        )
    } else {
        None
    };

    if clip_sess.is_none() && yunet_sess.is_none() {
        return Err(
            "Descarga primero los modelos de Fotografías IA (YuNet + CLIP) en 'Modelos IA'.".into(),
        );
    }

    struct Candidate {
        path: PathBuf,
        dims: (u32, u32),
        rotate_90_steps: u8,
        face: Option<DetectedFace>,
        intra_crop: Option<[f32; 4]>,
        occlusal_offset: Option<(f32, f32)>,
        scores: [f32; 9],
    }

    let mut candidates = Vec::new();
    for path in &image_paths {
        let Ok(bytes) = read_image_bytes_supporting_heic(path) else {
            continue;
        };
        let Ok(orig_img) = image::load_from_memory(&bytes) else {
            continue;
        };
        let sharpness = compute_sharpness_score(&orig_img);
        let (rotate_90_steps, face, img) = match yunet_sess.as_mut() {
            Some(sess) => match detect_upright_face_yunet(sess, &orig_img) {
                Some((rot, f, rimg)) => (rot, Some(f), rimg),
                None => (0, None, orig_img),
            },
            None => (0, None, orig_img),
        };
        let dims = img.dimensions();
        let clip_embed = match clip_sess.as_mut() {
            Some(sess) => encode_clip_vision(sess, &img).ok(),
            None => None,
        };

        let mut scores = [0.0_f32; 9];
        let is_portrait = dims.1 > dims.0;
        let has_face = face.is_some();
        let smile_score = face
            .as_ref()
            .map_or(0.0, |f| estimate_mouth_smile_score(&img, f));
        let enamel_centroid = if !has_face {
            compute_enamel_centroid(&img)
        } else {
            None
        };
        let occlusal_offset = if !has_face {
            compute_occlusal_enamel_offset(&img)
        } else {
            None
        };

        for (slot_idx, &slot) in ALL_PHOTO_SLOTS.iter().enumerate() {
            let mut s = clip_embed
                .as_ref()
                .map_or(0.0, |emb| dot_512(emb, prototype_for_slot(slot)));

            // Strong structural priors from YuNet face detection
            if slot.is_extraoral() {
                if has_face {
                    s += 0.12;
                } else {
                    s -= 0.18;
                }
                if is_portrait {
                    s += 0.03;
                }
                if let Some(ref f) = face {
                    let prof = f.looks_profile();
                    match slot {
                        PhotoSlot::ExtraoralProfile => {
                            s += if prof { 0.10 } else { -0.06 };
                        }
                        PhotoSlot::ExtraoralFrontalSmile => {
                            s += if !prof { 0.04 } else { -0.08 };
                            s += (smile_score - 0.12) * 0.25;
                        }
                        PhotoSlot::ExtraoralFrontalRest => {
                            s += if !prof { 0.04 } else { -0.08 };
                            s += (0.12 - smile_score) * 0.25;
                        }
                        _ => {}
                    }
                }
            } else {
                // Intraoral views should NOT contain a full extraoral face
                if has_face {
                    s -= 0.18;
                } else {
                    s += 0.06;
                    if let Some((cx, cy)) = enamel_centroid {
                        match slot {
                            PhotoSlot::IntraoralFrontal => {
                                // Frontal view has horizontally centered enamel distribution
                                let sym = (0.5 - (cx - 0.5).abs() * 2.0).clamp(0.0, 1.0);
                                s += (sym - 0.5) * 0.12;
                            }
                            PhotoSlot::IntraoralRightLateral => {
                                s += ((0.5 - cx) * 0.14).clamp(-0.04, 0.04);
                            }
                            PhotoSlot::IntraoralLeftLateral => {
                                s += ((cx - 0.5) * 0.14).clamp(-0.04, 0.04);
                            }
                            PhotoSlot::IntraoralUpperOcclusal => {
                                s += ((0.5 - cy) * 0.14).clamp(-0.04, 0.04);
                            }
                            PhotoSlot::IntraoralLowerOcclusal => {
                                s += ((cy - 0.5) * 0.14).clamp(-0.04, 0.04);
                            }
                            _ => {}
                        }
                    }
                }
            }

            s += filename_slot_boost(path, slot);
            s += sharpness * 0.025;
            scores[slot_idx] = s;
        }

        let intra_crop = if !has_face {
            compute_intraoral_crop_rect(&img)
        } else {
            None
        };

        candidates.push(Candidate {
            path: path.clone(),
            dims,
            rotate_90_steps,
            face,
            intra_crop,
            occlusal_offset,
            scores,
        });
    }

    // Optimal 1-to-1 greedy assignment across all (candidate, slot) pairs sorted by score descending
    let mut pairs: Vec<(f32, usize, usize)> = Vec::with_capacity(candidates.len() * 9);
    for (ci, c) in candidates.iter().enumerate() {
        for (si, &sc) in c.scores.iter().enumerate() {
            pairs.push((sc, ci, si));
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut used_cand = vec![false; candidates.len()];
    let mut used_slot = [false; 9];
    let mut assignments = Vec::new();

    let build_edit = |cand: &Candidate, slot: PhotoSlot| -> PhotoEditRecord {
        let mut edit = PhotoEditRecord {
            path: cand.path.display().to_string(),
            ..Default::default()
        };
        if slot.is_extraoral() {
            if let Some(ref f) = cand.face {
                edit.rotate_90_steps = cand.rotate_90_steps;
                if !matches!(
                    slot,
                    PhotoSlot::ExtraoralProfile | PhotoSlot::ExtraoralProfile34
                ) {
                    edit.fine_angle_deg =
                        f.interpupillary_level_deg(cand.dims.0 as f32, cand.dims.1 as f32);
                }
                edit.crop_rect =
                    Some(f.clinical_portrait_crop(cand.dims.0 as f32, cand.dims.1 as f32));
            }
        } else {
            // Apply clinical mirror/orientation protocol for intraorals (original file stays intact)
            match slot {
                PhotoSlot::IntraoralRightLateral | PhotoSlot::IntraoralLeftLateral => {
                    edit.flip_horizontal = true;
                    edit.crop_rect = cand
                        .intra_crop
                        .map(|[cx, cy, cw, ch]| [(1.0 - cx - cw).clamp(0.0, 1.0), cy, cw, ch]);
                }
                PhotoSlot::IntraoralUpperOcclusal | PhotoSlot::IntraoralLowerOcclusal => {
                    let is_upper = slot == PhotoSlot::IntraoralUpperOcclusal;
                    // Orient horseshoe arch upright using enamel centroid vs oral cavity center
                    // (incisors UP for Upper, incisors DOWN for Lower) instead of blind 180°.
                    let rot = cand
                        .occlusal_offset
                        .map_or(2u8, |off| choose_occlusal_rotation_steps(off, is_upper));
                    edit.rotate_90_steps = rot;
                    edit.flip_horizontal = true;
                    // Map crop rect into post-rotation + horizontal-flip coordinates
                    edit.crop_rect = cand.intra_crop.map(|[cx, cy, cw, ch]| {
                        let (rx, ry, rw, rh) = match rot {
                            1 => ((1.0 - cy - ch).clamp(0.0, 1.0), cx, ch, cw),
                            2 => (
                                (1.0 - cx - cw).clamp(0.0, 1.0),
                                (1.0 - cy - ch).clamp(0.0, 1.0),
                                cw,
                                ch,
                            ),
                            3 => (cy, (1.0 - cx - cw).clamp(0.0, 1.0), ch, cw),
                            _ => (cx, cy, cw, ch),
                        };
                        [(1.0 - rx - rw).clamp(0.0, 1.0), ry, rw, rh]
                    });
                }
                _ => {
                    edit.crop_rect = cand.intra_crop;
                }
            }
        }
        edit
    };

    for (score, ci, si) in pairs {
        if used_cand[ci] || used_slot[si] {
            continue;
        }
        used_cand[ci] = true;
        used_slot[si] = true;

        let cand = &candidates[ci];
        let slot = ALL_PHOTO_SLOTS[si];
        let edit = build_edit(cand, slot);
        assignments.push((slot, edit, score));
    }

    // Build top-6 candidate list per slot so the clinician can swap to any other photo in 1 click
    let mut candidates_by_slot = Vec::with_capacity(8);
    for (si, &slot) in ALL_PHOTO_SLOTS.iter().enumerate() {
        let mut ranked: Vec<(f32, usize)> = candidates
            .iter()
            .enumerate()
            .map(|(ci, c)| (c.scores[si], ci))
            .collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        let top: Vec<(PhotoEditRecord, f32)> = ranked
            .into_iter()
            .take(6)
            .map(|(sc, ci)| (build_edit(&candidates[ci], slot), sc))
            .collect();
        candidates_by_slot.push((slot, top));
    }

    Ok(FolderImportResult {
        total_scanned: image_paths.len(),
        assignments,
        candidates_by_slot,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_face(
        right_eye: [f32; 2],
        left_eye: [f32; 2],
        right_mouth: [f32; 2],
        left_mouth: [f32; 2],
    ) -> DetectedFace {
        DetectedFace {
            score: 0.90,
            bbox: [0.2, 0.2, 0.6, 0.6],
            right_eye,
            left_eye,
            nose: [0.5, 0.5],
            right_mouth,
            left_mouth,
        }
    }

    #[test]
    fn upright_face_orientation_scoring_prefers_vertical_head() {
        let upright = mk_face([0.40, 0.35], [0.60, 0.35], [0.42, 0.62], [0.58, 0.62]);
        let sideways = mk_face([0.35, 0.40], [0.35, 0.60], [0.62, 0.42], [0.62, 0.58]);
        let upside_down = mk_face([0.60, 0.65], [0.40, 0.65], [0.58, 0.38], [0.42, 0.38]);

        assert!(upright.is_upright());
        assert!(!sideways.is_upright());
        assert!(!upside_down.is_upright());

        assert!(upright.upright_orientation_score() > sideways.upright_orientation_score() + 0.5);
        assert!(
            upright.upright_orientation_score() > upside_down.upright_orientation_score() + 1.0
        );
    }

    #[test]
    fn occlusal_rotation_orients_upper_up_and_lower_down() {
        assert_eq!(choose_occlusal_rotation_steps((0.0, -0.2), true), 0);
        assert_eq!(choose_occlusal_rotation_steps((0.2, 0.0), true), 3);
        assert_eq!(choose_occlusal_rotation_steps((0.0, 0.2), true), 2);
        assert_eq!(choose_occlusal_rotation_steps((-0.2, 0.0), false), 3);
        assert_eq!(choose_occlusal_rotation_steps((0.0, 0.2), false), 0);
    }
}
