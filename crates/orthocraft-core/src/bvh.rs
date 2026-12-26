use glam::DVec3;

use crate::mesh::{Aabb, TriangleMesh};

/// Ray in 3D space (double precision).
#[derive(Debug, Clone, Copy)]
pub struct Ray {
    pub origin: DVec3,
    pub direction: DVec3,
}

impl Ray {
    pub fn new(origin: DVec3, direction: DVec3) -> Self {
        Self {
            origin,
            direction: direction.normalize(),
        }
    }
}

/// Result of a ray-mesh intersection.
#[derive(Debug, Clone, Copy)]
pub struct RaycastHit {
    pub point: DVec3,
    pub normal: DVec3,
    pub distance: f64,
    pub triangle_index: usize,
}

#[derive(Debug, Clone)]
struct BvhNode {
    aabb: Aabb,
    /// For leaves: `count > 0` and `start_or_left` is offset into `tri_indices`.
    /// For internal nodes: `count == 0` and `start_or_left` is left child index (right is `left + 1`).
    start_or_left: u32,
    count: u32,
}

/// Lightweight AABB Bounding Volume Hierarchy for fast ray-mesh picking.
#[derive(Debug, Clone)]
pub struct MeshBvh {
    nodes: Vec<BvhNode>,
    tri_indices: Vec<u32>,
}

impl MeshBvh {
    const MAX_LEAF_TRIS: usize = 8;

    pub fn build(mesh: &TriangleMesh) -> Self {
        let tri_count = mesh.triangle_count();
        if tri_count == 0 {
            return Self {
                nodes: Vec::new(),
                tri_indices: Vec::new(),
            };
        }

        let mut tri_indices: Vec<u32> = (0..tri_count as u32).collect();
        let mut tri_centroids = Vec::with_capacity(tri_count);
        let mut tri_aabbs = Vec::with_capacity(tri_count);

        for t in 0..tri_count {
            let i0 = mesh.indices[t * 3] as usize;
            let i1 = mesh.indices[t * 3 + 1] as usize;
            let i2 = mesh.indices[t * 3 + 2] as usize;
            let v0 = mesh.positions[i0];
            let v1 = mesh.positions[i1];
            let v2 = mesh.positions[i2];
            let mut box_ = Aabb::EMPTY;
            box_.expand_point(v0);
            box_.expand_point(v1);
            box_.expand_point(v2);
            tri_aabbs.push(box_);
            tri_centroids.push((v0 + v1 + v2) / 3.0);
        }

        let mut nodes = Vec::with_capacity(tri_count * 2);
        nodes.push(BvhNode {
            aabb: Aabb::EMPTY,
            start_or_left: 0,
            count: tri_count as u32,
        });

        Self::subdivide(
            0,
            0,
            tri_count,
            &mut nodes,
            &mut tri_indices,
            &tri_aabbs,
            &tri_centroids,
        );

        Self { nodes, tri_indices }
    }

