//! 3D dental crown segmentation utilities (100% MIT, pure Rust):
//! - Mesh sampling & feature extraction for MeshSegNet-style ONNX models
//! - Label propagation & adjacency smoothing for clean gingival margins
//! - Local geometric fallback segmentation (instant demo & quick arch split)
//! - Automatic mesiodistal tooth width measurement (feeds Bolton 6 & 12)

use std::collections::HashMap;

use glam::DVec3;

use crate::mesh::{ArchKind, TriangleMesh};

/// Label `0` represents gingiva; non-zero values are standard FDI tooth numbers (11..48).
pub const LABEL_GINGIVA: u8 = 0;

/// Standard 14-tooth FDI ordering from right 2nd molar to left 2nd molar.
pub const UPPER_FDI_14: [u8; 14] = [17, 16, 15, 14, 13, 12, 11, 21, 22, 23, 24, 25, 26, 27];
pub const LOWER_FDI_14: [u8; 14] = [47, 46, 45, 44, 43, 42, 41, 31, 32, 33, 34, 35, 36, 37];

/// Sampled triangle features for ONNX crown segmentation models (MeshSegNet / PointNet++).
#[derive(Debug, Clone)]
pub struct SampledFaceFeatures {
    pub face_indices: Vec<usize>,
    pub centroids: Vec<DVec3>,
    pub normals: Vec<DVec3>,
    /// Flattened `[15 * N]` MeshSegNet-style features: 3 vertices (9) + centroid (3) + normal (3).
    pub features_15_n: Vec<f32>,
}

/// Clinical reference landmark used to measure intermolar width (6–6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IntermolarCriterion {
    #[default]
    CentralFossa,
    MesiobuccalCusp,
    PalatalGingivalMcNamara,
}

impl IntermolarCriterion {
    pub const ALL: [Self; 3] = [
        Self::CentralFossa,
        Self::MesiobuccalCusp,
        Self::PalatalGingivalMcNamara,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::CentralFossa => "Fosa central (6–6)",
            Self::MesiobuccalCusp => "Cúspide mesiovestibular (6–6)",
            Self::PalatalGingivalMcNamara => "McNamara palatal/lingual (6–6)",
        }
    }

    pub fn as_id(self) -> &'static str {
        match self {
            Self::CentralFossa => "central_fossa",
            Self::MesiobuccalCusp => "mesiobuccal_cusp",
            Self::PalatalGingivalMcNamara => "palatal_gingival_mcnamara",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "mesiobuccal_cusp" => Self::MesiobuccalCusp,
            "palatal_gingival_mcnamara" => Self::PalatalGingivalMcNamara,
            _ => Self::CentralFossa,
        }
    }
}

/// Visual & numerical 3D geometry derived from segmented crowns to explain
/// arch discrepancy (available vs. required space) and transverse widths.
#[derive(Debug, Clone, Default)]
pub struct ArchAnalysisOverlay {
    /// `(fdi, mesial_pt, distal_pt, width_mm)` for each crown along the arch.
    pub crown_chords: Vec<(u8, DVec3, DVec3, f64)>,
    /// Ordered 3D polyline representing available arch perimeter (mm).
    pub arch_perimeter_curve: Vec<DVec3>,
    pub available_space_mm: f64,
    pub required_space_mm: f64,
    pub intercanine_chord: Option<(DVec3, DVec3, f64)>,
    pub intermolar_chord: Option<(DVec3, DVec3, f64)>,
}

/// Complete segmentation result on a `TriangleMesh`.
#[derive(Debug, Clone)]
pub struct MeshSegmentation {
    /// One FDI label (or `0` for gingiva) per triangle.
    pub triangle_labels: Vec<u8>,
    /// One FDI label per vertex (resolved by majority vote of incident triangles).
    pub vertex_labels: Vec<u8>,
    /// Automatic mesiodistal width (mm) per detected FDI tooth.
    pub tooth_widths_mm: Vec<(u8, f64)>,
    /// Mean ONNX softmax confidence (`0.0..=1.0`) per detected FDI tooth (empty for heuristic fallback).
    pub tooth_confidences: Vec<(u8, f32)>,
    /// Triangle count assigned to each detected FDI tooth (used to flag fragmented specks).
    pub tooth_face_counts: Vec<(u8, usize)>,
}

impl MeshSegmentation {
    pub fn from_triangle_labels(mesh: &TriangleMesh, triangle_labels: Vec<u8>) -> Self {
        Self::from_triangle_labels_with_confidences(mesh, triangle_labels, Vec::new())
    }

    pub fn from_triangle_labels_with_confidences(
        mesh: &TriangleMesh,
        triangle_labels: Vec<u8>,
        tooth_confidences: Vec<(u8, f32)>,
    ) -> Self {
        let vertex_labels = triangle_to_vertex_labels(mesh, &triangle_labels);
        let tooth_widths_mm = compute_tooth_widths_mm(mesh, &vertex_labels);
        let tooth_face_counts = compute_tooth_face_counts(&triangle_labels);
        Self {
            triangle_labels,
            vertex_labels,
            tooth_widths_mm,
            tooth_confidences,
            tooth_face_counts,
        }
    }

    /// Generates per-vertex RGB colors for the `wgpu` renderer (soft pink gingiva + distinct crown colors).
    pub fn vertex_colors(&self) -> Vec<[f32; 3]> {
        self.vertex_labels
            .iter()
            .map(|&lbl| fdi_to_color(lbl))
            .collect()
    }

    /// Sum of mesiodistal widths of the 6 anterior teeth (canine to canine).
    pub fn anterior_6_sum_mm(&self, kind: ArchKind) -> f64 {
        let targets: &[u8] = match kind {
            ArchKind::Upper => &[13, 12, 11, 21, 22, 23],
            ArchKind::Lower => &[43, 42, 41, 31, 32, 33],
        };
        let sum: f64 = self
            .tooth_widths_mm
            .iter()
            .filter(|(fdi, _)| targets.contains(fdi))
            .map(|(_, w)| *w)
            .sum();
        if sum == 0.0 { 0.0 } else { sum }
    }

    /// Sum of mesiodistal widths of the 12 teeth (1st molar to 1st molar).
    pub fn overall_12_sum_mm(&self, kind: ArchKind) -> f64 {
        let targets: &[u8] = match kind {
            ArchKind::Upper => &[16, 15, 14, 13, 12, 11, 21, 22, 23, 24, 25, 26],
            ArchKind::Lower => &[46, 45, 44, 43, 42, 41, 31, 32, 33, 34, 35, 36],
        };
        let sum: f64 = self
            .tooth_widths_mm
            .iter()
            .filter(|(fdi, _)| targets.contains(fdi))
            .map(|(_, w)| *w)
            .sum();
        if sum == 0.0 { 0.0 } else { sum }
    }

    /// Computes the 3D crown mesiodistal chords, smooth arch perimeter curve, and horizontal
    /// occlusal-plane transverse chords using the default `CentralFossa` intermolar criterion.
    pub fn compute_arch_analysis(
        &self,
        mesh: &TriangleMesh,
        kind: ArchKind,
    ) -> ArchAnalysisOverlay {
        self.compute_arch_analysis_with_criterion(mesh, kind, IntermolarCriterion::CentralFossa)
    }

    /// Computes the 3D crown mesiodistal chords, smooth Ridge-regularized arch perimeter curve,
    /// and horizontal occlusal-plane transverse chords with a user-selectable intermolar criterion.
    pub fn compute_arch_analysis_with_criterion(
        &self,
        mesh: &TriangleMesh,
        kind: ArchKind,
        criterion: IntermolarCriterion,
    ) -> ArchAnalysisOverlay {
        let fdi_14: &[u8] = match kind {
            ArchKind::Upper => &UPPER_FDI_14,
            ArchKind::Lower => &LOWER_FDI_14,
        };
        let fdi_10: &[u8] = match kind {
            ArchKind::Upper => &[15, 14, 13, 12, 11, 21, 22, 23, 24, 25],
            ArchKind::Lower => &[45, 44, 43, 42, 41, 31, 32, 33, 34, 35],
        };
        let fdi_12: &[u8] = match kind {
            ArchKind::Upper => &[16, 15, 14, 13, 12, 11, 21, 22, 23, 24, 25, 26],
            ArchKind::Lower => &[46, 45, 44, 43, 42, 41, 31, 32, 33, 34, 35, 36],
        };
        let (canine_r, canine_l, molar_r, molar_l) = match kind {
            ArchKind::Upper => (13u8, 23u8, 16u8, 26u8),
            ArchKind::Lower => (43u8, 33u8, 46u8, 36u8),
        };

        let (centroids, crown_points) = compute_clean_crown_clusters(mesh, &self.vertex_labels);
        let frame = compute_arch_frame(mesh, Some(&self.vertex_labels), fdi_14, &centroids);
        let (arch_center, e_lr, e_ap, n_occ) = frame;

        let curve_samples: Vec<(u8, DVec3)> = fdi_14
            .iter()
            .filter_map(|&fdi| centroids.get(&fdi).map(|&c| (fdi, c)))
            .collect();
        let arch_curve = SmoothArchCurve::fit(frame, &curve_samples);

        let mut crown_chords = Vec::new();
        for (pos_idx, &fdi) in fdi_14.iter().enumerate() {
            if !fdi_12.contains(&fdi) {
                continue;
            }
            let (Some(&mean), Some(pts)) = (centroids.get(&fdi), crown_points.get(&fdi)) else {
                continue;
            };
            if pts.len() < 4 {
                continue;
            }

            // Use local neighbor-to-neighbor tangent projected onto the occlusal plane (avoids
            // polynomial corner distortion on premolars 14/24 and end-of-arch extrapolation).
            let raw_tangent = neighbor_tangent_on_plane(fdi_14, pos_idx, &centroids, n_occ)
                .or_else(|| arch_curve.as_ref().map(|c| c.tangent_3d(c.theta_of(mean))))
                .unwrap_or_else(|| neighbor_mesiodistal_tangent(fdi_14, pos_idx, &centroids, mesh));
            let group = tooth_group_for_fdi(fdi);
            if let Some((p_a, p_b, width)) =
                compute_crown_contact_chord(pts, mean, n_occ, raw_tangent, group)
            {
                crown_chords.push((fdi, p_a, p_b, width));
            }
        }

        let required_space_mm: f64 = crown_chords
            .iter()
            .filter(|(fdi, _, _, _)| fdi_10.contains(fdi))
            .map(|(_, _, _, w)| *w)
            .sum();

        // Integrate available space along the smooth Ridge-regularized arch curve
        // from the mesial contact of right 1st molar (16/46) to mesial of left 1st molar (26/36)
        let (available_space_mm, arch_perimeter_curve) = if let Some(ref curve) = arch_curve {
            compute_curve_perimeter_from_chords(kind, curve, &crown_chords, &centroids)
        } else {
            (0.0, Vec::new())
        };

        let intercanine_chord = crown_points
            .get(&canine_r)
            .zip(crown_points.get(&canine_l))
            .map(|(pts_r, pts_l)| {
                let c_r = centroids[&canine_r];
                let c_l = centroids[&canine_l];
                let a = find_canine_cusp_tip(pts_r, c_r, n_occ);
                let b = find_canine_cusp_tip(pts_l, c_l, n_occ);
                (a, b, horizontal_distance(a, b, n_occ))
            });

        let intermolar_chord = crown_points
            .get(&molar_r)
            .zip(crown_points.get(&molar_l))
            .map(|(pts_r, pts_l)| {
                let c_r = centroids[&molar_r];
                let c_l = centroids[&molar_l];
                let t_r = arch_curve
                    .as_ref()
                    .map(|c| c.tangent_3d(c.theta_of(c_r)))
                    .unwrap_or(e_ap);
                let t_l = arch_curve
                    .as_ref()
                    .map(|c| c.tangent_3d(c.theta_of(c_l)))
                    .unwrap_or(-e_ap);
                let a =
                    find_molar_landmark(pts_r, c_r, arch_center, e_lr, e_ap, n_occ, t_r, criterion);
                let b =
                    find_molar_landmark(pts_l, c_l, arch_center, e_lr, e_ap, n_occ, t_l, criterion);
                (a, b, horizontal_distance(a, b, n_occ))
            });

        ArchAnalysisOverlay {
            crown_chords,
            arch_perimeter_curve,
            available_space_mm,
            required_space_mm,
            intercanine_chord,
            intermolar_chord,
        }
    }
}

