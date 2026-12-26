//! 3D Permanent Tooth Anatomical Template Matching (Crown + Root).
//!
//! Parses standard uncompressed glTF 2.0 binary (`.glb`) permanent tooth meshes from the
//! **University of Dundee, School of Dentistry** CC-BY anatomical atlas
//! (`sameralseedbth-Dental/dental-3d-models@v1`), normalizes their anatomical axes, and
//! registers each template's crown onto a patient's segmented intraoral crown via
//! [`trimmed_icp`] to recover:
//! 1. The true 3D anatomical crown–root long axis (`vertical_axis`),
//! 2. The true 3D root apex position (`root_apex_est`), and
//! 3. A lightweight decimated 3D root mesh aligned to the patient's tooth for translucent
//!    real-time rendering and animation in the orthodontic alignment simulator.

use std::collections::HashMap;
use std::path::Path;

use glam::{DMat3, DMat4, DVec3};
use serde_json::Value;

use crate::mesh::{MeshError, TriangleMesh};
use crate::registration::kabsch_rigid_transform;

/// CDN base URL for the University of Dundee CC-BY permanent tooth 3D atlas.
pub const DUNDEE_ATLAS_BASE_URL: &str =
    "https://cdn.jsdelivr.net/gh/sameralseedbth-Dental/dental-3d-models@v1";

/// Required CC-BY attribution string for UI display.
pub const DUNDEE_ATLAS_ATTRIBUTION: &str =
    "Atlas 3D de raíces: © University of Dundee, School of Dentistry (CC BY)";

/// All 14 permanent left-quadrant tooth `.glb` files in the University of Dundee atlas
/// (mirrored bilaterally for right quadrants to cover all 28 permanent FDI teeth).
pub const DUNDEE_ATLAS_FILES: [&str; 14] = [
    "maxillary_left_central_incisor.glb",
    "maxillary_lateral_incisor.glb",
    "maxillary_canine.glb",
    "maxillary_first_premolar.glb",
    "maxillary_second_premolar.glb",
    "maxillary_first_molar.glb",
    "maxillary_second_molar.glb",
    "mandibular_left_central_incisor.glb",
    "mandibular_left_lateral_incisor.glb",
    "mandibular_left_canine.glb",
    "mandibular_first_premolar.glb",
    "mandibular_left_second_premolar.glb",
    "mandibular_first_molar.glb",
    "mandibular_second_molar.glb",
];

/// Maps any permanent FDI tooth (`11..=17`, `21..=27`, `31..=37`, `41..=47`) to its
/// corresponding Dundee atlas `.glb` filename and whether to mirror along X (right quadrants).
pub fn template_filename_for_fdi(fdi: u8) -> Option<(&'static str, bool)> {
    let quad = fdi / 10;
    let num = fdi % 10;
    let mirror_x = match quad {
        1 | 4 => true,  // Right quadrants: mirror left-quadrant template
        2 | 3 => false, // Left quadrants: native Dundee orientation
        _ => return None,
    };
    let is_upper = matches!(quad, 1 | 2);
    let fname = match (is_upper, num) {
        (true, 1) => "maxillary_left_central_incisor.glb",
        (true, 2) => "maxillary_lateral_incisor.glb",
        (true, 3) => "maxillary_canine.glb",
        (true, 4) => "maxillary_first_premolar.glb",
        (true, 5) => "maxillary_second_premolar.glb",
        (true, 6) => "maxillary_first_molar.glb",
        (true, 7) => "maxillary_second_molar.glb",
        (false, 1) => "mandibular_left_central_incisor.glb",
        (false, 2) => "mandibular_left_lateral_incisor.glb",
        (false, 3) => "mandibular_left_canine.glb",
        (false, 4) => "mandibular_first_premolar.glb",
        (false, 5) => "mandibular_left_second_premolar.glb",
        (false, 6) => "mandibular_first_molar.glb",
        (false, 7) => "mandibular_second_molar.glb",
        _ => return None,
    };
    Some((fname, mirror_x))
}

/// Returns true if all 14 Dundee `.glb` files are present in `dir`.
pub fn is_atlas_complete(dir: &Path) -> bool {
    DUNDEE_ATLAS_FILES.iter().all(|f| dir.join(f).is_file())
}

