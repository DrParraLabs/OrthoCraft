use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::path::Path;

use glam::DVec3;

use crate::mesh::{MeshError, TriangleMesh};

/// Fast non-cryptographic FxHash-style hasher for 3D vertex coordinate welding
/// (~2-3× faster than SipHash on 700k+ triangle intraoral STL scans).
#[derive(Default)]
struct FastCoordHasher(u64);

impl Hasher for FastCoordHasher {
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
    fn write_u32(&mut self, i: u32) {
        self.0 = (self.0.rotate_left(5) ^ (i as u64)).wrapping_mul(0x517cc1b727220a95);
    }
}

type FastHashMap<K, V> = HashMap<K, V, BuildHasherDefault<FastCoordHasher>>;

/// Loads a binary or ASCII STL file from disk into memory.
pub fn load_stl_from_path(path: &Path) -> Result<TriangleMesh, MeshError> {
    let bytes = std::fs::read(path)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("model.stl")
        .to_string();
    load_stl_from_bytes(&name, &bytes)
}

/// Parses a binary or ASCII STL buffer into an indexed `TriangleMesh`.
pub fn load_stl_from_bytes(name: &str, bytes: &[u8]) -> Result<TriangleMesh, MeshError> {
    if is_binary_stl(bytes) {
        parse_binary_stl(name, bytes)
    } else {
        parse_ascii_stl(name, bytes)
    }
}

fn is_binary_stl(bytes: &[u8]) -> bool {
    if bytes.len() < 84 {
        return false;
    }
    let tri_count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
    let expected_len = 84usize.saturating_add(tri_count.saturating_mul(50));
    if expected_len == bytes.len() {
        return true;
    }
    // Fallback: if it doesn't look like ASCII "solid ... facet", treat as binary if >= 84
    let prefix = std::str::from_utf8(&bytes[..bytes.len().min(256)]).unwrap_or("");
    !prefix.trim_start().starts_with("solid")
}

#[inline]
fn quantize_f32_bits(v: [f32; 3]) -> [u32; 3] {
    // Normalize -0.0 to +0.0 so identical vertices weld cleanly
    let norm = |x: f32| {
        if x == 0.0 {
            0.0f32.to_bits()
        } else {
            x.to_bits()
        }
    };
    [norm(v[0]), norm(v[1]), norm(v[2])]
}

struct VertexBuilder {
    positions: Vec<DVec3>,
    indices: Vec<u32>,
    dedup: FastHashMap<[u32; 3], u32>,
}

impl VertexBuilder {
    fn with_capacity(tri_hint: usize) -> Self {
        Self {
            positions: Vec::with_capacity(tri_hint / 2),
            indices: Vec::with_capacity(tri_hint * 3),
            dedup: FastHashMap::with_capacity_and_hasher(
                tri_hint / 2,
                BuildHasherDefault::default(),
            ),
        }
    }

    #[inline]
    fn push_vertex(&mut self, v: [f32; 3]) {
        let key = quantize_f32_bits(v);
        let idx = *self.dedup.entry(key).or_insert_with(|| {
            let next = self.positions.len() as u32;
            self.positions
                .push(DVec3::new(v[0] as f64, v[1] as f64, v[2] as f64));
            next
        });
        self.indices.push(idx);
    }
}

fn parse_binary_stl(name: &str, bytes: &[u8]) -> Result<TriangleMesh, MeshError> {
    if bytes.len() < 84 {
        return Err(MeshError::InvalidStl("Binary STL header too short".into()));
    }
    let tri_count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
    let max_possible = (bytes.len() - 84) / 50;
    let count = tri_count.min(max_possible);
    if count == 0 {
        return Err(MeshError::EmptyMesh);
    }

    let mut builder = VertexBuilder::with_capacity(count);
    let mut offset = 84;
    for _ in 0..count {
        // Skip 12-byte facet normal; we compute smooth vertex normals from geometry
        let v1 = read_f32_vec3(&bytes[offset + 12..offset + 24]);
        let v2 = read_f32_vec3(&bytes[offset + 24..offset + 36]);
        let v3 = read_f32_vec3(&bytes[offset + 36..offset + 48]);
        builder.push_vertex(v1);
        builder.push_vertex(v2);
        builder.push_vertex(v3);
        offset += 50;
    }

    TriangleMesh::from_indexed(name, builder.positions, builder.indices)
}

#[inline]
fn read_f32_vec3(slice: &[u8]) -> [f32; 3] {
    [
        f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]),
        f32::from_le_bytes([slice[4], slice[5], slice[6], slice[7]]),
        f32::from_le_bytes([slice[8], slice[9], slice[10], slice[11]]),
    ]
}

