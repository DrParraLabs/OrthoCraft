//! `orthocraft-cli` — Headless CLI & stdio MCP (JSON-RPC 2.0) server for OrthoCraft.
//!
//! Ensures GUI = CLI = MCP parity: every clinical calculation and 3D mesh operation
//! runs identically without GPU or windowing, enabling scripts and AI agents (e.g. OpenBot).

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::Path;

use glam::DMat4;
use orthocraft_ceph::{
    CephCalibration, evaluate_cephalometry, export_markdown, landmark_from_code,
};
use orthocraft_core::{
    ArchKind, BaseBuildConfig, BaseStyle, IcpConfig, MeshBvh, build_printable_base,
    heuristic_arch_segmentation, load_stl_from_path, save_binary_stl, segment_mesh_onnx,
    trimmed_icp,
};
use orthocraft_ortho::BoltonInput;
use serde_json::{Value, json};

const EXIT_USAGE: i32 = 2;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        print_usage();
        std::process::exit(EXIT_USAGE);
    }

    match args[0].as_str() {
        "-h" | "--help" | "help" => {
            print_usage();
        }
        "stl-info" => {
            let Some(path) = args.get(1) else {
                eprintln!("Uso: orthocraft-cli stl-info <modelo.stl>");
                std::process::exit(EXIT_USAGE);
            };
            print_json_result(cmd_stl_info(&json!({ "path": path })));
        }
        "bolton" => {
            let (Some(u6_s), Some(l6_s)) = (args.get(1), args.get(2)) else {
                eprintln!("Uso: orthocraft-cli bolton <u6> <l6> [u12] [l12]");
                std::process::exit(EXIT_USAGE);
            };
            let parse_req = |s: &str, name: &str| -> f64 {
                match s.parse::<f64>() {
                    Ok(v) if v.is_finite() => v,
                    _ => {
                        eprintln!(
                            "Error: argumento inválido '{name}' = '{s}' (se esperaba número finito)"
                        );
                        std::process::exit(EXIT_USAGE);
                    }
                }
            };
            let u6 = parse_req(u6_s, "u6");
            let l6 = parse_req(l6_s, "l6");
            let u12 = args.get(3).map_or(0.0, |s| parse_req(s, "u12"));
            let l12 = args.get(4).map_or(0.0, |s| parse_req(s, "l12"));
            print_json_result(cmd_bolton(&json!({
                "upper_anterior_6_mm": u6,
                "lower_anterior_6_mm": l6,
                "upper_overall_12_mm": u12,
                "lower_overall_12_mm": l12
            })));
        }
        "icp" => {
            let (Some(moving), Some(reference)) = (args.get(1), args.get(2)) else {
                eprintln!("Uso: orthocraft-cli icp <movil.stl> <referencia.stl> [trim_ratio]");
                std::process::exit(EXIT_USAGE);
            };
            let trim: f64 = match args.get(3) {
                Some(s) => match s.parse::<f64>() {
                    Ok(v) if v.is_finite() && (0.05..=1.0).contains(&v) => v,
                    _ => {
                        eprintln!(
                            "Error: trim_ratio inválido '{s}' (se esperaba número entre 0.05 y 1.0)"
                        );
                        std::process::exit(EXIT_USAGE);
                    }
                },
                None => 0.80,
            };
            print_json_result(cmd_icp(&json!({
                "moving_path": moving,
                "reference_path": reference,
                "trim_ratio": trim
            })));
        }
        "segment" => {
            let (Some(path), Some(arch)) = (args.get(1), args.get(2)) else {
                eprintln!("Uso: orthocraft-cli segment <modelo.stl> <upper|lower> [modelo.onnx]");
                std::process::exit(EXIT_USAGE);
            };
            let arch_norm = arch.to_lowercase();
            if parse_arch(&arch_norm).is_err() {
                eprintln!("Error: arcada inválida '{arch}' (valores válidos: upper, lower)");
                std::process::exit(EXIT_USAGE);
            }
            let onnx = args.get(3).cloned();
            print_json_result(cmd_segment(&json!({
                "path": path,
                "arch": arch,
                "onnx_path": onnx
            })));
        }
        "ceph" => {
            let Some(json_path) = args.get(1) else {
                eprintln!("Uso: orthocraft-cli ceph <landmarks.json> [px_per_mm]");
                std::process::exit(EXIT_USAGE);
            };
            let raw = std::fs::read_to_string(json_path).unwrap_or_else(|e| {
                eprintln!("Error leyendo {json_path}: {e}");
                std::process::exit(1);
            });
            let landmarks: Value = serde_json::from_str(&raw).unwrap_or_else(|e| {
                eprintln!("JSON inválido: {e}");
                std::process::exit(1);
            });
            let px_per_mm: Option<f64> = args.get(2).map(|s| match s.parse::<f64>() {
                Ok(v) if v.is_finite() && v > 0.0 => v,
                _ => {
                    eprintln!("Error: px_per_mm inválido '{s}' (se esperaba número finito > 0)");
                    std::process::exit(EXIT_USAGE);
                }
            });
            print_json_result(cmd_ceph(&json!({
                "landmarks": landmarks,
                "pixels_per_mm": px_per_mm
            })));
        }
        "build-base" => {
            let (Some(input), Some(output)) = (args.get(1), args.get(2)) else {
                eprintln!(
                    "Uso: orthocraft-cli build-base <entrada.stl> <salida.stl> [upper|lower] [horseshoe|study] [altura_mm] [hollow=true|false] [texto]"
                );
                std::process::exit(EXIT_USAGE);
            };
            let arch = args.get(3).map(String::as_str).unwrap_or("upper");
            if let Err(err) = parse_arch(arch) {
                eprintln!("Error: {err}");
                std::process::exit(EXIT_USAGE);
            }
            let style = args.get(4).map(String::as_str).unwrap_or("horseshoe");
            if let Err(err) = parse_base_style(style) {
                eprintln!("Error: {err}");
                std::process::exit(EXIT_USAGE);
            }
            let height: f64 = match args.get(5) {
                Some(s) => match s.parse::<f64>() {
                    Ok(v) if v.is_finite() && v > 0.0 => v,
                    _ => {
                        eprintln!(
                            "Error: altura_mm inválida '{s}' (se esperaba número finito > 0)"
                        );
                        std::process::exit(EXIT_USAGE);
                    }
                },
                None => 5.0,
            };
            let hollow: bool = args
                .get(6)
                .map(|s| s.eq_ignore_ascii_case("true") || s == "1")
                .unwrap_or(false);
            let label = args.get(7).cloned().unwrap_or_default();
            print_json_result(cmd_build_base(&json!({
                "input_path": input,
                "output_path": output,
                "arch": arch,
                "style": style,
                "base_height_mm": height,
                "hollow": hollow,
                "emboss_text": label
            })));
        }
        "mcp" => run_mcp_stdio(),
        unknown => {
            eprintln!("Error: comando desconocido '{unknown}'\n");
            print_usage();
            std::process::exit(EXIT_USAGE);
        }
    }
}