/// Counts how many of the 14 Dundee `.glb` files exist in `dir`.
pub fn count_installed_templates(dir: &Path) -> usize {
    DUNDEE_ATLAS_FILES
        .iter()
        .filter(|f| dir.join(f).is_file())
        .count()
}

/// Parses an uncompressed glTF 2.0 binary (`.glb`) buffer into a [`TriangleMesh`] in raw
/// mesh coordinates (preserving the Dundee anatomical Z-up full-arch coordinate system).
pub fn parse_glb_mesh(bytes: &[u8]) -> Result<TriangleMesh, MeshError> {
    if bytes.len() < 20 || &bytes[0..4] != b"glTF" {
        return Err(MeshError::InvalidFormat(
            "Invalid GLB header (missing glTF magic)".into(),
        ));
    }
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if version != 2 {
        return Err(MeshError::InvalidFormat(format!(
            "Unsupported glTF version: {version}"
        )));
    }

    // Chunk 0: JSON
    let json_len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
    let json_type = &bytes[16..20];
    if json_type != b"JSON" || 20 + json_len > bytes.len() {
        return Err(MeshError::InvalidFormat(
            "Missing or truncated GLB JSON chunk".into(),
        ));
    }
    let gltf: Value = serde_json::from_slice(&bytes[20..20 + json_len])
        .map_err(|e| MeshError::InvalidFormat(format!("Invalid glTF JSON: {e}")))?;

    // Chunk 1: BIN
    let bin_header_off = 20 + json_len;
    if bin_header_off + 8 > bytes.len() {
        return Err(MeshError::InvalidFormat("Missing GLB BIN chunk".into()));
    }
    let bin_len = u32::from_le_bytes([
        bytes[bin_header_off],
        bytes[bin_header_off + 1],
        bytes[bin_header_off + 2],
        bytes[bin_header_off + 3],
    ]) as usize;
    let bin_type = &bytes[bin_header_off + 4..bin_header_off + 8];
    if bin_type != b"BIN\0" || bin_header_off + 8 + bin_len > bytes.len() {
        return Err(MeshError::InvalidFormat(
            "Invalid or truncated GLB BIN chunk".into(),
        ));
    }
    let bin = &bytes[bin_header_off + 8..bin_header_off + 8 + bin_len];

    let accessors = gltf
        .get("accessors")
        .and_then(|v| v.as_array())
        .ok_or_else(|| MeshError::InvalidFormat("glTF missing accessors".into()))?;
    let buffer_views = gltf
        .get("bufferViews")
        .and_then(|v| v.as_array())
        .ok_or_else(|| MeshError::InvalidFormat("glTF missing bufferViews".into()))?;
    let meshes = gltf
        .get("meshes")
        .and_then(|v| v.as_array())
        .ok_or_else(|| MeshError::InvalidFormat("glTF missing meshes".into()))?;

    let mut positions: Vec<DVec3> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    for mesh_val in meshes {
        let Some(prims) = mesh_val.get("primitives").and_then(|v| v.as_array()) else {
            continue;
        };
        for prim in prims {
            // Only triangle meshes (mode 4 or omitted)
            let mode = prim.get("mode").and_then(|v| v.as_u64()).unwrap_or(4);
            if mode != 4 {
                continue;
            }
            let Some(pos_acc_idx) = prim
                .get("attributes")
                .and_then(|a| a.get("POSITION"))
                .and_then(|v| v.as_u64())
                .map(|v| v as usize)
            else {
                continue;
            };
            let pos_acc = accessors.get(pos_acc_idx).ok_or_else(|| {
                MeshError::InvalidFormat("Invalid POSITION accessor index".into())
            })?;
            let pos_bv_idx = pos_acc
                .get("bufferView")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| MeshError::InvalidFormat("POSITION missing bufferView".into()))?
                as usize;
            let pos_bv = buffer_views
                .get(pos_bv_idx)
                .ok_or_else(|| MeshError::InvalidFormat("Invalid POSITION bufferView".into()))?;

            let comp_type = pos_acc
                .get("componentType")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if comp_type != 5126 {
                return Err(MeshError::InvalidFormat(format!(
                    "Unsupported POSITION componentType: {comp_type}"
                )));
            }
            let count = pos_acc.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let bv_off = pos_bv
                .get("byteOffset")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let acc_off = pos_acc
                .get("byteOffset")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let stride = pos_bv
                .get("byteStride")
                .and_then(|v| v.as_u64())
                .unwrap_or(12) as usize;

            let base_v = positions.len() as u32;
            positions.reserve(count);
            for i in 0..count {
                let off = bv_off + acc_off + i * stride;
                if off + 12 > bin.len() {
                    return Err(MeshError::InvalidFormat(
                        "POSITION buffer out of bounds".into(),
                    ));
                }
                let x = f32::from_le_bytes([bin[off], bin[off + 1], bin[off + 2], bin[off + 3]]);
                let y =
                    f32::from_le_bytes([bin[off + 4], bin[off + 5], bin[off + 6], bin[off + 7]]);
                let z =
                    f32::from_le_bytes([bin[off + 8], bin[off + 9], bin[off + 10], bin[off + 11]]);
                positions.push(DVec3::new(x as f64, y as f64, z as f64));
            }

            if let Some(idx_acc_idx) = prim
                .get("indices")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize)
            {
                let idx_acc = accessors
                    .get(idx_acc_idx)
                    .ok_or_else(|| MeshError::InvalidFormat("Invalid indices accessor".into()))?;
                let idx_bv_idx = idx_acc
                    .get("bufferView")
                    .and_then(|v| v.as_u64())
                    .ok_or_else(|| MeshError::InvalidFormat("indices missing bufferView".into()))?
                    as usize;
                let idx_bv = buffer_views
                    .get(idx_bv_idx)
                    .ok_or_else(|| MeshError::InvalidFormat("Invalid indices bufferView".into()))?;
                let idx_comp = idx_acc
                    .get("componentType")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let idx_count = idx_acc.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let idx_off = idx_bv
                    .get("byteOffset")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as usize
                    + idx_acc
                        .get("byteOffset")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as usize;

                let mut raw_idx: Vec<u32> = Vec::with_capacity(idx_count);
                match idx_comp {
                    5123 => {
                        // UNSIGNED_SHORT
                        if idx_off + idx_count * 2 > bin.len() {
                            return Err(MeshError::InvalidFormat(
                                "u16 indices out of bounds".into(),
                            ));
                        }
                        for i in 0..idx_count {
                            let o = idx_off + i * 2;
                            let v = u16::from_le_bytes([bin[o], bin[o + 1]]) as u32;
                            raw_idx.push(base_v + v);
                        }
                    }
                    5125 => {
                        // UNSIGNED_INT
                        if idx_off + idx_count * 4 > bin.len() {
                            return Err(MeshError::InvalidFormat(
                                "u32 indices out of bounds".into(),
                            ));
                        }
                        for i in 0..idx_count {
                            let o = idx_off + i * 4;
                            let v =
                                u32::from_le_bytes([bin[o], bin[o + 1], bin[o + 2], bin[o + 3]]);
                            raw_idx.push(base_v + v);
                        }
                    }
                    _ => {
                        return Err(MeshError::InvalidFormat(format!(
                            "Unsupported indices componentType: {idx_comp}"
                        )));
                    }
                }
                for tri in raw_idx.as_chunks::<3>().0 {
                    if tri[0] != tri[1] && tri[1] != tri[2] && tri[2] != tri[0] {
                        indices.extend_from_slice(tri);
                    }
                }
            } else {
                // Non-indexed triangle list
                for i in (0..count).step_by(3) {
                    if i + 2 < count {
                        indices.extend_from_slice(&[
                            base_v + i as u32,
                            base_v + (i + 1) as u32,
                            base_v + (i + 2) as u32,
                        ]);
                    }
                }
            }
        }
    }

    if positions.is_empty() || indices.is_empty() {
        return Err(MeshError::EmptyMesh);
    }

    TriangleMesh::from_indexed("glb_template", positions, indices)
}