/// Samples up to `target_faces` triangles uniformly from `mesh` and builds the exact
/// 15-channel normalized feature tensor expected by `iMeshSegNet` (Tai-Hsien/MeshSegNet):
/// - Channels 0..9: 3 triangle vertices `(v - v_mean) / v_std` per axis
/// - Channels 9..12: triangle barycenter `(bary - v_min) / (v_max - v_min)` per axis
/// - Channels 12..15: face normal `(n - n_mean) / n_std` per axis
pub fn sample_mesh_for_segmentation(
    mesh: &TriangleMesh,
    target_faces: usize,
) -> SampledFaceFeatures {
    let tri_count = mesh.triangle_count();
    let n = target_faces.min(tri_count).max(1);
    let stride = (tri_count as f64) / (n as f64);

    // Compute per-axis vertex mean, std, min, max (matching meshsegnet/data.py::compute_features)
    let v_count = mesh.positions.len().max(1) as f64;
    let v_mean = mesh.positions.iter().copied().sum::<DVec3>() / v_count;
    let mut v_var = DVec3::ZERO;
    let mut v_min = DVec3::splat(f64::INFINITY);
    let mut v_max = DVec3::splat(f64::NEG_INFINITY);
    for &p in &mesh.positions {
        let centered = p - v_mean;
        v_var += centered * centered;
        v_min = v_min.min(centered);
        v_max = v_max.max(centered);
    }
    let v_std = DVec3::new(
        (v_var.x / v_count).sqrt().max(1e-6),
        (v_var.y / v_count).sqrt().max(1e-6),
        (v_var.z / v_count).sqrt().max(1e-6),
    );
    let v_span = (v_max - v_min).max(DVec3::splat(1e-6));

    let mut face_indices = Vec::with_capacity(n);
    let mut centroids = Vec::with_capacity(n);
    let mut normals = Vec::with_capacity(n);
    let mut raw_verts = Vec::with_capacity(n);

    for slot in 0..n {
        let t = (((slot as f64) * stride).floor() as usize).min(tri_count - 1);
        face_indices.push(t);

        let v0 = mesh.positions[mesh.indices[t * 3] as usize];
        let v1 = mesh.positions[mesh.indices[t * 3 + 1] as usize];
        let v2 = mesh.positions[mesh.indices[t * 3 + 2] as usize];
        let c = (v0 + v1 + v2) / 3.0;
        let normal = (v1 - v0).cross(v2 - v0).normalize_or_zero();

        centroids.push(c);
        normals.push(normal);
        raw_verts.push((v0 - v_mean, v1 - v_mean, v2 - v_mean, c - v_mean));
    }

    let n_count = normals.len().max(1) as f64;
    let n_mean = normals.iter().copied().sum::<DVec3>() / n_count;
    let mut n_var = DVec3::ZERO;
    for &nm in &normals {
        let d = nm - n_mean;
        n_var += d * d;
    }
    let n_std = DVec3::new(
        (n_var.x / n_count).sqrt().max(1e-6),
        (n_var.y / n_count).sqrt().max(1e-6),
        (n_var.z / n_count).sqrt().max(1e-6),
    );

    let mut features_15_n = vec![0.0f32; 15 * n];
    for (slot, (&(c0, c1, c2, cb), &nm)) in raw_verts.iter().zip(normals.iter()).enumerate() {
        let nv0 = c0 / v_std;
        let nv1 = c1 / v_std;
        let nv2 = c2 / v_std;
        let nb = (cb - v_min) / v_span;
        let nn = (nm - n_mean) / n_std;

        let vals = [
            nv0.x, nv0.y, nv0.z, nv1.x, nv1.y, nv1.z, nv2.x, nv2.y, nv2.z, nb.x, nb.y, nb.z, nn.x,
            nn.y, nn.z,
        ];
        for (ch, &v) in vals.iter().enumerate() {
            features_15_n[ch * n + slot] = v as f32;
        }
    }

    SampledFaceFeatures {
        face_indices,
        centroids,
        normals,
        features_15_n,
    }
}

/// Propagates labels from sampled face centroids to all triangles in `mesh` using a 3D spatial
/// hash grid (O(T) instead of O(T * N) on 700k+ triangle intraoral scans), then smooths boundaries.
pub fn propagate_and_smooth_labels(
    mesh: &TriangleMesh,
    sampled_centroids: &[DVec3],
    sampled_labels: &[u8],
    smooth_iterations: usize,
) -> Vec<u8> {
    let tri_count = mesh.triangle_count();
    if tri_count == 0 || sampled_centroids.is_empty() || sampled_labels.is_empty() {
        return vec![LABEL_GINGIVA; tri_count];
    }

    // Build 3D uniform spatial hash grid over sampled centroids (2.5 mm cells)
    const CELL_MM: f64 = 2.5;
    let inv_cell = 1.0 / CELL_MM;
    let cell_of = |p: DVec3| -> (i32, i32, i32) {
        (
            (p.x * inv_cell).floor() as i32,
            (p.y * inv_cell).floor() as i32,
            (p.z * inv_cell).floor() as i32,
        )
    };

    let mut grid: HashMap<(i32, i32, i32), Vec<usize>> =
        HashMap::with_capacity(sampled_centroids.len());
    for (idx, &sc) in sampled_centroids.iter().enumerate() {
        grid.entry(cell_of(sc)).or_default().push(idx);
    }

    let mut labels = vec![LABEL_GINGIVA; tri_count];
    for (t, label_out) in labels.iter_mut().enumerate() {
        let v0 = mesh.positions[mesh.indices[t * 3] as usize];
        let v1 = mesh.positions[mesh.indices[t * 3 + 1] as usize];
        let v2 = mesh.positions[mesh.indices[t * 3 + 2] as usize];
        let c = (v0 + v1 + v2) / 3.0;
        let (cx, cy, cz) = cell_of(c);

        let mut best_d2 = f64::INFINITY;
        let mut best_lbl = LABEL_GINGIVA;

        // Search 3×3×3 neighborhood first
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(bucket) = grid.get(&(cx + dx, cy + dy, cz + dz)) {
                        for &s_idx in bucket {
                            let d2 = (sampled_centroids[s_idx] - c).length_squared();
                            if d2 < best_d2 {
                                best_d2 = d2;
                                best_lbl = sampled_labels[s_idx];
                            }
                        }
                    }
                }
            }
        }

        // Fallback to linear scan only if no sample landed within 3×3×3 cells
        if !best_d2.is_finite() {
            for (&sc, &sl) in sampled_centroids.iter().zip(sampled_labels.iter()) {
                let d2 = (sc - c).length_squared();
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_lbl = sl;
                }
            }
        }

        *label_out = best_lbl;
    }

    smooth_triangle_labels(mesh, &mut labels, smooth_iterations);
    labels
}

