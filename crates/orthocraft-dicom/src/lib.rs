//! `orthocraft-dicom` — Pure-Rust dental CBCT / DICOM volume loader,
//! synchronized MPR slicer (Axial / Coronal / Sagittal), Window/Level presets,
//! and curved panoramic (OPG) reconstruction.

use std::path::{Path, PathBuf};

use dicom_object::open_file;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DicomError {
    #[error("No se encontraron archivos DICOM válidos en la carpeta")]
    EmptySeries,
    #[error("No se pudo leer la carpeta DICOM: {0}")]
    Io(#[from] std::io::Error),
    #[error("Error decodificando archivo DICOM: {0}")]
    Parse(String),
    #[error("Dimensiones inconsistentes entre cortes ({expected:?} vs {actual:?})")]
    DimensionMismatch {
        expected: [usize; 2],
        actual: [usize; 2],
    },
    #[error("Profundidad de bits no soportada ({0} bits)")]
    UnsupportedBits(u16),
}

/// 3D volumetric rendering modes for dental CBCT visualization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VolumeRenderMode {
    #[default]
    Bone3D,
    DentalEnamel,
    BoneDensity,
    Mip,
    XRaySum,
    SoftTissue,
    Airway,
}

impl VolumeRenderMode {
    pub const ALL: [Self; 7] = [
        Self::Bone3D,
        Self::DentalEnamel,
        Self::BoneDensity,
        Self::Mip,
        Self::XRaySum,
        Self::SoftTissue,
        Self::Airway,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bone3D => "Hueso 3D",
            Self::DentalEnamel => "Dientes / Esmalte",
            Self::BoneDensity => "Densidad ósea (HU)",
            Self::Mip => "MIP (Máx.)",
            Self::XRaySum => "Radiográfico",
            Self::SoftTissue => "Tejido blando",
            Self::Airway => "Vía aérea",
        }
    }
}

/// Dental CBCT / CT Window-Level presets (Hounsfield Units).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowPreset {
    #[default]
    Bone,
    DentalEnamel,
    SoftTissue,
    Airway,
}

impl WindowPreset {
    pub const ALL: [Self; 4] = [
        Self::Bone,
        Self::DentalEnamel,
        Self::SoftTissue,
        Self::Airway,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bone => "Hueso",
            Self::DentalEnamel => "Esmalte / Dental",
            Self::SoftTissue => "Tejido blando",
            Self::Airway => "Vía aérea",
        }
    }

    pub fn window_level(self) -> (f32, f32) {
        match self {
            Self::Bone => (2200.0, 600.0),
            Self::DentalEnamel => (3600.0, 1400.0),
            Self::SoftTissue => (450.0, 40.0),
            Self::Airway => (1200.0, -450.0),
        }
    }
}

/// Orthogonal Multi-Planar Reconstruction (MPR) orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MprPlane {
    Axial,
    Coronal,
    Sagittal,
}

impl MprPlane {
    pub fn label(self) -> &'static str {
        match self {
            Self::Axial => "Axial",
            Self::Coronal => "Coronal",
            Self::Sagittal => "Sagital",
        }
    }
}

/// Compact 3D dental CBCT volume stored in signed 16-bit Hounsfield Units (HU).
#[derive(Debug, Clone)]
pub struct DicomVolume {
    /// `[nx (cols), ny (rows), nz (slices)]`
    pub dims: [usize; 3],
    /// Physical voxel size in millimeters: `[sx, sy, sz]`
    pub spacing_mm: [f64; 3],
    /// Row-major HU buffer: `z * (nx * ny) + y * nx + x`
    pub voxels: Vec<i16>,
    pub series_label: String,
    pub modality: String,
    pub min_hu: i16,
    pub max_hu: i16,
}

impl DicomVolume {
    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> i16 {
        let [nx, ny, nz] = self.dims;
        if x >= nx || y >= ny || z >= nz {
            return -1000;
        }
        self.voxels[z * nx * ny + y * nx + x]
    }

    /// Trilinear HU sampling in continuous millimeter coordinates.
    ///
    /// NOTE (known limitation): `ImageOrientationPatient` is not applied yet;
    /// volumes are assumed axial and axis-aligned (valid for current dental CBCT series).
    pub fn sample_mm(&self, x_mm: f64, y_mm: f64, z_mm: f64) -> f32 {
        let [nx, ny, nz] = self.dims;
        let [sx, sy, sz] = self.spacing_mm;
        let fx = x_mm / sx.max(1e-6);
        let fy = y_mm / sy.max(1e-6);
        let fz = z_mm / sz.max(1e-6);
        if fx < 0.0 || fy < 0.0 || fz < 0.0 {
            return -1000.0;
        }
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let z0 = fz.floor() as usize;
        if x0 >= nx || y0 >= ny || z0 >= nz {
            return -1000.0;
        }
        let x1 = (x0 + 1).min(nx - 1);
        let y1 = (y0 + 1).min(ny - 1);
        let z1 = (z0 + 1).min(nz - 1);
        let tx = (fx - x0 as f64) as f32;
        let ty = (fy - y0 as f64) as f32;
        let tz = (fz - z0 as f64) as f32;

        let c000 = self.get(x0, y0, z0) as f32;
        let c100 = self.get(x1, y0, z0) as f32;
        let c010 = self.get(x0, y1, z0) as f32;
        let c110 = self.get(x1, y1, z0) as f32;
        let c001 = self.get(x0, y0, z1) as f32;
        let c101 = self.get(x1, y0, z1) as f32;
        let c011 = self.get(x0, y1, z1) as f32;
        let c111 = self.get(x1, y1, z1) as f32;

        let c00 = c000 + (c100 - c000) * tx;
        let c10 = c010 + (c110 - c010) * tx;
        let c01 = c001 + (c101 - c001) * tx;
        let c11 = c011 + (c111 - c011) * tx;
        let c0 = c00 + (c10 - c00) * ty;
        let c1 = c01 + (c11 - c01) * ty;
        c0 + (c1 - c0) * tz
    }

    pub fn size_mm(&self) -> [f64; 3] {
        [
            self.dims[0] as f64 * self.spacing_mm[0],
            self.dims[1] as f64 * self.spacing_mm[1],
            self.dims[2] as f64 * self.spacing_mm[2],
        ]
    }

    /// Default 7-point dental horseshoe panoramic curve in axial millimeter coordinates.
    pub fn default_panoramic_curve_mm(&self) -> Vec<[f64; 2]> {
        let [w_mm, h_mm, _] = self.size_mm();
        let cx = w_mm * 0.5;
        let cy = h_mm * 0.56;
        let rx = w_mm * 0.30;
        let ry = h_mm * 0.32;
        let n = 7usize;
        (0..n)
            .map(|i| {
                let t = (i as f64) / ((n - 1) as f64) * 2.0 - 1.0;
                let ang = t * (std::f64::consts::PI * 0.48);
                [cx + rx * ang.sin(), cy - ry * ang.cos()]
            })
            .collect()
    }
}

struct ParsedSlice {
    sort_key: f64,
    z_mm: Option<f64>,
    rows: usize,
    cols: usize,
    spacing_xy: [f64; 2],
    thickness: f64,
    series_label: String,
    modality: String,
    pixels: Vec<i16>,
}

fn collect_candidate_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_candidate_files(&path, out)?;
        } else if path.is_file() {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase());
            // DICOM files often have .dcm/.dicom or no extension at all
            if ext.is_none() || matches!(ext.as_deref(), Some("dcm" | "dicom" | "ima")) {
                out.push(path);
            }
        }
    }
    Ok(())
}