/// Normalized anatomical 3D tooth template (crown + root) ready for crown-to-crown ICP fitting.
#[derive(Debug, Clone)]
pub struct ToothTemplate {
    pub fdi: u8,
    /// Subsampled crown points (centered at `crown_center`) for fast `trimmed_icp`.
    pub crown_points: Vec<DVec3>,
    /// Lightweight decimated root-only mesh (in template coordinates, centered at `crown_center`).
    pub root_mesh: TriangleMesh,
    /// Canonical anatomical unit axes in template space.
    pub e_md: DVec3,
    pub outward: DVec3,
    pub e_vert: DVec3,
    /// Crown mesiodistal width in template units (used for isotropic scaling).
    pub crown_width_md: f64,
    /// Root apex position in template coordinates (relative to `crown_center`).
    pub root_apex: DVec3,
}

/// Result of registering a 3D tooth template onto a patient's segmented crown.
#[derive(Debug, Clone)]
pub struct FittedToothTemplate {
    /// True 3D anatomical crown–root long axis (gingival -> occlusal/incisal) in patient space.
    pub vertical_axis: DVec3,
    /// True 3D root apex position in patient space (mm).
    pub root_apex: DVec3,
    /// Fitted 3D root mesh in patient space (mm), ready to render & animate rigidly with the crown.
    pub root_mesh: TriangleMesh,
    /// Final crown-to-crown trimmed ICP RMSE (mm), or `None` if initial anatomical pose was kept.
    pub icp_rmse_mm: Option<f64>,
}

