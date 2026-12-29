#[cfg(feature = "onnx")]
use std::fs;
#[cfg(feature = "onnx")]
use std::path::PathBuf;
#[cfg(feature = "onnx")]
use std::time::Instant;

#[cfg(feature = "onnx")]
use orthocraft_core::{
    ArchKind, IntermolarCriterion, export_crown_md_dataset_json, load_stl_from_path,
    segment_mesh_onnx,
};

#[cfg(not(feature = "onnx"))]
fn main() {
    eprintln!("Rebuild with --features onnx");
}

#[cfg(feature = "onnx")]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("Usage: batch_seg <stls_dir> <onnx_model> <out_work_dir>");
        std::process::exit(2);
    }
    let stls_dir = PathBuf::from(&args[1]);
    let model_path = PathBuf::from(&args[2]);
    let out_dir = PathBuf::from(&args[3]);
    fs::create_dir_all(&out_dir).expect("create out_dir");

    let mut entries: Vec<PathBuf> = fs::read_dir(&stls_dir)
        .expect("read stls_dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("stl"))
        })
        .collect();
    entries.sort();

    println!("Segmenting {} STL files with iMeshSegNet...", entries.len());
    let mut csv =
        String::from("id,arch,tris,crowns,ic_mm,im_fossa_mm,avail_mm,req_10_mm,disc_mm,secs\n");

    for path in &entries {
        let t0 = Instant::now();
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("case");
        let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let low = stem.to_lowercase();
        let kind = if low.contains("_inf") || low.contains("lower") || low.contains("mand") {
            ArchKind::Lower
        } else {
            ArchKind::Upper
        };
        let arch_str = match kind {
            ArchKind::Upper => "upper",
            ArchKind::Lower => "lower",
        };

        let mesh = match load_stl_from_path(path) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("[ERROR] {file_name}: load failed: {e}");
                continue;
            }
        };
        let tris = mesh.triangle_count();
        let seg = match segment_mesh_onnx(&model_path, &mesh, kind, 10_000) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[ERROR] {file_name}: onnx failed: {e}");
                continue;
            }
        };
        let ov = seg.compute_arch_analysis_with_criterion(
            &mesh,
            kind,
            IntermolarCriterion::CentralFossa,
        );
        let crowns_json: Vec<serde_json::Value> = ov
            .crown_chords
            .iter()
            .map(|&(fdi, a, b, w)| {
                serde_json::json!({
                    "fdi": fdi,
                    "p_a": [a.x, a.y, a.z],
                    "p_b": [b.x, b.y, b.z],
                    "width_mm": w,
                })
            })
            .collect();
        let crowns_tuple: Vec<(u8, glam::DVec3, glam::DVec3)> = ov
            .crown_chords
            .iter()
            .map(|&(f, a, b, _)| (f, a, b))
            .collect();
        let samples_val: serde_json::Value =
            export_crown_md_dataset_json(&mesh, &seg, kind, &crowns_tuple)
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .map(|v| v["samples"].clone())
                .unwrap_or_else(|| serde_json::json!([]));

        let ic = ov.intercanine_chord.map(|(_, _, w)| w).unwrap_or(0.0);
        let im = ov.intermolar_chord.map(|(_, _, w)| w).unwrap_or(0.0);
        let avail = ov.available_space_mm;
        let req = ov.required_space_mm;
        let disc = avail - req;
        let secs = t0.elapsed().as_secs_f64();

        let doc = serde_json::json!({
            "version": 1,
            "id": stem,
            "stl_file": file_name,
            "arch": arch_str,
            "crowns": crowns_json,
            "samples": samples_val,
            "intercanine_mm": ic,
            "intermolar_mm": im,
            "available_space_mm": avail,
            "required_space_mm": req,
        });
        let out_file = out_dir.join(format!("{stem}.json"));
        fs::write(&out_file, serde_json::to_string_pretty(&doc).unwrap()).expect("write json");

        println!(
            "  ✓ {stem:12} ({arch_str:5}) | {tris:6} tris | {:2} crowns | IC={ic:5.1} IM={im:5.1} Avail={avail:5.1} Req={req:5.1} Disc={disc:+5.1} | {secs:.1}s",
            ov.crown_chords.len()
        );
        csv.push_str(&format!(
            "{stem},{arch_str},{tris},{},{ic:.2},{im:.2},{avail:.2},{req:.2},{disc:+.2},{secs:.2}\n",
            ov.crown_chords.len()
        ));
    }

    fs::write(out_dir.join("summary.csv"), csv).expect("write summary.csv");
    println!(
        "Done! Saved work JSONs + summary.csv to {}",
        out_dir.display()
    );
}
