use std::path::Path;
use std::sync::{Mutex, OnceLock};

use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;

use crate::mesh::{ArchKind, TriangleMesh};
use crate::segmentation::{
    LABEL_GINGIVA, MeshSegmentation, propagate_and_smooth_labels, sample_mesh_for_segmentation,
};

static ORT_ENV: OnceLock<Environment> = OnceLock::new();
static ORT_INIT_LOCK: Mutex<()> = Mutex::new(());

/// Returns the process-wide ONNX Runtime `Environment` singleton.
/// `ort` only allows one environment per process, so all ONNX models (iMeshSegNet Upper/Lower,
/// CEPHA29, etc.) must share this instance safely across threads.
pub fn shared_ort_env() -> Result<&'static Environment, String> {
    if let Some(env) = ORT_ENV.get() {
        return Ok(env);
    }
    let _guard = ORT_INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(env) = ORT_ENV.get() {
        return Ok(env);
    }
    let env = ort::init()
        .with_name("OrthoCraft")
        .build()
        .map_err(|e| format!("Error inicializando ORT: {e}"))?;
    Ok(ORT_ENV.get_or_init(|| env))
}

/// Runs a user-supplied MeshSegNet-compatible `.onnx` model (`[1, 15, N]` -> `[1, C, N]` or `[1, N, C]`)
/// locally via ONNX Runtime (`ort`), then propagates & smooths FDI labels onto the full STL mesh.
pub fn segment_mesh_onnx(
    model_path: &Path,
    mesh: &TriangleMesh,
    kind: ArchKind,
    target_faces: usize,
) -> Result<MeshSegmentation, String> {
    let sampled = sample_mesh_for_segmentation(mesh, target_faces);
    let n = sampled.centroids.len();

    let env = shared_ort_env()?;

    let mut session = Session::builder(env)
        .map_err(|e| e.to_string())?
        .with_intra_threads(4)
        .map_err(|e| e.to_string())?
        .commit_from_file(model_path)
        .map_err(|e| format!("No se pudo cargar el modelo ONNX: {e}"))?;

    let input_tensor = Tensor::from_array(([1usize, 15, n], sampled.features_15_n))
        .map_err(|e| format!("Error creando tensor de malla: {e}"))?;

    let outputs = session
        .run(ort::inputs![input_tensor])
        .map_err(|e| format!("Error en inferencia ONNX: {e}"))?;

    let (shape, logits) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("Error leyendo salida ONNX: {e}"))?;

    let dims: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
    if dims.len() != 3 {
        return Err(format!(
            "Se esperaba salida 3D [1, C, N] o [1, N, C], llegó {dims:?}"
        ));
    }

    let (classes_first, num_classes) = if dims[2] == n {
        (true, dims[1])
    } else if dims[1] == n {
        (false, dims[2])
    } else {
        return Err(format!(
            "La salida {dims:?} no coincide con N={n} caras muestreadas"
        ));
    };

    let mut sampled_labels = vec![LABEL_GINGIVA; n];
    let mut conf_sums: std::collections::HashMap<u8, (f64, usize)> =
        std::collections::HashMap::new();
    for (i, out_lbl) in sampled_labels.iter_mut().enumerate() {
        let mut best_c = 0usize;
        let mut best_v = f32::NEG_INFINITY;
        for c in 0..num_classes {
            let idx = if classes_first {
                c * n + i
            } else {
                i * num_classes + c
            };
            let v = logits.get(idx).copied().unwrap_or(f32::NEG_INFINITY);
            if v > best_v {
                best_v = v;
                best_c = c;
            }
        }
        // Softmax probability of the winning class using numerically stable max shift.
        let mut sum_exp = 0.0f64;
        if best_v.is_finite() {
            for c in 0..num_classes {
                let idx = if classes_first {
                    c * n + i
                } else {
                    i * num_classes + c
                };
                let v = logits.get(idx).copied().unwrap_or(f32::NEG_INFINITY);
                if v.is_finite() {
                    sum_exp += ((v - best_v) as f64).exp();
                }
            }
        }
        let prob = if sum_exp > 0.0 {
            (1.0 / sum_exp).clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Exact iMeshSegNet 17-class FDI mapping (Tai-Hsien/MeshSegNet/meshsegnet/data.py):
        // 0 = gingiva; 1..=8 = 11..=18 (Upper) / 31..=38 (Lower); 9..=16 = 21..=28 (Upper) / 41..=48 (Lower)
        let fdi = match (kind, best_c) {
            (_, 0) => LABEL_GINGIVA,
            (ArchKind::Upper, 1..=8) => 10 + best_c as u8,
            (ArchKind::Upper, 9..=16) => 20 + (best_c - 8) as u8,
            (ArchKind::Lower, 1..=8) => 30 + best_c as u8,
            (ArchKind::Lower, 9..=16) => 40 + (best_c - 8) as u8,
            _ => LABEL_GINGIVA,
        };
        *out_lbl = fdi;
        if fdi != LABEL_GINGIVA {
            let entry = conf_sums.entry(fdi).or_insert((0.0, 0));
            entry.0 += prob;
            entry.1 += 1;
        }
    }

    let mut tooth_confidences: Vec<(u8, f32)> = conf_sums
        .into_iter()
        .map(|(fdi, (sum, count))| (fdi, (sum / count.max(1) as f64) as f32))
        .collect();
    tooth_confidences.sort_by_key(|&(fdi, _)| fdi);

    let tri_labels = propagate_and_smooth_labels(mesh, &sampled.centroids, &sampled_labels, 2);
    Ok(MeshSegmentation::from_triangle_labels_with_confidences(
        mesh,
        tri_labels,
        tooth_confidences,
    ))
}