impl ToothTemplate {
    /// Loads and normalizes a tooth template for `fdi` from a Dundee `.glb` directory.
    pub fn load_for_fdi(templates_dir: &Path, fdi: u8) -> Option<Self> {
        let (fname, mirror_x) = template_filename_for_fdi(fdi)?;
        let path = templates_dir.join(fname);
        let bytes = std::fs::read(&path).ok()?;
        let mesh = parse_glb_mesh(&bytes).ok()?;
        Self::from_raw_mesh(fdi, mesh, mirror_x)
    }

    /// Builds a normalized [`ToothTemplate`] from a raw Dundee-oriented mesh.
    pub fn from_raw_mesh(fdi: u8, mut mesh: TriangleMesh, mirror_x: bool) -> Option<Self> {
        if mesh.positions.len() < 12 || mesh.indices.is_empty() {
            return None;
        }
        if mirror_x {
            for p in &mut mesh.positions {
                p.x = -p.x;
            }
            for tri in mesh.indices.as_chunks_mut::<3>().0 {
                tri.swap(1, 2);
            }
        }

        let is_upper = matches!(fdi / 10, 1 | 2);
        let tooth_num = fdi % 10;

        // In raw Dundee full-mouth coordinates:
        //   +Z is superior (upper root apex, lower crown incisal/occlusal),
        //   -Z is inferior (upper crown incisal/occlusal, lower root apex),
        //   -Y is anterior (labial), +Y is posterior,
        //   +X is anatomical left.
        let e_vert = if is_upper { DVec3::NEG_Z } else { DVec3::Z };

        let mut outward = match tooth_num {
            1 => DVec3::new(0.0, -1.0, 0.0),
            2 => DVec3::new(0.35, -0.937, 0.0),
            3 => DVec3::new(0.65, -0.760, 0.0),
            4 => DVec3::new(0.88, -0.475, 0.0),
            5 => DVec3::new(0.95, -0.312, 0.0),
            6 => DVec3::new(0.98, -0.199, 0.0),
            _ => DVec3::new(0.99, -0.141, 0.0),
        }
        .normalize();
        if mirror_x {
            outward.x = -outward.x;
        }

        // Right-to-left arch tangent matching simulator.rs (`t_md`):
        // Upper: outward x (-Z) = +X at incisors; Lower: (+Z) x outward = +X at incisors.
        let e_md = if is_upper {
            outward.cross(e_vert).normalize()
        } else {
            e_vert.cross(outward).normalize()
        };

        // Partition crown vs root along e_vert
        let mut h_min = f64::INFINITY;
        let mut h_max = f64::NEG_INFINITY;
        for &p in &mesh.positions {
            let h = p.dot(e_vert);
            h_min = h_min.min(h);
            h_max = h_max.max(h);
        }
        let h_span = h_max - h_min;
        if h_span < 1e-5 {
            return None;
        }

        // Clinical crown occupies top ~42% (anterior/premolars) or ~45% (molars) of total tooth length
        let crown_frac = if tooth_num >= 6 { 0.45 } else { 0.42 };
        let crown_cut_h = h_max - crown_frac * h_span;
        // Root mesh extends slightly into cervical crown (+6%) so there is no visual seam at the gingiva
        let root_cut_h = h_max - (crown_frac - 0.06) * h_span;

        let mut crown_all: Vec<DVec3> = Vec::new();
        let mut apex_pts: Vec<DVec3> = Vec::new();
        let apex_thresh = h_min + 0.03 * h_span;

        for &p in &mesh.positions {
            let h = p.dot(e_vert);
            if h >= crown_cut_h {
                crown_all.push(p);
            }
            if h <= apex_thresh {
                apex_pts.push(p);
            }
        }
        if crown_all.len() < 8 {
            return None;
        }

        let crown_center = crown_all.iter().copied().sum::<DVec3>() / (crown_all.len() as f64);

        // Compute robust crown mesiodistal width (5th..95th percentile along e_md)
        let mut md_projs: Vec<f64> = crown_all
            .iter()
            .map(|&p| (p - crown_center).dot(e_md))
            .collect();
        md_projs.sort_by(|a, b| a.total_cmp(b));
        let p_lo = md_projs[md_projs.len() * 3 / 100];
        let p_hi = md_projs[(md_projs.len() * 97 / 100).min(md_projs.len() - 1)];
        let crown_width_md = (p_hi - p_lo).max(1e-4);

        // Uniformly subsample ~320 crown points for fast trimmed ICP
        let target_icp_pts = 320usize;
        let step = (crown_all.len() / target_icp_pts).max(1);
        let crown_points: Vec<DVec3> = crown_all
            .iter()
            .step_by(step)
            .map(|&p| p - crown_center)
            .collect();

        let root_apex = if !apex_pts.is_empty() {
            apex_pts.iter().copied().sum::<DVec3>() / (apex_pts.len() as f64) - crown_center
        } else {
            -e_vert * (h_span * 0.65)
        };

        // Refine template vertical axis slightly from true crown_center -> root_apex vector
        // (while keeping orthonormal basis for initial frame)
        let centered_positions: Vec<DVec3> =
            mesh.positions.iter().map(|&p| p - crown_center).collect();

        // Extract root submesh (triangles with at least one vertex <= root_cut_h)
        let root_mesh = extract_and_decimate_root(
            &centered_positions,
            &mesh.indices,
            e_vert,
            root_cut_h - crown_center.dot(e_vert),
            h_span,
        );

        Some(Self {
            fdi,
            crown_points,
            root_mesh,
            e_md,
            outward,
            e_vert,
            crown_width_md,
            root_apex,
        })
    }

