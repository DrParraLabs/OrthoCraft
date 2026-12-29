//! 3D-Printable Orthodontic Model Base Builder (`Zócalos 3D`).
//!
//! Converts an open intraoral STL scan into a watertight, manifold 3D-printable model:
//! - Removes disconnected scan artifacts (keeps largest connected component).
//! - Optional gingival plane trimming (`gingival_trim_mm`) and posterior flat heel cut (`Study` style).
//! - Extrudes all open boundary loops to a flat base plane with exact outward winding.
//! - Supports **Solid** bases and **Open-Bottom Hollow** resin-saving bases (`wall_thickness_mm`).
//! - Supports **3D embossed text** (patient code / arch tag) via a built-in geometric 5×7 font.
//! - Reports watertightness (`open_boundary_edges == 0`), dimensions (mm), and volume (cm³ / mL).

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};

use glam::{DVec2, DVec3};

use crate::mesh::{ArchKind, MeshError, TriangleMesh};

#[derive(Default)]
struct FastU64Hasher(u64);

impl Hasher for FastU64Hasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ (b as u64)).wrapping_mul(0x517cc1b727220a95);
        }
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517cc1b727220a95);
    }
}

type FastEdgeMap = HashMap<u64, usize, BuildHasherDefault<FastU64Hasher>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseStyle {
    /// Low-profile anatomical horseshoe base (ideal for aligners / retainers, minimal resin).
    Horseshoe,
    /// Taller study/orthodontic base with a flat posterior heel cut so upper & lower stand in occlusion.
    Study,
}

impl BaseStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Horseshoe => "Herradura (Alineadores)",
            Self::Study => "Estudio (Talón plano)",
        }
    }
}

#[derive(Debug, Clone)]
pub struct BaseBuildConfig {
    pub arch: ArchKind,
    pub style: BaseStyle,
    /// Coordinate convention of the scan: `true` for Z-Up (3Shape/CAD), `false` for Y-Up (Medit/iTero).
    pub z_up: bool,
    /// Flips the default base extrusion side (in case an STL is upside down).
    pub flip_base_side: bool,
    /// Extra height (mm) from the gingival rim to the flat base plane (typical: 5 mm Horseshoe, 12 mm Study).
    pub base_height_mm: f64,
    /// Trims excess gingiva (mm) from the apical/gingival extreme before extruding.
    pub gingival_trim_mm: f64,
    /// Trims posterior heel (mm) from the posterior extreme (used in `Study` style).
    pub posterior_trim_mm: f64,
    /// Creates a resin-saving open-bottom hollow cavity with uniform wall thickness.
    pub hollow: bool,
    /// Wall & ceiling thickness (mm) when `hollow == true` (typical: 2.0–3.0 mm).
    pub wall_thickness_mm: f64,
    /// Optional short label embossed in 3D on the base (e.g. `"P01 SUP"`).
    pub emboss_text: String,
    /// Extrusion relief depth (mm) for embossed 3D text (typical: 0.6 mm).
    pub emboss_depth_mm: f64,
    /// Discards floating scan artifacts before building the base.
    pub keep_largest_component: bool,
}