fn print_usage() {
    eprintln!(
        "OrthoCraft CLI & MCP Server (headless)\n\
         Comandos:\n\
           orthocraft-cli stl-info <modelo.stl>\n\
           orthocraft-cli bolton <u6> <l6> [u12] [l12]\n\
           orthocraft-cli icp <movil.stl> <referencia.stl> [trim_ratio]\n\
           orthocraft-cli segment <modelo.stl> <upper|lower> [modelo.onnx]\n\
           orthocraft-cli ceph <landmarks.json> [px_per_mm]\n\
           orthocraft-cli build-base <entrada.stl> <salida.stl> [upper|lower] [horseshoe|study] [altura_mm] [hollow] [texto]\n\
           orthocraft-cli mcp"
    );
}

/// Recursively normalizes floating-point `-0.0` to `0.0` in JSON values.
fn normalize_json_neg_zero(val: &mut Value) {
    match val {
        Value::Number(n) => {
            if let Some(f) = n.as_f64()
                && f == 0.0
                && f.is_sign_negative()
                && let Some(clean) = serde_json::Number::from_f64(0.0)
            {
                *n = clean;
            }
        }
        Value::Array(arr) => {
            for item in arr {
                normalize_json_neg_zero(item);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                normalize_json_neg_zero(v);
            }
        }
        _ => {}
    }
}

fn print_json_result(res: Result<Value, String>) {
    match res {
        Ok(mut val) => {
            normalize_json_neg_zero(&mut val);
            println!("{}", serde_json::to_string_pretty(&val).unwrap());
        }
        Err(err) => {
            eprintln!("Error: {err}");
            std::process::exit(1);
        }
    }
}

