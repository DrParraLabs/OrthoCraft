use std::f64::consts::PI;

use glam::DVec3;

use crate::mesh::{ArchKind, TriangleMesh};

/// Generates a clean procedural dental arch mesh (in mm) for testing and quick demos.
/// Upper arch sits slightly above Z=0; lower arch sits below Z=0 in occlusion.
pub fn generate_demo_arch(kind: ArchKind) -> TriangleMesh {
    let mut positions = Vec::new();
    let mut indices = Vec::new();

    let (z_sign, arch_scale, tooth_count) = match kind {
        ArchKind::Upper => (1.0, 1.0, 14),
        ArchKind::Lower => (-1.0, 0.93, 14),
    };

    // Horseshoe parabolic arch curve: 14 teeth from right 2nd molar to left 2nd molar
    for i in 0..tooth_count {
        let t = (i as f64) / ((tooth_count - 1) as f64) * 2.0 - 1.0; // -1.0 .. +1.0
        let angle = t * (PI * 0.48);
        let x = 28.0 * arch_scale * angle.sin();
        let y = 26.0 * arch_scale * angle.cos() - 6.0;

        // Larger crowns posteriorly, narrower anteriorly
        let is_molar = t.abs() > 0.65;
        let is_canine = (t.abs() - 0.36).abs() < 0.1;
        let rx = if is_molar {
            4.8
        } else if is_canine {
            3.6
        } else {
            3.2
        };
        let ry = if is_molar { 4.6 } else { 3.3 };
        let height = if is_canine { 9.5 } else { 8.2 };

        let z_base = z_sign * 0.4;
        let center = DVec3::new(x, y, z_base + z_sign * (height * 0.5));
        add_rounded_crown(
            &mut positions,
            &mut indices,
            center,
            DVec3::new(rx, ry, height * 0.5),
            angle,
        );
    }

    // Gingival horseshoe base
    add_gingival_rim(&mut positions, &mut indices, arch_scale, z_sign);

    let name = match kind {
        ArchKind::Upper => "Demo_Maxilar_Superior.stl",
        ArchKind::Lower => "Demo_Maxilar_Inferior.stl",
    };

    TriangleMesh::from_indexed(name, positions, indices).expect("valid demo mesh")
}

fn add_rounded_crown(
    positions: &mut Vec<DVec3>,
    indices: &mut Vec<u32>,
    center: DVec3,
    radii: DVec3,
    yaw: f64,
) {
    let rings = 8usize;
    let sectors = 16usize;
    let base_idx = positions.len() as u32;
    let cos_y = yaw.cos();
    let sin_y = yaw.sin();

    for r in 0..=rings {
        let v = (r as f64) / (rings as f64);
        let phi = v * PI;
        let sin_p = phi.sin();
        let cos_p = phi.cos();

        for s in 0..=sectors {
            let u = (s as f64) / (sectors as f64);
            let theta = u * 2.0 * PI;
            // Superellipsoid-like squaring for a more anatomical crown silhouette
            let lx = theta.cos() * sin_p * radii.x;
            let ly = theta.sin() * sin_p * radii.y;
            let lz = cos_p * radii.z;

            let rx = lx * cos_y - ly * sin_y;
            let ry = lx * sin_y + ly * cos_y;
            positions.push(center + DVec3::new(rx, ry, lz));
        }
    }

    let stride = (sectors + 1) as u32;
    for r in 0..rings as u32 {
        for s in 0..sectors as u32 {
            let a = base_idx + r * stride + s;
            let b = a + stride;
            indices.extend_from_slice(&[a, b, a + 1, b, b + 1, a + 1]);
        }
    }
}

fn add_gingival_rim(
    positions: &mut Vec<DVec3>,
    indices: &mut Vec<u32>,
    arch_scale: f64,
    z_sign: f64,
) {
    let segments = 32usize;
    let ring_pts = 10usize;
    let base_idx = positions.len() as u32;
    let tube_r = 5.0 * arch_scale;
    let z_center = z_sign * 7.0;

    for i in 0..=segments {
        let t = (i as f64) / (segments as f64) * 2.0 - 1.0;
        let angle = t * (PI * 0.52);
        let cx = 28.0 * arch_scale * angle.sin();
        let cy = 26.0 * arch_scale * angle.cos() - 6.0;
        let tx = angle.cos();
        let ty = -angle.sin();
        let nx = -ty;
        let ny = tx;

        for j in 0..=ring_pts {
            let phi = (j as f64) / (ring_pts as f64) * 2.0 * PI;
            let off_n = phi.cos() * tube_r;
            let off_z = phi.sin() * (tube_r * 0.75);
            positions.push(DVec3::new(
                cx + nx * off_n,
                cy + ny * off_n,
                z_center + off_z,
            ));
        }
    }

    let stride = (ring_pts + 1) as u32;
    for i in 0..segments as u32 {
        for j in 0..ring_pts as u32 {
            let a = base_idx + i * stride + j;
            let b = a + stride;
            indices.extend_from_slice(&[a, b, a + 1, b, b + 1, a + 1]);
        }
    }
}