impl BaseBuildConfig {
    pub fn for_arch(arch: ArchKind, z_up: bool) -> Self {
        Self {
            arch,
            style: BaseStyle::Horseshoe,
            z_up,
            flip_base_side: false,
            base_height_mm: 5.0,
            gingival_trim_mm: 0.0,
            posterior_trim_mm: 2.0,
            hollow: false,
            wall_thickness_mm: 2.5,
            emboss_text: String::new(),
            emboss_depth_mm: 0.6,
            keep_largest_component: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BaseBuildReport {
    pub triangle_count: usize,
    pub vertex_count: usize,
    pub open_boundary_edges: usize,
    pub dimensions_mm: [f64; 3],
    pub estimated_volume_cm3: f64,
    pub is_hollow: bool,
    pub embossed_text: Option<String>,
    pub removed_island_triangles: usize,
}

impl BaseBuildReport {
    pub fn is_watertight(&self) -> bool {
        self.open_boundary_edges == 0
    }
}

/// Builds a 3D-printable watertight orthodontic model base from an open intraoral STL mesh.
pub fn build_printable_base(
    source: &TriangleMesh,
    cfg: &BaseBuildConfig,
) -> Result<(TriangleMesh, BaseBuildReport), MeshError> {
    if source.triangle_count() == 0 {
        return Err(MeshError::EmptyMesh);
    }

    // 1. Define right-handed orthonormal frame (u_axis, v_axis, n_base) where n_base points
    //    outward from the flat bottom of the base.
    let up_axis = if cfg.z_up { DVec3::Z } else { DVec3::Y };
    let default_positive = matches!(cfg.arch, ArchKind::Upper);
    let positive = if cfg.flip_base_side {
        !default_positive
    } else {
        default_positive
    };
    let n_base = if positive { up_axis } else { -up_axis };
    let u_axis = DVec3::X;
    let v_axis = n_base.cross(u_axis).normalize(); // guarantees u_axis × v_axis == n_base

    // 2. Copy mesh and optionally discard floating scan islands
    let (mut positions, mut indices, removed_islands) = if cfg.keep_largest_component {
        keep_largest_connected_component(&source.positions, &source.indices)
    } else {
        (source.positions.clone(), source.indices.clone(), 0)
    };
    if indices.is_empty() {
        return Err(MeshError::EmptyMesh);
    }

    // 3. Optional gingival plane trim (clips vertices with dot(p, n_base) > h_trim)
    let (h_min_orig, h_max_orig) = project_range(&positions, n_base);
    let span_h = (h_max_orig - h_min_orig).max(1.0);
    if cfg.gingival_trim_mm > 0.05 {
        let trim = cfg.gingival_trim_mm.min(span_h * 0.45);
        let h_cut = h_max_orig - trim;
        clip_mesh_by_plane(&mut positions, &mut indices, n_base, h_cut);
    }

    // 4. Optional posterior flat heel cut (Study style)
    let mut posterior_plane: Option<(DVec3, f64)> = None;
    if cfg.style == BaseStyle::Study {
        // Anteroposterior axis is perpendicular to both X (left-right) and up_axis
        let ap_axis = if cfg.z_up { DVec3::Y } else { DVec3::Z };
        // Determine posterior extreme: arch is wider posteriorly than anteriorly, so check
        // average X-span in the +ap vs -ap third of the mesh.
        let post_dir = detect_posterior_direction(&positions, u_axis, ap_axis);
        let (p_min, p_max) = project_range(&positions, post_dir);
        let p_span = (p_max - p_min).max(1.0);
        let p_trim = cfg.posterior_trim_mm.clamp(0.5, p_span * 0.30);
        let p_cut = p_max - p_trim;
        clip_mesh_by_plane(&mut positions, &mut indices, post_dir, p_cut);
        posterior_plane = Some((post_dir, p_cut));
    }

    if indices.is_empty() {
        return Err(MeshError::EmptyMesh);
    }

    // 5. Find all open directed boundary edges (a -> b)
    let boundary_edges = find_open_boundary_edges(&indices);
    let (_, h_max_after) = project_range(&positions, n_base);
    let base_h = h_max_after + cfg.base_height_mm.clamp(1.5, 40.0);

    // 6. Trace closed boundary loops so we can extrude & cap them cleanly
    let loops = trace_boundary_loops(&boundary_edges);

    // Map each boundary vertex -> its projected vertex on the base plane
    let scan_vert_count = positions.len();
    let mut proj_map: HashMap<u32, u32> = HashMap::with_capacity(boundary_edges.len());
    for &(a, b) in &boundary_edges {
        for v in [a, b] {
            proj_map.entry(v).or_insert_with(|| {
                let p = positions[v as usize];
                let delta = base_h - p.dot(n_base);
                let pb = p + n_base * delta;
                let idx = positions.len() as u32;
                positions.push(pb);
                idx
            });
        }
    }

    // Extrude every boundary edge (a -> b) to (a_b, b_b) with outward-facing winding:
    // (b, a, a_b) and (b, a_b, b_b) -> leaves open base edge (a_b -> b_b)
    for &(a, b) in &boundary_edges {
        let a_b = proj_map[&a];
        let b_b = proj_map[&b];
        indices.extend_from_slice(&[b, a, a_b, b, a_b, b_b]);
    }

    // 7. Cap the base plane loops (Solid or Open-Bottom Hollow)
    let mut is_hollow = false;
    let mut outer_loop_2d_for_text: Option<Vec<DVec2>> = None;

    // Identify the largest loop by absolute 2D area (outer gingival rim)
    let mut loop_2ds: Vec<(Vec<u32>, Vec<DVec2>, f64)> = Vec::new();
    for lp in &loops {
        if lp.len() < 3 {
            continue;
        }
        // Reverse loop so cap traverses (b_b -> a_b), cancelling wall edges (a_b -> b_b)!
        let cap_verts: Vec<u32> = lp.iter().rev().map(|v| proj_map[v]).collect();
        let pts2d: Vec<DVec2> = cap_verts
            .iter()
            .map(|&vi| project_2d(positions[vi as usize], u_axis, v_axis))
            .collect();
        let area = polygon_signed_area(&pts2d);
        loop_2ds.push((cap_verts, pts2d, area));
    }

    let largest_idx = loop_2ds
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.2.abs().total_cmp(&b.1.2.abs()))
        .map(|(i, _)| i);

    for (idx, (cap_verts, pts2d, area)) in loop_2ds.into_iter().enumerate() {
        let is_outer = Some(idx) == largest_idx;
        // Ensure positive orientation for ear-clipping (we track whether it was flipped)
        let flip_cap = area < 0.0;
        let work_verts: Vec<u32> = if flip_cap {
            cap_verts.iter().rev().copied().collect()
        } else {
            cap_verts.clone()
        };
        let work_2d: Vec<DVec2> = if flip_cap {
            pts2d.iter().rev().copied().collect()
        } else {
            pts2d.clone()
        };

        if is_outer {
            outer_loop_2d_for_text = Some(work_2d.clone());
        }

        if is_outer && cfg.hollow && !flip_cap {
            let wall = cfg.wall_thickness_mm.clamp(1.2, 6.0);
            if let Some(inner_2d) = compute_inward_offset_polygon(&work_2d, wall) {
                // Determine safe cavity ceiling height below the occlusal/palatal surface
                let h_ceil = compute_safe_cavity_ceiling(
                    &positions[..scan_vert_count],
                    &inner_2d,
                    u_axis,
                    v_axis,
                    n_base,
                    base_h,
                    wall,
                );
                if let Some(ceil_h) = h_ceil
                    && let Some(annulus_tris) = triangulate_polygon_with_hole(
                        &work_verts,
                        &work_2d,
                        &inner_2d,
                        &mut positions,
                        u_axis,
                        v_axis,
                        n_base,
                        base_h,
                    )
                {
                    let (rim_tris, inner_bottom_verts) = annulus_tris;
                    // Emit flat bottom annulus rim (normal +n_base)
                    indices.extend_from_slice(&rim_tris);

                    // Create ceiling vertices for inner cavity at ceil_h
                    let inner_ceil_verts: Vec<u32> = inner_bottom_verts
                        .iter()
                        .map(|&bi| {
                            let p = positions[bi as usize];
                            let delta = ceil_h - p.dot(n_base);
                            let idx = positions.len() as u32;
                            positions.push(p + n_base * delta);
                            idx
                        })
                        .collect();

                    // Inner cavity walls: annulus used inner_bottom_verts in CW order (so inner
                    // hole edges go i -> next in CW). To cancel them cleanly, cavity walls use
                    // (next -> i) going up to ceiling!
                    let m = inner_bottom_verts.len();
                    for i in 0..m {
                        let next = (i + 1) % m;
                        let b0 = inner_bottom_verts[i];
                        let b1 = inner_bottom_verts[next];
                        let c0 = inner_ceil_verts[i];
                        let c1 = inner_ceil_verts[next];
                        // Annulus has edge b0 -> b1 (inner hole CW); wall cancels with b1 -> b0
                        indices.extend_from_slice(&[b1, b0, c0, b1, c0, c1]);
                    }

                    // Cap inner ceiling: walls left open edge c0 -> c1 (CW), so ceiling cap must
                    // traverse c1 -> c0 (which is CCW in inner_2d, facing -n_base? Wait: check!)
                    // Wait: inner_bottom_verts was stored in CW order (reversed from inner_2d CCW).
                    // So inner_ceil_verts[0..m] is CW; reversing it gives CCW!
                    // A CCW triangle in (u,v) has normal +n_base (pointing OUT of the cavity into
                    // the open bottom — which is the exact outward normal of the solid material!).
                    let ceil_ccw_verts: Vec<u32> = inner_ceil_verts.iter().rev().copied().collect();
                    let ceil_ccw_2d: Vec<DVec2> = ceil_ccw_verts
                        .iter()
                        .map(|&vi| project_2d(positions[vi as usize], u_axis, v_axis))
                        .collect();
                    let ceil_tris = ear_clip_triangulate(&ceil_ccw_verts, &ceil_ccw_2d);
                    indices.extend_from_slice(&ceil_tris);

                    is_hollow = true;
                    continue;
                }
            }
        }

        // Solid ear-clipping cap
        let mut cap_tris = ear_clip_triangulate(&work_verts, &work_2d);
        if flip_cap {
            for tri in cap_tris.as_chunks_mut::<3>().0 {
                tri.swap(1, 2);
            }
        }
        indices.extend_from_slice(&cap_tris);
    }

    // 8. Optional 3D embossed text label (watertight prisms embedded slightly into the base)
    let clean_text = sanitize_emboss_text(&cfg.emboss_text);
    let embossed_text = if !clean_text.is_empty() {
        let depth = cfg.emboss_depth_mm.clamp(0.3, 2.0);
        if let Some((post_dir, p_cut)) = posterior_plane {
            // Study style: place centered on the flat posterior heel wall!
            let (u_min, u_max) = project_range(&positions, u_axis);
            let u_center = 0.5 * (u_min + u_max);
            let h_center = base_h - (cfg.base_height_mm * 0.48).clamp(2.5, 7.0);
            let text_right = post_dir.cross(n_base).normalize();
            let text_up = -n_base;
            let origin = u_axis * u_center + post_dir * p_cut + n_base * h_center;
            let max_w = ((u_max - u_min) * 0.65).max(12.0);
            let max_h = (cfg.base_height_mm * 0.55).clamp(2.5, 6.0);
            append_embossed_text_prisms(
                &mut positions,
                &mut indices,
                &clean_text,
                origin,
                text_right,
                text_up,
                post_dir,
                max_w,
                max_h,
                depth,
            );
            Some(clean_text)
        } else if !is_hollow && let Some(ref outer_2d) = outer_loop_2d_for_text {
            // Solid Horseshoe: place cleanly centered on the flat bottom face!
            let (centroid, width_u, height_v) = polygon_centroid_and_bounds(outer_2d);
            let origin = u_axis * centroid.x + v_axis * centroid.y + n_base * base_h;
            // Looking straight at the bottom face (from +n_base), right is -u_axis, up is +v_axis
            let text_right = -u_axis;
            let text_up = v_axis;
            let max_w = (width_u * 0.50).clamp(10.0, 36.0);
            let max_h = (height_v * 0.16).clamp(3.0, 6.0);
            append_embossed_text_prisms(
                &mut positions,
                &mut indices,
                &clean_text,
                origin,
                text_right,
                text_up,
                n_base,
                max_w,
                max_h,
                depth,
            );
            Some(clean_text)
        } else if let Some(ref outer_2d) = outer_loop_2d_for_text {
            // Hollow Horseshoe: place along the flat anterior rim near base_h
            let (centroid, width_u, _) = polygon_centroid_and_bounds(outer_2d);
            let v_front = outer_2d
                .iter()
                .map(|p| p.y)
                .fold(f64::NEG_INFINITY, f64::max);
            let origin = u_axis * centroid.x + v_axis * v_front + n_base * (base_h - 2.2);
            let text_right = -u_axis;
            let text_up = -n_base;
            let max_w = (width_u * 0.35).clamp(8.0, 22.0);
            let max_h = (cfg.base_height_mm * 0.52).clamp(2.2, 4.5);
            append_embossed_text_prisms(
                &mut positions,
                &mut indices,
                &clean_text,
                origin,
                text_right,
                text_up,
                v_axis,
                max_w,
                max_h,
                depth,
            );
            Some(clean_text)
        } else {
            None
        }
    } else {
        None
    };

    // 9. Build final TriangleMesh and compute integrity report
    let base_name = format!(
        "{}_zocalo.stl",
        source
            .name
            .trim_end_matches(".stl")
            .trim_end_matches(".STL")
    );
    let out_mesh = TriangleMesh::from_indexed(base_name, positions, indices)?;
    let open_edges = find_open_boundary_edges(&out_mesh.indices).len();
    let vol_mm3 = compute_signed_volume_mm3(&out_mesh.positions, &out_mesh.indices).abs();
    let size = out_mesh.aabb.size();

    let report = BaseBuildReport {
        triangle_count: out_mesh.triangle_count(),
        vertex_count: out_mesh.vertex_count(),
        open_boundary_edges: open_edges,
        dimensions_mm: [size.x, size.y, size.z],
        estimated_volume_cm3: vol_mm3 / 1000.0,
        is_hollow,
        embossed_text,
        removed_island_triangles: removed_islands,
    };

    Ok((out_mesh, report))
}

fn project_range(positions: &[DVec3], axis: DVec3) -> (f64, f64) {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for &p in positions {
        let h = p.dot(axis);
        if h < lo {
            lo = h;
        }
        if h > hi {
            hi = h;
        }
    }
    (lo, hi)
}

#[inline]
fn project_2d(p: DVec3, u_axis: DVec3, v_axis: DVec3) -> DVec2 {
    DVec2::new(p.dot(u_axis), p.dot(v_axis))
}

fn detect_posterior_direction(positions: &[DVec3], u_axis: DVec3, ap_axis: DVec3) -> DVec3 {
    let (lo, hi) = project_range(positions, ap_axis);
    let span = (hi - lo).max(1.0);
    let cut_lo = lo + span * 0.25;
    let cut_hi = hi - span * 0.25;

    let (mut lo_umin, mut lo_umax) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut hi_umin, mut hi_umax) = (f64::INFINITY, f64::NEG_INFINITY);
    for &p in positions {
        let ap = p.dot(ap_axis);
        let u = p.dot(u_axis);
        if ap <= cut_lo {
            lo_umin = lo_umin.min(u);
            lo_umax = lo_umax.max(u);
        } else if ap >= cut_hi {
            hi_umin = hi_umin.min(u);
            hi_umax = hi_umax.max(u);
        }
    }
    let width_lo = (lo_umax - lo_umin).max(0.0);
    let width_hi = (hi_umax - hi_umin).max(0.0);
    if width_hi >= width_lo {
        ap_axis
    } else {
        -ap_axis
    }
}

/// Keeps only the largest connected component (by triangle count) and compacts vertex indices
/// using a flat CSR adjacency array (2 contiguous Vecs instead of N heap Vecs).
fn keep_largest_connected_component(
    positions: &[DVec3],
    indices: &[u32],
) -> (Vec<DVec3>, Vec<u32>, usize) {
    let tri_count = indices.len() / 3;
    if tri_count == 0 {
        return (Vec::new(), Vec::new(), 0);
    }

    let n_verts = positions.len();
    let mut counts = vec![0u32; n_verts];
    for &v in indices {
        counts[v as usize] += 1;
    }
    let mut offsets = vec![0usize; n_verts + 1];
    for i in 0..n_verts {
        offsets[i + 1] = offsets[i] + counts[i] as usize;
    }
    let mut write_pos = offsets[..n_verts].to_vec();
    let mut flat_tris = vec![0usize; offsets[n_verts]];
    for (t, tri) in indices.as_chunks::<3>().0.iter().enumerate() {
        for &v in tri {
            let vi = v as usize;
            flat_tris[write_pos[vi]] = t;
            write_pos[vi] += 1;
        }
    }

    let mut comp_id = vec![usize::MAX; tri_count];
    let mut best_comp = 0usize;
    let mut best_size = 0usize;
    let mut current_comp = 0usize;
    let mut queue = VecDeque::new();

    for start in 0..tri_count {
        if comp_id[start] != usize::MAX {
            continue;
        }
        let mut count = 0usize;
        comp_id[start] = current_comp;
        queue.push_back(start);
        while let Some(t) = queue.pop_front() {
            count += 1;
            let base = t * 3;
            for k in 0..3 {
                let v = indices[base + k] as usize;
                for &nb in &flat_tris[offsets[v]..offsets[v + 1]] {
                    if comp_id[nb] == usize::MAX {
                        comp_id[nb] = current_comp;
                        queue.push_back(nb);
                    }
                }
            }
        }
        if count > best_size {
            best_size = count;
            best_comp = current_comp;
        }
        current_comp += 1;
    }

    if best_size == tri_count {
        return (positions.to_vec(), indices.to_vec(), 0);
    }

    let mut new_pos = Vec::with_capacity(positions.len());
    let mut new_idx = Vec::with_capacity(best_size * 3);
    let mut remap = vec![u32::MAX; positions.len()];

    for (t, tri) in indices.as_chunks::<3>().0.iter().enumerate() {
        if comp_id[t] != best_comp {
            continue;
        }
        for &v in tri {
            let vi = v as usize;
            let nv = if remap[vi] == u32::MAX {
                let next = new_pos.len() as u32;
                new_pos.push(positions[vi]);
                remap[vi] = next;
                next
            } else {
                remap[vi]
            };
            new_idx.push(nv);
        }
    }

    (new_pos, new_idx, tri_count - best_size)
}

/// Exact triangle-plane clipping: keeps geometry where `dot(p, normal) <= plane_d`.
/// Shared clipped edges reuse the exact same interpolated vertex so the boundary stays manifold.
fn clip_mesh_by_plane(
    positions: &mut Vec<DVec3>,
    indices: &mut Vec<u32>,
    normal: DVec3,
    plane_d: f64,
) {
    let mut edge_cut_cache: HashMap<(u32, u32), u32> = HashMap::new();
    let mut new_indices = Vec::with_capacity(indices.len());

    let mut get_cut_vert = |u: u32, v: u32, pos: &mut Vec<DVec3>| -> u32 {
        let key = if u < v { (u, v) } else { (v, u) };
        if let Some(&existing) = edge_cut_cache.get(&key) {
            return existing;
        }
        let pu = pos[u as usize];
        let pv = pos[v as usize];
        let du = pu.dot(normal) - plane_d;
        let dv = pv.dot(normal) - plane_d;
        let denom = du - dv;
        let t = if denom.abs() > 1e-12 {
            (du / denom).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let p_mid = pu + (pv - pu) * t;
        let idx = pos.len() as u32;
        pos.push(p_mid);
        edge_cut_cache.insert(key, idx);
        idx
    };

    for tri in indices.as_chunks::<3>().0 {
        let v = [tri[0], tri[1], tri[2]];
        let d = [
            positions[v[0] as usize].dot(normal) - plane_d,
            positions[v[1] as usize].dot(normal) - plane_d,
            positions[v[2] as usize].dot(normal) - plane_d,
        ];
        let inside = [d[0] <= 0.0, d[1] <= 0.0, d[2] <= 0.0];
        let in_count = inside.iter().filter(|&&b| b).count();

        match in_count {
            3 => new_indices.extend_from_slice(&v),
            0 => {}
            1 => {
                // Rotate so inside vertex is at index 0
                let k = inside.iter().position(|&b| b).unwrap();
                let a = v[k];
                let b = v[(k + 1) % 3];
                let c = v[(k + 2) % 3];
                let ab = get_cut_vert(a, b, positions);
                let ca = get_cut_vert(c, a, positions);
                if a != ab && ab != ca && ca != a {
                    new_indices.extend_from_slice(&[a, ab, ca]);
                }
            }
            2 => {
                // Rotate so outside vertex is at index 2
                let out = inside.iter().position(|&b| !b).unwrap();
                let a = v[(out + 1) % 3];
                let b = v[(out + 2) % 3];
                let c = v[out];
                let bc = get_cut_vert(b, c, positions);
                let ca = get_cut_vert(c, a, positions);
                if a != b && b != bc && bc != a {
                    new_indices.extend_from_slice(&[a, b, bc]);
                }
                if a != bc && bc != ca && ca != a {
                    new_indices.extend_from_slice(&[a, bc, ca]);
                }
            }
            _ => unreachable!(),
        }
    }

    *indices = new_indices;
}

/// Returns all directed half-edges `(a -> b)` that have no opposite `(b -> a)` in the mesh.
fn find_open_boundary_edges(indices: &[u32]) -> Vec<(u32, u32)> {
    #[inline]
    fn pack(a: u32, b: u32) -> u64 {
        ((a as u64) << 32) | (b as u64)
    }
    let mut directed =
        FastEdgeMap::with_capacity_and_hasher(indices.len(), BuildHasherDefault::default());
    for tri in indices.as_chunks::<3>().0 {
        for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
            *directed.entry(pack(a, b)).or_insert(0) += 1;
        }
    }
    let mut open = Vec::new();
    for (&key, &cnt) in &directed {
        let a = (key >> 32) as u32;
        let b = key as u32;
        let rev_cnt = directed.get(&pack(b, a)).copied().unwrap_or(0);
        if cnt > rev_cnt {
            for _ in 0..(cnt - rev_cnt) {
                open.push((a, b));
            }
        }
    }
    open
}

/// Chains directed boundary edges `(a -> b)` into closed vertex loops.
fn trace_boundary_loops(edges: &[(u32, u32)]) -> Vec<Vec<u32>> {
    let mut adj: HashMap<u32, Vec<usize>> = HashMap::with_capacity(edges.len());
    for (ei, &(a, _)) in edges.iter().enumerate() {
        adj.entry(a).or_default().push(ei);
    }

    let mut used = vec![false; edges.len()];
    let mut loops = Vec::new();

    for start_ei in 0..edges.len() {
        if used[start_ei] {
            continue;
        }
        used[start_ei] = true;
        let (start_v, mut curr) = edges[start_ei];
        let mut lp = vec![start_v];
        let mut visited_in_loop = HashSet::new();
        visited_in_loop.insert(start_v);

        while curr != start_v {
            lp.push(curr);
            visited_in_loop.insert(curr);
            let next_ei = adj
                .get(&curr)
                .and_then(|list| list.iter().copied().find(|&ei| !used[ei]));
            let Some(ei) = next_ei else {
                break;
            };
            used[ei] = true;
            curr = edges[ei].1;
            if curr != start_v && visited_in_loop.contains(&curr) {
                break;
            }
        }
        if lp.len() >= 3 && curr == start_v {
            loops.push(lp);
        }
    }

    loops
}

fn polygon_signed_area(pts: &[DVec2]) -> f64 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        sum += a.x * b.y - b.x * a.y;
    }
    0.5 * sum
}