/// Iterative vertex-neighborhood majority smoothing to clean up noisy gingival/interproximal borders.
pub fn smooth_triangle_labels(mesh: &TriangleMesh, labels: &mut [u8], iterations: usize) {
    if iterations == 0 || labels.len() != mesh.triangle_count() {
        return;
    }

    let v_count = mesh.vertex_count();
    let t_count = mesh.triangle_count();

    // Flat CSR (Compressed Sparse Row) vertex -> incident triangles adjacency:
    // 2 contiguous allocations instead of ~366,000 separate Vec heap allocations.
    let mut deg = vec![0u32; v_count + 1];
    for &vi in &mesh.indices {
        deg[vi as usize + 1] += 1;
    }
    for i in 1..=v_count {
        deg[i] += deg[i - 1];
    }
    let mut cursor = deg[..v_count].to_vec();
    let mut adj = vec![0u32; t_count * 3];
    for t in 0..t_count {
        for k in 0..3 {
            let vi = mesh.indices[t * 3 + k] as usize;
            let pos = cursor[vi] as usize;
            adj[pos] = t as u32;
            cursor[vi] += 1;
        }
    }

    let mut next = labels.to_vec();
    // FDI labels are u8 in 0..=48; stack-allocated histogram avoids ~26M HashMap lookups
    let mut counts = [0u16; 64];
    let mut touched = [0u8; 64];

    for _ in 0..iterations {
        for t in 0..t_count {
            let mut touched_len = 0usize;
            for k in 0..3 {
                let vi = mesh.indices[t * 3 + k] as usize;
                let start = deg[vi] as usize;
                let end = deg[vi + 1] as usize;
                for &nt in &adj[start..end] {
                    let lbl = labels[nt as usize];
                    let idx = (lbl as usize).min(63);
                    if counts[idx] == 0 {
                        touched[touched_len] = idx as u8;
                        touched_len += 1;
                    }
                    counts[idx] = counts[idx].saturating_add(1);
                }
            }
            let mut best_lbl = labels[t];
            let mut best_c = 0u16;
            for &idx_u8 in &touched[..touched_len] {
                let idx = idx_u8 as usize;
                let c = counts[idx];
                if c > best_c {
                    best_c = c;
                    best_lbl = idx_u8;
                }
                counts[idx] = 0;
            }
            next[t] = best_lbl;
        }
        labels.copy_from_slice(&next);
    }
}

/// Fast local geometric arch segmentation (no external model required).
/// Automatically adapts to Y-Up (Medit/iTero) and Z-Up (3Shape/CAD) scans.
pub fn heuristic_arch_segmentation(mesh: &TriangleMesh, kind: ArchKind) -> MeshSegmentation {
    let tri_count = mesh.triangle_count();
    let fdi_order = match kind {
        ArchKind::Upper => UPPER_FDI_14,
        ArchKind::Lower => LOWER_FDI_14,
    };

    let center = mesh.aabb.center();
    let sz = mesh.aabb.size();
    let y_up = sz.y < sz.z && sz.y < sz.x;

    let (v_min, v_span) = if y_up {
        (mesh.aabb.min.y, sz.y.max(1.0))
    } else {
        (mesh.aabb.min.z, sz.z.max(1.0))
    };

    let mut labels = vec![LABEL_GINGIVA; tri_count];
    for (t, out_lbl) in labels.iter_mut().enumerate() {
        let v0 = mesh.positions[mesh.indices[t * 3] as usize];
        let v1 = mesh.positions[mesh.indices[t * 3 + 1] as usize];
        let v2 = mesh.positions[mesh.indices[t * 3 + 2] as usize];
        let c = (v0 + v1 + v2) / 3.0;

        let v_coord = if y_up { c.y } else { c.z };
        let v_norm = (v_coord - v_min) / v_span; // 0 = bottom, 1 = top
        let is_crown = match kind {
            ArchKind::Upper => v_norm < 0.62,
            ArchKind::Lower => v_norm > 0.38,
        };
        if !is_crown {
            *out_lbl = LABEL_GINGIVA;
            continue;
        }

        // Map angular position along the horseshoe arch (-PI/2 .. +PI/2) to 14 FDI slots
        let dx = c.x - center.x;
        let d_ap = if y_up {
            (c.z - (center.z - sz.z * 0.32)).max(-15.0)
        } else {
            (c.y - (center.y - sz.y * 0.32)).max(-15.0)
        };
        let angle = dx.atan2(d_ap);
        let norm_t = ((angle / (std::f64::consts::PI * 0.54)) + 1.0) * 0.5;
        let idx = (norm_t.clamp(0.0, 0.999) * 14.0) as usize;
        *out_lbl = fdi_order[idx.min(13)];
    }

    smooth_triangle_labels(mesh, &mut labels, 2);
    MeshSegmentation::from_triangle_labels(mesh, labels)
}

/// Paints a spherical brush (radius in mm) on `seg` to manually correct a tooth or gingiva label.
pub fn paint_segmentation_brush(
    mesh: &TriangleMesh,
    seg: &mut MeshSegmentation,
    hit_point: DVec3,
    radius_mm: f64,
    new_label: u8,
) {
    let r2 = radius_mm * radius_mm;
    for (t, lbl) in seg.triangle_labels.iter_mut().enumerate() {
        let v0 = mesh.positions[mesh.indices[t * 3] as usize];
        let v1 = mesh.positions[mesh.indices[t * 3 + 1] as usize];
        let v2 = mesh.positions[mesh.indices[t * 3 + 2] as usize];
        let c = (v0 + v1 + v2) / 3.0;
        if (c - hit_point).length_squared() <= r2 {
            *lbl = new_label;
        }
    }
    seg.vertex_labels = triangle_to_vertex_labels(mesh, &seg.triangle_labels);
    seg.tooth_widths_mm = compute_tooth_widths_mm(mesh, &seg.vertex_labels);
    seg.tooth_face_counts = compute_tooth_face_counts(&seg.triangle_labels);
}

fn compute_tooth_face_counts(tri_labels: &[u8]) -> Vec<(u8, usize)> {
    let mut counts: HashMap<u8, usize> = HashMap::new();
    for &lbl in tri_labels {
        if lbl != LABEL_GINGIVA {
            *counts.entry(lbl).or_insert(0) += 1;
        }
    }
    let mut out: Vec<(u8, usize)> = counts.into_iter().collect();
    out.sort_by_key(|&(fdi, _)| fdi);
    out
}

fn triangle_to_vertex_labels(mesh: &TriangleMesh, tri_labels: &[u8]) -> Vec<u8> {
    let mut votes: Vec<HashMap<u8, usize>> = vec![HashMap::new(); mesh.vertex_count()];
    for (t, &lbl) in tri_labels.iter().enumerate() {
        for k in 0..3 {
            let vi = mesh.indices[t * 3 + k] as usize;
            *votes[vi].entry(lbl).or_insert(0) += 1;
        }
    }
    votes
        .into_iter()
        .map(|m| {
            m.into_iter()
                .max_by_key(|(_, c)| *c)
                .map_or(LABEL_GINGIVA, |(lbl, _)| lbl)
        })
        .collect()
}

/// Keeps only the largest mesh-connected component of each FDI tooth label, completely
/// discarding disconnected stray label specks/islands on neighboring teeth or gingiva
/// (even when they lie within a few mm of the crown centroid).
fn compute_clean_crown_clusters(
    mesh: &TriangleMesh,
    vertex_labels: &[u8],
) -> (HashMap<u8, DVec3>, HashMap<u8, Vec<DVec3>>) {
    let v_count = mesh.vertex_count();
    let t_count = mesh.triangle_count();
    if v_count == 0 || t_count == 0 || vertex_labels.len() != v_count {
        return (HashMap::new(), HashMap::new());
    }

    // Build flat CSR vertex -> incident triangles adjacency in O(V + T)
    let mut deg = vec![0u32; v_count + 1];
    for &vi in &mesh.indices {
        deg[vi as usize + 1] += 1;
    }
    for i in 1..=v_count {
        deg[i] += deg[i - 1];
    }
    let mut cursor = deg[..v_count].to_vec();
    let mut adj = vec![0u32; t_count * 3];
    for t in 0..t_count {
        for k in 0..3 {
            let vi = mesh.indices[t * 3 + k] as usize;
            adj[cursor[vi] as usize] = t as u32;
            cursor[vi] += 1;
        }
    }

    // BFS per connected component of identical non-gingiva FDI label; keep largest per FDI
    let mut visited = vec![false; v_count];
    let mut best_by_fdi: HashMap<u8, Vec<u32>> = HashMap::new();
    let mut queue: Vec<u32> = Vec::new();
    let mut comp: Vec<u32> = Vec::new();

    for start in 0..v_count {
        if visited[start] {
            continue;
        }
        let fdi = vertex_labels[start];
        if fdi == LABEL_GINGIVA {
            visited[start] = true;
            continue;
        }
        visited[start] = true;
        queue.clear();
        comp.clear();
        queue.push(start as u32);
        comp.push(start as u32);

        let mut head = 0usize;
        while head < queue.len() {
            let u = queue[head] as usize;
            head += 1;
            let t_start = deg[u] as usize;
            let t_end = deg[u + 1] as usize;
            for &tri in &adj[t_start..t_end] {
                let base = (tri as usize) * 3;
                for k in 0..3 {
                    let nb = mesh.indices[base + k] as usize;
                    if !visited[nb] && vertex_labels[nb] == fdi {
                        visited[nb] = true;
                        queue.push(nb as u32);
                        comp.push(nb as u32);
                    }
                }
            }
        }

        let replace = best_by_fdi
            .get(&fdi)
            .is_none_or(|prev| comp.len() > prev.len());
        if replace {
            best_by_fdi.insert(fdi, comp.clone());
        }
    }

    let mut centroids = HashMap::with_capacity(best_by_fdi.len());
    let mut clean = HashMap::with_capacity(best_by_fdi.len());

    for (fdi, indices) in best_by_fdi {
        if indices.len() < 4 {
            continue;
        }
        let pts: Vec<DVec3> = indices
            .into_iter()
            .map(|vi| mesh.positions[vi as usize])
            .collect();
        let mean = pts.iter().copied().sum::<DVec3>() / (pts.len() as f64);
        centroids.insert(fdi, mean);
        clean.insert(fdi, pts);
    }

    (centroids, clean)
}