fn parse_ascii_stl(name: &str, bytes: &[u8]) -> Result<TriangleMesh, MeshError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| MeshError::InvalidStl("ASCII STL is not valid UTF-8".into()))?;

    let mut builder = VertexBuilder::with_capacity(1024);
    let mut tri_verts = Vec::with_capacity(3);

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("vertex") {
            let mut coords = rest
                .split_whitespace()
                .filter_map(|s| s.parse::<f32>().ok());
            if let (Some(x), Some(y), Some(z)) = (coords.next(), coords.next(), coords.next()) {
                tri_verts.push([x, y, z]);
                if tri_verts.len() == 3 {
                    builder.push_vertex(tri_verts[0]);
                    builder.push_vertex(tri_verts[1]);
                    builder.push_vertex(tri_verts[2]);
                    tri_verts.clear();
                }
            }
        }
    }

    if builder.indices.is_empty() {
        return Err(MeshError::EmptyMesh);
    }

    TriangleMesh::from_indexed(name, builder.positions, builder.indices)
}

/// Serializes a `TriangleMesh` into standard binary STL bytes (80-byte header + u32 triangle count
/// + 50 bytes per triangle with computed facet normals).
pub fn write_binary_stl_bytes(mesh: &TriangleMesh) -> Vec<u8> {
    let tri_count = mesh.triangle_count();
    let mut out = Vec::with_capacity(84 + tri_count * 50);

    let mut header = [0u8; 80];
    let tag = b"OrthoCraft Binary STL (f64 geometry)";
    let copy_len = tag.len().min(80);
    header[..copy_len].copy_from_slice(&tag[..copy_len]);
    out.extend_from_slice(&header);
    out.extend_from_slice(&(tri_count as u32).to_le_bytes());

    for tri in mesh.indices.as_chunks::<3>().0 {
        let a = mesh.positions[tri[0] as usize];
        let b = mesh.positions[tri[1] as usize];
        let c = mesh.positions[tri[2] as usize];
        let n = (b - a).cross(c - a).normalize_or_zero();

        for v in [n, a, b, c] {
            out.extend_from_slice(&(v.x as f32).to_le_bytes());
            out.extend_from_slice(&(v.y as f32).to_le_bytes());
            out.extend_from_slice(&(v.z as f32).to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }

    out
}

/// Writes a `TriangleMesh` to disk as a standard binary `.stl` file.
pub fn save_binary_stl(mesh: &TriangleMesh, path: &Path) -> Result<(), MeshError> {
    let bytes = write_binary_stl_bytes(mesh);
    std::fs::write(path, bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ascii_stl_triangle() {
        let ascii = b"\
solid test
  facet normal 0 0 1
    outer loop
      vertex 0 0 0
      vertex 10 0 0
      vertex 0 10 0
    endloop
  endfacet
endsolid test
";
        let mesh = load_stl_from_bytes("tri.stl", ascii).expect("valid ASCII STL");
        assert_eq!(mesh.triangle_count(), 1);
        assert_eq!(mesh.vertex_count(), 3);
        assert!((mesh.aabb.max.x - 10.0).abs() < 1e-6);
    }

    #[test]
    fn parses_binary_stl_even_with_solid_header() {
        let mut buf = vec![0u8; 84 + 50];
        buf[..5].copy_from_slice(b"solid");
        buf[80..84].copy_from_slice(&1u32.to_le_bytes());
        // v1 = (0,0,0), v2 = (5,0,0), v3 = (0,5,0)
        buf[84 + 24..84 + 28].copy_from_slice(&5.0f32.to_le_bytes());
        buf[84 + 40..84 + 44].copy_from_slice(&5.0f32.to_le_bytes());

        let mesh = load_stl_from_bytes("bin.stl", &buf).expect("valid binary STL");
        assert_eq!(mesh.triangle_count(), 1);
        assert!((mesh.aabb.max.y - 5.0).abs() < 1e-6);
    }

    #[test]
    fn binary_stl_write_and_read_roundtrip() {
        let orig = TriangleMesh::from_indexed(
            "quad",
            vec![
                DVec3::new(0.0, 0.0, 0.0),
                DVec3::new(10.0, 0.0, 0.0),
                DVec3::new(10.0, 5.0, 0.0),
                DVec3::new(0.0, 5.0, 0.0),
            ],
            vec![0, 1, 2, 0, 2, 3],
        )
        .unwrap();
        let bytes = write_binary_stl_bytes(&orig);
        assert_eq!(bytes.len(), 84 + 2 * 50);
        let reloaded = load_stl_from_bytes("quad.stl", &bytes).unwrap();
        assert_eq!(reloaded.triangle_count(), 2);
        assert_eq!(reloaded.vertex_count(), 4);
        assert!((reloaded.aabb.max.x - 10.0).abs() < 1e-5);
        assert!((reloaded.aabb.max.y - 5.0).abs() < 1e-5);
    }
}