    fn subdivide(
        node_idx: usize,
        start: usize,
        count: usize,
        nodes: &mut Vec<BvhNode>,
        tri_indices: &mut [u32],
        tri_aabbs: &[Aabb],
        tri_centroids: &[DVec3],
    ) {
        let mut node_aabb = Aabb::EMPTY;
        for &tri_id in &tri_indices[start..start + count] {
            node_aabb = node_aabb.union(tri_aabbs[tri_id as usize]);
        }
        nodes[node_idx].aabb = node_aabb;

        if count <= Self::MAX_LEAF_TRIS {
            nodes[node_idx].start_or_left = start as u32;
            nodes[node_idx].count = count as u32;
            return;
        }

        // Split along longest axis at midpoint
        let extent = node_aabb.size();
        let axis = if extent.x >= extent.y && extent.x >= extent.z {
            0
        } else if extent.y >= extent.z {
            1
        } else {
            2
        };

        let mid_coord = match axis {
            0 => node_aabb.center().x,
            1 => node_aabb.center().y,
            _ => node_aabb.center().z,
        };

        let slice = &mut tri_indices[start..start + count];
        let mut i = 0;
        let mut j = count;
        while i < j {
            let c = tri_centroids[slice[i] as usize];
            let val = match axis {
                0 => c.x,
                1 => c.y,
                _ => c.z,
            };
            if val < mid_coord {
                i += 1;
            } else {
                j -= 1;
                slice.swap(i, j);
            }
        }

        // Fallback to median split if all centroids fell on one side
        let left_count = if i == 0 || i == count { count / 2 } else { i };

        let left_idx = nodes.len();
        nodes.push(BvhNode {
            aabb: Aabb::EMPTY,
            start_or_left: 0,
            count: 0,
        });
        nodes.push(BvhNode {
            aabb: Aabb::EMPTY,
            start_or_left: 0,
            count: 0,
        });

        nodes[node_idx].start_or_left = left_idx as u32;
        nodes[node_idx].count = 0;

        Self::subdivide(
            left_idx,
            start,
            left_count,
            nodes,
            tri_indices,
            tri_aabbs,
            tri_centroids,
        );
        Self::subdivide(
            left_idx + 1,
            start + left_count,
            count - left_count,
            nodes,
            tri_indices,
            tri_aabbs,
            tri_centroids,
        );
    }

    /// Returns the closest hit along `ray`, if any.
    pub fn raycast(&self, mesh: &TriangleMesh, ray: Ray) -> Option<RaycastHit> {
        if self.nodes.is_empty() {
            return None;
        }

        let inv_dir = DVec3::new(
            1.0 / ray.direction.x,
            1.0 / ray.direction.y,
            1.0 / ray.direction.z,
        );

        let mut best_t = f64::INFINITY;
        let mut best_hit: Option<RaycastHit> = None;
        let mut stack = [0usize; 64];
        let mut stack_ptr = 1usize;
        stack[0] = 0;

        while stack_ptr > 0 {
            stack_ptr -= 1;
            let node = &self.nodes[stack[stack_ptr]];
            if !ray_intersects_aabb(ray.origin, inv_dir, node.aabb, best_t) {
                continue;
            }

            if node.count > 0 {
                let start = node.start_or_left as usize;
                let end = start + node.count as usize;
                for &tri_id in &self.tri_indices[start..end] {
                    let t_idx = tri_id as usize;
                    let i0 = mesh.indices[t_idx * 3] as usize;
                    let i1 = mesh.indices[t_idx * 3 + 1] as usize;
                    let i2 = mesh.indices[t_idx * 3 + 2] as usize;
                    let v0 = mesh.positions[i0];
                    let v1 = mesh.positions[i1];
                    let v2 = mesh.positions[i2];

                    if let Some((t, normal)) = moller_trumbore(ray, v0, v1, v2)
                        && t < best_t
                    {
                        best_t = t;
                        best_hit = Some(RaycastHit {
                            point: ray.origin + ray.direction * t,
                            normal,
                            distance: t,
                            triangle_index: t_idx,
                        });
                    }
                }
            } else {
                let left = node.start_or_left as usize;
                let right = left + 1;
                if stack_ptr + 2 <= stack.len() {
                    stack[stack_ptr] = right;
                    stack[stack_ptr + 1] = left;
                    stack_ptr += 2;
                }
            }
        }

        best_hit
    }