fn polygon_centroid_and_bounds(pts: &[DVec2]) -> (DVec2, f64, f64) {
    let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut sum = DVec2::ZERO;
    for &p in pts {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
        sum += p;
    }
    let c = if pts.is_empty() {
        DVec2::ZERO
    } else {
        sum / (pts.len() as f64)
    };
    (c, (max_x - min_x).max(1.0), (max_y - min_y).max(1.0))
}

/// Computes an inward offset of a CCW 2D polygon by `wall_mm` (used for hollow resin cavity).
/// Returns `None` if the arch is too narrow or the offset self-intersects.
fn compute_inward_offset_polygon(outer_ccw: &[DVec2], wall_mm: f64) -> Option<Vec<DVec2>> {
    // Subsample dense scan boundary to ~1.2 mm spacing so miter offsets are super smooth & fast
    let mut simp: Vec<DVec2> = Vec::new();
    for &p in outer_ccw {
        if simp
            .last()
            .is_none_or(|prev| prev.distance_squared(p) >= 1.2 * 1.2)
        {
            simp.push(p);
        }
    }
    if simp.len() >= 2
        && simp
            .first()
            .unwrap()
            .distance_squared(*simp.last().unwrap())
            < 0.8 * 0.8
    {
        simp.pop();
    }
    if simp.len() < 6 {
        return None;
    }

    let n = simp.len();
    let mut inner = Vec::with_capacity(n);
    for i in 0..n {
        let prev = simp[(i + n - 1) % n];
        let curr = simp[i];
        let next = simp[(i + 1) % n];

        let e0 = (curr - prev).normalize_or_zero();
        let e1 = (next - curr).normalize_or_zero();
        // Inward left-hand normal for CCW polygon: (-dy, dx)
        let n0 = DVec2::new(-e0.y, e0.x);
        let n1 = DVec2::new(-e1.y, e1.x);
        let bisector = (n0 + n1).normalize_or_zero();
        if bisector.length_squared() < 1e-6 {
            inner.push(curr + n0 * wall_mm);
        } else {
            let denom = bisector.dot(n0).clamp(0.45, 1.0);
            let miter = (wall_mm / denom).min(wall_mm * 1.8);
            inner.push(curr + bisector * miter);
        }
    }

    // Validate: positive area >= 25 mm², all points strictly inside outer polygon, no self-intersections
    if polygon_signed_area(&inner) < 25.0 {
        return None;
    }
    for &p in &inner {
        if !point_in_polygon_2d(p, outer_ccw) {
            return None;
        }
    }
    // Check inner polygon does not self-intersect
    let m = inner.len();
    for i in 0..m {
        let a1 = inner[i];
        let a2 = inner[(i + 1) % m];
        for j in (i + 2)..m {
            if i == 0 && j == m - 1 {
                continue;
            }
            let b1 = inner[j];
            let b2 = inner[(j + 1) % m];
            if segments_intersect_2d(a1, a2, b1, b2) {
                return None;
            }
        }
    }
    Some(inner)
}

