//! Rigid 3D registration for intraoral STL models:
//! - Kabsch alignment (3+ homologous landmark pairs)
//! - Trimmed ICP (Iterative Closest Point with outlier rejection)
//! - Per-vertex surface distance calculation for mm heatmaps

use glam::{DMat3, DMat4, DVec3};

use crate::bvh::MeshBvh;
use crate::mesh::TriangleMesh;

/// Configuration for Trimmed ICP refinement.
#[derive(Debug, Clone, Copy)]
pub struct IcpConfig {
    pub max_iterations: usize,
    /// Fraction of closest correspondences kept each iteration (e.g. `0.80` trims top 20% outliers).
    pub trim_ratio: f64,
    /// Maximum sampled vertices from the moving mesh per iteration.
    pub max_samples: usize,
    /// Stop when RMSE change between iterations drops below this threshold (mm).
    pub convergence_tol_mm: f64,
}

impl Default for IcpConfig {
    fn default() -> Self {
        Self {
            max_iterations: 40,
            trim_ratio: 0.80,
            max_samples: 2500,
            convergence_tol_mm: 1e-4,
        }
    }
}

/// Result of a Trimmed ICP registration run.
#[derive(Debug, Clone, Copy)]
pub struct IcpResult {
    pub transform: DMat4,
    pub rmse_mm: f64,
    pub mean_inlier_mm: f64,
    pub iterations: usize,
}

/// Computes the optimal rigid transform (`R`, `t`) mapping `source` points onto `target` points
/// using the Kabsch algorithm in double precision. Requires at least 3 point pairs.
pub fn kabsch_rigid_transform(source: &[DVec3], target: &[DVec3]) -> Option<DMat4> {
    if source.len() < 3 || source.len() != target.len() {
        return None;
    }

    let n = source.len() as f64;
    let mean_src = source.iter().copied().sum::<DVec3>() / n;
    let mean_tgt = target.iter().copied().sum::<DVec3>() / n;

    // Cross-covariance H = sum (p_i - mean_src) * (q_i - mean_tgt)^T
    let mut h = [[0.0f64; 3]; 3];
    for (&p, &q) in source.iter().zip(target.iter()) {
        let dp = (p - mean_src).to_array();
        let dq = (q - mean_tgt).to_array();
        for r in 0..3 {
            for c in 0..3 {
                h[r][c] += dp[r] * dq[c];
            }
        }
    }

    let rot = kabsch_rotation_from_covariance(h);
    let translation = mean_tgt - rot * mean_src;

    let mut mat = DMat4::from_mat3(rot);
    mat.w_axis = glam::DVec4::new(translation.x, translation.y, translation.z, 1.0);
    Some(mat)
}

/// Runs Trimmed ICP to align `source_mesh` onto `target_mesh`, starting from `initial_transform`.
pub fn trimmed_icp(
    source_mesh: &TriangleMesh,
    target_mesh: &TriangleMesh,
    target_bvh: &MeshBvh,
    initial_transform: DMat4,
    config: IcpConfig,
) -> Option<IcpResult> {
    let total_verts = source_mesh.positions.len();
    if total_verts < 3 || target_mesh.positions.is_empty() {
        return None;
    }

    let stride = (total_verts / config.max_samples.max(1)).max(1);
    let sampled: Vec<DVec3> = source_mesh
        .positions
        .iter()
        .step_by(stride)
        .copied()
        .collect();

    let mut transform = initial_transform;
    let mut prev_rmse = f64::INFINITY;
    let mut final_rmse = 0.0;
    let mut final_mean = 0.0;
    let mut iterations = 0;

    let mut pairs: Vec<(DVec3, DVec3, f64)> = Vec::with_capacity(sampled.len());

    for iter in 0..config.max_iterations {
        iterations = iter + 1;
        pairs.clear();

        for &src_local in &sampled {
            let src_world = transform.transform_point3(src_local);
            if let Some((tgt_pt, dist)) = target_bvh.closest_point(target_mesh, src_world) {
                pairs.push((src_world, tgt_pt, dist));
            }
        }

        if pairs.len() < 3 {
            return None;
        }

        // Trim outliers by keeping closest `trim_ratio` correspondences
        pairs.sort_by(|a, b| a.2.total_cmp(&b.2));
        let keep = ((pairs.len() as f64) * config.trim_ratio.clamp(0.2, 1.0))
            .round()
            .max(3.0) as usize;
        let inliers = &pairs[..keep.min(pairs.len())];

        let sum_sq: f64 = inliers.iter().map(|p| p.2 * p.2).sum();
        let sum_d: f64 = inliers.iter().map(|p| p.2).sum();
        final_rmse = (sum_sq / inliers.len() as f64).sqrt();
        final_mean = sum_d / inliers.len() as f64;

        let src_in: Vec<DVec3> = inliers.iter().map(|p| p.0).collect();
        let tgt_in: Vec<DVec3> = inliers.iter().map(|p| p.1).collect();

        let Some(delta) = kabsch_rigid_transform(&src_in, &tgt_in) else {
            break;
        };
        transform = delta * transform;

        if (prev_rmse - final_rmse).abs() < config.convergence_tol_mm {
            break;
        }
        prev_rmse = final_rmse;
    }

    Some(IcpResult {
        transform,
        rmse_mm: final_rmse,
        mean_inlier_mm: final_mean,
        iterations,
    })
}