/// True local neighbor-to-neighbor mesiodistal tangent projected onto the occlusal plane.
/// Much more faithful on premolars (14/24) and end-of-arch teeth than a global polynomial tangent.
fn neighbor_tangent_on_plane(
    fdi_order: &[u8],
    idx: usize,
    centroids: &HashMap<u8, DVec3>,
    n_occ: DVec3,
) -> Option<DVec3> {
    let prev = (0..idx)
        .rev()
        .find_map(|i| centroids.get(&fdi_order[i]).copied());
    let next = (idx + 1..fdi_order.len()).find_map(|i| centroids.get(&fdi_order[i]).copied());
    let cur = centroids.get(&fdi_order[idx]).copied();

    let dir = match (prev, cur, next) {
        (Some(p), _, Some(n)) => project_on_plane(n - p, n_occ),
        (Some(p), Some(c), None) => project_on_plane(c - p, n_occ),
        (None, Some(c), Some(n)) => project_on_plane(n - c, n_occ),
        _ => return None,
    };
    (dir.length_squared() > 1e-6).then(|| dir.normalize())
}

/// Computes the true mesiodistal tangent of tooth `fdi_order[idx]` using its neighboring teeth's
/// centroids projected onto the horizontal occlusal plane.
fn neighbor_mesiodistal_tangent(
    fdi_order: &[u8],
    idx: usize,
    centroids: &HashMap<u8, DVec3>,
    mesh: &TriangleMesh,
) -> DVec3 {
    let sz = mesh.aabb.size();
    let y_up = sz.y < sz.z && sz.y < sz.x;
    let project_horiz = |v: DVec3| -> DVec3 {
        if y_up {
            DVec3::new(v.x, 0.0, v.z)
        } else {
            DVec3::new(v.x, v.y, 0.0)
        }
    };

    let prev = (0..idx)
        .rev()
        .find_map(|i| centroids.get(&fdi_order[i]).copied());
    let next = (idx + 1..fdi_order.len()).find_map(|i| centroids.get(&fdi_order[i]).copied());
    let cur = centroids.get(&fdi_order[idx]).copied();

    let dir = match (prev, cur, next) {
        (Some(p), _, Some(n)) => project_horiz(n - p),
        (Some(p), Some(c), None) => project_horiz(c - p),
        (None, Some(c), Some(n)) => project_horiz(n - c),
        _ => DVec3::X,
    };

    if dir.length_squared() > 1e-6 {
        dir.normalize()
    } else {
        DVec3::X
    }
}

/// Computes the mesiodistal width (mm) of each detected FDI tooth using the shared mid-crown
/// contact-band chord projected onto the smooth arch tangent.
pub fn compute_tooth_widths_mm(mesh: &TriangleMesh, vertex_labels: &[u8]) -> Vec<(u8, f64)> {
    let (centroids, clean) = compute_clean_crown_clusters(mesh, vertex_labels);
    let mut widths = Vec::new();

    for fdi_order in [&UPPER_FDI_14[..], &LOWER_FDI_14[..]] {
        let present: Vec<(u8, DVec3)> = fdi_order
            .iter()
            .filter_map(|&fdi| centroids.get(&fdi).map(|&c| (fdi, c)))
            .collect();
        if present.is_empty() {
            continue;
        }
        let frame = compute_arch_frame(mesh, Some(vertex_labels), fdi_order, &centroids);
        let (_, _, _, n_occ) = frame;
        let arch_curve = SmoothArchCurve::fit(frame, &present);

        for (idx, &fdi) in fdi_order.iter().enumerate() {
            let (Some(&mean), Some(pts)) = (centroids.get(&fdi), clean.get(&fdi)) else {
                continue;
            };
            let raw_tangent = neighbor_tangent_on_plane(fdi_order, idx, &centroids, n_occ)
                .or_else(|| arch_curve.as_ref().map(|c| c.tangent_3d(c.theta_of(mean))))
                .unwrap_or_else(|| neighbor_mesiodistal_tangent(fdi_order, idx, &centroids, mesh));
            let group = tooth_group_for_fdi(fdi);
            if let Some((_, _, width)) =
                compute_crown_contact_chord(pts, mean, n_occ, raw_tangent, group)
            {
                widths.push((fdi, width));
            }
        }
    }

    widths.sort_by_key(|(fdi, _)| *fdi);
    widths
}

/// Exports an anonymized JSON dataset of segmented crowns and clinician-adjusted mesiodistal
/// endpoints (`fdi, p_a, p_b`) normalized into the arch frame `(e_lr, e_ap, n_occ)` for training
/// lightweight PointNet/ONNX `M–D` landmark models (512 points per crown, zero patient metadata).
pub fn export_crown_md_dataset_json(
    mesh: &TriangleMesh,
    seg: &MeshSegmentation,
    kind: ArchKind,
    crowns: &[(u8, DVec3, DVec3)],
) -> Option<String> {
    let fdi_14: &[u8] = match kind {
        ArchKind::Upper => &UPPER_FDI_14,
        ArchKind::Lower => &LOWER_FDI_14,
    };
    let (centroids, clean) = compute_clean_crown_clusters(mesh, &seg.vertex_labels);
    if centroids.is_empty() {
        return None;
    }
    let (_, e_lr, e_ap, n_occ) =
        compute_arch_frame(mesh, Some(&seg.vertex_labels), fdi_14, &centroids);
    let to_local = |p: DVec3, center: DVec3, inv_scale: f64| -> [f64; 3] {
        let d = p - center;
        [
            d.dot(e_lr) * inv_scale,
            d.dot(e_ap) * inv_scale,
            d.dot(n_occ) * inv_scale,
        ]
    };

    let mut samples = Vec::new();
    for &(fdi, p_a, p_b) in crowns {
        let (Some(&center), Some(pts)) = (centroids.get(&fdi), clean.get(&fdi)) else {
            continue;
        };
        if pts.len() < 16 {
            continue;
        }
        let scale_mm = pts
            .iter()
            .map(|&p| (p - center).length())
            .fold(0.0_f64, f64::max);
        if !scale_mm.is_finite() || scale_mm < 1e-3 {
            continue;
        }
        let inv_scale = 1.0 / scale_mm;
        const N_PTS: usize = 512;
        let mut points_512 = Vec::with_capacity(N_PTS);
        for i in 0..N_PTS {
            let idx = (i * pts.len()) / N_PTS;
            points_512.push(to_local(pts[idx.min(pts.len() - 1)], center, inv_scale));
        }
        let group = match tooth_group_for_fdi(fdi) {
            ToothGroup::Incisor => "incisor",
            ToothGroup::Canine => "canine",
            ToothGroup::Posterior => "posterior",
        };
        samples.push(serde_json::json!({
            "fdi": fdi,
            "group": group,
            "scale_mm": scale_mm,
            "width_mm": (p_b - p_a).length(),
            "points_512": points_512,
            "p_a": to_local(p_a, center, inv_scale),
            "p_b": to_local(p_b, center, inv_scale),
        }));
    }

    if samples.is_empty() {
        return None;
    }
    let arch_str = match kind {
        ArchKind::Upper => "upper",
        ArchKind::Lower => "lower",
    };
    let doc = serde_json::json!({
        "version": 1,
        "arch": arch_str,
        "samples": samples,
    });
    serde_json::to_string_pretty(&doc).ok()
}

/// Estimates available arch perimeter (mm) and smooth 3D polyline from manually placed or edited
/// crown `(fdi, p_a, p_b)` pairs (fallback when no segmentation overlay is active).
pub fn estimate_arch_perimeter_from_crowns(
    kind: ArchKind,
    crowns: &[(u8, DVec3, DVec3)],
) -> Option<(f64, Vec<DVec3>)> {
    if crowns.len() < 3 {
        return None;
    }
    let fdi_14: &[u8] = match kind {
        ArchKind::Upper => &UPPER_FDI_14,
        ArchKind::Lower => &LOWER_FDI_14,
    };
    let mut centroids = HashMap::new();
    let mut chords = Vec::with_capacity(crowns.len());
    for &(fdi, a, b) in crowns {
        let mid = (a + b) * 0.5;
        centroids.insert(fdi, mid);
        chords.push((fdi, a, b, (b - a).length()));
    }
    let frame = compute_arch_frame_from_points(fdi_14, &centroids, None)?;
    let samples: Vec<(u8, DVec3)> = fdi_14
        .iter()
        .filter_map(|&fdi| centroids.get(&fdi).map(|&c| (fdi, c)))
        .collect();
    let curve = SmoothArchCurve::fit(frame, &samples)?;
    let (len, poly) = compute_curve_perimeter_from_chords(kind, &curve, &chords, &centroids);
    if len > 0.0 { Some((len, poly)) } else { None }
}

type ArchFrame = (DVec3, DVec3, DVec3, DVec3);

fn horizontal_distance(a: DVec3, b: DVec3, n_occ: DVec3) -> f64 {
    let d = b - a;
    (d - n_occ * d.dot(n_occ)).length()
}

fn project_on_plane(v: DVec3, n: DVec3) -> DVec3 {
    v - n * v.dot(n)
}