fn parse_multi_f64(raw: &str) -> Vec<f64> {
    raw.split('\\')
        .filter_map(|p| p.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .collect()
}

/// Loads either a directory of `.dcm` slices OR a single (mono-frame or multi-frame) `.dcm` file.
pub fn load_dicom_path(path: &Path) -> Result<DicomVolume, DicomError> {
    if path.is_dir() {
        load_dicom_series_from_dir(path)
    } else {
        load_dicom_single_file(path)
    }
}

/// Loads a single `.dcm` file (supports both single-frame radiographs and multi-frame CBCT volumes).
pub fn load_dicom_single_file(path: &Path) -> Result<DicomVolume, DicomError> {
    let slices = parse_dicom_file(path)?;
    if slices.is_empty() {
        return Err(DicomError::EmptySeries);
    }
    assemble_volume(slices)
}

fn parse_dicom_file(path: &Path) -> Result<Vec<ParsedSlice>, DicomError> {
    let obj = open_file(path).map_err(|e| DicomError::Parse(e.to_string()))?;
    let Some(rows) = obj
        .element_by_name("Rows")
        .ok()
        .and_then(|e| e.to_int::<u16>().ok())
    else {
        return Err(DicomError::EmptySeries);
    };
    let Some(cols) = obj
        .element_by_name("Columns")
        .ok()
        .and_then(|e| e.to_int::<u16>().ok())
    else {
        return Err(DicomError::EmptySeries);
    };
    let num_frames = obj
        .element_by_name("NumberOfFrames")
        .ok()
        .and_then(|e| e.to_str().ok())
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(1);
    let bits = obj
        .element_by_name("BitsAllocated")
        .ok()
        .and_then(|e| e.to_int::<u16>().ok())
        .unwrap_or(16);
    if bits != 8 && bits != 16 {
        return Err(DicomError::UnsupportedBits(bits));
    }
    let is_signed = obj
        .element_by_name("PixelRepresentation")
        .ok()
        .and_then(|e| e.to_int::<u16>().ok())
        .unwrap_or(0)
        != 0;
    let slope = obj
        .element_by_name("RescaleSlope")
        .ok()
        .and_then(|e| e.to_str().ok())
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v != 0.0)
        .unwrap_or(1.0);
    let intercept = obj
        .element_by_name("RescaleIntercept")
        .ok()
        .and_then(|e| e.to_str().ok())
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);

    let spacing_xy = obj
        .element_by_name("PixelSpacing")
        .ok()
        .and_then(|e| e.to_str().ok())
        .map(|s| parse_multi_f64(&s))
        .filter(|v| v.len() >= 2 && v[0] > 0.0 && v[1] > 0.0)
        .map(|v| [v[1], v[0]])
        .unwrap_or([0.3, 0.3]);
    let thickness = obj
        .element_by_name("SpacingBetweenSlices")
        .or_else(|_| obj.element_by_name("SliceThickness"))
        .ok()
        .and_then(|e| e.to_str().ok())
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(spacing_xy[0]);
    // NOTE (known limitation): `ImageOrientationPatient` is not read/applied yet;
    // slices are assumed axial and axis-aligned (valid for current dental CBCT series).
    let z_mm = obj
        .element_by_name("ImagePositionPatient")
        .ok()
        .and_then(|e| e.to_str().ok())
        .map(|s| parse_multi_f64(&s))
        .filter(|v| v.len() >= 3)
        .map(|v| v[2]);
    let inst_num = obj
        .element_by_name("InstanceNumber")
        .ok()
        .and_then(|e| e.to_int::<i32>().ok())
        .unwrap_or(0) as f64;
    let series_label = obj
        .element_by_name("SeriesDescription")
        .ok()
        .and_then(|e| e.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Serie DICOM")
                .to_string()
        });
    let modality = obj
        .element_by_name("Modality")
        .ok()
        .and_then(|e| e.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "CBCT".to_string());

    let pd = obj
        .element_by_name("PixelData")
        .map_err(|e| DicomError::Parse(e.to_string()))?;
    let bytes = pd
        .to_bytes()
        .map_err(|e| DicomError::Parse(e.to_string()))?;
    let frame_px = (rows as usize) * (cols as usize);
    let bytes_per_px = if bits == 16 { 2 } else { 1 };
    let frame_bytes = frame_px * bytes_per_px;
    let avail_frames = bytes.len() / frame_bytes.max(1);
    let frames = num_frames.min(avail_frames);
    if frames == 0 {
        return Err(DicomError::Parse(
            "PixelData vacío o comprimido (JPEG/JPEG2000 no soportado aún)".to_string(),
        ));
    }

    let mut out = Vec::with_capacity(frames);
    for f in 0..frames {
        let start = f * frame_bytes;
        let slice_bytes = &bytes[start..start + frame_bytes];
        let mut pixels = Vec::with_capacity(frame_px);
        if bits == 16 {
            for &chunk in slice_bytes.as_chunks::<2>().0 {
                let raw = if is_signed {
                    i16::from_le_bytes(chunk) as f64
                } else {
                    u16::from_le_bytes(chunk) as f64
                };
                let hu = (raw * slope + intercept).round().clamp(-32768.0, 32767.0) as i16;
                pixels.push(hu);
            }
        } else {
            for &b in slice_bytes {
                let raw = if is_signed { b as i8 as f64 } else { b as f64 };
                let hu = (raw * slope + intercept).round().clamp(-32768.0, 32767.0) as i16;
                pixels.push(hu);
            }
        }
        let z_val = z_mm.map(|z0| z0 + f as f64 * thickness);
        out.push(ParsedSlice {
            sort_key: z_val.unwrap_or(inst_num + f as f64),
            z_mm: z_val,
            rows: rows as usize,
            cols: cols as usize,
            spacing_xy,
            thickness,
            series_label: series_label.clone(),
            modality: modality.clone(),
            pixels,
        });
    }
    Ok(out)
}

/// Loads an uncompressed dental CBCT / CT DICOM series from `dir` (recursively).
/// Slices are sorted by `ImagePositionPatient.z` (or `InstanceNumber` fallback).
pub fn load_dicom_series_from_dir(dir: &Path) -> Result<DicomVolume, DicomError> {
    let mut files = Vec::new();
    collect_candidate_files(dir, &mut files)?;
    files.sort();

    let mut slices: Vec<ParsedSlice> = Vec::new();
    let mut last_err: Option<DicomError> = None;
    for path in files {
        match parse_dicom_file(&path) {
            Ok(mut parsed) => slices.append(&mut parsed),
            Err(e) => last_err = Some(e),
        }
    }
    if slices.is_empty() {
        return Err(last_err.unwrap_or(DicomError::EmptySeries));
    }
    assemble_volume(slices)
}

fn assemble_volume(mut slices: Vec<ParsedSlice>) -> Result<DicomVolume, DicomError> {
    slices.sort_by(|a, b| a.sort_key.total_cmp(&b.sort_key));

    let expected_dims = [slices[0].cols, slices[0].rows];
    for s in &slices {
        if [s.cols, s.rows] != expected_dims {
            return Err(DicomError::DimensionMismatch {
                expected: expected_dims,
                actual: [s.cols, s.rows],
            });
        }
    }

    // Estimate true Z slice spacing from consecutive ImagePositionPatient values when available
    let sz = if slices.len() >= 2
        && let (Some(z0), Some(z1)) = (slices[0].z_mm, slices[1].z_mm)
        && (z1 - z0).abs() > 1e-3
    {
        (z1 - z0).abs()
    } else {
        slices[0].thickness
    };

    let nz = slices.len();
    let mut voxels = Vec::with_capacity(expected_dims[0] * expected_dims[1] * nz);
    let mut min_hu = i16::MAX;
    let mut max_hu = i16::MIN;
    let series_label = slices[0].series_label.clone();
    let modality = slices[0].modality.clone();
    let [sx, sy] = slices[0].spacing_xy;

    for s in slices {
        for &v in &s.pixels {
            if v < min_hu {
                min_hu = v;
            }
            if v > max_hu {
                max_hu = v;
            }
            voxels.push(v);
        }
    }

    Ok(DicomVolume {
        dims: [expected_dims[0], expected_dims[1], nz],
        spacing_mm: [sx, sy, sz],
        voxels,
        series_label,
        modality,
        min_hu,
        max_hu,
    })
}

/// Generates a lightweight synthetic dental CBCT phantom (128×128×96, 0.7 mm isotropic)
/// with cortical mandible/maxilla arches, enamel-density teeth, soft tissue, and airway lumen
/// so the MPR & curved panoramic viewer can be explored immediately without external `.dcm` files.
pub fn generate_demo_cbct() -> DicomVolume {
    let [nx, ny, nz] = [128usize, 128usize, 96usize];
    let sp = 0.7_f64;
    let mut voxels = vec![-950_i16; nx * ny * nz];
    let cx = nx as f64 * 0.5;
    let cy = ny as f64 * 0.56;

    for z in 0..nz {
        let z_norm = z as f64 / (nz - 1) as f64;
        for y in 0..ny {
            for x in 0..nx {
                let dx = (x as f64 - cx) / 38.0;
                let dy = (y as f64 - cy) / 40.0;
                let r_head = (dx * dx + (dy + 0.15) * (dy + 0.15)).sqrt();
                let mut hu = -950_i16;

                // Soft-tissue head outline
                if r_head < 1.15 {
                    hu = 45;
                }
                // Posterior airway lumen
                let ax = (x as f64 - cx) / 10.0;
                let ay = (y as f64 - (cy + 14.0)) / 9.0;
                if ax * ax + ay * ay < 1.0 {
                    hu = -920;
                }

                // Horseshoe dental arch distance
                let ang = (x as f64 - cx).atan2(-(y as f64 - cy));
                if ang.abs() < 1.65 {
                    let tx = cx + 38.0 * ang.sin();
                    let ty = cy - 41.0 * ang.cos();
                    let d_arch = ((x as f64 - tx).powi(2) + (y as f64 - ty).powi(2)).sqrt();

                    // Lower mandible bone (z 0.14..0.44) & upper maxilla (z 0.54..0.82)
                    let in_mand = (0.14..=0.44).contains(&z_norm);
                    let in_max = (0.54..=0.82).contains(&z_norm);
                    if (in_mand || in_max) && d_arch < 7.5 {
                        hu = if d_arch > 4.6 { 1150 } else { 420 };
                    }
                    // Individual tooth crowns along the arch (enamel shell + dentin core)
                    let tooth_wave = ((ang / 1.65) * 7.0 * std::f64::consts::PI).cos().abs();
                    let in_lower_teeth = (0.38..=0.50).contains(&z_norm);
                    let in_upper_teeth = (0.48..=0.60).contains(&z_norm);
                    if (in_lower_teeth || in_upper_teeth) && d_arch < 4.5 && tooth_wave > 0.32 {
                        hu = if d_arch > 2.6 { 2250 } else { 1550 };
                    }
                }

                voxels[z * nx * ny + y * nx + x] = hu;
            }
        }
    }

    DicomVolume {
        dims: [nx, ny, nz],
        spacing_mm: [sp, sp, sp],
        voxels,
        series_label: "Demo CBCT Dental".to_string(),
        modality: "CBCT".to_string(),
        min_hu: -950,
        max_hu: 2250,
    }
}

#[inline]
pub fn hu_to_u8(hu: f32, window_width: f32, window_level: f32) -> u8 {
    let w = window_width.max(1.0);
    let lo = window_level - 0.5 * w;
    let t = ((hu - lo) / w).clamp(0.0, 1.0);
    (t * 255.0).round() as u8
}

/// Renders an orthogonal MPR slice (`Axial`, `Coronal`, or `Sagittal`) to RGBA bytes.
pub fn render_mpr_slice_rgba(
    vol: &DicomVolume,
    plane: MprPlane,
    slice_idx: usize,
    window_width: f32,
    window_level: f32,
) -> (usize, usize, Vec<u8>) {
    let [nx, ny, nz] = vol.dims;
    let (w, h) = match plane {
        MprPlane::Axial => (nx, ny),
        MprPlane::Coronal => (nx, nz),
        MprPlane::Sagittal => (ny, nz),
    };
    let mut rgba = vec![255u8; w * h * 4];
    match plane {
        MprPlane::Axial => {
            let z = slice_idx.min(nz.saturating_sub(1));
            for y in 0..ny {
                for x in 0..nx {
                    let g = hu_to_u8(vol.get(x, y, z) as f32, window_width, window_level);
                    let off = (y * w + x) * 4;
                    rgba[off] = g;
                    rgba[off + 1] = g;
                    rgba[off + 2] = g;
                }
            }
        }
        MprPlane::Coronal => {
            let y = slice_idx.min(ny.saturating_sub(1));
            for row in 0..nz {
                // Flip Z vertically so superior (max Z) appears at top
                let z = nz - 1 - row;
                for x in 0..nx {
                    let g = hu_to_u8(vol.get(x, y, z) as f32, window_width, window_level);
                    let off = (row * w + x) * 4;
                    rgba[off] = g;
                    rgba[off + 1] = g;
                    rgba[off + 2] = g;
                }
            }
        }
        MprPlane::Sagittal => {
            let x = slice_idx.min(nx.saturating_sub(1));
            for row in 0..nz {
                let z = nz - 1 - row;
                for y in 0..ny {
                    let g = hu_to_u8(vol.get(x, y, z) as f32, window_width, window_level);
                    let off = (row * w + y) * 4;
                    rgba[off] = g;
                    rgba[off + 1] = g;
                    rgba[off + 2] = g;
                }
            }
        }
    }
    (w, h, rgba)
}