    /// Registers this 3D crown+root template onto a patient's segmented crown using
    /// isotropic scaling + anatomical frame alignment + `trimmed_icp` refinement.
    #[allow(clippy::too_many_arguments)]
    pub fn fit_to_patient_crown(
        &self,
        patient_crown_pts: &[DVec3],
        patient_crown_center: DVec3,
        patient_e_md: DVec3,
        patient_outward: DVec3,
        patient_e_vert: DVec3,
        patient_width_md_mm: f64,
    ) -> FittedToothTemplate {
        // 1. Isotropic scale from template units -> patient mm
        let scale = (patient_width_md_mm / self.crown_width_md).clamp(0.1, 50.0);

        // 2. Build orthonormal initial rotation R0 mapping template frame -> patient crown frame
        let tpl_x = self.e_md.normalize();
        let tpl_z = self.e_vert.normalize();
        let tpl_y = tpl_z.cross(tpl_x).normalize();

        let pat_z = patient_e_vert.normalize();
        let mut pat_x = patient_e_md - pat_z * patient_e_md.dot(pat_z);
        if pat_x.length_squared() < 1e-6 {
            pat_x = patient_outward.cross(pat_z);
        }
        pat_x = pat_x.normalize();
        let mut pat_y = pat_z.cross(pat_x).normalize();

        // Ensure outward side matches template outward side (prevent 180-deg buccal/lingual flip)
        let tpl_out_y = self.outward.dot(tpl_y);
        let pat_out_y = patient_outward.dot(pat_y);
        if tpl_out_y * pat_out_y < 0.0 {
            pat_x = -pat_x;
            pat_y = -pat_y;
        }

        let m_tpl = DMat3::from_cols(tpl_x, tpl_y, tpl_z);
        let m_pat = DMat3::from_cols(pat_x, pat_y, pat_z);
        let r0 = m_pat * m_tpl.transpose();
        let t0 = patient_crown_center;

        // 3. Transform template crown points into initial patient pose for trimmed ICP
        let init_crown_pts: Vec<DVec3> = self
            .crown_points
            .iter()
            .map(|&p| r0 * (p * scale) + t0)
            .collect();

        // Subsample patient crown to ~450 points for fast convergence
        let pat_step = (patient_crown_pts.len() / 450).max(1);
        let pat_sample: Vec<DVec3> = patient_crown_pts
            .iter()
            .step_by(pat_step)
            .copied()
            .collect();

        // 4. Refine 6-DoF rigid pose with point-cloud Trimmed ICP (tolerant to gingival margin noise)
        let (r_final, t_final, icp_rmse) = if pat_sample.len() >= 16 && init_crown_pts.len() >= 16 {
            if let Some((delta_xform, rmse_mm)) =
                point_cloud_trimmed_icp(&init_crown_pts, &pat_sample, 45, 0.78, 1e-4)
            {
                let delta_r = DMat3::from_mat4(delta_xform);
                let delta_t = delta_xform.w_axis.truncate();
                // Sanity-check ICP delta: rotation <= 28 deg, translation <= 3.5 mm, RMSE <= 1.6 mm
                let trace =
                    (delta_r.x_axis.x + delta_r.y_axis.y + delta_r.z_axis.z).clamp(-1.0, 3.0);
                let rot_angle_deg = ((trace - 1.0) * 0.5).clamp(-1.0, 1.0).acos().to_degrees();
                let shift_mm = ((delta_r * t0 + delta_t) - t0).length();

                if rot_angle_deg <= 28.0 && shift_mm <= 3.5 && rmse_mm <= 1.6 {
                    let r_comb = delta_r * r0;
                    let t_comb = delta_r * t0 + delta_t;
                    (r_comb, t_comb, Some(rmse_mm))
                } else {
                    (r0, t0, None)
                }
            } else {
                (r0, t0, None)
            }
        } else {
            (r0, t0, None)
        };

        // 5. Compute true 3D root apex, true anatomical long axis, and fitted 3D root mesh
        let fitted_apex = r_final * (self.root_apex * scale) + t_final;
        let fitted_vert = (r_final * self.e_vert).normalize_or_zero();
        let vertical_axis = if fitted_vert.length_squared() > 0.5 {
            fitted_vert
        } else {
            patient_e_vert
        };

        let fitted_positions: Vec<DVec3> = self
            .root_mesh
            .positions
            .iter()
            .map(|&p| r_final * (p * scale) + t_final)
            .collect();
        let root_mesh = TriangleMesh::from_indexed(
            format!("root_fdi_{}", self.fdi),
            fitted_positions,
            self.root_mesh.indices.clone(),
        )
        .unwrap_or_else(|_| self.root_mesh.clone());

        FittedToothTemplate {
            vertical_axis,
            root_apex: fitted_apex,
            root_mesh,
            icp_rmse_mm: icp_rmse,
        }
    }
}