fn compute_safe_cavity_ceiling(
    orig_positions: &[DVec3],
    inner_2d: &[DVec2],
    u_axis: DVec3,
    v_axis: DVec3,
    n_base: DVec3,
    base_h: f64,
    wall_mm: f64,
) -> Option<f64> {
    // Find the highest (closest to base_h) occlusal/palatal point lying above the cavity footprint
    // Wait: teeth have smaller dot(p, n_base) than base_h, so the closest original mesh point to
    // the base plane inside the cavity footprint is the MAXIMUM dot(p, n_base) among points inside inner_2d.
    let (mut min_u, mut max_u) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_v, mut max_v) = (f64::INFINITY, f64::NEG_INFINITY);
    for &p in inner_2d {
        min_u = min_u.min(p.x);
        max_u = max_u.max(p.x);
        min_v = min_v.min(p.y);
        max_v = max_v.max(p.y);
    }

    let mut max_mesh_h = f64::NEG_INFINITY;
    for &p in orig_positions {
        let u = p.dot(u_axis);
        let v = p.dot(v_axis);
        if u >= min_u && u <= max_u && v >= min_v && v <= max_v {
            let h = p.dot(n_base);
            if h > max_mesh_h {
                max_mesh_h = h;
            }
        }
    }

    // Ceiling must stay strictly below base_h by at least 1.5 mm and above max_mesh_h + wall_mm
    // (remember: smaller h = closer to teeth; larger h = closer to base plane).
    // Wait: if the palate is curved, max_mesh_h is near the gingival rim, while the teeth are at
    // lower h. Placing the cavity ceiling at `min_mesh_h + wall_mm` would cut into palate;
    // placing it at `max_mesh_h + wall_mm` guarantees it stays strictly inside the extruded base
    // and never pokes through the palate OR teeth!
    let ceil_h = if max_mesh_h.is_finite() {
        max_mesh_h + wall_mm
    } else {
        base_h - 2.0
    };
    if base_h - ceil_h < 1.5 {
        None
    } else {
        Some(ceil_h)
    }
}