/// Evaluates a smooth Catmull-Rom 2D polyline in millimeters for curved panoramic reconstruction.
pub fn eval_catmull_rom_2d(ctrl: &[[f64; 2]], samples_per_seg: usize) -> Vec<[f64; 2]> {
    let n = ctrl.len();
    if n < 2 {
        return ctrl.to_vec();
    }
    let steps = samples_per_seg.max(4);
    let mut out = Vec::with_capacity((n - 1) * steps + 1);
    for i in 0..(n - 1) {
        let p0 = if i == 0 {
            [ctrl[0][0] * 2.0 - ctrl[1][0], ctrl[0][1] * 2.0 - ctrl[1][1]]
        } else {
            ctrl[i - 1]
        };
        let p1 = ctrl[i];
        let p2 = ctrl[i + 1];
        let p3 = if i + 2 < n {
            ctrl[i + 2]
        } else {
            [
                ctrl[n - 1][0] * 2.0 - ctrl[n - 2][0],
                ctrl[n - 1][1] * 2.0 - ctrl[n - 2][1],
            ]
        };
        for s in 0..steps {
            let t = s as f64 / steps as f64;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5
                * (2.0 * p1[0]
                    + (-p0[0] + p2[0]) * t
                    + (2.0 * p0[0] - 5.0 * p1[0] + 4.0 * p2[0] - p3[0]) * t2
                    + (-p0[0] + 3.0 * p1[0] - 3.0 * p2[0] + p3[0]) * t3);
            let y = 0.5
                * (2.0 * p1[1]
                    + (-p0[1] + p2[1]) * t
                    + (2.0 * p0[1] - 5.0 * p1[1] + 4.0 * p2[1] - p3[1]) * t2
                    + (-p0[1] + 3.0 * p1[1] - 3.0 * p2[1] + p3[1]) * t3);
            out.push([x, y]);
        }
    }
    out.push(ctrl[n - 1]);
    out
}

/// Projection mode across the panoramic (CPR) slab thickness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanoramicProjectionMode {
    #[default]
    Mip,
    Mean,
}

impl PanoramicProjectionMode {
    pub const ALL: [Self; 2] = [Self::Mip, Self::Mean];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mip => "MIP",
            Self::Mean => "Promedio",
        }
    }
}

/// Computes the number of slab samples so sampling density is at most 1.0 mm per step.
#[inline]
pub fn panoramic_slab_steps(slab_thickness_mm: f64) -> usize {
    slab_thickness_mm.max(0.0).ceil().max(1.0) as usize
}