/// Fast point-cloud Trimmed ICP using Kabsch rigid registration.
/// Returns `(accumulated_transform, final_inlier_rmse_mm)`.
fn point_cloud_trimmed_icp(
    source: &[DVec3],
    target: &[DVec3],
    max_iterations: usize,
    trim_ratio: f64,
    convergence_tol_mm: f64,
) -> Option<(DMat4, f64)> {
    if source.len() < 8 || target.len() < 8 {
        return None;
    }
    let keep = ((source.len() as f64 * trim_ratio.clamp(0.4, 1.0)).round() as usize)
        .clamp(6, source.len());

    let mut total_xform = DMat4::IDENTITY;
    let mut prev_rmse = f64::INFINITY;
    let mut pairs: Vec<(f64, DVec3, DVec3)> = Vec::with_capacity(source.len());
    let mut src_inliers: Vec<DVec3> = Vec::with_capacity(keep);
    let mut tgt_inliers: Vec<DVec3> = Vec::with_capacity(keep);

    for _ in 0..max_iterations {
        pairs.clear();
        for &sp in source {
            let p = total_xform.transform_point3(sp);
            let mut best_d2 = f64::INFINITY;
            let mut best_q = target[0];
            for &q in target {
                let d2 = p.distance_squared(q);
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_q = q;
                }
            }
            pairs.push((best_d2, p, best_q));
        }

        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

        src_inliers.clear();
        tgt_inliers.clear();
        let mut sum_d2 = 0.0;
        for &(d2, p, q) in pairs.iter().take(keep) {
            sum_d2 += d2;
            src_inliers.push(p);
            tgt_inliers.push(q);
        }
        let rmse = (sum_d2 / (keep as f64)).sqrt();

        let Some(step) = kabsch_rigid_transform(&src_inliers, &tgt_inliers) else {
            break;
        };
        total_xform = step * total_xform;

        if (prev_rmse - rmse).abs() < convergence_tol_mm {
            return Some((total_xform, rmse));
        }
        prev_rmse = rmse;
    }

    Some((total_xform, prev_rmse))
}