/// Computes a robust orthonormal dental arch frame `(arch_center, e_lr, e_ap, n_occ)` via
/// 3×3 symmetric Jacobi eigendecomposition of crown centroids, oriented occlusally using
/// the gingival centroid when available.
fn compute_arch_frame(
    mesh: &TriangleMesh,
    vertex_labels: Option<&[u8]>,
    fdi_order: &[u8],
    centroids: &HashMap<u8, DVec3>,
) -> ArchFrame {
    let gingiva_mean = vertex_labels.and_then(|labels| {
        let mut sum = DVec3::ZERO;
        let mut count = 0usize;
        for (&p, &l) in mesh.positions.iter().zip(labels.iter()) {
            if l == LABEL_GINGIVA {
                sum += p;
                count += 1;
            }
        }
        (count > 0).then(|| sum / (count as f64))
    });

    if let Some(frame) = compute_arch_frame_from_points(fdi_order, centroids, gingiva_mean) {
        return frame;
    }

    // Fallback for < 3 crowns: shortest AABB extent is vertical occlusal axis
    let center = mesh.aabb.center();
    let sz = mesh.aabb.size();
    let y_up = sz.y < sz.z && sz.y < sz.x;
    let mut n_occ = if y_up { DVec3::Y } else { DVec3::Z };
    if let Some(g_mean) = gingiva_mean
        && (center - g_mean).dot(n_occ) < 0.0
    {
        n_occ = -n_occ;
    }
    let e_lr = DVec3::X;
    let e_ap = n_occ.cross(e_lr).normalize_or_zero();
    (center, e_lr, e_ap, n_occ)
}

fn compute_arch_frame_from_points(
    fdi_order: &[u8],
    centroids: &HashMap<u8, DVec3>,
    gingiva_mean: Option<DVec3>,
) -> Option<ArchFrame> {
    let pts: Vec<(u8, DVec3)> = fdi_order
        .iter()
        .filter_map(|&fdi| centroids.get(&fdi).map(|&c| (fdi, c)))
        .collect();
    if pts.len() < 3 {
        return None;
    }

    let n = pts.len() as f64;
    let arch_center = pts.iter().map(|(_, p)| *p).sum::<DVec3>() / n;

    let mut cov = [[0.0_f64; 3]; 3];
    for &(_, p) in &pts {
        let d = p - arch_center;
        let v = [d.x, d.y, d.z];
        for r in 0..3 {
            for c in 0..3 {
                cov[r][c] += v[r] * v[c];
            }
        }
    }
    for row in &mut cov {
        for val in row.iter_mut() {
            *val /= n;
        }
    }

    let (vals, vecs) = jacobi_eigen_3x3(cov);
    // Sort eigenpairs descending by eigenvalue: largest = e_lr, smallest = n_occ
    let mut order = [0usize, 1, 2];
    order.sort_by(|&a, &b| vals[b].total_cmp(&vals[a]));

    let mut e_lr = vecs[order[0]].normalize_or_zero();
    let mut n_occ = vecs[order[2]].normalize_or_zero();

    // Orient n_occ toward the occlusal crowns (away from gingiva)
    if let Some(g_mean) = gingiva_mean
        && (arch_center - g_mean).dot(n_occ) < 0.0
    {
        n_occ = -n_occ;
    }

    e_lr = project_on_plane(e_lr, n_occ).normalize_or_zero();
    if e_lr.length_squared() < 1e-6 {
        e_lr = DVec3::X;
    }
    let mut e_ap = n_occ.cross(e_lr).normalize_or_zero();

    // Ensure e_ap points anteriorly (incisors 1..=2 > molars 5..=7)
    let mut ant_sum = 0.0;
    let mut ant_cnt = 0usize;
    let mut post_sum = 0.0;
    let mut post_cnt = 0usize;
    for &(fdi, p) in &pts {
        let proj = (p - arch_center).dot(e_ap);
        match fdi % 10 {
            1 | 2 => {
                ant_sum += proj;
                ant_cnt += 1;
            }
            5..=7 => {
                post_sum += proj;
                post_cnt += 1;
            }
            _ => {}
        }
    }
    if ant_cnt > 0 && post_cnt > 0 && (ant_sum / ant_cnt as f64) < (post_sum / post_cnt as f64) {
        e_ap = -e_ap;
    }

    // Ensure e_lr points from patient right (FDI 1x/4x) toward patient left (FDI 2x/3x)
    let mut r_sum = 0.0;
    let mut r_cnt = 0usize;
    let mut l_sum = 0.0;
    let mut l_cnt = 0usize;
    for &(fdi, p) in &pts {
        let proj = (p - arch_center).dot(e_lr);
        match fdi / 10 {
            1 | 4 => {
                r_sum += proj;
                r_cnt += 1;
            }
            2 | 3 => {
                l_sum += proj;
                l_cnt += 1;
            }
            _ => {}
        }
    }
    if r_cnt > 0 && l_cnt > 0 && (r_sum / r_cnt as f64) > (l_sum / l_cnt as f64) {
        e_lr = -e_lr;
    }

    Some((arch_center, e_lr, e_ap, n_occ))
}

/// Jacobi eigendecomposition for a symmetric 3×3 matrix.
/// Returns `(eigenvalues, eigenvectors_as_DVec3)`.
fn jacobi_eigen_3x3(mut a: [[f64; 3]; 3]) -> ([f64; 3], [DVec3; 3]) {
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..30 {
        let (mut p, mut q) = (0usize, 1usize);
        let mut max_off = a[0][1].abs();
        if a[0][2].abs() > max_off {
            max_off = a[0][2].abs();
            p = 0;
            q = 2;
        }
        if a[1][2].abs() > max_off {
            max_off = a[1][2].abs();
            p = 1;
            q = 2;
        }
        if max_off < 1e-12 {
            break;
        }
        let app = a[p][p];
        let aqq = a[q][q];
        let apq = a[p][q];
        let tau = (aqq - app) / (2.0 * apq);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;

        a[p][p] = app - t * apq;
        a[q][q] = aqq + t * apq;
        a[p][q] = 0.0;
        a[q][p] = 0.0;

        for r in 0..3 {
            if r != p && r != q {
                let arp = a[r][p];
                let arq = a[r][q];
                a[r][p] = c * arp - s * arq;
                a[p][r] = a[r][p];
                a[r][q] = s * arp + c * arq;
                a[q][r] = a[r][q];
            }
        }
        for row in &mut v {
            let vip = row[p];
            let viq = row[q];
            row[p] = c * vip - s * viq;
            row[q] = s * vip + c * viq;
        }
    }

    let vals = [a[0][0], a[1][1], a[2][2]];
    let vecs = [
        DVec3::new(v[0][0], v[1][0], v[2][0]),
        DVec3::new(v[0][1], v[1][1], v[2][1]),
        DVec3::new(v[0][2], v[1][2], v[2][2]),
    ];
    (vals, vecs)
}

/// 2×2 symmetric eigendecomposition returning `(lambda_max, v_max, lambda_min)`.
fn eigen_2x2(cxx: f64, cxy: f64, cyy: f64) -> (f64, (f64, f64), f64) {
    let tr = cxx + cyy;
    let diff = cxx - cyy;
    let disc = (diff * diff + 4.0 * cxy * cxy).sqrt();
    let l_max = 0.5 * (tr + disc);
    let l_min = 0.5 * (tr - disc);
    let (vx, vy) = if cxy.abs() > 1e-12 {
        (l_max - cyy, cxy)
    } else if cxx >= cyy {
        (1.0, 0.0)
    } else {
        (0.0, 1.0)
    };
    let len = (vx * vx + vy * vy).sqrt().max(1e-12);
    (l_max, (vx / len, vy / len), l_min)
}

/// Ridge-regularized parametric dental arch curve `(lr(θ), ap(θ), occ(θ))` in the arch frame.
/// Resists local tooth crowding zig-zags while faithfully tracking ovoid, square, or tapered arches.
struct SmoothArchCurve {
    origin: DVec3,
    e_lr: DVec3,
    e_ap: DVec3,
    n_occ: DVec3,
    lr_coeffs: Vec<f64>,
    ap_coeffs: Vec<f64>,
    occ_coeffs: Vec<f64>,
}

impl SmoothArchCurve {
    fn fit(frame: ArchFrame, crowns: &[(u8, DVec3)]) -> Option<Self> {
        if crowns.len() < 3 {
            return None;
        }
        let (arch_center, e_lr, e_ap, n_occ) = frame;
        let mut min_ap = f64::INFINITY;
        let mut max_ap = f64::NEG_INFINITY;
        for &(_, p) in crowns {
            let ap = (p - arch_center).dot(e_ap);
            min_ap = min_ap.min(ap);
            max_ap = max_ap.max(ap);
        }
        let ap_span = (max_ap - min_ap).max(1.0);
        // Place origin slightly posterior to the most distal molars so θ stays in (-π/2, +π/2)
        let origin = arch_center + e_ap * (min_ap - 0.15 * ap_span);

        let mut thetas = Vec::with_capacity(crowns.len());
        let mut lrs = Vec::with_capacity(crowns.len());
        let mut aps = Vec::with_capacity(crowns.len());
        let mut occs = Vec::with_capacity(crowns.len());
        for &(_, p) in crowns {
            let d = p - origin;
            let lr = d.dot(e_lr);
            let ap = d.dot(e_ap);
            let occ = d.dot(n_occ);
            thetas.push(lr.atan2(ap));
            lrs.push(lr);
            aps.push(ap);
            occs.push(occ);
        }

        let deg = if crowns.len() >= 7 {
            4
        } else if crowns.len() >= 5 {
            3
        } else {
            2
        };

        let lr_coeffs = fit_ridge_poly(&thetas, &lrs, deg, 0.008)?;
        let ap_coeffs = fit_ridge_poly(&thetas, &aps, deg, 0.008)?;
        let occ_coeffs = fit_ridge_poly(&thetas, &occs, 2.min(deg), 0.01)?;

        Some(Self {
            origin,
            e_lr,
            e_ap,
            n_occ,
            lr_coeffs,
            ap_coeffs,
            occ_coeffs,
        })
    }

    fn theta_of(&self, p: DVec3) -> f64 {
        let d = p - self.origin;
        d.dot(self.e_lr).atan2(d.dot(self.e_ap))
    }

    fn eval(&self, theta: f64) -> DVec3 {
        let lr = eval_poly(&self.lr_coeffs, theta);
        let ap = eval_poly(&self.ap_coeffs, theta);
        let occ = eval_poly(&self.occ_coeffs, theta);
        self.origin + self.e_lr * lr + self.e_ap * ap + self.n_occ * occ
    }