    /// Returns the closest point on the mesh surface to `query` and its Euclidean distance (mm).
    pub fn closest_point(&self, mesh: &TriangleMesh, query: DVec3) -> Option<(DVec3, f64)> {
        if self.nodes.is_empty() {
            return None;
        }

        let mut best_dist_sq = f64::INFINITY;
        let mut best_pt = DVec3::ZERO;
        let mut stack = [0usize; 64];
        let mut stack_ptr = 1usize;
        stack[0] = 0;

        while stack_ptr > 0 {
            stack_ptr -= 1;
            let node = &self.nodes[stack[stack_ptr]];
            if node.aabb.distance_sq_to_point(query) >= best_dist_sq {
                continue;
            }

            if node.count > 0 {
                let start = node.start_or_left as usize;
                let end = start + node.count as usize;
                for &tri_id in &self.tri_indices[start..end] {
                    let t_idx = tri_id as usize;
                    let v0 = mesh.positions[mesh.indices[t_idx * 3] as usize];
                    let v1 = mesh.positions[mesh.indices[t_idx * 3 + 1] as usize];
                    let v2 = mesh.positions[mesh.indices[t_idx * 3 + 2] as usize];
                    let cp = closest_point_on_triangle(query, v0, v1, v2);
                    let d2 = (cp - query).length_squared();
                    if d2 < best_dist_sq {
                        best_dist_sq = d2;
                        best_pt = cp;
                    }
                }
            } else {
                let left = node.start_or_left as usize;
                let right = left + 1;
                let d_left = self.nodes[left].aabb.distance_sq_to_point(query);
                let d_right = self.nodes[right].aabb.distance_sq_to_point(query);
                if stack_ptr + 2 <= stack.len() {
                    // Visit closer child first to prune faster
                    if d_left < d_right {
                        stack[stack_ptr] = right;
                        stack[stack_ptr + 1] = left;
                    } else {
                        stack[stack_ptr] = left;
                        stack[stack_ptr + 1] = right;
                    }
                    stack_ptr += 2;
                }
            }
        }

        if best_dist_sq.is_finite() {
            Some((best_pt, best_dist_sq.sqrt()))
        } else {
            None
        }
    }
}

/// Exact closest point on triangle `(a, b, c)` to point `p` (Ericson, Real-Time Collision Detection).
#[inline]
fn closest_point_on_triangle(p: DVec3, a: DVec3, b: DVec3, c: DVec3) -> DVec3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }

    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }

    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return a + ab * v;
    }

    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }

    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return a + ac * w;
    }

    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return b + (c - b) * w;
    }

    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    a + ab * v + ac * w
}

#[inline]
fn ray_intersects_aabb(origin: DVec3, inv_dir: DVec3, aabb: Aabb, max_t: f64) -> bool {
    let t1 = (aabb.min - origin) * inv_dir;
    let t2 = (aabb.max - origin) * inv_dir;
    let tmin = t1.min(t2);
    let tmax = t1.max(t2);
    let t_enter = tmin.x.max(tmin.y).max(tmin.z).max(0.0);
    let t_exit = tmax.x.min(tmax.y).min(tmax.z).min(max_t);
    t_exit >= t_enter
}

#[inline]
fn moller_trumbore(ray: Ray, v0: DVec3, v1: DVec3, v2: DVec3) -> Option<(f64, DVec3)> {
    const EPS: f64 = 1e-9;
    let e1 = v1 - v0;
    let e2 = v2 - v0;
    let pvec = ray.direction.cross(e2);
    let det = e1.dot(pvec);
    if det.abs() < EPS {
        return None;
    }
    let inv_det = 1.0 / det;
    let tvec = ray.origin - v0;
    let u = tvec.dot(pvec) * inv_det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let qvec = tvec.cross(e1);
    let v = ray.direction.dot(qvec) * inv_det;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(qvec) * inv_det;
    if t > EPS {
        let normal = e1.cross(e2).normalize_or_zero();
        Some((t, normal))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::generate_demo_arch;
    use crate::mesh::ArchKind;

    #[test]
    fn bvh_hits_demo_arch() {
        let mesh = generate_demo_arch(ArchKind::Upper);
        let bvh = MeshBvh::build(&mesh);
        let center = mesh.aabb.center();
        let ray = Ray::new(center + DVec3::new(0.0, 0.0, 100.0), DVec3::NEG_Z);
        let hit = bvh.raycast(&mesh, ray);
        // Demo arch has teeth around the perimeter, so let's cast onto a known tooth at (0, 24, 100)
        let tooth_ray = Ray::new(DVec3::new(0.0, 24.0, 100.0), DVec3::NEG_Z);
        let tooth_hit = bvh.raycast(&mesh, tooth_ray);
        assert!(hit.is_some() || tooth_hit.is_some());
    }
}