fn cmd_stl_info(params: &Value) -> Result<Value, String> {
    let path = params["path"].as_str().ok_or("falta parámetro 'path'")?;
    let mesh = load_stl_from_path(Path::new(path)).map_err(|e| e.to_string())?;
    let size = mesh.aabb.size();
    Ok(json!({
        "name": mesh.name,
        "vertices": mesh.vertex_count(),
        "triangles": mesh.triangle_count(),
        "size_mm": [size.x, size.y, size.z]
    }))
}

fn cmd_bolton(params: &Value) -> Result<Value, String> {
    let input = BoltonInput {
        upper_anterior_6_mm: params["upper_anterior_6_mm"].as_f64().unwrap_or(0.0),
        lower_anterior_6_mm: params["lower_anterior_6_mm"].as_f64().unwrap_or(0.0),
        upper_overall_12_mm: params["upper_overall_12_mm"].as_f64().unwrap_or(0.0),
        lower_overall_12_mm: params["lower_overall_12_mm"].as_f64().unwrap_or(0.0),
    };
    let report = input.evaluate();
    if report.anterior_6.is_none() && report.overall_12.is_none() {
        return Err(
            "Argumentos insuficientes o inválidos: se requieren valores > 0 para <u6> <l6> (y opcionalmente <u12> <l12>)."
                .to_string(),
        );
    }
    Ok(json!({
        "anterior_6": report.anterior_6.map(|r| json!({
            "ratio_percent": r.ratio_percent,
            "ideal_mean_percent": r.ideal_mean_percent,
            "diagnosis": r.diagnosis.label(),
            "excess_mm": r.excess_mm
        })),
        "overall_12": report.overall_12.map(|r| json!({
            "ratio_percent": r.ratio_percent,
            "ideal_mean_percent": r.ideal_mean_percent,
            "diagnosis": r.diagnosis.label(),
            "excess_mm": r.excess_mm
        }))
    }))
}

fn parse_arch(s: &str) -> Result<ArchKind, String> {
    match s.trim().to_lowercase().as_str() {
        "upper" | "superior" => Ok(ArchKind::Upper),
        "lower" | "inferior" => Ok(ArchKind::Lower),
        other => Err(format!(
            "arcada inválida '{other}' (valores válidos: upper, lower)"
        )),
    }
}

fn parse_base_style(s: &str) -> Result<BaseStyle, String> {
    match s.trim().to_lowercase().as_str() {
        "horseshoe" | "herradura" => Ok(BaseStyle::Horseshoe),
        "study" | "estudio" | "abo" => Ok(BaseStyle::Study),
        other => Err(format!(
            "estilo de zócalo inválido '{other}' (valores válidos: horseshoe, study)"
        )),
    }
}

fn cmd_icp(params: &Value) -> Result<Value, String> {
    let moving_path = params["moving_path"]
        .as_str()
        .ok_or("falta 'moving_path'")?;
    let ref_path = params["reference_path"]
        .as_str()
        .ok_or("falta 'reference_path'")?;
    let trim_ratio = match params.get("trim_ratio") {
        None | Some(Value::Null) => 0.80,
        Some(v) => v
            .as_f64()
            .filter(|t| t.is_finite() && (0.05..=1.0).contains(t))
            .ok_or("trim_ratio inválido (se esperaba número entre 0.05 y 1.0)")?,
    };

    let moving = load_stl_from_path(Path::new(moving_path)).map_err(|e| e.to_string())?;
    let reference = load_stl_from_path(Path::new(ref_path)).map_err(|e| e.to_string())?;
    let bvh = MeshBvh::build(&reference);

    let res = trimmed_icp(
        &moving,
        &reference,
        &bvh,
        DMat4::IDENTITY,
        IcpConfig {
            trim_ratio,
            ..Default::default()
        },
    )
    .ok_or("ICP no pudo converger")?;

    Ok(json!({
        "rmse_mm": res.rmse_mm,
        "mean_inlier_mm": res.mean_inlier_mm,
        "iterations": res.iterations,
        "transform_cols": res.transform.to_cols_array_2d()
    }))
}