    fn tangent_3d(&self, theta: f64) -> DVec3 {
        let dlr = eval_poly_deriv(&self.lr_coeffs, theta);
        let dap = eval_poly_deriv(&self.ap_coeffs, theta);
        let docc = eval_poly_deriv(&self.occ_coeffs, theta);
        (self.e_lr * dlr + self.e_ap * dap + self.n_occ * docc).normalize_or_zero()
    }

    fn arc_length_and_polyline(
        &self,
        theta_a: f64,
        theta_b: f64,
        samples: usize,
    ) -> (f64, Vec<DVec3>) {
        let steps = samples.max(8);
        let mut poly = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = (i as f64) / (steps as f64);
            let th = theta_a + (theta_b - theta_a) * t;
            poly.push(self.eval(th));
        }
        let len: f64 = poly.windows(2).map(|w| (w[1] - w[0]).length()).sum();
        (len, poly)
    }
}

fn eval_poly(coeffs: &[f64], x: f64) -> f64 {
    let mut acc = 0.0;
    let mut pow = 1.0;
    for &c in coeffs {
        acc += c * pow;
        pow *= x;
    }
    acc
}

fn eval_poly_deriv(coeffs: &[f64], x: f64) -> f64 {
    let mut acc = 0.0;
    let mut pow = 1.0;
    for (k, &c) in coeffs.iter().enumerate().skip(1) {
        acc += (k as f64) * c * pow;
        pow *= x;
    }
    acc
}

fn fit_ridge_poly(xs: &[f64], ys: &[f64], degree: usize, ridge: f64) -> Option<Vec<f64>> {
    let m = degree + 1;
    let mut ata = vec![0.0_f64; m * m];
    let mut atb = vec![0.0_f64; m];
    for (&x, &y) in xs.iter().zip(ys.iter()) {
        let mut pows = vec![1.0_f64; m];
        for k in 1..m {
            pows[k] = pows[k - 1] * x;
        }
        for r in 0..m {
            atb[r] += pows[r] * y;
            for c in 0..m {
                ata[r * m + c] += pows[r] * pows[c];
            }
        }
    }
    // Slight Ridge penalty on non-constant terms (stronger on higher degrees) to suppress zig-zags
    for r in 1..m {
        ata[r * m + r] += ridge * (r as f64) * (r as f64);
    }
    solve_linear_system(ata, atb, m)
}

fn solve_linear_system(mut a: Vec<f64>, mut b: Vec<f64>, n: usize) -> Option<Vec<f64>> {
    for col in 0..n {
        let mut pivot_row = col;
        let mut pivot_abs = a[col * n + col].abs();
        for row in (col + 1)..n {
            let val = a[row * n + col].abs();
            if val > pivot_abs {
                pivot_abs = val;
                pivot_row = row;
            }
        }
        if pivot_abs < 1e-12 {
            return None;
        }
        if pivot_row != col {
            for c in col..n {
                a.swap(col * n + c, pivot_row * n + c);
            }
            b.swap(col, pivot_row);
        }
        let diag = a[col * n + col];
        for row in (col + 1)..n {
            let factor = a[row * n + col] / diag;
            a[row * n + col] = 0.0;
            for c in (col + 1)..n {
                a[row * n + c] -= factor * a[col * n + c];
            }
            b[row] -= factor * b[col];
        }
    }
    let mut x = vec![0.0_f64; n];
    for row in (0..n).rev() {
        let mut sum = b[row];
        for c in (row + 1)..n {
            sum -= a[row * n + c] * x[c];
        }
        x[row] = sum / a[row * n + row];
    }
    Some(x)
}

