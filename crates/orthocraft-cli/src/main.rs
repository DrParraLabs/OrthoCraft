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
    ArchKind, IcpConfig, MeshBvh, heuristic_arch_segmentation, load_stl_from_path,
    segment_mesh_onnx, trimmed_icp,
};
use orthocraft_ortho::BoltonInput;
use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        print_usage();
        return;
    }

    match args[0].as_str() {
        "stl-info" => {
            let Some(path) = args.get(1) else {
                eprintln!("Uso: orthocraft-cli stl-info <modelo.stl>");
                std::process::exit(1);
            };
            print_json_result(cmd_stl_info(&json!({ "path": path })));
        }
        "bolton" => {
            let u6: f64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let l6: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let u12: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let l12: f64 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(0.0);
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
                std::process::exit(1);
            };
            let trim: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.80);
            print_json_result(cmd_icp(&json!({
                "moving_path": moving,
                "reference_path": reference,
                "trim_ratio": trim
            })));
        }
        "segment" => {
            let (Some(path), Some(arch)) = (args.get(1), args.get(2)) else {
                eprintln!("Uso: orthocraft-cli segment <modelo.stl> <upper|lower> [modelo.onnx]");
                std::process::exit(1);
            };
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
                std::process::exit(1);
            };
            let raw = std::fs::read_to_string(json_path).unwrap_or_else(|e| {
                eprintln!("Error leyendo {json_path}: {e}");
                std::process::exit(1);
            });
            let landmarks: Value = serde_json::from_str(&raw).unwrap_or_else(|e| {
                eprintln!("JSON inválido: {e}");
                std::process::exit(1);
            });
            let px_per_mm: Option<f64> = args.get(2).and_then(|s| s.parse().ok());
            print_json_result(cmd_ceph(&json!({
                "landmarks": landmarks,
                "pixels_per_mm": px_per_mm
            })));
        }
        "mcp" => run_mcp_stdio(),
        _ => print_usage(),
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
           orthocraft-cli mcp"
    );
}

fn print_json_result(res: Result<Value, String>) {
    match res {
        Ok(val) => println!("{}", serde_json::to_string_pretty(&val).unwrap()),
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

fn cmd_icp(params: &Value) -> Result<Value, String> {
    let moving_path = params["moving_path"]
        .as_str()
        .ok_or("falta 'moving_path'")?;
    let ref_path = params["reference_path"]
        .as_str()
        .ok_or("falta 'reference_path'")?;
    let trim_ratio = params["trim_ratio"].as_f64().unwrap_or(0.80);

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
    let kind = match params["arch"]
        .as_str()
        .unwrap_or("upper")
        .to_lowercase()
        .as_str()
    {
        "lower" | "inferior" => ArchKind::Lower,
        _ => ArchKind::Upper,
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
                        { "name": "evaluate_cephalometry", "description": "Evaluate Steiner, Ricketts (Wang et al. 2023 CL norms) and Bjork-Jarabak from 2D landmarks", "inputSchema": { "type": "object", "properties": { "landmarks": { "type": "object" }, "pixels_per_mm": { "type": "number" } }, "required": ["landmarks"] } }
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
                    _ => Err(format!("Herramienta MCP desconocida: {name}")),
                };
                Some(match res {
                    Ok(val) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&val).unwrap() }]
                        }
                    }),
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