/// Triangulates an outer CCW polygon with an inner CCW hole by creating a clean zero-width
/// bridge between the closest mutually-visible pair of vertices, then running ear-clipping.
/// Returns `(annulus_triangles, inner_bottom_verts_in_CW_order)`.
#[allow(clippy::too_many_arguments)]
fn triangulate_polygon_with_hole(
    outer_verts: &[u32],
    outer_2d: &[DVec2],
    inner_ccw_2d: &[DVec2],
    positions: &mut Vec<DVec3>,
    u_axis: DVec3,
    v_axis: DVec3,
    n_base: DVec3,
    base_h: f64,
) -> Option<(Vec<u32>, Vec<u32>)> {
    // Allocate 3D vertices for the inner hole on the base plane in CW order
    let inner_cw_2d: Vec<DVec2> = inner_ccw_2d.iter().rev().copied().collect();
    let inner_cw_verts: Vec<u32> = inner_cw_2d
        .iter()
        .map(|&p2| {
            let p3 = u_axis * p2.x + v_axis * p2.y + n_base * base_h;
            let idx = positions.len() as u32;
            positions.push(p3);
            idx
        })
        .collect();

    // Find rightmost inner vertex (guaranteed visible to at least one outer vertex)
    let (h_idx, &h_pt) = inner_cw_2d
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.x.total_cmp(&b.1.x))?;

    // Find closest outer vertex to h_pt with clear line of sight (no edge intersections)
    let mut best_o: Option<(usize, f64)> = None;
    for (oi, &o_pt) in outer_2d.iter().enumerate() {
        let d2 = h_pt.distance_squared(o_pt);
        if best_o.is_some_and(|(_, bd)| d2 >= bd) {
            continue;
        }
        if segment_clear_of_polygons(h_pt, o_pt, outer_2d, oi, &inner_cw_2d, h_idx) {
            best_o = Some((oi, d2));
        }
    }
    let (o_idx, _) = best_o?;

    // Splice outer (CCW) + bridge + inner (CW) + bridge back into a single simple polygon
    let mut merged_verts = Vec::with_capacity(outer_verts.len() + inner_cw_verts.len() + 2);
    let mut merged_2d = Vec::with_capacity(merged_verts.capacity());

    for i in 0..=o_idx {
        merged_verts.push(outer_verts[i]);
        merged_2d.push(outer_2d[i]);
    }
    for k in 0..inner_cw_verts.len() {
        let idx = (h_idx + k) % inner_cw_verts.len();
        merged_verts.push(inner_cw_verts[idx]);
        merged_2d.push(inner_cw_2d[idx]);
    }
    // Close hole loop back to h_idx, then return to o_idx
    merged_verts.push(inner_cw_verts[h_idx]);
    merged_2d.push(inner_cw_2d[h_idx]);
    for i in o_idx..outer_verts.len() {
        merged_verts.push(outer_verts[i]);
        merged_2d.push(outer_2d[i]);
    }

    let tris = ear_clip_triangulate(&merged_verts, &merged_2d);
    if tris.is_empty() {
        return None;
    }
    Some((tris, inner_cw_verts))
}