fn cmd_segment(params: &Value) -> Result<Value, String> {
    let path = params["path"].as_str().ok_or("falta 'path'")?;
    let kind = match params.get("arch") {
        None | Some(Value::Null) => ArchKind::Upper,
        Some(v) => {
            let s = v
                .as_str()
                .ok_or("'arch' debe ser una cadena ('upper' o 'lower')")?;
            parse_arch(s)?
        }
    };
    let mesh = load_stl_from_path(Path::new(path)).map_err(|e| e.to_string())?;
    let seg = if let Some(onnx) = params["onnx_path"].as_str().filter(|s| !s.is_empty()) {
        segment_mesh_onnx(Path::new(onnx), &mesh, kind, 10_000)?
    } else {
        heuristic_arch_segmentation(&mesh, kind)
    };

    Ok(json!({
        "arch": kind.label(),
        "crowns_detected": seg.tooth_widths_mm.len(),
        "anterior_6_sum_mm": seg.anterior_6_sum_mm(kind),
        "overall_12_sum_mm": seg.overall_12_sum_mm(kind),
        "tooth_widths_mm": seg.tooth_widths_mm.iter().map(|(fdi, w)| json!({"fdi": fdi, "width_mm": w})).collect::<Vec<_>>()
    }))
}

fn cmd_ceph(params: &Value) -> Result<Value, String> {
    let map = params["landmarks"]
        .as_object()
        .ok_or("falta objeto 'landmarks' { \"S\": [x, y], ... }")?;
    let mut pts = HashMap::new();
    for (k, v) in map {
        if let (Some(id), Some(arr)) = (landmark_from_code(k), v.as_array())
            && arr.len() >= 2
            && let (Some(x), Some(y)) = (arr[0].as_f64(), arr[1].as_f64())
        {
            pts.insert(id, [x, y]);
        }
    }
    let cal = params["pixels_per_mm"]
        .as_f64()
        .filter(|&v| v > 0.0)
        .map(|px| CephCalibration {
            pixels_per_mm: px,
            reference_mm: 10.0,
        });

    let report = evaluate_cephalometry(&pts, cal);
    let md = export_markdown(&report, cal);
    let metrics: Vec<Value> = report
        .metrics
        .iter()
        .map(|m| {
            json!({
                "panel": m.panel.title(),
                "name": m.name,
                "value": m.value,
                "unit": m.unit,
                "within_norm": m.is_within_norm()
            })
        })
        .collect();

    Ok(json!({
        "metrics": metrics,
        "markdown": md
    }))
}

fn cmd_build_base(params: &Value) -> Result<Value, String> {
    let input_path = params["input_path"].as_str().ok_or("falta 'input_path'")?;
    let output_path = params["output_path"]
        .as_str()
        .ok_or("falta 'output_path'")?;
    let arch = match params.get("arch") {
        None | Some(Value::Null) => ArchKind::Upper,
        Some(v) => {
            let s = v
                .as_str()
                .ok_or("'arch' debe ser una cadena ('upper' o 'lower')")?;
            parse_arch(s)?
        }
    };
    let style = match params.get("style") {
        None | Some(Value::Null) => BaseStyle::Horseshoe,
        Some(v) => {
            let s = v
                .as_str()
                .ok_or("'style' debe ser una cadena ('horseshoe' o 'study')")?;
            parse_base_style(s)?
        }
    };
    let mesh = load_stl_from_path(Path::new(input_path)).map_err(|e| e.to_string())?;
    let sz = mesh.aabb.size();
    let auto_z_up = !(sz.y < sz.z && sz.y < sz.x);
    let z_up = params["z_up"].as_bool().unwrap_or(auto_z_up);

    let mut cfg = BaseBuildConfig::for_arch(arch, z_up);
    cfg.style = style;
    if let Some(h) = params["base_height_mm"].as_f64() {
        cfg.base_height_mm = h;
    } else if style == BaseStyle::Study {
        cfg.base_height_mm = 12.0;
    }
    if let Some(gt) = params["gingival_trim_mm"].as_f64() {
        cfg.gingival_trim_mm = gt;
    }
    if let Some(pt) = params["posterior_trim_mm"].as_f64() {
        cfg.posterior_trim_mm = pt;
    }
    cfg.flip_base_side = params["flip_base_side"].as_bool().unwrap_or(false);
    cfg.hollow = params["hollow"].as_bool().unwrap_or(false);
    if let Some(w) = params["wall_thickness_mm"].as_f64() {
        cfg.wall_thickness_mm = w;
    }
    if let Some(txt) = params["emboss_text"].as_str() {
        cfg.emboss_text = txt.to_string();
    }

    let (out_mesh, report) = build_printable_base(&mesh, &cfg).map_err(|e| e.to_string())?;
    save_binary_stl(&out_mesh, Path::new(output_path)).map_err(|e| e.to_string())?;

    Ok(json!({
        "output_path": output_path,
        "watertight": report.is_watertight(),
        "open_boundary_edges": report.open_boundary_edges,
        "triangles": report.triangle_count,
        "dimensions_mm": report.dimensions_mm,
        "estimated_volume_cm3": report.estimated_volume_cm3,
        "is_hollow": report.is_hollow,
        "embossed_text": report.embossed_text,
        "removed_island_triangles": report.removed_island_triangles
    }))
}