/// Computes the Euclidean distance (in mm) from each vertex of `source_mesh` to `target_mesh`
/// in parallel across available CPU cores.
pub fn compute_vertex_distances_mm(
    source_mesh: &TriangleMesh,
    target_mesh: &TriangleMesh,
    target_bvh: &MeshBvh,
) -> Vec<f32> {
    let n = source_mesh.positions.len();
    if n == 0 {
        return Vec::new();
    }
    let threads = std::thread::available_parallelism()
        .map(|p| p.get())
        .unwrap_or(1)
        .clamp(1, 8);
    if threads == 1 || n < 4096 {
        return source_mesh
            .positions
            .iter()
            .map(|&p| {
                target_bvh
                    .closest_point(target_mesh, p)
                    .map_or(0.0, |(_, d)| d as f32)
            })
            .collect();
    }

    let chunk_size = n.div_ceil(threads);
    let mut out = vec![0.0_f32; n];
    std::thread::scope(|s| {
        for (chunk_idx, out_chunk) in out.chunks_mut(chunk_size).enumerate() {
            let start = chunk_idx * chunk_size;
            let pos_chunk = &source_mesh.positions[start..start + out_chunk.len()];
            s.spawn(move || {
                for (dst, &p) in out_chunk.iter_mut().zip(pos_chunk.iter()) {
                    *dst = target_bvh
                        .closest_point(target_mesh, p)
                        .map_or(0.0, |(_, d)| d as f32);
                }
            });
        }
    });
    out
}

/// Summary statistics for occlusal contact clearance between opposing arches.
#[derive(Debug, Clone, Copy, Default)]
pub struct OcclusalContactStats {
    pub vertex_count: usize,
    pub min_distance_mm: f64,
    pub contacts_heavy_lt_0_2mm: usize,
    pub contacts_light_0_2_to_0_5mm: usize,
    pub close_0_5_to_1_0mm: usize,
    pub open_gt_max_mm: usize,
}

/// Maps occlusal clearance distance in mm to a clinical occlusogram RGB color:
/// `< 0.2 mm` (strong/interference red), `0.2–0.5 mm` (amber/yellow contact),
/// `0.5–1.0 mm` (green close), `1.0–max_mm` (cyan/blue), `> max_mm` (stone ivory).
pub fn occlusal_clearance_to_rgb(dist_mm: f32, max_mm: f32) -> [f32; 3] {
    let cap = max_mm.max(0.5);
    if dist_mm < 0.2 {
        [0.92, 0.16, 0.18]
    } else if dist_mm < 0.5 {
        let u = (dist_mm - 0.2) / 0.3;
        [0.96, 0.56 + 0.30 * u, 0.12]
    } else if dist_mm < 1.0 {
        let u = (dist_mm - 0.5) / 0.5;
        [0.96 - 0.78 * u, 0.86 - 0.04 * u, 0.12 + 0.26 * u]
    } else if dist_mm <= cap {
        let u = (dist_mm - 1.0) / (cap - 1.0).max(0.1);
        [0.18 - 0.04 * u, 0.82 - 0.38 * u, 0.38 + 0.54 * u]
    } else {
        [0.86, 0.84, 0.79]
    }
}