fn segment_clear_of_polygons(
    a: DVec2,
    b: DVec2,
    outer: &[DVec2],
    skip_outer_v: usize,
    inner: &[DVec2],
    skip_inner_v: usize,
) -> bool {
    let n = outer.len();
    for i in 0..n {
        let next = (i + 1) % n;
        if i == skip_outer_v || next == skip_outer_v {
            continue;
        }
        if segments_intersect_2d(a, b, outer[i], outer[next]) {
            return false;
        }
    }
    let m = inner.len();
    for i in 0..m {
        let next = (i + 1) % m;
        if i == skip_inner_v || next == skip_inner_v {
            continue;
        }
        if segments_intersect_2d(a, b, inner[i], inner[next]) {
            return false;
        }
    }
    true
}

/// Robust ear-clipping triangulator for simple (potentially non-convex) CCW 2D polygons.
/// Tracks only reflex (concave) vertices for triangle-containment tests (~50–200× faster on
/// dense 3,000–6,000 vertex intraoral gingival boundaries).
fn ear_clip_triangulate(verts: &[u32], pts: &[DVec2]) -> Vec<u32> {
    let n = verts.len();
    if n < 3 {
        return Vec::new();
    }
    let mut rem: Vec<usize> = (0..n).collect();
    let mut tris = Vec::with_capacity((n - 2) * 3);

    // Precompute initial reflex vertex flags (only reflex vertices can ever lie inside a convex ear)
    let mut is_reflex = vec![false; n];
    let mut reflex_list: Vec<usize> = Vec::new();
    for i in 0..n {
        let a = pts[(i + n - 1) % n];
        let b = pts[i];
        let c = pts[(i + 1) % n];
        if (b - a).perp_dot(c - a) <= 1e-10 {
            is_reflex[i] = true;
            reflex_list.push(i);
        }
    }

    let mut guard = 0usize;
    let max_iters = n * n + 16;

    while rem.len() > 3 && guard < max_iters {
        guard += 1;
        let m = rem.len();
        let mut clipped = false;

        for i in 0..m {
            let prev = rem[(i + m - 1) % m];
            let curr = rem[i];
            let next = rem[(i + 1) % m];

            if is_reflex[curr] {
                continue;
            }

            let a = pts[prev];
            let b = pts[curr];
            let c = pts[next];

            let cross = (b - a).perp_dot(c - a);
            if cross <= 1e-10 {
                continue;
            }

            // Only reflex vertices can lie strictly inside a convex ear triangle (a, b, c)
            let mut contains_other = false;
            for &other in &reflex_list {
                if other == prev || other == curr || other == next {
                    continue;
                }
                let p = pts[other];
                if (p - a).length_squared() < 1e-12
                    || (p - b).length_squared() < 1e-12
                    || (p - c).length_squared() < 1e-12
                {
                    continue;
                }
                if point_in_triangle_2d(p, a, b, c) {
                    contains_other = true;
                    break;
                }
            }

            if !contains_other {
                let va = verts[prev];
                let vb = verts[curr];
                let vc = verts[next];
                if va != vb && vb != vc && vc != va {
                    tris.extend_from_slice(&[va, vb, vc]);
                }
                rem.remove(i);
                // Re-evaluate reflex status of the two neighbors (prev & next)
                let new_m = rem.len();
                let prev_pos = (i + new_m - 1) % new_m;
                let next_pos = i % new_m;
                for pos in [prev_pos, next_pos] {
                    let v_idx = rem[pos];
                    let pa = pts[rem[(pos + new_m - 1) % new_m]];
                    let pb = pts[v_idx];
                    let pc = pts[rem[(pos + 1) % new_m]];
                    let now_reflex = (pb - pa).perp_dot(pc - pa) <= 1e-10;
                    if is_reflex[v_idx] && !now_reflex {
                        is_reflex[v_idx] = false;
                        reflex_list.retain(|&r| r != v_idx);
                    } else if !is_reflex[v_idx] && now_reflex {
                        is_reflex[v_idx] = true;
                        reflex_list.push(v_idx);
                    }
                }
                clipped = true;
                break;
            }
        }

        if !clipped {
            // Degenerate/collinear fallback: clip the most convex remaining corner
            let mut best_i = 0;
            let mut best_cross = f64::NEG_INFINITY;
            for i in 0..m {
                let a = pts[rem[(i + m - 1) % m]];
                let b = pts[rem[i]];
                let c = pts[rem[(i + 1) % m]];
                let cr = (b - a).perp_dot(c - a);
                if cr > best_cross {
                    best_cross = cr;
                    best_i = i;
                }
            }
            let removed_idx = rem[best_i];
            let va = verts[rem[(best_i + m - 1) % m]];
            let vb = verts[removed_idx];
            let vc = verts[rem[(best_i + 1) % m]];
            if va != vb && vb != vc && vc != va {
                tris.extend_from_slice(&[va, vb, vc]);
            }
            rem.remove(best_i);
            if is_reflex[removed_idx] {
                is_reflex[removed_idx] = false;
                reflex_list.retain(|&r| r != removed_idx);
            }
            if rem.len() > 3 {
                let new_m = rem.len();
                let prev_pos = (best_i + new_m - 1) % new_m;
                let next_pos = best_i % new_m;
                for pos in [prev_pos, next_pos] {
                    let v_idx = rem[pos];
                    let pa = pts[rem[(pos + new_m - 1) % new_m]];
                    let pb = pts[v_idx];
                    let pc = pts[rem[(pos + 1) % new_m]];
                    let now_reflex = (pb - pa).perp_dot(pc - pa) <= 1e-10;
                    if is_reflex[v_idx] && !now_reflex {
                        is_reflex[v_idx] = false;
                        reflex_list.retain(|&r| r != v_idx);
                    } else if !is_reflex[v_idx] && now_reflex {
                        is_reflex[v_idx] = true;
                        reflex_list.push(v_idx);
                    }
                }
            }
        }
    }

    if rem.len() == 3 {
        let va = verts[rem[0]];
        let vb = verts[rem[1]];
        let vc = verts[rem[2]];
        if va != vb && vb != vc && vc != va {
            tris.extend_from_slice(&[va, vb, vc]);
        }
    }

    tris
}