/// Extracts the root submesh (`p.dot(e_vert) <= max_root_h`) and applies fast voxel-grid
/// vertex clustering so each root has ~800–1,600 vertices for smooth 60–120 FPS rendering.
fn extract_and_decimate_root(
    positions: &[DVec3],
    indices: &[u32],
    e_vert: DVec3,
    max_root_h: f64,
    total_tooth_height: f64,
) -> TriangleMesh {
    // Cell size ~3.2% of total tooth height (~0.65 mm on a 20 mm tooth) yields crisp roots (~1k verts)
    let cell = (total_tooth_height * 0.032).max(1e-4);
    let inv_cell = 1.0 / cell;

    let mut cell_to_idx: HashMap<(i32, i32, i32), u32> = HashMap::new();
    let mut cell_sum: Vec<DVec3> = Vec::new();
    let mut cell_cnt: Vec<u32> = Vec::new();
    let mut out_tris: Vec<u32> = Vec::new();

    let mut map_vert = |p: DVec3| -> u32 {
        let key = (
            (p.x * inv_cell).floor() as i32,
            (p.y * inv_cell).floor() as i32,
            (p.z * inv_cell).floor() as i32,
        );
        if let Some(&idx) = cell_to_idx.get(&key) {
            cell_sum[idx as usize] += p;
            cell_cnt[idx as usize] += 1;
            idx
        } else {
            let idx = cell_sum.len() as u32;
            cell_to_idx.insert(key, idx);
            cell_sum.push(p);
            cell_cnt.push(1);
            idx
        }
    };

    for tri in indices.as_chunks::<3>().0 {
        let pa = positions[tri[0] as usize];
        let pb = positions[tri[1] as usize];
        let pc = positions[tri[2] as usize];
        let ha = pa.dot(e_vert);
        let hb = pb.dot(e_vert);
        let hc = pc.dot(e_vert);
        if ha <= max_root_h || hb <= max_root_h || hc <= max_root_h {
            let na = map_vert(pa);
            let nb = map_vert(pb);
            let nc = map_vert(pc);
            if na != nb && nb != nc && nc != na {
                out_tris.extend_from_slice(&[na, nb, nc]);
            }
        }
    }

    let out_pos: Vec<DVec3> = cell_sum
        .into_iter()
        .zip(cell_cnt)
        .map(|(s, c)| s / (c as f64))
        .collect();

    TriangleMesh::from_indexed("root_submesh", out_pos, out_tris).unwrap_or_else(|_| {
        TriangleMesh::from_indexed(
            "root_fallback",
            vec![DVec3::ZERO, DVec3::X, DVec3::Y],
            vec![0, 1, 2],
        )
        .expect("fallback triangle")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a minimal valid uncompressed GLB byte buffer from positions & u32 indices.
    fn build_test_glb(positions: &[[f32; 3]], indices: &[u32]) -> Vec<u8> {
        let mut bin = Vec::new();
        for p in positions {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let idx_offset = bin.len();
        for &idx in indices {
            bin.extend_from_slice(&idx.to_le_bytes());
        }
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }

        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":{},"type":"VEC3"}},{{"bufferView":1,"componentType":5125,"count":{},"type":"SCALAR"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1,"mode":4}}]}}]}}"#,
            bin.len(),
            idx_offset,
            idx_offset,
            indices.len() * 4,
            positions.len(),
            indices.len()
        );
        let mut json_bytes = json_str.into_bytes();
        while !json_bytes.len().is_multiple_of(4) {
            json_bytes.push(b' ');
        }

        let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
        let mut out = Vec::with_capacity(total_len);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total_len as u32).to_le_bytes());
        out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&json_bytes);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&bin);
        out
    }

    #[test]
    fn glb_parser_roundtrip_and_template_fit() {
        // Synthetic Dundee-oriented upper left central incisor (crown at z=0..8, root at z=8..20)
        let mut pos_f32 = Vec::new();
        let mut idx_u32 = Vec::new();
        let rings = 20usize;
        let segs = 12usize;
        for r in 0..=rings {
            let t = r as f32 / rings as f32; // 0 = incisal (-Z), 1 = root apex (+Z)
            let z = t * 20.0;
            let rx = if t < 0.42 {
                4.2
            } else {
                4.2 * (1.0 - (t - 0.42) / 0.62).max(0.12)
            };
            let ry = if t < 0.42 {
                2.8
            } else {
                2.8 * (1.0 - (t - 0.42) / 0.62).max(0.12)
            };
            for s in 0..segs {
                let ang = 2.0 * std::f32::consts::PI * (s as f32) / (segs as f32);
                pos_f32.push([rx * ang.cos(), ry * ang.sin(), z]);
            }
        }
        for r in 0..rings {
            for s in 0..segs {
                let a = (r * segs + s) as u32;
                let b = (r * segs + (s + 1) % segs) as u32;
                let c = ((r + 1) * segs + s) as u32;
                let d = ((r + 1) * segs + (s + 1) % segs) as u32;
                idx_u32.extend_from_slice(&[a, b, c, b, d, c]);
            }
        }

        let glb = build_test_glb(&pos_f32, &idx_u32);
        let parsed = parse_glb_mesh(&glb).expect("parse synthetic GLB");
        assert_eq!(parsed.vertex_count(), pos_f32.len());
        assert_eq!(parsed.triangle_count(), idx_u32.len() / 3);

        // Build template for FDI 21
        let tpl = ToothTemplate::from_raw_mesh(21, parsed, false).expect("build ToothTemplate");
        assert!(!tpl.crown_points.is_empty());
        assert!(tpl.root_mesh.triangle_count() > 0);

        // Fit onto a tilted patient crown (tilted 10 deg in patient space)
        let tilt = glam::DQuat::from_rotation_y(10.0_f64.to_radians());
        let pat_center = DVec3::new(5.0, 20.0, 3.0);
        let pat_crown: Vec<DVec3> = tpl
            .crown_points
            .iter()
            .map(|&p| tilt * p + pat_center)
            .collect();

        let fitted = tpl.fit_to_patient_crown(
            &pat_crown,
            pat_center,
            DVec3::X,
            DVec3::NEG_Y,
            DVec3::NEG_Z,
            tpl.crown_width_md,
        );

        let true_vert = (tilt * tpl.e_vert).normalize();
        let angle_err_deg = fitted
            .vertical_axis
            .dot(true_vert)
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees();
        assert!(
            angle_err_deg < 3.0,
            "Expected ICP-fitted 3D root axis within 3 deg of ground truth, got {angle_err_deg:.2} deg"
        );
        assert!(fitted.root_mesh.triangle_count() > 0);
    }

    #[test]
    fn fdi_mapping_covers_all_28_permanent_teeth() {
        for quad in [1u8, 2, 3, 4] {
            for num in 1..=7 {
                let fdi = quad * 10 + num;
                let (fname, mirror) =
                    template_filename_for_fdi(fdi).expect("FDI must map to a Dundee template");
                assert!(DUNDEE_ATLAS_FILES.contains(&fname));
                assert_eq!(mirror, matches!(quad, 1 | 4));
            }
        }
        assert!(template_filename_for_fdi(0).is_none());
        assert!(template_filename_for_fdi(18).is_none());
    }
}
