use glam::DVec3;
use thiserror::Error;

/// Anatomical arch designation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArchKind {
    Upper,
    Lower,
}

impl ArchKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Upper => "Maxilar Superior",
            Self::Lower => "Maxilar Inferior",
        }
    }
}

/// Errors produced when loading or processing meshes.
#[derive(Debug, Error)]
pub enum MeshError {
    #[error("I/O error reading mesh: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid or corrupted STL file: {0}")]
    InvalidStl(String),
    #[error("Invalid or corrupted mesh format: {0}")]
    InvalidFormat(String),
    #[error("Mesh contains no triangles")]
    EmptyMesh,
}

/// Axis-aligned bounding box in double precision (millimeters).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: DVec3,
    pub max: DVec3,
}

impl Aabb {
    pub const EMPTY: Self = Self {
        min: DVec3::splat(f64::INFINITY),
        max: DVec3::splat(f64::NEG_INFINITY),
    };

    #[inline]
    pub fn expand_point(&mut self, p: DVec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    #[inline]
    pub fn union(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    #[inline]
    pub fn center(self) -> DVec3 {
        (self.min + self.max) * 0.5
    }

    #[inline]
    pub fn size(self) -> DVec3 {
        self.max - self.min
    }

    #[inline]
    pub fn radius(self) -> f64 {
        (self.size() * 0.5).length()
    }

    #[inline]
    pub fn is_valid(self) -> bool {
        self.min.x.is_finite()
            && self.min.y.is_finite()
            && self.min.z.is_finite()
            && self.max.x.is_finite()
            && self.max.y.is_finite()
            && self.max.z.is_finite()
    }

    #[inline]
    pub fn distance_sq_to_point(self, p: DVec3) -> f64 {
        let clamped = p.clamp(self.min, self.max);
        (p - clamped).length_squared()
    }
}

/// Indexed triangle mesh in double precision (coordinates in millimeters).
#[derive(Debug, Clone)]
pub struct TriangleMesh {
    pub name: String,
    pub positions: Vec<DVec3>,
    pub normals: Vec<DVec3>,
    pub indices: Vec<u32>,
    /// Optional per-vertex sRGB colors (`0.0..=1.0`) preserved from color intraoral scans (`.ply`/`.obj`).
    pub vertex_colors: Option<Vec<[f32; 3]>>,
    pub aabb: Aabb,
}

impl TriangleMesh {
    /// Builds a `TriangleMesh`, computing area-weighted smooth vertex normals and AABB.
    pub fn from_indexed(
        name: impl Into<String>,
        positions: Vec<DVec3>,
        indices: Vec<u32>,
    ) -> Result<Self, MeshError> {
        if indices.len() < 3 || !indices.len().is_multiple_of(3) {
            return Err(MeshError::EmptyMesh);
        }

        let mut aabb = Aabb::EMPTY;
        for &p in &positions {
            aabb.expand_point(p);
        }

        let mut normals = vec![DVec3::ZERO; positions.len()];
        for &[i0, i1, i2] in indices.as_chunks::<3>().0 {
            let (i0, i1, i2) = (i0 as usize, i1 as usize, i2 as usize);
            if i0 >= positions.len() || i1 >= positions.len() || i2 >= positions.len() {
                return Err(MeshError::InvalidFormat(
                    "Triangle vertex index out of bounds".into(),
                ));
            }
            let v0 = positions[i0];
            let v1 = positions[i1];
            let v2 = positions[i2];
            // Area-weighted face normal (cross product without normalizing)
            let face_n = (v1 - v0).cross(v2 - v0);
            normals[i0] += face_n;
            normals[i1] += face_n;
            normals[i2] += face_n;
        }

        for n in &mut normals {
            let len = n.length();
            if len > 1e-12 {
                *n /= len;
            } else {
                *n = DVec3::Z;
            }
        }

        Ok(Self {
            name: name.into(),
            positions,
            normals,
            indices,
            vertex_colors: None,
            aabb,
        })
    }

    /// Attaches per-vertex RGB colors (`0.0..=1.0`) if the count matches `positions.len()`.
    pub fn with_vertex_colors(mut self, colors: Vec<[f32; 3]>) -> Self {
        if colors.len() == self.positions.len() {
            self.vertex_colors = Some(colors);
        }
        self
    }

    #[inline]
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    #[inline]
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Applies a rigid 3D transform (`DMat4`) to all positions, normals, and recomputes AABB.
    pub fn transform_in_place(&mut self, mat: glam::DMat4) {
        let mut aabb = Aabb::EMPTY;
        for p in &mut self.positions {
            *p = mat.transform_point3(*p);
            aabb.expand_point(*p);
        }
        for n in &mut self.normals {
            *n = mat.transform_vector3(*n).normalize_or_zero();
        }
        self.aabb = aabb;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_indexed_rejects_out_of_bounds_index() {
        let res = TriangleMesh::from_indexed(
            "bad",
            vec![DVec3::ZERO, DVec3::X, DVec3::Y],
            vec![0, 1, 99],
        );
        assert!(matches!(res, Err(MeshError::InvalidFormat(_))));
    }
}
