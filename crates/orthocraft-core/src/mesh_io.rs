//! Pure-Rust multi-format intraoral mesh loader (`.stl`, `.ply`, `.obj`) with optional
//! per-vertex RGB color support for natural intraoral scanner colors (zero extra dependencies).

use std::path::Path;

use glam::DVec3;

use crate::mesh::{MeshError, TriangleMesh};
use crate::stl::load_stl_from_bytes;

/// Loads an intraoral mesh from `path`, detecting `.ply`, `.obj`, or `.stl` by extension or magic bytes.
pub fn load_mesh_from_path(path: &Path) -> Result<TriangleMesh, MeshError> {
    let bytes = std::fs::read(path)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("model.stl");
    load_mesh_from_bytes(name, &bytes)
}

/// Loads an intraoral mesh from raw bytes, detecting `.ply`, `.obj`, or `.stl` by file name extension
/// or content header. Preserves per-vertex RGB colors when present (`.ply` and colored `.obj`).
pub fn load_mesh_from_bytes(name: &str, bytes: &[u8]) -> Result<TriangleMesh, MeshError> {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());

    if matches!(ext.as_deref(), Some("ply"))
        || bytes.starts_with(b"ply\n")
        || bytes.starts_with(b"ply\r\n")
    {
        return load_ply_from_bytes(name, bytes);
    }
    if matches!(ext.as_deref(), Some("obj")) || looks_like_obj_bytes(bytes) {
        return load_obj_from_bytes(name, bytes);
    }
    load_stl_from_bytes(name, bytes)
}

/// Detects Wavefront `.obj` payloads even when stored without extension (e.g. encrypted `.enc`
/// blobs restored from the patient vault).
fn looks_like_obj_bytes(bytes: &[u8]) -> bool {
    let sample_len = bytes.len().min(8192);
    let mut end = sample_len;
    while end > 0 && std::str::from_utf8(&bytes[..end]).is_err() {
        end -= 1;
    }
    let Ok(prefix) = std::str::from_utf8(&bytes[..end]) else {
        return false;
    };
    let trimmed_start = prefix.trim_start();
    if trimmed_start.len() >= 6
        && trimmed_start[..5].eq_ignore_ascii_case("solid")
        && trimmed_start.as_bytes()[5].is_ascii_whitespace()
        && trimmed_start.contains("facet")
    {
        return false;
    }
    for raw_line in prefix.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with("mtllib ") || line.starts_with("usemtl ") {
            return true;
        }
        if let Some(rest) = line.strip_prefix("v ") {
            let mut it = rest.split_whitespace();
            if let (Some(x), Some(y), Some(z)) = (it.next(), it.next(), it.next())
                && x.parse::<f64>().is_ok()
                && y.parse::<f64>().is_ok()
                && z.parse::<f64>().is_ok()
            {
                return true;
            }
        }
        if line.starts_with("vn ") || line.starts_with("vt ") || line.starts_with("f ") {
            return true;
        }
    }
    false
}