/// Minimal synchronous stdio JSON-RPC 2.0 MCP server for agent integration (e.g. OpenBot).
fn run_mcp_stdio() {
    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line in stdin.lock().lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            let err_resp = json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": "Parse error" }
            });
            let _ = writeln!(stdout, "{}", serde_json::to_string(&err_resp).unwrap());
            let _ = stdout.flush();
            continue;
        };
        let id = req.get("id").cloned();
        let method = req["method"].as_str().unwrap_or("");

        let response = match method {
            "initialize" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "orthocraft-mcp", "version": env!("CARGO_PKG_VERSION") }
                }
            })),
            "notifications/initialized" => None,
            "tools/list" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": [
                        { "name": "stl_info", "description": "Inspect STL mesh geometry (vertices, triangles, AABB mm)", "inputSchema": { "type": "object", "properties": { "path": { "type": "string" } }, "required": ["path"] } },
                        { "name": "calculate_bolton", "description": "Compute Bolton Anterior 6 & Overall 12 ratios and excess mm", "inputSchema": { "type": "object", "properties": { "upper_anterior_6_mm": { "type": "number" }, "lower_anterior_6_mm": { "type": "number" }, "upper_overall_12_mm": { "type": "number" }, "lower_overall_12_mm": { "type": "number" } } } },
                        { "name": "run_trimmed_icp", "description": "Align moving STL onto reference STL via Trimmed ICP", "inputSchema": { "type": "object", "properties": { "moving_path": { "type": "string" }, "reference_path": { "type": "string" }, "trim_ratio": { "type": "number" } }, "required": ["moving_path", "reference_path"] } },
                        { "name": "segment_crowns", "description": "Segment dental crowns (geometric or local ONNX) and compute FDI mesiodistal widths", "inputSchema": { "type": "object", "properties": { "path": { "type": "string" }, "arch": { "type": "string" }, "onnx_path": { "type": "string" } }, "required": ["path"] } },
                        { "name": "evaluate_cephalometry", "description": "Evaluate Steiner, Ricketts (Wang et al. 2023 CL norms) and Bjork-Jarabak from 2D landmarks", "inputSchema": { "type": "object", "properties": { "landmarks": { "type": "object" }, "pixels_per_mm": { "type": "number" } }, "required": ["landmarks"] } },
                        { "name": "build_printable_base", "description": "Generate a watertight 3D-printable orthodontic model base (solid or hollow resin-saving) with optional 3D embossed text and save as binary STL", "inputSchema": { "type": "object", "properties": { "input_path": { "type": "string" }, "output_path": { "type": "string" }, "arch": { "type": "string" }, "style": { "type": "string" }, "base_height_mm": { "type": "number" }, "hollow": { "type": "boolean" }, "wall_thickness_mm": { "type": "number" }, "emboss_text": { "type": "string" } }, "required": ["input_path", "output_path"] } }
                    ]
                }
            })),
            "tools/call" => {
                let name = req["params"]["name"].as_str().unwrap_or("");
                let args = &req["params"]["arguments"];
                let res = match name {
                    "stl_info" => cmd_stl_info(args),
                    "calculate_bolton" => cmd_bolton(args),
                    "run_trimmed_icp" => cmd_icp(args),
                    "segment_crowns" => cmd_segment(args),
                    "evaluate_cephalometry" => cmd_ceph(args),
                    "build_printable_base" => cmd_build_base(args),
                    _ => Err(format!("Herramienta MCP desconocida: {name}")),
                };
                Some(match res {
                    Ok(mut val) => {
                        normalize_json_neg_zero(&mut val);
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": serde_json::to_string_pretty(&val).unwrap() }]
                            }
                        })
                    }
                    Err(err) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "isError": true,
                            "content": [{ "type": "text", "text": err }]
                        }
                    }),
                })
            }
            _ => id.map(|req_id| {
                json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": { "code": -32601, "message": format!("Method not found: {method}") }
                })
            }),
        };

        if let Some(resp) = response {
            let _ = writeln!(stdout, "{}", serde_json::to_string(&resp).unwrap());
            let _ = stdout.flush();
        }
    }
}
