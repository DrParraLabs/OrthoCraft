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
}

impl MeshSegmentation {
    pub fn from_triangle_labels(mesh: &TriangleMesh, triangle_labels: Vec<u8>) -> Self {
        let vertex_labels = triangle_to_vertex_labels(mesh, &triangle_labels);
        let tooth_widths_mm = compute_tooth_widths_mm(mesh, &vertex_labels);
        Self {
            triangle_labels,
            vertex_labels,
            tooth_widths_mm,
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

    /// Computes the 3D crown mesiodistal chords, arch perimeter curve, and transverse chords
    /// so the clinician can visually verify arch discrepancy & widths directly on the STL.
    pub fn compute_arch_analysis(
        &self,
        mesh: &TriangleMesh,
        kind: ArchKind,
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
        let mut crown_chords = Vec::new();

        for (pos_idx, &fdi) in fdi_14.iter().enumerate() {
            if !fdi_12.contains(&fdi) {
                continue;
            }
            let Some(&mean) = centroids.get(&fdi) else {
                continue;
            };
            let Some(pts) = crown_points.get(&fdi) else {
                continue;
            };
            if pts.len() < 4 {
                continue;
            }

            let tangent = neighbor_mesiodistal_tangent(fdi_14, pos_idx, &centroids, mesh);
            let mut projs: Vec<f64> = pts.iter().map(|&p| (p - mean).dot(tangent)).collect();
            projs.sort_by(|a, b| a.total_cmp(b));

            // Trim 1.5% extreme vertices at each end to ignore stray gingival/interproximal noise
            let trim = ((projs.len() as f64) * 0.015).floor() as usize;
            let min_t = projs[trim.min(projs.len() - 1)];
            let max_t = projs[projs.len().saturating_sub(1 + trim)];
            let width = (max_t - min_t).max(0.0);

            if width > 2.5 && width < 15.5 {
                let p_a = mean + tangent * min_t;
                let p_b = mean + tangent * max_t;
                crown_chords.push((fdi, p_a, p_b, width));
            }
        }

        let required_space_mm: f64 = crown_chords
            .iter()
            .filter(|(fdi, _, _, _)| fdi_10.contains(fdi))
            .map(|(_, _, _, w)| *w)
            .sum();

        // Build smooth arch perimeter polyline connecting the 5-5 crown centroids (plus distal ends)
        let mut arch_perimeter_curve = Vec::new();
        for &fdi in fdi_10 {
            if let Some(&c) = centroids.get(&fdi) {
                arch_perimeter_curve.push(c);
            }
        }
        let mut available_space_mm = 0.0;
        for seg in arch_perimeter_curve.windows(2) {
            available_space_mm += (seg[1] - seg[0]).length();
        }
        if let Some((_, _, _, w_first)) = crown_chords
            .iter()
            .find(|(f, _, _, _)| fdi_10.first() == Some(f))
        {
            available_space_mm += w_first * 0.5;
        }
        if let Some((_, _, _, w_last)) = crown_chords
            .iter()
            .find(|(f, _, _, _)| fdi_10.last() == Some(f))
        {
            available_space_mm += w_last * 0.5;
        }

        let intercanine_chord = centroids
            .get(&canine_r)
            .zip(centroids.get(&canine_l))
            .map(|(&a, &b)| (a, b, (b - a).length()));
        let intermolar_chord = centroids
            .get(&molar_r)
            .zip(centroids.get(&molar_l))
            .map(|(&a, &b)| (a, b, (b - a).length()));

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

/// Filters out isolated stray label specks (e.g. a small mislabeled patch on a neighboring tooth)
/// by keeping only vertices within a robust radius around each tooth's median centroid.
fn compute_clean_crown_clusters(
    mesh: &TriangleMesh,
    vertex_labels: &[u8],
) -> (HashMap<u8, DVec3>, HashMap<u8, Vec<DVec3>>) {
    let mut raw: HashMap<u8, Vec<DVec3>> = HashMap::new();
    for (&pos, &lbl) in mesh.positions.iter().zip(vertex_labels.iter()) {
        if lbl != LABEL_GINGIVA {
            raw.entry(lbl).or_default().push(pos);
        }
    }

    let mut centroids = HashMap::new();
    let mut clean = HashMap::new();

    for (fdi, pts) in raw {
        if pts.len() < 4 {
            continue;
        }
        // Component-wise median is immune to stray outlier patches on neighboring teeth
        let mut xs: Vec<f64> = pts.iter().map(|p| p.x).collect();
        let mut ys: Vec<f64> = pts.iter().map(|p| p.y).collect();
        let mut zs: Vec<f64> = pts.iter().map(|p| p.z).collect();
        xs.sort_by(|a, b| a.total_cmp(b));
        ys.sort_by(|a, b| a.total_cmp(b));
        zs.sort_by(|a, b| a.total_cmp(b));
        let mid = pts.len() / 2;
        let med = DVec3::new(xs[mid], ys[mid], zs[mid]);

        // Keep vertices within 8.5 mm of the crown's median (discards distant outlier islands)
        let filtered: Vec<DVec3> = pts
            .into_iter()
            .filter(|&p| (p - med).length_squared() <= 8.5 * 8.5)
            .collect();
        if filtered.len() < 4 {
            continue;
        }
        let mean = filtered.iter().copied().sum::<DVec3>() / (filtered.len() as f64);
        centroids.insert(fdi, mean);
        clean.insert(fdi, filtered);
    }

    (centroids, clean)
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

/// Computes the mesiodistal width (mm) of each detected FDI tooth along the neighbor-to-neighbor arch tangent.
pub fn compute_tooth_widths_mm(mesh: &TriangleMesh, vertex_labels: &[u8]) -> Vec<(u8, f64)> {
    let (centroids, clean) = compute_clean_crown_clusters(mesh, vertex_labels);
    let mut widths = Vec::new();

    for fdi_order in [&UPPER_FDI_14[..], &LOWER_FDI_14[..]] {
        for (idx, &fdi) in fdi_order.iter().enumerate() {
            let (Some(&mean), Some(pts)) = (centroids.get(&fdi), clean.get(&fdi)) else {
                continue;
            };
            let tangent = neighbor_mesiodistal_tangent(fdi_order, idx, &centroids, mesh);
            let mut projs: Vec<f64> = pts.iter().map(|&p| (p - mean).dot(tangent)).collect();
            projs.sort_by(|a, b| a.total_cmp(b));
            let trim = ((projs.len() as f64) * 0.015).floor() as usize;
            let min_t = projs[trim.min(projs.len() - 1)];
            let max_t = projs[projs.len().saturating_sub(1 + trim)];
            let width = (max_t - min_t).max(0.0);
            if width > 2.5 && width < 15.5 {
                widths.push((fdi, width));
            }
        }
    }

    widths.sort_by_key(|(fdi, _)| *fdi);
    widths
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
        assert!(seg.anterior_6_sum_mm(ArchKind::Upper) > 25.0);
        assert!(seg.overall_12_sum_mm(ArchKind::Upper) > 60.0);
    }

    #[test]
    fn sample_mesh_builds_15_channel_features() {
        let upper = generate_demo_arch(ArchKind::Upper);
        let sampled = sample_mesh_for_segmentation(&upper, 512);
        assert_eq!(sampled.centroids.len(), 512);
        assert_eq!(sampled.features_15_n.len(), 15 * 512);
    }
}