/// Resamples a 2D Catmull-Rom panoramic curve uniformly by physical arc length (mm).
pub fn resample_curve_by_arc_length(ctrl_xy_mm: &[[f64; 2]], out_count: usize) -> Vec<[f64; 2]> {
    let raw = eval_catmull_rom_2d(ctrl_xy_mm, 48);
    if raw.len() < 2 || out_count < 2 {
        return raw;
    }

    let mut cum_len = Vec::with_capacity(raw.len());
    cum_len.push(0.0_f64);
    for pair in raw.windows(2) {
        let ds = ((pair[1][0] - pair[0][0]).powi(2) + (pair[1][1] - pair[0][1]).powi(2)).sqrt();
        cum_len.push(cum_len.last().copied().unwrap_or(0.0) + ds);
    }
    let total_len_mm = cum_len.last().copied().unwrap_or(0.0);

    let mut dense = Vec::with_capacity(out_count);
    let mut seg_idx = 0usize;
    for i in 0..out_count {
        let target_s = total_len_mm * (i as f64) / ((out_count - 1) as f64);
        while seg_idx + 2 < cum_len.len() && cum_len[seg_idx + 1] < target_s {
            seg_idx += 1;
        }
        let s0 = cum_len[seg_idx];
        let s1 = cum_len[seg_idx + 1];
        let t = if s1 > s0 + 1e-9 {
            ((target_s - s0) / (s1 - s0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let p0 = raw[seg_idx];
        let p1 = raw[seg_idx + 1];
        dense.push([p0[0] + (p1[0] - p0[0]) * t, p0[1] + (p1[1] - p0[1]) * t]);
    }
    dense
}

fn curve_total_arc_length_mm(ctrl_xy_mm: &[[f64; 2]]) -> f64 {
    let raw = eval_catmull_rom_2d(ctrl_xy_mm, 48);
    raw.windows(2)
        .map(|p| ((p[1][0] - p[0][0]).powi(2) + (p[1][1] - p[0][1]).powi(2)).sqrt())
        .sum()
}

/// Reconstructs a curved dental panoramic image (OPG) using a perpendicular slab
/// resampled **by physical arc length** at isotropic resolution (`vol.spacing_mm[2]`)
/// so the panoramic has true 1:1 anatomical width-to-height proportions.
///
/// Convenience wrapper using [`PanoramicProjectionMode::Mip`].
pub fn reconstruct_panoramic_mip_rgba(
    vol: &DicomVolume,
    ctrl_xy_mm: &[[f64; 2]],
    slab_thickness_mm: f64,
    window_width: f32,
    window_level: f32,
) -> (usize, usize, Vec<u8>) {
    reconstruct_panoramic_rgba(
        vol,
        ctrl_xy_mm,
        slab_thickness_mm,
        PanoramicProjectionMode::Mip,
        window_width,
        window_level,
    )
}

/// Reconstructs a curved dental panoramic image (OPG) using either [`PanoramicProjectionMode::Mip`]
/// or [`PanoramicProjectionMode::Mean`] projection across a density-aware perpendicular slab.
pub fn reconstruct_panoramic_rgba(
    vol: &DicomVolume,
    ctrl_xy_mm: &[[f64; 2]],
    slab_thickness_mm: f64,
    projection: PanoramicProjectionMode,
    window_width: f32,
    window_level: f32,
) -> (usize, usize, Vec<u8>) {
    let h = vol.dims[2].max(1);
    if ctrl_xy_mm.len() < 2 {
        return (1, h, vec![255u8; h * 4]);
    }

    let total_len_mm = curve_total_arc_length_mm(ctrl_xy_mm);
    let sz = vol.spacing_mm[2].max(1e-6);
    let w = ((total_len_mm / sz).round() as usize).clamp(64, 1200);
    let dense = resample_curve_by_arc_length(ctrl_xy_mm, w);
    if dense.len() < 2 {
        return (1, h, vec![255u8; h * 4]);
    }

    let mut rgba = vec![255u8; w * h * 4];
    let half_slab = (slab_thickness_mm * 0.5).max(0.5);
    let slab_steps = panoramic_slab_steps(slab_thickness_mm);

    // Precompute column point & unit normal once before parallel row sampling
    let col_frames: Vec<([f64; 2], [f64; 2])> = (0..w)
        .map(|col| {
            let p = dense[col];
            let prev = dense[col.saturating_sub(1)];
            let next = dense[(col + 1).min(w - 1)];
            let tx = next[0] - prev[0];
            let ty = next[1] - prev[1];
            let tlen = (tx * tx + ty * ty).sqrt().max(1e-6);
            (p, [-ty / tlen, tx / tlen])
        })
        .collect();

    let n_threads = std::thread::available_parallelism()
        .map(|n| n.get().min(8))
        .unwrap_or(1);
    let rows_per_chunk = h.div_ceil(n_threads).max(1);

    std::thread::scope(|scope| {
        for (chunk_idx, row_slice) in rgba.chunks_mut(rows_per_chunk * w * 4).enumerate() {
            let row_start = chunk_idx * rows_per_chunk;
            let frames = &col_frames;
            scope.spawn(move || {
                let num_rows = row_slice.len() / (w * 4);
                for local_row in 0..num_rows {
                    let row = row_start + local_row;
                    let z_mm = (h - 1 - row) as f64 * sz;
                    for (col, &(p, n)) in frames.iter().enumerate() {
                        let [nx, ny] = n;
                        let hu_val = match projection {
                            PanoramicProjectionMode::Mip => {
                                let mut max_hu = -1000.0_f32;
                                for k in 0..slab_steps {
                                    let frac = if slab_steps <= 1 {
                                        0.0
                                    } else {
                                        (k as f64) / ((slab_steps - 1) as f64) * 2.0 - 1.0
                                    };
                                    let off = frac * half_slab;
                                    let hu = vol.sample_mm(p[0] + nx * off, p[1] + ny * off, z_mm);
                                    if hu > max_hu {
                                        max_hu = hu;
                                    }
                                }
                                max_hu
                            }
                            PanoramicProjectionMode::Mean => {
                                let mut sum_hu = 0.0_f32;
                                for k in 0..slab_steps {
                                    let frac = if slab_steps <= 1 {
                                        0.0
                                    } else {
                                        (k as f64) / ((slab_steps - 1) as f64) * 2.0 - 1.0
                                    };
                                    let off = frac * half_slab;
                                    sum_hu += vol.sample_mm(p[0] + nx * off, p[1] + ny * off, z_mm);
                                }
                                sum_hu / (slab_steps as f32)
                            }
                        };
                        let g = hu_to_u8(hu_val, window_width, window_level);
                        let idx = (local_row * w + col) * 4;
                        row_slice[idx] = g;
                        row_slice[idx + 1] = g;
                        row_slice[idx + 2] = g;
                    }
                }
            });
        }
    });
    (w, h, rgba)
}

/// Heuristically estimates a 7-point dental panoramic arch curve (in axial mm, ordered
/// right → front → left to match [`DicomVolume::default_panoramic_curve_mm`]).
///
/// Method (no ML / no extra dependencies):
/// 1. Axial thin-slab MIP over the mid-volume dental band (or `focal_z_idx ± slab_half_mm`
///    via [`estimate_auto_arch_curve_at_z_mm`]).
/// 2. Adaptive HU threshold to isolate bone/tooth voxels.
/// 3. HU-weighted centroid `(cx, cy)` of the bone map.
/// 4. Radial sweep over ±115° (230° total) keeping the radius of the bone peak along each ray.
/// 5. Smoothing of the radial profile (moving average).
/// 6. Arc-length resampling to 7 control points inside volume bounds.
///
/// Returns `None` when no reliable dental arch band is found (e.g., empty/edentulous volume
/// or severe artifacts) so callers can silently preserve the current template curve.
pub fn estimate_auto_arch_curve_mm(vol: &DicomVolume) -> Option<Vec<[f64; 2]>> {
    estimate_auto_arch_curve_at_z_mm(vol, None, 6.0)
}

/// Variant of [`estimate_auto_arch_curve_mm`] centered on a specific axial slice `focal_z_idx`
/// with half-thickness `slab_half_mm` (default 6.0 mm). When `focal_z_idx` is `None`, projects
/// the mid-volume dental band (`35%..65%` of `nz`).
pub fn estimate_auto_arch_curve_at_z_mm(
    vol: &DicomVolume,
    focal_z_idx: Option<usize>,
    slab_half_mm: f64,
) -> Option<Vec<[f64; 2]>> {
    let [nx, ny, nz] = vol.dims;
    if nx < 8 || ny < 8 || nz < 4 {
        return None;
    }
    let [sx, sy, sz] = vol.spacing_mm;
    let [w_mm, h_mm, _] = vol.size_mm();

    // 1. Axial MIP over focal Z ± slab_half_mm (or mid-volume ~35%..65% if unspecified)
    let (z0, z1) = match focal_z_idx {
        Some(kz) => {
            let kc = kz.min(nz - 1);
            let k_half = (slab_half_mm.max(0.5) / sz.max(1e-6)).round() as usize;
            (kc.saturating_sub(k_half), (kc + k_half + 1).min(nz))
        }
        None => {
            let lo = (nz as f64 * 0.35).floor() as usize;
            let hi = ((nz as f64 * 0.65).ceil() as usize).clamp(lo + 1, nz);
            (lo, hi)
        }
    };
    let mut mip = vec![-1000.0_f32; nx * ny];
    for z in z0..z1 {
        let base = z * nx * ny;
        for i in 0..(nx * ny) {
            let v = vol.voxels[base + i] as f32;
            if v > mip[i] {
                mip[i] = v;
            }
        }
    }

    // 2. Adaptive HU bone threshold
    let range = (vol.max_hu as f32 - vol.min_hu as f32).max(1.0);
    if range < 400.0 {
        return None;
    }
    let thr = (vol.min_hu as f32 + range * 0.46).clamp(350.0, 900.0);

    // 3. Weighted centroid of bone pixels above threshold
    let mut w_sum = 0.0_f64;
    let mut cx_sum = 0.0_f64;
    let mut cy_sum = 0.0_f64;
    let mut count = 0usize;
    for y in 0..ny {
        let y_mm = (y as f64 + 0.5) * sy;
        for x in 0..nx {
            let hu = mip[y * nx + x];
            if hu >= thr {
                let w = (hu - thr) as f64 + 1.0;
                let x_mm = (x as f64 + 0.5) * sx;
                cx_sum += x_mm * w;
                cy_sum += y_mm * w;
                w_sum += w;
                count += 1;
            }
        }
    }
    if count < 25 || w_sum <= 1e-6 {
        return None;
    }
    let cx = cx_sum / w_sum;
    let cy = cy_sum / w_sum;

    // 4. Radial sweep right → front → left across ±115° (230° total) to cover posterior molars
    const N_RAYS: usize = 47;
    let half_span_rad = 115.0_f64.to_radians();
    let step_mm = sx.min(sy).max(0.25) * 0.6;
    let r_min = (w_mm.min(h_mm) * 0.06).max(2.0);
    let r_max = w_mm.hypot(h_mm) * 0.46;

    let mut raw_r: [Option<f64>; N_RAYS] = [None; N_RAYS];
    let mut valid_count = 0usize;
    for (i, slot) in raw_r.iter_mut().enumerate() {
        let t = (i as f64) / ((N_RAYS - 1) as f64) * 2.0 - 1.0;
        let ang = t * half_span_rad;
        let dx = ang.sin();
        let dy = -ang.cos();

        let mut best_hu = thr;
        let mut best_r: Option<f64> = None;
        let mut r = r_min;
        while r <= r_max {
            let px = cx + dx * r;
            let py = cy + dy * r;
            if px < 0.0 || py < 0.0 || px >= w_mm || py >= h_mm {
                break;
            }
            let xi = (px / sx).floor() as usize;
            let yi = (py / sy).floor() as usize;
            if xi < nx && yi < ny {
                let hu = mip[yi * nx + xi];
                if hu >= best_hu {
                    best_hu = hu;
                    best_r = Some(r);
                }
            }
            r += step_mm;
        }
        if best_r.is_some() {
            valid_count += 1;
        }
        *slot = best_r;
    }

    // Require enough angular coverage to be confident an arch exists
    if valid_count < N_RAYS * 4 / 10 {
        return None;
    }

    // Fill missing rays by nearest valid interpolation
    let mut radii = [0.0_f64; N_RAYS];
    for i in 0..N_RAYS {
        if let Some(r) = raw_r[i] {
            radii[i] = r;
        } else {
            let left = (0..i).rev().find_map(|j| raw_r[j].map(|r| (j, r)));
            let right = ((i + 1)..N_RAYS).find_map(|j| raw_r[j].map(|r| (j, r)));
            radii[i] = match (left, right) {
                (Some((jl, rl)), Some((jr, rr))) => {
                    let frac = (i - jl) as f64 / (jr - jl) as f64;
                    rl + (rr - rl) * frac
                }
                (Some((_, rl)), None) => rl,
                (None, Some((_, rr))) => rr,
                (None, None) => return None,
            };
        }
    }

    // 5. Smooth radial profile (2 passes of [0.25, 0.5, 0.25] kernel)
    for _ in 0..2 {
        let prev = radii;
        for i in 1..(N_RAYS - 1) {
            radii[i] = 0.25 * prev[i - 1] + 0.5 * prev[i] + 0.25 * prev[i + 1];
        }
    }

    // Build polyline in mm clamped slightly inside the volume bounds
    let margin_x = sx.max(0.5);
    let margin_y = sy.max(0.5);
    let pts: Vec<[f64; 2]> = radii
        .iter()
        .enumerate()
        .map(|(i, &r)| {
            let t = (i as f64) / ((N_RAYS - 1) as f64) * 2.0 - 1.0;
            let ang = t * half_span_rad;
            let px = (cx + ang.sin() * r).clamp(margin_x, (w_mm - margin_x).max(margin_x));
            let py = (cy - ang.cos() * r).clamp(margin_y, (h_mm - margin_y).max(margin_y));
            [px, py]
        })
        .collect();

    // 6. Resample to 7 control points by physical arc length
    let resampled = resample_curve_by_arc_length(&pts, 7);
    (resampled.len() == 7).then_some(resampled)
}

/// Renders a fast, pure-Rust 3D volumetric view of a dental CBCT volume via ray-AABB
/// front-to-back raymarching with central-difference surface shading.
#[allow(clippy::too_many_arguments)]
pub fn render_volume_3d_rgba(
    vol: &DicomVolume,
    mode: VolumeRenderMode,
    yaw_rad: f32,
    pitch_rad: f32,
    zoom: f32,
    pan_mm: [f32; 2],
    out_w: usize,
    out_h: usize,
    threshold_offset_hu: f32,
) -> Vec<u8> {
    let w = out_w.max(16);
    let h = out_h.max(16);
    let mut rgba = vec![0u8; w * h * 4];
    for px in rgba.as_chunks_mut::<4>().0 {
        px[0] = 12;
        px[1] = 14;
        px[2] = 19;
        px[3] = 255;
    }

    let [lx, ly, lz] = vol.size_mm();
    let center = [lx * 0.5, ly * 0.5, lz * 0.5];
    let radius = (lx * lx + ly * ly + lz * lz).sqrt() * 0.52;

    // Orthonormal camera basis orbiting around volume center (Z = superior, -Y = anterior)
    let cy = (yaw_rad as f64).cos();
    let sy = (yaw_rad as f64).sin();
    let cp = (pitch_rad as f64).cos();
    let sp = (pitch_rad as f64).sin();

    // Forward ray direction (from camera toward volume center)
    // Strictly orthonormal basis: up = right x fwd (fixes pitch shear/stretching!)
    let fwd = [-sy * cp, cy * cp, -sp];
    let right = [cy, sy, 0.0];
    let up = [-sy * sp, cy * sp, cp];
    let light_dir = [
        (-fwd[0] + right[0] * 0.35 + up[0] * 0.45),
        (-fwd[1] + right[1] * 0.35 + up[1] * 0.45),
        (-fwd[2] + right[2] * 0.35 + up[2] * 0.45),
    ];
    let l_norm =
        (light_dir[0] * light_dir[0] + light_dir[1] * light_dir[1] + light_dir[2] * light_dir[2])
            .sqrt()
            .max(1e-6);
    let ldir = [
        light_dir[0] / l_norm,
        light_dir[1] / l_norm,
        light_dir[2] / l_norm,
    ];

    let max_dim = lx.max(ly).max(lz).max(1.0);
    let high_quality = w >= 240;
    let step_mm = if high_quality {
        (max_dim / 260.0).max(0.22)
    } else {
        (max_dim / 150.0).max(0.40)
    };
    let grad_h = vol.spacing_mm[0].max(vol.spacing_mm[1]).max(0.35);
    let safe_zoom = (zoom as f64).clamp(0.35, 5.0);
    let half_span = (max_dim * 0.62) / safe_zoom;
    let aspect = w as f64 / h as f64;
    let cam_target = [
        center[0] + right[0] * (pan_mm[0] as f64) + up[0] * (pan_mm[1] as f64),
        center[1] + right[1] * (pan_mm[0] as f64) + up[1] * (pan_mm[1] as f64),
        center[2] + right[2] * (pan_mm[0] as f64) + up[2] * (pan_mm[1] as f64),
    ];

    // Adaptive HU thresholds using volume's range so uncalibrated CBCT scanners still look crisp
    let range = (vol.max_hu as f32 - vol.min_hu as f32).max(1.0);
    let auto_bone = (vol.min_hu as f32 + range * 0.48).clamp(250.0, 950.0);
    let auto_enamel = (vol.min_hu as f32 + range * 0.68).clamp(900.0, 2100.0);
    let auto_soft = (vol.min_hu as f32 + range * 0.24).clamp(-450.0, -50.0);
    let thr_bone = auto_bone + threshold_offset_hu;
    let thr_enamel = auto_enamel + threshold_offset_hu;
    let thr_soft = auto_soft + threshold_offset_hu;
    let thr_air = -500.0 + threshold_offset_hu * 0.5;

    let inv_aabb = |ro: [f64; 3], rd: [f64; 3]| -> Option<(f64, f64)> {
        let bmax = [lx, ly, lz];
        let mut tmin = f64::NEG_INFINITY;
        let mut tmax = f64::INFINITY;
        for a in 0..3 {
            if rd[a].abs() < 1e-8 {
                if ro[a] < 0.0 || ro[a] > bmax[a] {
                    return None;
                }
            } else {
                let t1 = (0.0 - ro[a]) / rd[a];
                let t2 = (bmax[a] - ro[a]) / rd[a];
                tmin = tmin.max(t1.min(t2));
                tmax = tmax.min(t1.max(t2));
            }
        }
        (tmax > tmin.max(0.0)).then(|| (tmin.max(0.0), tmax))
    };

    let sample_shaded = |p: [f64; 3], base_rgb: [f32; 3], spec_strength: f32| -> [f32; 3] {
        let gx =
            vol.sample_mm(p[0] + grad_h, p[1], p[2]) - vol.sample_mm(p[0] - grad_h, p[1], p[2]);
        let gy =
            vol.sample_mm(p[0], p[1] + grad_h, p[2]) - vol.sample_mm(p[0], p[1] - grad_h, p[2]);
        let gz =
            vol.sample_mm(p[0], p[1], p[2] + grad_h) - vol.sample_mm(p[0], p[1], p[2] - grad_h);
        let gn = (gx * gx + gy * gy + gz * gz).sqrt().max(1e-4);
        // Gradient points toward higher density -> negate for outward surface normal
        let mut nx = (-gx / gn) as f64;
        let mut ny = (-gy / gn) as f64;
        let mut nz = (-gz / gn) as f64;
        if nx * fwd[0] + ny * fwd[1] + nz * fwd[2] > 0.0 {
            nx = -nx;
            ny = -ny;
            nz = -nz;
        }
        let ndl = (nx * ldir[0] + ny * ldir[1] + nz * ldir[2]).max(0.0) as f32;
        let hx = ldir[0] - fwd[0];
        let hy = ldir[1] - fwd[1];
        let hz = ldir[2] - fwd[2];
        let hlen = (hx * hx + hy * hy + hz * hz).sqrt().max(1e-6);
        let ndh = ((nx * hx + ny * hy + nz * hz) / hlen).max(0.0) as f32;
        let spec = ndh.powf(24.0) * spec_strength * 255.0;
        let shade = 0.22 + 0.78 * ndl;
        [
            (base_rgb[0] * shade + spec).clamp(0.0, 255.0),
            (base_rgb[1] * shade + spec).clamp(0.0, 255.0),
            (base_rgb[2] * shade + spec).clamp(0.0, 255.0),
        ]
    };

    let n_threads = std::thread::available_parallelism()
        .map(|n| n.get().min(8))
        .unwrap_or(1);
    let rows_per_chunk = h.div_ceil(n_threads).max(1);

    std::thread::scope(|scope| {
        for (chunk_idx, row_slice) in rgba.chunks_mut(rows_per_chunk * w * 4).enumerate() {
            let row_start = chunk_idx * rows_per_chunk;
            scope.spawn(move || {
                let num_rows = row_slice.len() / (w * 4);
                for local_row in 0..num_rows {
                    let row = row_start + local_row;
                    let v = (1.0 - 2.0 * (row as f64 + 0.5) / h as f64) * half_span;
                    for col in 0..w {
                        let u = (2.0 * (col as f64 + 0.5) / w as f64 - 1.0) * half_span * aspect;
                        let ro = [
                            cam_target[0] - fwd[0] * radius * 1.6 + right[0] * u + up[0] * v,
                            cam_target[1] - fwd[1] * radius * 1.6 + right[1] * u + up[1] * v,
                            cam_target[2] - fwd[2] * radius * 1.6 + right[2] * u + up[2] * v,
                        ];
                        let Some((t0, t1)) = inv_aabb(ro, fwd) else {
                            continue;
                        };

                        let out_idx = (local_row * w + col) * 4;
                        match mode {
                            VolumeRenderMode::Bone3D
                            | VolumeRenderMode::DentalEnamel
                            | VolumeRenderMode::BoneDensity
                            | VolumeRenderMode::SoftTissue => {
                                let (thr, rgb, spec) = match mode {
                                    VolumeRenderMode::Bone3D => {
                                        (thr_bone, [234.0, 224.0, 202.0], 0.14)
                                    }
                                    VolumeRenderMode::DentalEnamel => {
                                        (thr_enamel, [242.0, 246.0, 252.0], 0.28)
                                    }
                                    VolumeRenderMode::BoneDensity => {
                                        (thr_soft + 180.0, [200.0, 220.0, 120.0], 0.12)
                                    }
                                    _ => (thr_soft, [218.0, 178.0, 152.0], 0.08),
                                };
                                let mut t = t0;
                                while t <= t1 {
                                    let p = [
                                        ro[0] + fwd[0] * t,
                                        ro[1] + fwd[1] * t,
                                        ro[2] + fwd[2] * t,
                                    ];
                                    let hu = vol.sample_mm(p[0], p[1], p[2]);
                                    if hu >= thr {
                                        let mut lo = (t - step_mm).max(t0);
                                        let mut hi = t;
                                        if high_quality {
                                            for _ in 0..4 {
                                                let mid = 0.5 * (lo + hi);
                                                let mp = [
                                                    ro[0] + fwd[0] * mid,
                                                    ro[1] + fwd[1] * mid,
                                                    ro[2] + fwd[2] * mid,
                                                ];
                                                if vol.sample_mm(mp[0], mp[1], mp[2]) >= thr {
                                                    hi = mid;
                                                } else {
                                                    lo = mid;
                                                }
                                            }
                                        }
                                        let hp = [
                                            ro[0] + fwd[0] * hi,
                                            ro[1] + fwd[1] * hi,
                                            ro[2] + fwd[2] * hi,
                                        ];
                                        let hit_hu = vol.sample_mm(hp[0], hp[1], hp[2]);
                                        let (base, sp_s) = if mode == VolumeRenderMode::BoneDensity
                                        {
                                            let t_d = ((hit_hu - thr)
                                                / (thr_enamel - thr).max(1.0))
                                            .clamp(0.0, 1.0);
                                            (density_heatmap_rgb(t_d), 0.16)
                                        } else if mode == VolumeRenderMode::Bone3D
                                            && hit_hu >= thr_enamel
                                        {
                                            ([248.0, 250.0, 255.0], 0.26)
                                        } else {
                                            (rgb, spec)
                                        };
                                        let c = sample_shaded(hp, base, sp_s);
                                        row_slice[out_idx] = c[0] as u8;
                                        row_slice[out_idx + 1] = c[1] as u8;
                                        row_slice[out_idx + 2] = c[2] as u8;
                                        break;
                                    }
                                    t += step_mm;
                                }
                            }
                            VolumeRenderMode::Mip => {
                                let mut max_hu = vol.min_hu as f32;
                                let mut t = t0;
                                while t <= t1 {
                                    let hu = vol.sample_mm(
                                        ro[0] + fwd[0] * t,
                                        ro[1] + fwd[1] * t,
                                        ro[2] + fwd[2] * t,
                                    );
                                    if hu > max_hu {
                                        max_hu = hu;
                                    }
                                    t += step_mm;
                                }
                                let g = hu_to_u8(max_hu, 2600.0, 800.0 + threshold_offset_hu);
                                row_slice[out_idx] = g;
                                row_slice[out_idx + 1] = g;
                                row_slice[out_idx + 2] = g;
                            }
                            VolumeRenderMode::XRaySum => {
                                let mut acc = 0.0_f32;
                                let mut count = 0.0_f32;
                                let mut t = t0;
                                while t <= t1 {
                                    let hu = vol.sample_mm(
                                        ro[0] + fwd[0] * t,
                                        ro[1] + fwd[1] * t,
                                        ro[2] + fwd[2] * t,
                                    );
                                    acc += (hu - (vol.min_hu as f32)).max(0.0);
                                    count += 1.0;
                                    t += step_mm;
                                }
                                let mean_norm = if count > 0.0 {
                                    (acc / (count * range * 0.42)).clamp(0.0, 1.0)
                                } else {
                                    0.0
                                };
                                let g = (mean_norm * 255.0) as u8;
                                row_slice[out_idx] = g;
                                row_slice[out_idx + 1] = g;
                                row_slice[out_idx + 2] = g;
                            }
                            VolumeRenderMode::Airway => {
                                let mut t = t0;
                                let mut entered_body = false;
                                let mut air_acc = 0.0_f32;
                                while t <= t1 {
                                    let p = [
                                        ro[0] + fwd[0] * t,
                                        ro[1] + fwd[1] * t,
                                        ro[2] + fwd[2] * t,
                                    ];
                                    let hu = vol.sample_mm(p[0], p[1], p[2]);
                                    if hu > thr_soft + 120.0 {
                                        entered_body = true;
                                    } else if entered_body && hu < thr_air {
                                        air_acc += 0.045;
                                        if air_acc >= 0.95 {
                                            break;
                                        }
                                    }
                                    t += step_mm;
                                }
                                if air_acc > 0.01 {
                                    let a = air_acc.clamp(0.0, 1.0);
                                    row_slice[out_idx] = (12.0 + 44.0 * a) as u8;
                                    row_slice[out_idx + 1] = (14.0 + 188.0 * a) as u8;
                                    row_slice[out_idx + 2] = (19.0 + 232.0 * a) as u8;
                                }
                            }
                        }
                    }
                }
            });
        }
    });

    rgba
}

/// Maps normalized bone density `t ∈ [0, 1]` (Misch D4 → D1 / Enamel) to RGB `0..255`.
#[inline]
fn density_heatmap_rgb(t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    if t < 0.33 {
        let u = t / 0.33;
        [45.0, 120.0 + 115.0 * u, 245.0 - 45.0 * u]
    } else if t < 0.66 {
        let u = (t - 0.33) / 0.33;
        [45.0 + 205.0 * u, 235.0 - 30.0 * u, 200.0 - 165.0 * u]
    } else {
        let u = (t - 0.66) / 0.34;
        [250.0, 205.0 - 145.0 * u, 35.0 + 25.0 * u]
    }
}

/// Result of volumetric airway analysis inside the posterior region of the CBCT.
#[derive(Debug, Clone)]
pub struct AirwayAnalysis {
    pub volume_cm3: f64,
    pub min_area_mm2: f64,
    pub min_area_slice_z: usize,
    pub slice_areas_mm2: Vec<f64>,
}

/// Computes airway volume (cm³) and minimum cross-sectional area (mm²) across axial slices
/// by counting internal air voxels (behind soft-tissue anterior border) in `[z_min_frac, z_max_frac]`.
pub fn compute_airway_analysis(
    vol: &DicomVolume,
    z_min_frac: f64,
    z_max_frac: f64,
    air_threshold_hu: f32,
) -> AirwayAnalysis {
    let [nx, ny, nz] = vol.dims;
    let [sx, sy, sz] = vol.spacing_mm;
    let px_area_mm2 = sx * sy;
    let z0 = ((z_min_frac.clamp(0.0, 0.99)) * (nz.saturating_sub(1) as f64)).round() as usize;
    let z1 = ((z_max_frac.clamp(0.01, 1.0)) * (nz.saturating_sub(1) as f64))
        .round()
        .max(z0 as f64) as usize;

    // Focus on central-posterior airway ROI (30%-70% X, 38%-82% Y)
    let x0 = nx * 30 / 100;
    let x1 = (nx * 70 / 100).max(x0 + 1);
    let y0 = ny * 38 / 100;
    let y1 = (ny * 82 / 100).max(y0 + 1);

    let mut slice_areas = vec![0.0_f64; nz];
    let mut total_mm3 = 0.0_f64;
    let mut min_area = f64::INFINITY;
    let mut min_z = z0;

    for (z, out_area) in slice_areas
        .iter_mut()
        .enumerate()
        .skip(z0)
        .take(z1 - z0 + 1)
    {
        let mut count = 0usize;
        for y in y0..y1 {
            // Confirm this row actually passes through tissue on left & right (internal lumen)
            let mut has_left = false;
            let mut has_right = false;
            for x in x0..x1 {
                if vol.get(x, y, z) as f32 > air_threshold_hu + 250.0 {
                    if x < (x0 + x1) / 2 {
                        has_left = true;
                    } else {
                        has_right = true;
                    }
                }
            }
            if !(has_left && has_right) {
                continue;
            }
            for x in x0..x1 {
                if (vol.get(x, y, z) as f32) < air_threshold_hu {
                    count += 1;
                }
            }
        }
        let area = count as f64 * px_area_mm2;
        *out_area = area;
        total_mm3 += area * sz;
        if area > 1.0 && area < min_area {
            min_area = area;
            min_z = z;
        }
    }

    AirwayAnalysis {
        volume_cm3: total_mm3 / 1000.0,
        min_area_mm2: if min_area.is_finite() { min_area } else { 0.0 },
        min_area_slice_z: min_z,
        slice_areas_mm2: slice_areas,
    }
}

/// Maximum allowed cross-section tilt angle (±30°, DenCT P4 spec) to prevent silent
/// clipping of cortical/apical anatomy and severe out-of-plane distortion.
pub const MAX_CROSS_SECTION_TILT_DEG: f64 = 30.0;

/// Clamps cross-section tilt angle into `[-MAX_CROSS_SECTION_TILT_DEG, +MAX_CROSS_SECTION_TILT_DEG]`.
#[inline]
pub fn clamp_cross_section_tilt_deg(tilt_deg: f64) -> f64 {
    tilt_deg.clamp(-MAX_CROSS_SECTION_TILT_DEG, MAX_CROSS_SECTION_TILT_DEG)
}

/// Evaluates the point and unit outward normal along the **arc-length resampled**
/// 2D Catmull-Rom panoramic curve at `pos_frac ∈ [0, 1]`.
pub fn panoramic_curve_point_and_normal(
    ctrl_xy_mm: &[[f64; 2]],
    pos_frac: f64,
) -> Option<([f64; 2], [f64; 2])> {
    let dense = resample_curve_by_arc_length(ctrl_xy_mm, 256);
    if dense.len() < 2 {
        return None;
    }
    let idx = ((pos_frac.clamp(0.0, 1.0)) * ((dense.len() - 1) as f64)).round() as usize;
    let p = dense[idx.min(dense.len() - 1)];
    let prev = dense[idx.saturating_sub(1)];
    let next = dense[(idx + 1).min(dense.len() - 1)];
    let tx = next[0] - prev[0];
    let ty = next[1] - prev[1];
    let len = (tx * tx + ty * ty).sqrt().max(1e-6);
    Some((p, [-ty / len, tx / len]))
}

/// Reconstructs a perpendicular cross-sectional CBCT slice at `pos_frac` along `ctrl_xy_mm`
/// (ideal for buccal/palatal cortical thickness, TADs, MARPE, and impacted teeth).
pub fn reconstruct_cross_section_rgba(
    vol: &DicomVolume,
    ctrl_xy_mm: &[[f64; 2]],
    pos_frac: f64,
    width_mm: f64,
    window_width: f32,
    window_level: f32,
) -> (usize, usize, Vec<u8>) {
    reconstruct_cross_section_tilted_rgba(
        vol,
        ctrl_xy_mm,
        pos_frac,
        width_mm,
        0.0,
        window_width,
        window_level,
    )
}

/// Reconstructs a cross-sectional CBCT slice at `pos_frac` along `ctrl_xy_mm` with an optional
/// obliquity tilt rotated around the local arch tangent axis.
///
/// `tilt_deg` is strictly clamped to `±30°` (`MAX_CROSS_SECTION_TILT_DEG`, DenCT P4) to avoid
/// silent clipping of cortical or apical anatomy outside the occlusal plane.
pub fn reconstruct_cross_section_tilted_rgba(
    vol: &DicomVolume,
    ctrl_xy_mm: &[[f64; 2]],
    pos_frac: f64,
    width_mm: f64,
    tilt_deg: f64,
    window_width: f32,
    window_level: f32,
) -> (usize, usize, Vec<u8>) {
    let h = vol.dims[2].max(1);
    let sz = vol.spacing_mm[2].max(1e-6);
    let w = ((width_mm.max(6.0) / sz).round() as usize).clamp(48, 320);
    let mut rgba = vec![255u8; w * h * 4];
    let Some((p, n)) = panoramic_curve_point_and_normal(ctrl_xy_mm, pos_frac) else {
        return (w, h, rgba);
    };
    let clamped_deg = clamp_cross_section_tilt_deg(tilt_deg);
    let (sa, ca) = clamped_deg.to_radians().sin_cos();
    let u_axis = [n[0] * ca, n[1] * ca, -sa];
    let v_axis = [n[0] * sa, n[1] * sa, ca];
    let z_center_mm = (h.saturating_sub(1) as f64) * sz * 0.5;
    let half_w = width_mm.max(6.0) * 0.5;
    for col in 0..w {
        let u = (col as f64 / (w - 1).max(1) as f64) * 2.0 - 1.0;
        let u_mm = u * half_w;
        for row in 0..h {
            let v_mm = (h - 1 - row) as f64 * sz - z_center_mm;
            let x_mm = p[0] + u_axis[0] * u_mm + v_axis[0] * v_mm;
            let y_mm = p[1] + u_axis[1] * u_mm + v_axis[1] * v_mm;
            let z_mm = z_center_mm + u_axis[2] * u_mm + v_axis[2] * v_mm;
            let hu = vol.sample_mm(x_mm, y_mm, z_mm);
            let g = hu_to_u8(hu, window_width, window_level);
            let idx = (row * w + col) * 4;
            rgba[idx] = g;
            rgba[idx + 1] = g;
            rgba[idx + 2] = g;
        }
    }
    (w, h, rgba)
}

/// Extracts sparse high-density dental/cortical surface points (mm, centered at volume origin)
/// suitable for rigid `trimmed_icp` registration against an intraoral STL scan.
pub fn extract_cbct_surface_points(
    vol: &DicomVolume,
    min_hu: f32,
    max_points: usize,
) -> Vec<[f64; 3]> {
    let [nx, ny, nz] = vol.dims;
    let [sx, sy, sz] = vol.spacing_mm;
    let stride = ((nx * ny * nz) as f64 / (max_points.max(500) as f64 * 14.0))
        .cbrt()
        .ceil()
        .max(1.0) as usize;
    let mut pts = Vec::new();
    for z in (1..nz.saturating_sub(1)).step_by(stride) {
        for y in (1..ny.saturating_sub(1)).step_by(stride) {
            for x in (1..nx.saturating_sub(1)).step_by(stride) {
                let hu = vol.get(x, y, z) as f32;
                if hu < min_hu {
                    continue;
                }
                let is_boundary = (vol.get(x - 1, y, z) as f32) < min_hu
                    || (vol.get(x + 1, y, z) as f32) < min_hu
                    || (vol.get(x, y - 1, z) as f32) < min_hu
                    || (vol.get(x, y + 1, z) as f32) < min_hu;
                if is_boundary {
                    pts.push([x as f64 * sx, y as f64 * sy, z as f64 * sz]);
                    if pts.len() >= max_points {
                        return pts;
                    }
                }
            }
        }
    }
    pts
}

/// Casts a single orthographic ray through the 3D CBCT volume (matching `volume.wgsl` camera
/// basis & adaptive HU thresholds) and returns the first visible surface hit in mm.
#[allow(clippy::too_many_arguments)]
pub fn raycast_volume_3d_mm(
    vol: &DicomVolume,
    mode: VolumeRenderMode,
    yaw_rad: f32,
    pitch_rad: f32,
    zoom: f32,
    pan_mm: [f32; 2],
    threshold_offset_hu: f32,
    clip_min: [f32; 3],
    clip_max: [f32; 3],
    uv_norm: [f32; 2],
    aspect: f32,
) -> Option<[f64; 3]> {
    let [lx, ly, lz] = vol.size_mm();
    let center = [lx * 0.5, ly * 0.5, lz * 0.5];
    let radius = (lx * lx + ly * ly + lz * lz).sqrt() * 0.52;

    let cy = (yaw_rad as f64).cos();
    let sy = (yaw_rad as f64).sin();
    let cp = (pitch_rad as f64).cos();
    let sp = (pitch_rad as f64).sin();

    let fwd = [-sy * cp, cy * cp, -sp];
    let right = [cy, sy, 0.0];
    let up = [-sy * sp, cy * sp, cp];

    let max_dim = lx.max(ly).max(lz).max(1.0);
    let safe_zoom = (zoom as f64).clamp(0.35, 5.0);
    let half_span = (max_dim * 0.62) / safe_zoom;
    let cam_target = [
        center[0] + right[0] * (pan_mm[0] as f64) + up[0] * (pan_mm[1] as f64),
        center[1] + right[1] * (pan_mm[0] as f64) + up[1] * (pan_mm[1] as f64),
        center[2] + right[2] * (pan_mm[0] as f64) + up[2] * (pan_mm[1] as f64),
    ];

    let cu = (uv_norm[0] as f64 * 2.0 - 1.0) * half_span * (aspect.max(0.1) as f64);
    let cv = (1.0 - uv_norm[1] as f64 * 2.0) * half_span;
    let ro = [
        cam_target[0] - fwd[0] * radius * 1.6 + right[0] * cu + up[0] * cv,
        cam_target[1] - fwd[1] * radius * 1.6 + right[1] * cu + up[1] * cv,
        cam_target[2] - fwd[2] * radius * 1.6 + right[2] * cu + up[2] * cv,
    ];

    let bmin = [
        clip_min[0].clamp(0.0, 1.0) as f64 * lx,
        clip_min[1].clamp(0.0, 1.0) as f64 * ly,
        clip_min[2].clamp(0.0, 1.0) as f64 * lz,
    ];
    let bmax = [
        clip_max[0].clamp(0.0, 1.0) as f64 * lx,
        clip_max[1].clamp(0.0, 1.0) as f64 * ly,
        clip_max[2].clamp(0.0, 1.0) as f64 * lz,
    ];

    let mut tmin = f64::NEG_INFINITY;
    let mut tmax = f64::INFINITY;
    for a in 0..3 {
        if fwd[a].abs() < 1e-8 {
            if ro[a] < bmin[a] || ro[a] > bmax[a] {
                return None;
            }
        } else {
            let t1 = (bmin[a] - ro[a]) / fwd[a];
            let t2 = (bmax[a] - ro[a]) / fwd[a];
            tmin = tmin.max(t1.min(t2));
            tmax = tmax.min(t1.max(t2));
        }
    }
    let t0 = tmin.max(0.0);
    if tmax <= t0 {
        return None;
    }

    let range = (vol.max_hu as f32 - vol.min_hu as f32).max(1.0);
    let thr_bone = (vol.min_hu as f32 + range * 0.48).clamp(250.0, 950.0) + threshold_offset_hu;
    let thr_enamel = (vol.min_hu as f32 + range * 0.68).clamp(900.0, 2100.0) + threshold_offset_hu;
    let thr_soft = (vol.min_hu as f32 + range * 0.24).clamp(-450.0, -50.0) + threshold_offset_hu;
    let thr_air = -500.0 + threshold_offset_hu * 0.5;
    let step_mm = (max_dim / 320.0).max(0.18);

    let pt_at = |t: f64| -> [f64; 3] {
        [
            (ro[0] + fwd[0] * t).clamp(0.0, lx),
            (ro[1] + fwd[1] * t).clamp(0.0, ly),
            (ro[2] + fwd[2] * t).clamp(0.0, lz),
        ]
    };
    let sample_t = |t: f64| -> f32 {
        let p = pt_at(t);
        vol.sample_mm(p[0], p[1], p[2])
    };
    let bisect = |mut lo: f64, mut hi: f64, thr: f32, above: bool| -> f64 {
        for _ in 0..4 {
            let mid = 0.5 * (lo + hi);
            let hit = if above {
                sample_t(mid) >= thr
            } else {
                sample_t(mid) <= thr
            };
            if hit {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        0.5 * (lo + hi)
    };

    let mut t = t0;
    let mut t_prev = t0;
    let mut entered_head = false;
    let mut best_t = t0;
    let mut best_hu = f32::NEG_INFINITY;

    while t <= tmax {
        let hu = sample_t(t);
        match mode {
            VolumeRenderMode::Bone3D | VolumeRenderMode::BoneDensity => {
                if hu >= thr_bone {
                    return Some(pt_at(bisect(t_prev, t, thr_bone, true)));
                }
            }
            VolumeRenderMode::DentalEnamel => {
                if hu >= thr_enamel {
                    return Some(pt_at(bisect(t_prev, t, thr_enamel, true)));
                }
            }
            VolumeRenderMode::SoftTissue => {
                if hu >= thr_soft {
                    return Some(pt_at(bisect(t_prev, t, thr_soft, true)));
                }
            }
            VolumeRenderMode::Airway => {
                if hu > thr_soft {
                    entered_head = true;
                } else if entered_head && hu <= thr_air {
                    return Some(pt_at(bisect(t_prev, t, thr_air, false)));
                }
            }
            VolumeRenderMode::Mip | VolumeRenderMode::XRaySum => {
                if hu > best_hu {
                    best_hu = hu;
                    best_t = t;
                }
            }
        }
        t_prev = t;
        t += step_mm;
    }

    if matches!(mode, VolumeRenderMode::Mip | VolumeRenderMode::XRaySum) && best_hu >= thr_soft {
        Some(pt_at(best_t))
    } else {
        None
    }
}

/// Projects a 2D axial `(x, y)` coordinate in mm onto the Catmull-Rom panoramic arch curve,
/// returning its normalized physical arc-length fraction in `0.0..=1.0`.
pub fn project_xy_onto_panoramic_curve(ctrl_mm: &[[f64; 2]], xy_mm: [f64; 2]) -> Option<f64> {
    let dense = eval_catmull_rom_2d(ctrl_mm, 16);
    if dense.len() < 2 {
        return None;
    }
    let mut total_len = 0.0f64;
    let mut best_dist_sq = f64::INFINITY;
    let mut best_arc = 0.0f64;
    for w in dense.windows(2) {
        let a = w[0];
        let b = w[1];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let seg_len_sq = dx * dx + dy * dy;
        let seg_len = seg_len_sq.sqrt();
        if seg_len > 1e-9 {
            let s =
                (((xy_mm[0] - a[0]) * dx + (xy_mm[1] - a[1]) * dy) / seg_len_sq).clamp(0.0, 1.0);
            let px = a[0] + dx * s;
            let py = a[1] + dy * s;
            let d2 = (xy_mm[0] - px).powi(2) + (xy_mm[1] - py).powi(2);
            if d2 < best_dist_sq {
                best_dist_sq = d2;
                best_arc = total_len + seg_len * s;
            }
        }
        total_len += seg_len;
    }
    (total_len > 1e-6).then(|| (best_arc / total_len).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_level_mapping_clamps_correctly() {
        assert_eq!(hu_to_u8(-1000.0, 2000.0, 500.0), 0);
        assert_eq!(hu_to_u8(2500.0, 2000.0, 500.0), 255);
        let mid = hu_to_u8(500.0, 2000.0, 500.0);
        assert!((126..=129).contains(&mid));
    }

    #[test]
    fn demo_cbct_slices_and_panoramic_render() {
        let vol = generate_demo_cbct();
        assert_eq!(vol.dims, [128, 128, 96]);
        let (aw, ah, a_rgba) = render_mpr_slice_rgba(&vol, MprPlane::Axial, 48, 2200.0, 600.0);
        assert_eq!((aw, ah, a_rgba.len()), (128, 128, 128 * 128 * 4));
        let (cw, ch, _) = render_mpr_slice_rgba(&vol, MprPlane::Coronal, 64, 2200.0, 600.0);
        assert_eq!((cw, ch), (128, 96));
        let (sw, sh, _) = render_mpr_slice_rgba(&vol, MprPlane::Sagittal, 64, 2200.0, 600.0);
        assert_eq!((sw, sh), (128, 96));

        let ctrl = vol.default_panoramic_curve_mm();
        let (pw, ph, p_rgba) = reconstruct_panoramic_mip_rgba(&vol, &ctrl, 6.0, 2200.0, 600.0);
        assert!(pw > 100 && ph == 96);
        assert_eq!(p_rgba.len(), pw * ph * 4);
        // Enamel/bone should appear brighter than air background
        assert!(p_rgba.iter().step_by(4).any(|&v| v > 180));
    }

    #[test]
    fn volume_3d_render_modes_produce_non_empty_images() {
        let vol = generate_demo_cbct();
        for mode in VolumeRenderMode::ALL {
            let rgba = render_volume_3d_rgba(&vol, mode, 0.35, 0.15, 1.0, [0.0, 0.0], 64, 64, 0.0);
            assert_eq!(rgba.len(), 64 * 64 * 4);
            let bright = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[0] > 40 || p[2] > 60)
                .count();
            assert!(bright > 20, "mode {mode:?} rendered empty image");
        }
    }

    #[test]
    fn volume_3d_camera_basis_is_orthonormal_at_steep_pitch() {
        let vol = generate_demo_cbct();
        // Steep top-down pitch should render cleanly with zero NaN/skew
        let rgba = render_volume_3d_rgba(
            &vol,
            VolumeRenderMode::Bone3D,
            0.4,
            1.45,
            1.2,
            [0.0, 0.0],
            64,
            64,
            0.0,
        );
        let bright = rgba.as_chunks::<4>().0.iter().filter(|p| p[0] > 40).count();
        assert!(bright > 50);
    }

    #[test]
    fn airway_cross_section_and_surface_points_work() {
        let vol = generate_demo_cbct();
        let aw = compute_airway_analysis(&vol, 0.15, 0.85, -450.0);
        assert!(aw.volume_cm3 > 0.5, "expected positive airway volume");
        assert!(aw.min_area_mm2 > 0.0);

        let ctrl = vol.default_panoramic_curve_mm();
        let (cw, ch, rgba) = reconstruct_cross_section_rgba(&vol, &ctrl, 0.5, 24.0, 2200.0, 600.0);
        assert!(cw >= 20 && ch == vol.dims[2]);
        assert_eq!(rgba.len(), cw * ch * 4);

        let surf = extract_cbct_surface_points(&vol, 1100.0, 1000);
        assert!(!surf.is_empty());
    }

    #[test]
    fn panoramic_slab_steps_scale_with_thickness() {
        assert_eq!(panoramic_slab_steps(0.0), 1);
        assert_eq!(panoramic_slab_steps(0.5), 1);
        assert_eq!(panoramic_slab_steps(1.0), 1);
        assert_eq!(panoramic_slab_steps(8.0), 8);
        assert_eq!(panoramic_slab_steps(24.0), 24);
        assert!(panoramic_slab_steps(24.0) > panoramic_slab_steps(8.0));
        assert!(panoramic_slab_steps(8.0) > panoramic_slab_steps(1.0));
    }

    #[test]
    fn panoramic_mean_mode_is_softer_than_mip() {
        let vol = generate_demo_cbct();
        let ctrl = vol.default_panoramic_curve_mm();
        let (wm, hm, mip) = reconstruct_panoramic_rgba(
            &vol,
            &ctrl,
            16.0,
            PanoramicProjectionMode::Mip,
            2200.0,
            600.0,
        );
        let (wa, ha, mean) = reconstruct_panoramic_rgba(
            &vol,
            &ctrl,
            16.0,
            PanoramicProjectionMode::Mean,
            2200.0,
            600.0,
        );
        assert_eq!((wm, hm), (wa, ha));
        let mip_sum: u64 = mip.iter().step_by(4).map(|&v| v as u64).sum();
        let mean_sum: u64 = mean.iter().step_by(4).map(|&v| v as u64).sum();
        assert!(
            mean_sum < mip_sum,
            "Mean projection ({mean_sum}) should have lower peak intensity than MIP ({mip_sum})"
        );
    }

    #[test]
    fn auto_arch_curve_tracks_demo_and_shifted_arch_and_handles_empty() {
        // Demo CBCT: 7 points ordered right → front → left
        let vol = generate_demo_cbct();
        let auto = estimate_auto_arch_curve_mm(&vol).expect("demo CBCT should yield arch curve");
        assert_eq!(auto.len(), 7);
        assert!(auto[0][0] < auto[3][0] && auto[3][0] < auto[6][0]);
        assert!(auto[3][1] < auto[0][1] && auto[3][1] < auto[6][1]);

        // Empty (edentulous) air volume: returns None cleanly
        let empty = DicomVolume {
            dims: [64, 64, 32],
            spacing_mm: [1.0, 1.0, 1.0],
            voxels: vec![-1000; 64 * 64 * 32],
            series_label: "Empty".into(),
            modality: "CBCT".into(),
            min_hu: -1000,
            max_hu: -1000,
        };
        assert!(estimate_auto_arch_curve_mm(&empty).is_none());

        // Shifted synthetic horseshoe arch: curve must follow shift, not stay centered
        let [nx, ny, nz] = [96usize, 96usize, 48usize];
        let mut voxels = vec![-950_i16; nx * ny * nz];
        let shift_x = 14.0_f64;
        let shift_y = -10.0_f64;
        let cx = nx as f64 * 0.5 + shift_x;
        let cy = ny as f64 * 0.56 + shift_y;
        for z in 14..34 {
            for y in 0..ny {
                for x in 0..nx {
                    let ang = (x as f64 - cx).atan2(-(y as f64 - cy));
                    if ang.abs() < 1.55 {
                        let tx = cx + 22.0 * ang.sin();
                        let ty = cy - 24.0 * ang.cos();
                        let d = ((x as f64 - tx).powi(2) + (y as f64 - ty).powi(2)).sqrt();
                        if d < 3.5 {
                            voxels[z * nx * ny + y * nx + x] = 1600;
                        }
                    }
                }
            }
        }
        let shifted = DicomVolume {
            dims: [nx, ny, nz],
            spacing_mm: [1.0, 1.0, 1.0],
            voxels,
            series_label: "Shifted".into(),
            modality: "CBCT".into(),
            min_hu: -950,
            max_hu: 1600,
        };
        let default_pts = shifted.default_panoramic_curve_mm();
        let auto_pts =
            estimate_auto_arch_curve_mm(&shifted).expect("shifted arch should be detected");
        let mean_x = |pts: &[[f64; 2]]| pts.iter().map(|p| p[0]).sum::<f64>() / pts.len() as f64;
        let mean_y = |pts: &[[f64; 2]]| pts.iter().map(|p| p[1]).sum::<f64>() / pts.len() as f64;
        assert!(
            mean_x(&auto_pts) > mean_x(&default_pts) + 6.0,
            "auto curve X ({:.1}) should shift right of default ({:.1})",
            mean_x(&auto_pts),
            mean_x(&default_pts)
        );
        assert!(
            mean_y(&auto_pts) < mean_y(&default_pts) - 4.0,
            "auto curve Y ({:.1}) should shift anterior of default ({:.1})",
            mean_y(&auto_pts),
            mean_y(&default_pts)
        );

        // Focal Z targeting: finds arch on slice inside dental band, returns None on empty outer slice
        assert!(estimate_auto_arch_curve_at_z_mm(&shifted, Some(24), 6.0).is_some());
        assert!(estimate_auto_arch_curve_at_z_mm(&shifted, Some(2), 4.0).is_none());
    }

    #[test]
    fn raycast_volume_3d_and_curve_projection_sync_mpr() {
        let vol = generate_demo_cbct();
        let [lx, ly, lz] = vol.size_mm();
        let hit = raycast_volume_3d_mm(
            &vol,
            VolumeRenderMode::Bone3D,
            0.0,
            0.0,
            1.0,
            [0.0, 0.0],
            0.0,
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
            [0.5, 0.5],
            1.0,
        )
        .expect("center ray should hit demo CBCT bone");
        assert!(hit[0] >= 0.0 && hit[0] <= lx);
        assert!(hit[1] >= 0.0 && hit[1] <= ly);
        assert!(hit[2] >= 0.0 && hit[2] <= lz);

        let curve = vol.default_panoramic_curve_mm();
        let t_r = project_xy_onto_panoramic_curve(&curve, curve[0]).expect("right projection");
        let t_mid = project_xy_onto_panoramic_curve(&curve, curve[curve.len() / 2])
            .expect("anterior projection");
        let t_l = project_xy_onto_panoramic_curve(&curve, curve[curve.len() - 1])
            .expect("left projection");
        assert!((0.0..0.35).contains(&t_r));
        assert!((0.35..0.65).contains(&t_mid));
        assert!((0.65..=1.0).contains(&t_l));
    }

    #[test]
    fn cross_section_tilt_clamps_at_30_degrees() {
        assert_eq!(clamp_cross_section_tilt_deg(45.0), 30.0);
        assert_eq!(clamp_cross_section_tilt_deg(-90.0), -30.0);
        assert_eq!(clamp_cross_section_tilt_deg(12.5), 12.5);

        let vol = generate_demo_cbct();
        let curve = vol.default_panoramic_curve_mm();
        let (w0, h0, px0) = reconstruct_cross_section_rgba(&vol, &curve, 0.5, 24.0, 2200.0, 600.0);
        let (w20, h20, px20) =
            reconstruct_cross_section_tilted_rgba(&vol, &curve, 0.5, 24.0, 20.0, 2200.0, 600.0);
        let (_, _, px30) =
            reconstruct_cross_section_tilted_rgba(&vol, &curve, 0.5, 24.0, 30.0, 2200.0, 600.0);
        let (_, _, px45) =
            reconstruct_cross_section_tilted_rgba(&vol, &curve, 0.5, 24.0, 45.0, 2200.0, 600.0);
        let (_, _, px_n30) =
            reconstruct_cross_section_tilted_rgba(&vol, &curve, 0.5, 24.0, -30.0, 2200.0, 600.0);
        let (_, _, px_n60) =
            reconstruct_cross_section_tilted_rgba(&vol, &curve, 0.5, 24.0, -60.0, 2200.0, 600.0);

        assert_eq!((w0, h0), (w20, h20));
        assert_eq!(px30, px45, "tilt > +30° must clamp identically to +30°");
        assert_eq!(px_n30, px_n60, "tilt < -30° must clamp identically to -30°");
        assert_ne!(px0, px20, "oblique tilt should change the sampled slice");
    }
}