/// Parses a Wavefront `.obj` mesh (supports `v x y z [r g b]`, `f v`, `v/vt`, `v//vn`, `v/vt/vn`,
/// negative indices, and fan-triangulation of quads/n-gons).
pub fn load_obj_from_bytes(name: &str, bytes: &[u8]) -> Result<TriangleMesh, MeshError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|e| MeshError::InvalidFormat(format!("OBJ inválido (UTF-8): {e}")))?;

    let mut positions: Vec<DVec3> = Vec::new();
    let mut colors: Vec<[f32; 3]> = Vec::new();
    let mut any_color = false;
    let mut max_color_val = 0.0_f32;
    let mut indices: Vec<u32> = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("v") => {
                let (Some(xs), Some(ys), Some(zs)) = (parts.next(), parts.next(), parts.next())
                else {
                    continue;
                };
                let (Ok(x), Ok(y), Ok(z)) =
                    (xs.parse::<f64>(), ys.parse::<f64>(), zs.parse::<f64>())
                else {
                    continue;
                };
                positions.push(DVec3::new(x, y, z));
                if let (Some(rs), Some(gs), Some(bs)) = (parts.next(), parts.next(), parts.next())
                    && let (Ok(r), Ok(g), Ok(b)) =
                        (rs.parse::<f32>(), gs.parse::<f32>(), bs.parse::<f32>())
                {
                    if !any_color {
                        colors.resize(positions.len() - 1, [0.86, 0.84, 0.79]);
                        any_color = true;
                    }
                    max_color_val = max_color_val.max(r).max(g).max(b);
                    colors.push([r, g, b]);
                } else if any_color {
                    colors.push([0.86, 0.84, 0.79]);
                }
            }
            Some("f") => {
                let mut face_idx: Vec<u32> = Vec::new();
                for tok in parts {
                    let v_str = tok.split('/').next().unwrap_or("");
                    if let Ok(raw) = v_str.parse::<isize>() {
                        let resolved = if raw > 0 {
                            raw - 1
                        } else if raw < 0 {
                            positions.len() as isize + raw
                        } else {
                            continue;
                        };
                        if resolved >= 0 && (resolved as usize) < positions.len() {
                            face_idx.push(resolved as u32);
                        }
                    }
                }
                if face_idx.len() >= 3 {
                    for i in 1..(face_idx.len() - 1) {
                        indices.extend_from_slice(&[face_idx[0], face_idx[i], face_idx[i + 1]]);
                    }
                }
            }
            _ => {}
        }
    }

    let mut mesh = TriangleMesh::from_indexed(name, positions, indices)?;
    if any_color && colors.len() == mesh.positions.len() {
        let scale = if max_color_val > 1.001 {
            1.0 / 255.0
        } else {
            1.0
        };
        for c in &mut colors {
            c[0] = (c[0] * scale).clamp(0.0, 1.0);
            c[1] = (c[1] * scale).clamp(0.0, 1.0);
            c[2] = (c[2] * scale).clamp(0.0, 1.0);
        }
        mesh = mesh.with_vertex_colors(colors);
    }
    Ok(mesh)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlyFormat {
    Ascii,
    BinaryLittleEndian,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlyScalar {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl PlyScalar {
    fn from_name(s: &str) -> Option<Self> {
        match s {
            "char" | "int8" => Some(Self::I8),
            "uchar" | "uint8" => Some(Self::U8),
            "short" | "int16" => Some(Self::I16),
            "ushort" | "uint16" => Some(Self::U16),
            "int" | "int32" => Some(Self::I32),
            "uint" | "uint32" => Some(Self::U32),
            "float" | "float32" => Some(Self::F32),
            "double" | "float64" => Some(Self::F64),
            _ => None,
        }
    }

    fn byte_len(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::F64 => 8,
        }
    }

    fn read_le_f64(self, bytes: &[u8], off: usize) -> Result<(f64, usize), MeshError> {
        let end = off + self.byte_len();
        let slice = bytes
            .get(off..end)
            .ok_or_else(|| MeshError::InvalidFormat("PLY truncado al leer vértices".into()))?;
        let v = match self {
            Self::I8 => slice[0] as i8 as f64,
            Self::U8 => slice[0] as f64,
            Self::I16 => i16::from_le_bytes(slice.try_into().unwrap()) as f64,
            Self::U16 => u16::from_le_bytes(slice.try_into().unwrap()) as f64,
            Self::I32 => i32::from_le_bytes(slice.try_into().unwrap()) as f64,
            Self::U32 => u32::from_le_bytes(slice.try_into().unwrap()) as f64,
            Self::F32 => f32::from_le_bytes(slice.try_into().unwrap()) as f64,
            Self::F64 => f64::from_le_bytes(slice.try_into().unwrap()),
        };
        Ok((v, end))
    }

    fn is_float(self) -> bool {
        matches!(self, Self::F32 | Self::F64)
    }
}

#[derive(Debug, Clone)]
enum PlyProp {
    Scalar {
        ty: PlyScalar,
        name: String,
    },
    List {
        count_ty: PlyScalar,
        item_ty: PlyScalar,
    },
}

/// Parses a Polygon File Format (`.ply`) mesh in ASCII or `binary_little_endian` format,
/// preserving per-vertex RGB colors when present (`red/green/blue` or `r/g/b`).
pub fn load_ply_from_bytes(name: &str, bytes: &[u8]) -> Result<TriangleMesh, MeshError> {
    let header_end = find_ply_header_end(bytes)
        .ok_or_else(|| MeshError::InvalidFormat("No se encontró `end_header` en el PLY".into()))?;
    let header = std::str::from_utf8(&bytes[..header_end.0])
        .map_err(|e| MeshError::InvalidFormat(format!("Cabecera PLY inválida: {e}")))?;
    let body = &bytes[header_end.1..];

    let mut format: Option<PlyFormat> = None;
    let mut vertex_count = 0usize;
    let mut face_count = 0usize;
    let mut current_elem = "";
    let mut vertex_props: Vec<PlyProp> = Vec::new();
    let mut face_props: Vec<PlyProp> = Vec::new();

    for raw_line in header.lines() {
        let line = raw_line.trim();
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.is_empty() {
            continue;
        }
        match parts[0] {
            "format" if parts.len() >= 2 => {
                format = match parts[1] {
                    "ascii" => Some(PlyFormat::Ascii),
                    "binary_little_endian" => Some(PlyFormat::BinaryLittleEndian),
                    other => {
                        return Err(MeshError::InvalidFormat(format!(
                            "Formato PLY no soportado: {other}"
                        )));
                    }
                };
            }
            "element" if parts.len() >= 3 => {
                current_elem = parts[1];
                let cnt = parts[2].parse::<usize>().map_err(|_| {
                    MeshError::InvalidFormat("Conteo de elemento PLY inválido".into())
                })?;
                if current_elem == "vertex" {
                    vertex_count = cnt;
                } else if current_elem == "face" {
                    face_count = cnt;
                }
            }
            "property" if parts.len() >= 3 => {
                let prop = if parts[1] == "list" && parts.len() >= 5 {
                    let count_ty = PlyScalar::from_name(parts[2]).ok_or_else(|| {
                        MeshError::InvalidFormat(format!(
                            "Tipo de lista PLY inválido: {}",
                            parts[2]
                        ))
                    })?;
                    let item_ty = PlyScalar::from_name(parts[3]).ok_or_else(|| {
                        MeshError::InvalidFormat(format!(
                            "Tipo de elemento PLY inválido: {}",
                            parts[3]
                        ))
                    })?;
                    PlyProp::List { count_ty, item_ty }
                } else {
                    let ty = PlyScalar::from_name(parts[1]).ok_or_else(|| {
                        MeshError::InvalidFormat(format!(
                            "Tipo de propiedad PLY inválido: {}",
                            parts[1]
                        ))
                    })?;
                    PlyProp::Scalar {
                        ty,
                        name: parts[2].to_ascii_lowercase(),
                    }
                };
                if current_elem == "vertex" {
                    vertex_props.push(prop);
                } else if current_elem == "face" {
                    face_props.push(prop);
                }
            }
            _ => {}
        }
    }

    let format =
        format.ok_or_else(|| MeshError::InvalidFormat("Falta `format` en cabecera PLY".into()))?;
    if vertex_count == 0 || face_count == 0 {
        return Err(MeshError::EmptyMesh);
    }
    if vertex_count > 25_000_000 || face_count > 50_000_000 {
        return Err(MeshError::InvalidFormat(
            "Cabecera PLY con conteo de vértices/caras fuera de rango".into(),
        ));
    }

    let mut has_rgb = false;
    let mut color_is_float = false;

    for prop in &vertex_props {
        if let PlyProp::Scalar { ty, name } = prop
            && matches!(name.as_str(), "red" | "r")
        {
            has_rgb = true;
            color_is_float = ty.is_float();
        }
    }

    let cap_v = vertex_count.min(bytes.len() / 12 + 1024);
    let mut positions = Vec::with_capacity(cap_v);
    let mut colors: Vec<[f32; 3]> = if has_rgb {
        Vec::with_capacity(cap_v)
    } else {
        Vec::new()
    };
    let mut indices = Vec::with_capacity(face_count.min(bytes.len() / 6 + 1024) * 3);

    let mut max_col = 0.0_f32;
    match format {
        PlyFormat::Ascii => {
            let text = std::str::from_utf8(body)
                .map_err(|e| MeshError::InvalidFormat(format!("Cuerpo ASCII PLY inválido: {e}")))?;
            let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
            for _ in 0..vertex_count {
                let line = lines.next().ok_or_else(|| {
                    MeshError::InvalidFormat("Faltan vértices en PLY ASCII".into())
                })?;
                let vals: Vec<&str> = line.split_whitespace().collect();
                let (mut x, mut y, mut z) = (0.0, 0.0, 0.0);
                let (mut r, mut g, mut b) = (0.86_f32, 0.84_f32, 0.79_f32);
                for (pi, prop) in vertex_props.iter().enumerate() {
                    if let PlyProp::Scalar { name, .. } = prop
                        && let Some(tok) = vals.get(pi)
                        && let Ok(v) = tok.parse::<f64>()
                    {
                        match name.as_str() {
                            "x" => x = v,
                            "y" => y = v,
                            "z" => z = v,
                            "red" | "r" => r = v as f32,
                            "green" | "g" => g = v as f32,
                            "blue" | "b" => b = v as f32,
                            _ => {}
                        }
                    }
                }
                positions.push(DVec3::new(x, y, z));
                if has_rgb {
                    max_col = max_col.max(r).max(g).max(b);
                    colors.push([r, g, b]);
                }
            }
            for _ in 0..face_count {
                let Some(line) = lines.next() else {
                    break;
                };
                let vals: Vec<&str> = line.split_whitespace().collect();
                if vals.len() < 4 {
                    continue;
                }
                let Ok(n) = vals[0].parse::<usize>() else {
                    continue;
                };
                if n < 3 || vals.len() < 1 + n {
                    continue;
                }
                let mut fidx = Vec::with_capacity(n);
                for tok in &vals[1..=n] {
                    if let Ok(vi) = tok.parse::<u32>()
                        && (vi as usize) < vertex_count
                    {
                        fidx.push(vi);
                    }
                }
                for i in 1..(fidx.len().saturating_sub(1)) {
                    indices.extend_from_slice(&[fidx[0], fidx[i], fidx[i + 1]]);
                }
            }
        }
        PlyFormat::BinaryLittleEndian => {
            let mut off = 0usize;
            for _ in 0..vertex_count {
                let (mut x, mut y, mut z) = (0.0, 0.0, 0.0);
                let (mut r, mut g, mut b) = (0.86_f32, 0.84_f32, 0.79_f32);
                for prop in &vertex_props {
                    match prop {
                        PlyProp::Scalar { ty, name } => {
                            let (v, next) = ty.read_le_f64(body, off)?;
                            off = next;
                            match name.as_str() {
                                "x" => x = v,
                                "y" => y = v,
                                "z" => z = v,
                                "red" | "r" => r = v as f32,
                                "green" | "g" => g = v as f32,
                                "blue" | "b" => b = v as f32,
                                _ => {}
                            }
                        }
                        PlyProp::List { count_ty, item_ty } => {
                            let (cnt, next) = count_ty.read_le_f64(body, off)?;
                            let skip = (cnt.max(0.0) as usize)
                                .checked_mul(item_ty.byte_len())
                                .and_then(|n| next.checked_add(n))
                                .filter(|&end| end <= body.len())
                                .ok_or_else(|| {
                                    MeshError::InvalidFormat(
                                        "PLY binario truncado o corrupto".into(),
                                    )
                                })?;
                            off = skip;
                        }
                    }
                }
                positions.push(DVec3::new(x, y, z));
                if has_rgb {
                    max_col = max_col.max(r).max(g).max(b);
                    colors.push([r, g, b]);
                }
            }
            for _ in 0..face_count {
                if off >= body.len() {
                    break;
                }
                for prop in &face_props {
                    match prop {
                        PlyProp::List { count_ty, item_ty } => {
                            let (cnt_f, next) = count_ty.read_le_f64(body, off)?;
                            off = next;
                            let n = cnt_f.max(0.0) as usize;
                            let mut fidx = Vec::with_capacity(n);
                            for _ in 0..n {
                                let (vi, n2) = item_ty.read_le_f64(body, off)?;
                                off = n2;
                                let u = vi as u32;
                                if (u as usize) < vertex_count {
                                    fidx.push(u);
                                }
                            }
                            for i in 1..(fidx.len().saturating_sub(1)) {
                                indices.extend_from_slice(&[fidx[0], fidx[i], fidx[i + 1]]);
                            }
                        }
                        PlyProp::Scalar { ty, .. } => {
                            off = off
                                .checked_add(ty.byte_len())
                                .filter(|&end| end <= body.len())
                                .ok_or_else(|| {
                                    MeshError::InvalidFormat(
                                        "PLY binario truncado o corrupto".into(),
                                    )
                                })?;
                        }
                    }
                }
            }
        }
    }

    let mut mesh = TriangleMesh::from_indexed(name, positions, indices)?;
    if has_rgb && colors.len() == mesh.positions.len() {
        let scale = if !color_is_float || max_col > 1.001 {
            1.0 / 255.0
        } else {
            1.0
        };
        for c in &mut colors {
            c[0] = (c[0] * scale).clamp(0.0, 1.0);
            c[1] = (c[1] * scale).clamp(0.0, 1.0);
            c[2] = (c[2] * scale).clamp(0.0, 1.0);
        }
        mesh = mesh.with_vertex_colors(colors);
    }
    Ok(mesh)
}

fn find_ply_header_end(bytes: &[u8]) -> Option<(usize, usize)> {
    let needle = b"end_header";
    let search_len = bytes.len().min(65_536);
    for i in 0..search_len.saturating_sub(needle.len()) {
        if &bytes[i..i + needle.len()] == needle {
            let mut body_start = i + needle.len();
            if body_start < bytes.len() && bytes[body_start] == b'\r' {
                body_start += 1;
            }
            if body_start < bytes.len() && bytes[body_start] == b'\n' {
                body_start += 1;
            }
            return Some((i + needle.len(), body_start));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ascii_ply_with_rgb_colors() {
        let ply = "\
ply
format ascii 1.0
element vertex 3
property float x
property float y
property float z
property uchar red
property uchar green
property uchar blue
element face 1
property list uchar int vertex_indices
end_header
0 0 0 255 0 0
1 0 0 0 255 0
0 1 0 0 0 255
3 0 1 2
";
        let mesh = load_mesh_from_bytes("scan.ply", ply.as_bytes()).expect("ascii ply");
        assert_eq!(mesh.vertex_count(), 3);
        assert_eq!(mesh.triangle_count(), 1);
        let cols = mesh.vertex_colors.expect("vertex colors");
        assert!((cols[0][0] - 1.0).abs() < 1e-4);
        assert!((cols[1][1] - 1.0).abs() < 1e-4);
        assert!((cols[2][2] - 1.0).abs() < 1e-4);
    }

    #[test]
    fn parses_binary_little_endian_ply_with_colors() {
        let header = "\
ply
format binary_little_endian 1.0
element vertex 3
property float x
property float y
property float z
property uchar red
property uchar green
property uchar blue
element face 1
property list uchar uint vertex_indices
end_header
";
        let mut buf = header.as_bytes().to_vec();
        for (p, c) in [
            ([0.0_f32, 0.0, 0.0], [200u8, 100, 50]),
            ([1.0_f32, 0.0, 0.0], [100u8, 200, 50]),
            ([0.0_f32, 1.0, 0.0], [50u8, 100, 200]),
        ] {
            for f in p {
                buf.extend_from_slice(&f.to_le_bytes());
            }
            buf.extend_from_slice(&c);
        }
        buf.push(3u8);
        for vi in [0u32, 1, 2] {
            buf.extend_from_slice(&vi.to_le_bytes());
        }
        let mesh = load_mesh_from_bytes("scan_bin.ply", &buf).expect("binary ply");
        assert_eq!(mesh.triangle_count(), 1);
        assert!(mesh.vertex_colors.is_some());
    }

    #[test]
    fn parses_obj_with_optional_rgb_and_quads() {
        let obj = "\
# test quad
v 0 0 0 1 0 0
v 1 0 0 0 1 0
v 1 1 0 0 0 1
v 0 1 0 1 1 1
f 1/1/1 2/2/1 3/3/1 4/4/1
";
        let mesh = load_mesh_from_bytes("scan.obj", obj.as_bytes()).expect("obj");
        assert_eq!(mesh.vertex_count(), 4);
        assert_eq!(mesh.triangle_count(), 2);
        let cols = mesh.vertex_colors.expect("obj colors");
        assert!((cols[0][0] - 1.0).abs() < 1e-4);
    }

    #[test]
    fn detects_obj_without_extension_for_encrypted_vault_blobs() {
        let obj = "\
# colored obj stored as .enc
v 0 0 0 255 0 0
v 1 0 0 0 255 0
v 0 1 0 0 0 255
f 1 2 3
";
        let mesh = load_mesh_from_bytes("deadbeef1234.enc", obj.as_bytes()).expect("obj from enc");
        assert_eq!(mesh.vertex_count(), 3);
        assert_eq!(mesh.triangle_count(), 1);
        let cols = mesh.vertex_colors.expect("vertex colors preserved");
        assert!((cols[0][0] - 1.0).abs() < 1e-4);
        assert!((cols[1][1] - 1.0).abs() < 1e-4);
        assert!((cols[2][2] - 1.0).abs() < 1e-4);
    }

    #[test]
    fn rejects_corrupt_ply_header_counts_without_panicking() {
        let bad = "\
ply
format binary_little_endian 1.0
element vertex 999999999
property float x
property float y
property float z
element face 1
property list uchar int vertex_indices
end_header
";
        let res = load_mesh_from_bytes("corrupt.ply", bad.as_bytes());
        assert!(res.is_err());
    }
}