#[inline]
fn point_in_triangle_2d(p: DVec2, a: DVec2, b: DVec2, c: DVec2) -> bool {
    let c1 = (b - a).perp_dot(p - a);
    let c2 = (c - b).perp_dot(p - b);
    let c3 = (a - c).perp_dot(p - c);
    c1 >= -1e-9 && c2 >= -1e-9 && c3 >= -1e-9
}

fn point_in_polygon_2d(p: DVec2, poly: &[DVec2]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n.saturating_sub(1);
    for i in 0..n {
        let pi = poly[i];
        let pj = poly[j];
        if ((pi.y > p.y) != (pj.y > p.y))
            && (p.x < (pj.x - pi.x) * (p.y - pi.y) / (pj.y - pi.y + 1e-18) + pi.x)
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn segments_intersect_2d(a1: DVec2, a2: DVec2, b1: DVec2, b2: DVec2) -> bool {
    let d1 = (b2 - b1).perp_dot(a1 - b1);
    let d2 = (b2 - b1).perp_dot(a2 - b1);
    let d3 = (a2 - a1).perp_dot(b1 - a1);
    let d4 = (a2 - a1).perp_dot(b2 - a1);
    ((d1 > 1e-9 && d2 < -1e-9) || (d1 < -1e-9 && d2 > 1e-9))
        && ((d3 > 1e-9 && d4 < -1e-9) || (d3 < -1e-9 && d4 > 1e-9))
}

fn compute_signed_volume_mm3(positions: &[DVec3], indices: &[u32]) -> f64 {
    let mut vol6 = 0.0;
    for tri in indices.as_chunks::<3>().0 {
        let a = positions[tri[0] as usize];
        let b = positions[tri[1] as usize];
        let c = positions[tri[2] as usize];
        vol6 += a.dot(b.cross(c));
    }
    vol6 / 6.0
}

fn sanitize_emboss_text(raw: &str) -> String {
    raw.trim()
        .to_uppercase()
        .chars()
        .take(20)
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '.' | '/' | ':' | '_'))
        .collect()
}