/// Computes per-vertex occlusal contact colors and summary statistics for `source_mesh`
/// measured against the opposing arch `opposing_mesh` using its BVH.
pub fn compute_occlusal_clearance_colors(
    source_mesh: &TriangleMesh,
    opposing_mesh: &TriangleMesh,
    opposing_bvh: &MeshBvh,
    max_mm: f64,
) -> (Vec<[f32; 3]>, OcclusalContactStats) {
    let distances = compute_vertex_distances_mm(source_mesh, opposing_mesh, opposing_bvh);
    let max_f = max_mm.max(0.5) as f32;
    let mut stats = OcclusalContactStats {
        vertex_count: distances.len(),
        min_distance_mm: f64::INFINITY,
        ..Default::default()
    };
    let mut colors = Vec::with_capacity(distances.len());
    for &d in &distances {
        let df = d as f64;
        if df < stats.min_distance_mm {
            stats.min_distance_mm = df;
        }
        if d < 0.2 {
            stats.contacts_heavy_lt_0_2mm += 1;
        } else if d < 0.5 {
            stats.contacts_light_0_2_to_0_5mm += 1;
        } else if d < 1.0 {
            stats.close_0_5_to_1_0mm += 1;
        } else if d > max_f {
            stats.open_gt_max_mm += 1;
        }
        colors.push(occlusal_clearance_to_rgb(d, max_f));
    }
    if !stats.min_distance_mm.is_finite() {
        stats.min_distance_mm = 0.0;
    }
    (colors, stats)
}

/// Maps a surface distance in mm to a clinical heatmap RGB color:
/// `0.0 mm` (blue) → `0.5 * max_mm` (green) → `max_mm` (red).
pub fn distance_to_heatmap_rgb(dist_mm: f32, max_mm: f32) -> [f32; 3] {
    let t = (dist_mm / max_mm.max(0.1)).clamp(0.0, 1.0);
    if t < 0.25 {
        let u = t / 0.25;
        [0.12, 0.35 + 0.55 * u, 0.92]
    } else if t < 0.5 {
        let u = (t - 0.25) / 0.25;
        [0.12 + 0.10 * u, 0.90, 0.92 - 0.52 * u]
    } else if t < 0.75 {
        let u = (t - 0.5) / 0.25;
        [0.22 + 0.74 * u, 0.90 - 0.12 * u, 0.40 - 0.28 * u]
    } else {
        let u = (t - 0.75) / 0.25;
        [0.96, 0.78 - 0.58 * u, 0.12]
    }
}

/// Extracts the optimal proper rotation matrix `R` (`det(R) = +1`) from 3×3 covariance `H = U Σ V^T`,
/// returning `R = V diag(1, 1, det(V U^T)) U^T`.
fn kabsch_rotation_from_covariance(h: [[f64; 3]; 3]) -> DMat3 {
    // Compute symmetric S = H^T * H
    let mut s = [[0.0f64; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            s[i][j] = h[0][i] * h[0][j] + h[1][i] * h[1][j] + h[2][i] * h[2][j];
        }
    }

    let (eigenvalues, v_cols) = jacobi_eigen_3x3(s);
    // Sort eigenpairs descending by eigenvalue
    let mut order = [0usize, 1, 2];
    order.sort_by(|&a, &b| eigenvalues[b].total_cmp(&eigenvalues[a]));

    let mut v0 = v_cols[order[0]].normalize_or_zero();
    let mut v1 = v_cols[order[1]].normalize_or_zero();
    // Ensure right-handed orthonormal V
    v1 = (v1 - v0 * v0.dot(v1)).normalize_or_zero();
    let v2 = v0.cross(v1).normalize_or_zero();
    if v0.length_squared() < 0.5 || v1.length_squared() < 0.5 {
        return DMat3::IDENTITY;
    }

    let h_mul = |v: DVec3| -> DVec3 {
        DVec3::new(
            h[0][0] * v.x + h[0][1] * v.y + h[0][2] * v.z,
            h[1][0] * v.x + h[1][1] * v.y + h[1][2] * v.z,
            h[2][0] * v.x + h[2][1] * v.y + h[2][2] * v.z,
        )
    };

    let s0 = eigenvalues[order[0]].max(0.0).sqrt();
    let s1 = eigenvalues[order[1]].max(0.0).sqrt();
    let s2 = eigenvalues[order[2]].max(0.0).sqrt();

    if s0 < 1e-12 || s1 < 1e-12 {
        return DMat3::IDENTITY;
    }

    let u0 = (h_mul(v0) / s0).normalize_or_zero();
    let mut u1 = h_mul(v1) / s1;
    u1 = (u1 - u0 * u0.dot(u1)).normalize_or_zero();

    // For rank-2 (coplanar 3-point Kabsch), u2 is uniquely determined by right-handed cross product
    let mut u2 = if s2 > 1e-10 {
        let raw = h_mul(v2) / s2;
        (raw - u0 * u0.dot(raw) - u1 * u1.dot(raw)).normalize_or_zero()
    } else {
        u0.cross(u1).normalize_or_zero()
    };

    if u2.length_squared() < 0.5 {
        u2 = u0.cross(u1).normalize_or_zero();
    }

    // Ensure det(V * U^T) = +1 (no reflection)
    let u_mat = DMat3::from_cols(u0, u1, u2);
    let v_mat = DMat3::from_cols(v0, v1, v2);
    let mut r = v_mat * u_mat.transpose();
    if r.determinant() < 0.0 {
        let u_fixed = DMat3::from_cols(u0, u1, -u2);
        r = v_mat * u_fixed.transpose();
    }
    // Re-orthonormalize v0 unused warning prevention
    let _ = &mut v0;
    r
}