fn compute_curve_perimeter_from_chords(
    kind: ArchKind,
    curve: &SmoothArchCurve,
    crown_chords: &[(u8, DVec3, DVec3, f64)],
    centroids: &HashMap<u8, DVec3>,
) -> (f64, Vec<DVec3>) {
    let fdi_10: &[u8] = match kind {
        ArchKind::Upper => &[15, 14, 13, 12, 11, 21, 22, 23, 24, 25],
        ArchKind::Lower => &[45, 44, 43, 42, 41, 31, 32, 33, 34, 35],
    };
    let (m_r, p2_r, p2_l, m_l) = match kind {
        ArchKind::Upper => (16u8, 15u8, 25u8, 26u8),
        ArchKind::Lower => (46u8, 45u8, 35u8, 36u8),
    };

    let chord_map: HashMap<u8, (DVec3, DVec3)> = crown_chords
        .iter()
        .map(|&(f, a, b, _)| (f, (a, b)))
        .collect();

    let mesial_theta = |fdi: u8| -> Option<f64> {
        let &(a, b) = chord_map.get(&fdi)?;
        let ta = curve.theta_of(a);
        let tb = curve.theta_of(b);
        Some(if ta.abs() < tb.abs() { ta } else { tb })
    };
    let distal_theta = |fdi: u8| -> Option<f64> {
        let &(a, b) = chord_map.get(&fdi)?;
        let ta = curve.theta_of(a);
        let tb = curve.theta_of(b);
        Some(if ta.abs() > tb.abs() { ta } else { tb })
    };

    let theta_right = match (mesial_theta(m_r), distal_theta(p2_r)) {
        (Some(tm), Some(td)) => 0.5 * (tm + td),
        (Some(tm), None) => tm,
        (None, Some(td)) => td,
        (None, None) => {
            let mut min_th = f64::INFINITY;
            for &f in fdi_10 {
                if let Some(&(a, b)) = chord_map.get(&f) {
                    min_th = min_th.min(curve.theta_of(a)).min(curve.theta_of(b));
                } else if let Some(&c) = centroids.get(&f) {
                    min_th = min_th.min(curve.theta_of(c));
                }
            }
            if min_th.is_finite() {
                min_th
            } else {
                return (0.0, Vec::new());
            }
        }
    };

    let theta_left = match (mesial_theta(m_l), distal_theta(p2_l)) {
        (Some(tm), Some(td)) => 0.5 * (tm + td),
        (Some(tm), None) => tm,
        (None, Some(td)) => td,
        (None, None) => {
            let mut max_th = f64::NEG_INFINITY;
            for &f in fdi_10 {
                if let Some(&(a, b)) = chord_map.get(&f) {
                    max_th = max_th.max(curve.theta_of(a)).max(curve.theta_of(b));
                } else if let Some(&c) = centroids.get(&f) {
                    max_th = max_th.max(curve.theta_of(c));
                }
            }
            if max_th.is_finite() {
                max_th
            } else {
                return (0.0, Vec::new());
            }
        }
    };

    if (theta_left - theta_right).abs() < 1e-4 {
        return (0.0, Vec::new());
    }
    curve.arc_length_and_polyline(theta_right, theta_left, 48)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToothGroup {
    Incisor,
    Canine,
    Posterior,
}

fn tooth_group_for_fdi(fdi: u8) -> ToothGroup {
    match fdi % 10 {
        1 | 2 => ToothGroup::Incisor,
        3 => ToothGroup::Canine,
        _ => ToothGroup::Posterior,
    }
}

/// Shared mesiodistal contact-chord extractor driven directly by the clean connected iMeshSegNet
/// crown vertices:
/// - Evaluates candidate height bands along `n_occ` (`0%` cervical -> `100%` incisal/occlusal)
///   and picks the **widest** mesiodistal band of the crown.
/// - For **incisors (1–2)**, prefers the **incisal edge** on near-ties (`<= 0.35 mm`) and aligns
///   with 2D occlusal PCA on that incisal blade so rotated incisors run cleanly corner-to-corner.
/// - For **canines (3)** and **posteriors (4–7)**, runs along the smooth arch tangent from the
///   most mesial to the most distal contact point (no lingual-buccal PCA tilt).
/// - Uses the outer `5%` centroids on each side, leveled to the same occlusal height `h_contact`,
///   and snaps both endpoints onto actual mesh vertices inside the band.
fn compute_crown_contact_chord(
    pts: &[DVec3],
    centroid: DVec3,
    n_occ: DVec3,
    raw_tangent: DVec3,
    group: ToothGroup,
) -> Option<(DVec3, DVec3, f64)> {
    if pts.len() < 4 {
        return None;
    }

    let mut h_all: Vec<(f64, usize)> = pts
        .iter()
        .enumerate()
        .map(|(i, &p)| ((p - centroid).dot(n_occ), i))
        .collect();
    h_all.sort_by(|a, b| a.0.total_cmp(&b.0));

    let base_tangent = {
        let mut t = project_on_plane(raw_tangent, n_occ).normalize_or_zero();
        if t.length_squared() < 1e-6 {
            t = project_on_plane(DVec3::X, n_occ).normalize_or_zero();
        }
        if t.length_squared() < 1e-6 {
            DVec3::Y
        } else {
            t
        }
    };

    // Single calibrated clinical band per tooth group (no max-of-4-bands upward bias).
    let (lo_pct, hi_pct) = match group {
        ToothGroup::Incisor => (48usize, 82usize),
        ToothGroup::Canine => (45usize, 78usize),
        ToothGroup::Posterior => (40usize, 75usize),
    };
    let b_lo = h_all.len() * lo_pct / 100;
    let b_hi = (h_all.len() * hi_pct / 100).max(b_lo + 1);
    let band_pts: Vec<DVec3> = if b_hi - b_lo >= 8 {
        h_all[b_lo..b_hi].iter().map(|&(_, i)| pts[i]).collect()
    } else {
        pts.to_vec()
    };

    // Only align via 2D occlusal PCA on the incisal edge of incisors (tight angle guard).
    let mut tangent = base_tangent;
    if group == ToothGroup::Incisor && band_pts.len() >= 8 {
        let u = base_tangent;
        let v = n_occ.cross(u).normalize_or_zero();
        if v.length_squared() > 1e-6 {
            let bn = band_pts.len() as f64;
            let b_mean = band_pts.iter().copied().sum::<DVec3>() / bn;
            let mut cuu = 0.0;
            let mut cuv = 0.0;
            let mut cvv = 0.0;
            for &p in &band_pts {
                let d = p - b_mean;
                let du = d.dot(u);
                let dv = d.dot(v);
                cuu += du * du;
                cuv += du * dv;
                cvv += dv * dv;
            }
            let (l_max, (eu, ev), l_min) = eigen_2x2(cuu / bn, cuv / bn, cvv / bn);
            let ratio = l_max / l_min.max(1e-6);
            let mut pca_dir = (u * eu + v * ev).normalize_or_zero();
            if pca_dir.dot(u) < 0.0 {
                pca_dir = -pca_dir;
            }
            let cos_ang = pca_dir.dot(u).clamp(-1.0, 1.0);
            if ratio >= 1.35 && cos_ang >= 30.0_f64.to_radians().cos() {
                tangent = pca_dir;
            }
        }
    }

    let mut md_pairs: Vec<(f64, DVec3)> = band_pts
        .iter()
        .map(|&p| ((p - centroid).dot(tangent), p))
        .collect();
    md_pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

    // Robust outer 10% centroids (calibrated against 118 human-labeled teeth)
    let end_n = (md_pairs.len() / 10).max(1);
    let pm_raw: DVec3 = md_pairs[..end_n].iter().map(|(_, p)| *p).sum::<DVec3>() / (end_n as f64);
    let pd_raw: DVec3 = md_pairs[md_pairs.len() - end_n..]
        .iter()
        .map(|(_, p)| *p)
        .sum::<DVec3>()
        / (end_n as f64);

    let h_contact = 0.5 * ((pm_raw - centroid).dot(n_occ) + (pd_raw - centroid).dot(n_occ));
    let pm_leveled = pm_raw + n_occ * (h_contact - (pm_raw - centroid).dot(n_occ));
    let pd_leveled = pd_raw + n_occ * (h_contact - (pd_raw - centroid).dot(n_occ));

    let p_a = snap_to_nearest_vertex(&band_pts, pm_leveled);
    let p_b = snap_to_nearest_vertex(&band_pts, pd_leveled);
    let width = (p_b - p_a).length();

    if width > 2.5 && width < 15.5 {
        Some((p_a, p_b, width))
    } else {
        None
    }
}

fn snap_to_nearest_vertex(pts: &[DVec3], target: DVec3) -> DVec3 {
    pts.iter()
        .copied()
        .min_by(|&a, &b| {
            (a - target)
                .length_squared()
                .total_cmp(&(b - target).length_squared())
        })
        .unwrap_or(target)
}

/// Surface-snapped canine cusp tip (robust mean of the highest 10% vertices along `n_occ`,
/// snapped back onto the actual crown mesh).
fn find_canine_cusp_tip(pts: &[DVec3], centroid: DVec3, n_occ: DVec3) -> DVec3 {
    if pts.is_empty() {
        return centroid;
    }
    let mut ranked: Vec<(f64, usize)> = pts
        .iter()
        .enumerate()
        .map(|(i, &p)| ((p - centroid).dot(n_occ), i))
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let k = ((ranked.len() as f64) * 0.10).ceil() as usize;
    let k = k.clamp(1, ranked.len());
    let avg = ranked[..k].iter().map(|&(_, i)| pts[i]).sum::<DVec3>() / (k as f64);
    snap_to_nearest_vertex(pts, avg)
}

/// Surface-snapped molar landmark matching the selected `IntermolarCriterion`.
#[allow(clippy::too_many_arguments)]
fn find_molar_landmark(
    pts: &[DVec3],
    centroid: DVec3,
    arch_center: DVec3,
    _e_lr: DVec3,
    _e_ap: DVec3,
    n_occ: DVec3,
    tangent: DVec3,
    criterion: IntermolarCriterion,
) -> DVec3 {
    if pts.is_empty() {
        return centroid;
    }
    let mut buccal = project_on_plane(centroid - arch_center, n_occ).normalize_or_zero();
    if buccal.length_squared() < 1e-6 {
        buccal = DVec3::X;
    }
    let mut mesial = project_on_plane(tangent, n_occ).normalize_or_zero();
    if mesial.length_squared() < 1e-6 {
        mesial = n_occ.cross(buccal).normalize_or_zero();
    }
    // Orient mesial vector toward the dental midline (arch_center)
    if (arch_center - centroid).dot(mesial) < 0.0 {
        mesial = -mesial;
    }

    let hs: Vec<f64> = pts.iter().map(|&p| (p - centroid).dot(n_occ)).collect();
    let bs: Vec<f64> = pts.iter().map(|&p| (p - centroid).dot(buccal)).collect();
    let ms: Vec<f64> = pts.iter().map(|&p| (p - centroid).dot(mesial)).collect();

    let min_max = |xs: &[f64]| -> (f64, f64) {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for &x in xs {
            lo = lo.min(x);
            hi = hi.max(x);
        }
        (lo, hi)
    };
    let (h_min, h_max) = min_max(&hs);
    let (b_min, b_max) = min_max(&bs);
    let (m_min, m_max) = min_max(&ms);
    let h_span = (h_max - h_min).max(1e-6);
    let b_span = (b_max - b_min).max(1e-6);
    let m_span = (m_max - m_min).max(1e-6);
    let b_mid = 0.5 * (b_min + b_max);
    let m_mid = 0.5 * (m_min + m_max);

    match criterion {
        IntermolarCriterion::CentralFossa => {
            let mut candidates: Vec<usize> = (0..pts.len())
                .filter(|&i| {
                    hs[i] >= h_min + 0.50 * h_span
                        && (bs[i] - b_mid).abs() <= 0.28 * b_span
                        && (ms[i] - m_mid).abs() <= 0.28 * m_span
                })
                .collect();
            if candidates.is_empty() {
                candidates = (0..pts.len())
                    .filter(|&i| hs[i] >= h_min + 0.50 * h_span)
                    .collect();
            }
            if candidates.is_empty() {
                return snap_to_nearest_vertex(pts, centroid);
            }
            candidates.sort_by(|&a, &b| hs[a].total_cmp(&hs[b]));
            let k = ((candidates.len() as f64) * 0.25).ceil() as usize;
            let k = k.clamp(1, candidates.len());
            let avg = candidates[..k].iter().map(|&i| pts[i]).sum::<DVec3>() / (k as f64);
            let sub: Vec<DVec3> = candidates.iter().map(|&i| pts[i]).collect();
            snap_to_nearest_vertex(&sub, avg)
        }
        IntermolarCriterion::MesiobuccalCusp => {
            let mut candidates: Vec<usize> = (0..pts.len())
                .filter(|&i| bs[i] >= b_mid && ms[i] >= m_mid)
                .collect();
            if candidates.is_empty() {
                candidates = (0..pts.len()).collect();
            }
            candidates.sort_by(|&a, &b| hs[b].total_cmp(&hs[a]));
            let k = ((candidates.len() as f64) * 0.15).ceil() as usize;
            let k = k.clamp(1, candidates.len());
            let avg = candidates[..k].iter().map(|&i| pts[i]).sum::<DVec3>() / (k as f64);
            let sub: Vec<DVec3> = candidates.iter().map(|&i| pts[i]).collect();
            snap_to_nearest_vertex(&sub, avg)
        }
        IntermolarCriterion::PalatalGingivalMcNamara => {
            let mut candidates: Vec<usize> = (0..pts.len())
                .filter(|&i| bs[i] <= b_mid - 0.15 * b_span)
                .collect();
            if candidates.is_empty() {
                candidates = (0..pts.len()).filter(|&i| bs[i] <= b_mid).collect();
            }
            if candidates.is_empty() {
                return snap_to_nearest_vertex(pts, centroid);
            }
            candidates.sort_by(|&a, &b| hs[a].total_cmp(&hs[b]));
            let k = ((candidates.len() as f64) * 0.25).ceil() as usize;
            let k = k.clamp(1, candidates.len());
            // Pick the palatal-most cervical vertices inside the lowest 25% band
            let band = &candidates[..k];
            let avg = band.iter().map(|&i| pts[i]).sum::<DVec3>() / (band.len() as f64);
            let sub: Vec<DVec3> = band.iter().map(|&i| pts[i]).collect();
            snap_to_nearest_vertex(&sub, avg)
        }
    }
}

/// Clinical palette for FDI tooth segmentation (0 = soft gingival pink; teeth = distinct hues).
pub fn fdi_to_color(fdi: u8) -> [f32; 3] {
    if fdi == LABEL_GINGIVA {
        return [0.76, 0.48, 0.52]; // Soft clinical gingival pink
    }
    const PALETTE: &[[f32; 3]] = &[
        [0.35, 0.78, 0.95], // Central incisor
        [0.42, 0.88, 0.72], // Lateral incisor
        [0.96, 0.78, 0.32], // Canine
        [0.95, 0.52, 0.44], // 1st premolar
        [0.72, 0.56, 0.96], // 2nd premolar
        [0.48, 0.72, 0.98], // 1st molar
        [0.86, 0.64, 0.42], // 2nd molar
        [0.64, 0.86, 0.44], // 3rd molar
    ];
    let tooth_pos = ((fdi % 10).saturating_sub(1) as usize) % PALETTE.len();
    let quadrant_tint = if (fdi / 10) % 2 == 0 { 0.92 } else { 1.0 };
    let c = PALETTE[tooth_pos];
    [
        c[0] * quadrant_tint,
        c[1] * quadrant_tint,
        c[2] * quadrant_tint,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::generate_demo_arch;

    #[test]
    fn heuristic_segmentation_detects_crowns_and_bolton_sums() {
        let upper = generate_demo_arch(ArchKind::Upper);
        let seg = heuristic_arch_segmentation(&upper, ArchKind::Upper);
        assert_eq!(seg.triangle_labels.len(), upper.triangle_count());
        assert!(seg.tooth_widths_mm.len() >= 10);
        assert!(seg.anterior_6_sum_mm(ArchKind::Upper) > 20.0);
        assert!(seg.overall_12_sum_mm(ArchKind::Upper) > 45.0);
    }

    #[test]
    fn sample_mesh_builds_15_channel_features() {
        let upper = generate_demo_arch(ArchKind::Upper);
        let sampled = sample_mesh_for_segmentation(&upper, 512);
        assert_eq!(sampled.centroids.len(), 512);
        assert_eq!(sampled.features_15_n.len(), 15 * 512);
    }

    #[test]
    fn smooth_arch_perimeter_resists_crowding_zigzag_and_snaps_to_surface() {
        let upper = generate_demo_arch(ArchKind::Upper);
        let seg = heuristic_arch_segmentation(&upper, ArchKind::Upper);

        let ov_fossa = seg.compute_arch_analysis_with_criterion(
            &upper,
            ArchKind::Upper,
            IntermolarCriterion::CentralFossa,
        );
        let ov_mb = seg.compute_arch_analysis_with_criterion(
            &upper,
            ArchKind::Upper,
            IntermolarCriterion::MesiobuccalCusp,
        );
        let ov_mcnamara = seg.compute_arch_analysis_with_criterion(
            &upper,
            ArchKind::Upper,
            IntermolarCriterion::PalatalGingivalMcNamara,
        );

        // Every endpoint of every crown chord and transverse chord snaps exactly onto the STL mesh
        let snap_dist = |p: DVec3| -> f64 {
            upper
                .positions
                .iter()
                .map(|&v| (v - p).length())
                .fold(f64::INFINITY, f64::min)
        };
        assert!(!ov_fossa.crown_chords.is_empty());
        for &(_, a, b, _) in &ov_fossa.crown_chords {
            assert!(
                snap_dist(a) < 1e-9,
                "mesial/distal A not snapped: {}",
                snap_dist(a)
            );
            assert!(
                snap_dist(b) < 1e-9,
                "mesial/distal B not snapped: {}",
                snap_dist(b)
            );
        }
        let (ic_a, ic_b, _) = ov_fossa.intercanine_chord.expect("intercanine chord");
        assert!(snap_dist(ic_a) < 1e-9);
        assert!(snap_dist(ic_b) < 1e-9);
        let (im_a, im_b, _) = ov_fossa.intermolar_chord.expect("intermolar chord");
        assert!(snap_dist(im_a) < 1e-9);
        assert!(snap_dist(im_b) < 1e-9);

        // Palatal/lingual McNamara intermolar width is strictly narrower than mesiobuccal cusps
        let w_mb = ov_mb.intermolar_chord.unwrap().2;
        let w_mcn = ov_mcnamara.intermolar_chord.unwrap().2;
        assert!(
            w_mcn < w_mb,
            "expected McNamara ({w_mcn:.2}) < Mesiobuccal ({w_mb:.2})"
        );

        // Verify smooth arch perimeter does NOT inflate under alternating ±3 mm crowding zig-zag
        let mut normal_crowns = Vec::new();
        let mut crowded_crowns = Vec::new();
        for (i, &fdi) in UPPER_FDI_14.iter().enumerate() {
            let t = (i as f64) / 13.0 * 2.0 - 1.0;
            let angle = t * (std::f64::consts::PI * 0.48);
            let x = 28.0 * angle.sin();
            let y = 26.0 * angle.cos() - 6.0;
            let tang = DVec3::new(angle.cos(), -angle.sin(), 0.0).normalize();
            let rad = DVec3::new(angle.sin(), angle.cos(), 0.0).normalize();
            let center = DVec3::new(x, y, 4.0);
            let jitter = if matches!(fdi, 12 | 21 | 22 | 14) {
                if i % 2 == 0 { 3.0 } else { -3.0 }
            } else {
                0.0
            };
            normal_crowns.push((fdi, center - tang * 3.0, center + tang * 3.0));
            let c_j = center + rad * jitter;
            crowded_crowns.push((fdi, c_j - tang * 3.0, c_j + tang * 3.0));
        }
        // Verify curve does NOT shrink backward into the palate at the incisors
        let (len_norm, poly_norm) =
            estimate_arch_perimeter_from_crowns(ArchKind::Upper, &normal_crowns)
                .expect("normal perimeter");
        let incisor_11 = normal_crowns
            .iter()
            .find(|(f, _, _)| *f == 11)
            .map(|(_, a, b)| (*a + *b) * 0.5)
            .unwrap();
        let min_dist_to_11 = poly_norm
            .iter()
            .map(|p| (*p - incisor_11).length())
            .fold(f64::INFINITY, f64::min);
        assert!(
            min_dist_to_11 < 2.0,
            "arch perimeter curve must pass through incisors, not shrink into palate (dist={min_dist_to_11:.2} mm)"
        );
        let (len_crowd, _) = estimate_arch_perimeter_from_crowns(ArchKind::Upper, &crowded_crowns)
            .expect("crowded perimeter");
        let zigzag_len: f64 = crowded_crowns
            .iter()
            .filter(|(f, _, _)| !matches!(f, 17 | 16 | 26 | 27))
            .map(|(_, a, b)| (*a + *b) * 0.5)
            .collect::<Vec<_>>()
            .windows(2)
            .map(|w| (w[1] - w[0]).length())
            .sum();
        assert!(
            len_crowd < zigzag_len && (len_crowd - len_norm).abs() < 4.5,
            "smooth perimeter should resist zig-zag: norm={len_norm:.2}, crowd={len_crowd:.2}, zigzag={zigzag_len:.2}"
        );
    }

    #[test]
    fn intercanine_ignores_vertical_cant() {
        let mut upper = generate_demo_arch(ArchKind::Upper);
        let seg = heuristic_arch_segmentation(&upper, ArchKind::Upper);
        let ov_base = seg.compute_arch_analysis(&upper, ArchKind::Upper);
        let base_ic = ov_base.intercanine_chord.expect("base IC").2;

        // Shift one canine (FDI 13) +4.0 mm vertically along Z (occlusal plane normal)
        for (v, &lbl) in upper.positions.iter_mut().zip(seg.vertex_labels.iter()) {
            if lbl == 13 {
                v.z += 4.0;
            }
        }
        let ov_canted = seg.compute_arch_analysis(&upper, ArchKind::Upper);
        let canted_ic = ov_canted.intercanine_chord.expect("canted IC").2;
        assert!(
            (canted_ic - base_ic).abs() < 0.25,
            "horizontal intercanine width must ignore 4mm vertical cant: base={base_ic:.3}, canted={canted_ic:.3}"
        );
    }

    #[test]
    fn disconnected_specks_do_not_inflate_crown_width() {
        let upper = generate_demo_arch(ArchKind::Upper);
        let seg = heuristic_arch_segmentation(&upper, ArchKind::Upper);
        let base_ov = seg.compute_arch_analysis(&upper, ArchKind::Upper);
        let base_w12 = base_ov
            .crown_chords
            .iter()
            .find(|(f, _, _, _)| *f == 12)
            .expect("FDI 12 chord")
            .3;

        // Inject a small disconnected island of label 12 onto neighboring tooth 13 (within 8.5 mm!)
        let mut polluted_labels = seg.vertex_labels.clone();
        let mut injected = 0usize;
        for (i, lbl) in polluted_labels.iter_mut().enumerate() {
            if *lbl == 13 && injected < 12 {
                let p = upper.positions[i];
                let d12 = upper
                    .positions
                    .iter()
                    .zip(seg.vertex_labels.iter())
                    .filter(|(_, l)| **l == 12)
                    .map(|(q, _)| (*q - p).length())
                    .fold(f64::INFINITY, f64::min);
                if d12 > 2.5 && d12 < 8.0 {
                    *lbl = 12;
                    injected += 1;
                }
            }
        }
        assert!(injected >= 3, "should have injected disconnected speck");

        let polluted_seg = MeshSegmentation {
            triangle_labels: seg.triangle_labels.clone(),
            vertex_labels: polluted_labels,
            tooth_widths_mm: seg.tooth_widths_mm.clone(),
            tooth_confidences: Vec::new(),
            tooth_face_counts: compute_tooth_face_counts(&seg.triangle_labels),
        };
        let polluted_ov = polluted_seg.compute_arch_analysis(&upper, ArchKind::Upper);
        let w12 = polluted_ov
            .crown_chords
            .iter()
            .find(|(f, _, _, _)| *f == 12)
            .expect("FDI 12 chord after speck")
            .3;

        assert!(
            (w12 - base_w12).abs() < 0.05,
            "disconnected speck on neighbor must not inflate width: base={base_w12:.2}, after={w12:.2}"
        );
    }

    #[test]
    fn export_crown_md_dataset_json_normalizes_512_points() {
        let upper = generate_demo_arch(ArchKind::Upper);
        let seg = heuristic_arch_segmentation(&upper, ArchKind::Upper);
        let ov = seg.compute_arch_analysis(&upper, ArchKind::Upper);
        let crowns: Vec<(u8, DVec3, DVec3)> = ov
            .crown_chords
            .iter()
            .map(|&(f, a, b, _)| (f, a, b))
            .collect();
        let json_str = export_crown_md_dataset_json(&upper, &seg, ArchKind::Upper, &crowns)
            .expect("dataset json");
        let v: serde_json::Value = serde_json::from_str(&json_str).expect("valid json");
        let samples = v["samples"].as_array().expect("samples array");
        assert!(!samples.is_empty());
        assert_eq!(samples[0]["points_512"].as_array().unwrap().len(), 512);
        assert_eq!(samples[0]["p_a"].as_array().unwrap().len(), 3);
        assert_eq!(samples[0]["p_b"].as_array().unwrap().len(), 3);
    }
}