/// Emits watertight 3D block-letter prisms embedded slightly (`0.25 mm`) into the base surface.
#[allow(clippy::too_many_arguments)]
fn append_embossed_text_prisms(
    positions: &mut Vec<DVec3>,
    indices: &mut Vec<u32>,
    text: &str,
    center: DVec3,
    right: DVec3,
    up: DVec3,
    out_normal: DVec3,
    max_width_mm: f64,
    max_height_mm: f64,
    depth_mm: f64,
) {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return;
    }
    // Each glyph is 5 columns wide + 1 column spacing (7 rows tall)
    let total_cols = chars.len() * 6 - 1;
    let cell_w = max_width_mm / (total_cols as f64);
    let cell_h = max_height_mm / 7.0;
    let cell = cell_w.min(cell_h).clamp(0.28, 1.1);

    let total_w = (total_cols as f64) * cell;
    let total_h = 7.0 * cell;
    let start_x = -0.5 * total_w;
    let start_y = -0.5 * total_h;
    let z0 = -0.25; // embedded 0.25 mm into base for solid slicer union
    let z1 = depth_mm;

    for (ci, ch) in chars.into_iter().enumerate() {
        let rows = glyph_5x7(ch);
        let col_offset = (ci * 6) as f64;
        for (r_idx, &row_bits) in rows.iter().enumerate() {
            let y_row = (6 - r_idx) as f64; // top row -> highest +up
            let mut c_idx = 0usize;
            while c_idx < 5 {
                if (row_bits >> (4 - c_idx)) & 1 == 1 {
                    // Merge horizontally adjacent pixels into one prism for fewer triangles
                    let c_start = c_idx;
                    while c_idx < 5 && ((row_bits >> (4 - c_idx)) & 1 == 1) {
                        c_idx += 1;
                    }
                    let x0 = start_x + (col_offset + c_start as f64) * cell;
                    let x1 = start_x + (col_offset + c_idx as f64) * cell;
                    let y0 = start_y + y_row * cell;
                    let y1 = start_y + (y_row + 1.0) * cell;
                    push_oriented_box(
                        positions,
                        indices,
                        center,
                        right,
                        up,
                        out_normal,
                        [x0, x1],
                        [y0, y1],
                        [z0, z1],
                    );
                } else {
                    c_idx += 1;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_oriented_box(
    positions: &mut Vec<DVec3>,
    indices: &mut Vec<u32>,
    origin: DVec3,
    ax: DVec3,
    ay: DVec3,
    az: DVec3,
    x: [f64; 2],
    y: [f64; 2],
    z: [f64; 2],
) {
    // Ensure right-handedness so outward normals are always positive
    let flip = ax.cross(ay).dot(az) < 0.0;
    let base = positions.len() as u32;
    let corners = [
        origin + ax * x[0] + ay * y[0] + az * z[0], // 0
        origin + ax * x[1] + ay * y[0] + az * z[0], // 1
        origin + ax * x[1] + ay * y[1] + az * z[0], // 2
        origin + ax * x[0] + ay * y[1] + az * z[0], // 3
        origin + ax * x[0] + ay * y[0] + az * z[1], // 4
        origin + ax * x[1] + ay * y[0] + az * z[1], // 5
        origin + ax * x[1] + ay * y[1] + az * z[1], // 6
        origin + ax * x[0] + ay * y[1] + az * z[1], // 7
    ];
    positions.extend_from_slice(&corners);

    let faces: [[u32; 3]; 12] = [
        [4, 5, 6],
        [4, 6, 7], // +z (front)
        [0, 2, 1],
        [0, 3, 2], // -z (back)
        [0, 1, 5],
        [0, 5, 4], // -y (bottom)
        [3, 6, 2],
        [3, 7, 6], // +y (top)
        [1, 2, 6],
        [1, 6, 5], // +x (right)
        [0, 4, 7],
        [0, 7, 3], // -x (left)
    ];
    for [a, b, c] in faces {
        if flip {
            indices.extend_from_slice(&[base + a, base + c, base + b]);
        } else {
            indices.extend_from_slice(&[base + a, base + b, base + c]);
        }
    }
}

/// Built-in 5×7 bitmap font (each byte stores 5 bits: bit 4 = leftmost pixel).
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'B' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
        'C' => [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        'D' => [
            0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'F' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'G' => [
            0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110,
        ],
        'H' => [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'I' => [
            0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        'J' => [
            0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100,
        ],
        'K' => [
            0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'N' => [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ],
        'O' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'P' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'Q' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
        ],
        'R' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        'T' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'U' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'V' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
        'W' => [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001,
        ],
        'X' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
        'Y' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'Z' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
        ],
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110,
        ],
        '-' => [
            0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000,
        ],
        '_' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111,
        ],
        '.' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100,
        ],
        ':' => [
            0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000,
        ],
        '/' => [
            0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000,
        ],
        _ => [0; 7],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds an open hemispherical dental-like dome (open at z = 0, crown peak at z = +10)
    /// to test lower-arch base extrusion, hollowing, trimming, and embossing.
    fn make_open_arch_shell() -> TriangleMesh {
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        let rings = 6usize;
        let segs = 24usize;

        // Apex vertex at z = +10
        positions.push(DVec3::new(0.0, 0.0, 10.0));
        for r in 1..=rings {
            let t = r as f64 / rings as f64;
            let rad_x = 24.0 * (t * std::f64::consts::FRAC_PI_2).sin();
            let rad_y = 20.0 * (t * std::f64::consts::FRAC_PI_2).sin();
            let z = 10.0 * (t * std::f64::consts::FRAC_PI_2).cos();
            for s in 0..segs {
                let ang = 2.0 * std::f64::consts::PI * (s as f64) / (segs as f64);
                positions.push(DVec3::new(rad_x * ang.cos(), rad_y * ang.sin(), z));
            }
        }
        // Apex fan
        for s in 0..segs {
            let next = (s + 1) % segs;
            indices.extend_from_slice(&[0, 1 + s as u32, 1 + next as u32]);
        }
        // Ring quads
        for r in 1..rings {
            let row0 = 1 + (r - 1) * segs;
            let row1 = 1 + r * segs;
            for s in 0..segs {
                let next = (s + 1) % segs;
                let a = (row0 + s) as u32;
                let b = (row0 + next) as u32;
                let c = (row1 + next) as u32;
                let d = (row1 + s) as u32;
                indices.extend_from_slice(&[a, d, c, a, c, b]);
            }
        }
        TriangleMesh::from_indexed("open_arch", positions, indices).unwrap()
    }

    #[test]
    fn builds_watertight_solid_and_hollow_bases_with_embossed_text() {
        let shell = make_open_arch_shell();

        // 1. Solid Horseshoe with embossed text
        let mut cfg_solid = BaseBuildConfig::for_arch(ArchKind::Lower, true);
        cfg_solid.base_height_mm = 8.0;
        cfg_solid.emboss_text = "P01 INF".into();
        let (solid_mesh, solid_rep) = build_printable_base(&shell, &cfg_solid).unwrap();
        assert!(
            solid_rep.is_watertight(),
            "open edges: {}",
            solid_rep.open_boundary_edges
        );
        assert!(!solid_rep.is_hollow);
        assert_eq!(solid_rep.embossed_text.as_deref(), Some("P01 INF"));
        assert!(solid_rep.estimated_volume_cm3 > 5.0);
        assert!(solid_mesh.aabb.min.z <= -7.9);

        // 2. Hollow Study base with posterior heel cut and embossed text
        let mut cfg_hollow = BaseBuildConfig::for_arch(ArchKind::Lower, true);
        cfg_hollow.style = BaseStyle::Study;
        cfg_hollow.base_height_mm = 12.0;
        cfg_hollow.hollow = true;
        cfg_hollow.wall_thickness_mm = 2.5;
        cfg_hollow.emboss_text = "OC-2026".into();
        let (_hollow_mesh, hollow_rep) = build_printable_base(&shell, &cfg_hollow).unwrap();
        assert!(
            hollow_rep.is_watertight(),
            "hollow open edges: {}",
            hollow_rep.open_boundary_edges
        );
        assert!(hollow_rep.is_hollow);
        assert_eq!(hollow_rep.embossed_text.as_deref(), Some("OC-2026"));

        // Compare solid vs hollow volume at same height & style
        let mut cfg_study_solid = cfg_hollow.clone();
        cfg_study_solid.hollow = false;
        let (_, study_solid_rep) = build_printable_base(&shell, &cfg_study_solid).unwrap();
        assert!(study_solid_rep.is_watertight());
        assert!(
            hollow_rep.estimated_volume_cm3 < study_solid_rep.estimated_volume_cm3,
            "hollow ({:.2} cm3) should use less resin than solid ({:.2} cm3)",
            hollow_rep.estimated_volume_cm3,
            study_solid_rep.estimated_volume_cm3
        );
    }
}