/// Classic Jacobi eigendecomposition for a 3×3 symmetric matrix.
/// Returns `(eigenvalues, eigenvectors_as_columns)`.
fn jacobi_eigen_3x3(mut a: [[f64; 3]; 3]) -> ([f64; 3], [DVec3; 3]) {
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    for _ in 0..32 {
        // Find largest off-diagonal element
        let (p, q) = [(0, 1), (0, 2), (1, 2)]
            .into_iter()
            .max_by(|&(i1, j1), &(i2, j2)| a[i1][j1].abs().total_cmp(&a[i2][j2].abs()))
            .unwrap();

        if a[p][q].abs() < 1e-13 {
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
            let vp = row[p];
            let vq = row[q];
            row[p] = c * vp - s * vq;
            row[q] = s * vp + c * vq;
        }
    }

    (
        [a[0][0], a[1][1], a[2][2]],
        [
            DVec3::new(v[0][0], v[1][0], v[2][0]),
            DVec3::new(v[0][1], v[1][1], v[2][1]),
            DVec3::new(v[0][2], v[1][2], v[2][2]),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::generate_demo_arch;
    use crate::mesh::ArchKind;

    #[test]
    fn kabsch_recovers_exact_rigid_transform() {
        let rot = DMat4::from_rotation_z(0.45) * DMat4::from_rotation_x(-0.22);
        let trans = DMat4::from_translation(DVec3::new(4.5, -2.3, 1.8));
        let expected = trans * rot;

        let src = [
            DVec3::new(0.0, 0.0, 0.0),
            DVec3::new(20.0, 0.0, 1.0),
            DVec3::new(5.0, 18.0, -2.0),
            DVec3::new(-12.0, 10.0, 4.0),
        ];
        let tgt: Vec<DVec3> = src.iter().map(|&p| expected.transform_point3(p)).collect();

        let est = kabsch_rigid_transform(&src, &tgt).expect("valid kabsch");
        for (&p, &q) in src.iter().zip(tgt.iter()) {
            let err = (est.transform_point3(p) - q).length();
            assert!(err < 1e-6, "kabsch error too high: {err}");
        }
    }

    #[test]
    fn trimmed_icp_aligns_misaligned_arch() {
        let target = generate_demo_arch(ArchKind::Upper);
        let target_bvh = MeshBvh::build(&target);

        let mut moving = target.clone();
        // Perturb moving arch by 4mm translation + 8 deg rotation
        let perturb = DMat4::from_translation(DVec3::new(3.2, -2.5, 1.4))
            * DMat4::from_rotation_z(8.0_f64.to_radians());
        moving.transform_in_place(perturb);

        let result = trimmed_icp(
            &moving,
            &target,
            &target_bvh,
            DMat4::IDENTITY,
            IcpConfig {
                max_iterations: 45,
                trim_ratio: 0.85,
                max_samples: 800,
                convergence_tol_mm: 1e-4,
            },
        )
        .expect("icp converged");

        assert!(
            result.rmse_mm < 0.35,
            "expected ICP RMSE < 0.35 mm, got {:.4} mm",
            result.rmse_mm
        );
    }

    #[test]
    fn occlusogram_highlights_close_opposing_contacts() {
        let upper = generate_demo_arch(ArchKind::Upper);
        let mut lower = upper.clone();
        // Shift slightly vertically so some vertices are in contact and others separated
        lower.transform_in_place(DMat4::from_translation(DVec3::new(0.0, 0.0, 0.1)));
        let lower_bvh = MeshBvh::build(&lower);
        let (colors, stats) = compute_occlusal_clearance_colors(&upper, &lower, &lower_bvh, 2.0);
        assert_eq!(colors.len(), upper.vertex_count());
        assert_eq!(stats.vertex_count, upper.vertex_count());
        assert!(stats.contacts_heavy_lt_0_2mm > 0);
        assert!(stats.min_distance_mm < 0.2);

        let red = occlusal_clearance_to_rgb(0.05, 2.0);
        let stone = occlusal_clearance_to_rgb(3.5, 2.0);
        assert!(red[0] > 0.8 && red[1] < 0.3);
        assert!((stone[0] - 0.86).abs() < 1e-4);
    }
}
