<p align="center">
  <img src="assets/icons/icon-rounded-512.png" alt="OrthoCraft Logo" width="128" />
</p>

<h1 align="center">OrthoCraft</h1>

<p align="center">
  <strong>Local-first digital orthodontics desktop, CLI &amp; MCP suite written in Rust.</strong><br/>
  3D intraoral STL viewer · Orthodontics (Bolton &amp; arch discrepancy) · Kabsch + Trimmed ICP · Crown segmentation · Chairside outcome simulator · 2D Cephalometry · 9-view Clinical photography · Encrypted local patient vault (`XChaCha20-Poly1305`).
</p>

---

> [!CAUTION]
> **MEDICAL DISCLAIMER — NOT A MEDICAL DEVICE**  
> OrthoCraft has **no** CE mark, FDA 510(k), ISP, or other regulatory clearance. It is provided strictly for **research, educational, and non-commercial use** under the [PolyForm Noncommercial License 1.0.0](LICENSE). **Do not use OrthoCraft for clinical diagnosis, treatment planning, or patient-care decisions.** See [NOTICE.md](NOTICE.md).

---

## Preview Status (`v0.1.2`)

- **Platforms**: Actively tested on **macOS (Apple Silicon `arm64`, Metal)**. **Windows** and **Linux** are built and verified continuously in GitHub Actions CI (`fmt`, `clippy -D warnings`, `cargo test --workspace`), with native OS keychain backends configured per platform (`macOS Keychain`, `Windows Credential Manager`, `Linux Secret Service`) and Recovery Key fallback when no keyring daemon is available.
- **ONNX Runtime**: Optional local AI inference (`CEPHA29`, `iMeshSegNet`, `YuNet`, `CLIP`) currently uses `ort 2.0.0-rc.15` (release candidate) and will migrate to `ort 2.0` stable upon release.

---

## Core Principles

- **100% Local & Privacy-First (Zero-Knowledge Encrypted Vault)**: Runs entirely on your machine with no cloud uploads and no telemetry. In **Quick Analysis** (no active patient), everything stays in memory with zero patient files written to disk. When a case is created or selected for a patient, OrthoCraft encrypts all patient records, STLs, radiographs, photos, and segmentation caches at rest using **XChaCha20-Poly1305** (AEAD) + **Argon2id** Recovery Key wrapping + native OS Keychain (**macOS Keychain**, **Windows Credential Manager**, **Linux Secret Service**), decrypting directly into RAM with zero plaintext temp files. No patient data ever leaves this machine.
- **Double-Precision Geometry (`f64`)**: All mesh operations, BVH raycasting, 3D caliper distances, Kabsch/ICP registration, and orthodontic calculations run in `f64` for numerical stability, converting to `f32` only for GPU rendering.
- **Native GPU Performance**: Built with `eframe` / `egui` and a native `wgpu` renderer (Metal on macOS Apple Silicon, Vulkan on Linux/Windows, DX12 on Windows) capable of orbiting 1.4M+ triangle intraoral scans smoothly.
- **Unidirectional Headless Architecture (`GUI = CLI = MCP`)**: Geometry, orthodontic math, cephalometry, and SQLite persistence live in headless Rust crates with zero UI/GPU dependencies—invocable identically from the desktop app, CLI, or stdio MCP server (for scripts and AI agents).
- **Traceable Clinical Evidence**: Every default clinical norm and formula is documented alongside its primary publication in [SOURCES.md](SOURCES.md) and `evidence.rs`.

---

## Features

### 1. 3D Intraoral Models (`Modelos 3D`)
- **Drag & Drop / File Picker STL Loading**: Supports binary and ASCII `.stl` scans with automatic vertex welding, smooth area-weighted normals, and automatic **Y-Up** (Medit / iTero) vs. **Z-Up** (3Shape / CAD) detection.
- **Interactive Viewport**: Orbit, pan, pinch-to-zoom, persistent top-right visibility & opacity HUD (`Sup.` / `Inf.`), and floating bottom camera presets (`3D`, `Superior`, `Inferior`, `Frontal`, `Lat. Der.`, `Lat. Izq.`, `Encuadrar`, `Y-Up/Z-Up`).
- **3D Surface Caliper (`Regla 3D`, shortcut `M`)**: Instant BVH Möller–Trumbore picking in mm with floating badges and 1-click linking to orthodontic fields.
- **Undo (`⌘Z` / `Ctrl+Z`)**: Multi-step undo across measurements, Kabsch pairs, ICP transforms, and FDI brush edits.

### 2. Orthodontic Analysis (`Ortodoncia`)
- **Guided Manual Mesiodistal Caliper (`6–6`)**: 2-click mesial → distal measurement per tooth (`16..26` / `46..36`) with auto-advance, 3D amber crown chords, and live calculation of:
  - **Bolton Index**: Anterior (6) (`77.2 ± 1.65%`) and Overall (12) (`91.3 ± 1.91%`) with excess in mm ([Bolton, 1958](SOURCES.md)).
  - **Arch Length Discrepancy**: Available vs. required space (`5–5`) with crowding severity classification.
  - **Transverse Widths**: Intercanine (`3–3`), intermolar (`6–6`), and Maxillary − Mandibular delta.
- **3D Visual Verification Overlay**: Toggleable 3D lines showing arch perimeter (green), crown mesiodistal chords (amber), and intercanine/intermolar chords (teal).

### 3. 3D Registration (`ICP`)
- **Initial 3-Point Kabsch Alignment**: Pick homologous pairs (`M1/R1`, `M2/R2`, `M3/R3`) on moving and reference models.
- **Trimmed ICP Refinement**: Iterative closest-point alignment with configurable inlier ratio (default `80%`, rejecting gingival/bracket outliers) and RMSE reporting in mm.
- **Distance Heatmap (mm)**: Per-vertex color-mapped surface discrepancy (`0 mm` blue → green → red max).

### 4. Crown Segmentation (`Coronas`) & Chairside Outcome Simulator (`Simulador`)
- **Native ONNX Segmentation (`iMeshSegNet`)**: Supports 17-class `iMeshSegNet` `.onnx` models locally via ONNX Runtime (`ort`) with adjacency smoothing and a 3D **FDI Correction Brush** (plus a fast geometric fallback for quick demos).
- **Chairside Outcome Simulator**: Fits an ideal arch curve (**Ovoide**, **Cuadrada**, **Triangular**), computes per-crown rigid alignment plans (incompressible mesiodistal width + automatic arch expansion + vertical axis uprighting + derotation + occlusal leveling), supports optional **3D anatomical crown+root template matching** (University of Dundee CC-BY atlas via Trimmed ICP) with translucent 3D roots, and animates **Antes (0%) ↔ Después (100%)** in real time with natural tooth shading.

### 5. 2D Cephalometry (`Cefalometría 2D`)
- **In-Memory Radiograph Viewer**: Drag & drop PNG/JPG lateral cephalograms with organic trackpad pinch-to-zoom (cursor-anchored), 2-finger pan, and direct landmark dragging (including macOS 3-finger drag).
- **Ruler Calibration (`px/mm`)**: 2-point ruler calibration; millimeter metrics remain hidden until calibrated.
- **Optional 1-Click Auto-Tracing (`CEPHA29`)**: Downloads `landmarks-cepha29.int8.onnx` on demand from Hugging Face and runs locally via `ort`, with **`★ PT`** and **`★ Xi`** highlighted for priority manual placement/review.
- **Clinical Panels & Export**: **Steiner**, **Ricketts**, **Palatal & Soft Tissue (E-Line)**, and **Björk–Jarabak** using **Chilean-Latin norms (Wang et al., 2023)** alongside classical norms. Exports directly to **Markdown** and **PDF**.

### 6. Clinical Photography (`Fotografías`)
- **9-View Orthodontic Cross Montage**: 4 extraoral carnet 3:4 views (`Frontal Reposo`, `Frontal Sonrisa`, `Perfil`, `Perfil 3/4`) + 5 intraoral views arranged in clinical cross layout (`Oclusal Superior` / `Lateral Der. | Intraoral Frontal | Lateral Izq.` / `Oclusal Inferior`) with native `.heic`/`.heif` support, non-destructive mirror flip, rotation, brightness/contrast, **Full-Screen Lightbox** (swipe/prev-next, interactive crop & degree rotation), optional local AI (`YuNet` + `CLIP`), and **PNG Clinical Montage export**.

### 7. Encrypted Local Patient Vault (`Pacientes`)
- **Zero-Knowledge Encryption at Rest (`orthocraft-vault`)**: All patient records in SQLite (`code_or_name`, `notes`, `snapshot_json`), imported STLs, radiographs, clinical photos, and `iMeshSegNet` segmentation caches are automatically encrypted with **XChaCha20-Poly1305** AEAD (`<sha256_16>.enc`) and **Argon2id** Recovery Key wrapping (`OC-XXXX-…`).
- **Transparent Cross-Platform OS Keychain**: Automatically unlocks via **macOS Keychain**, **Windows Credential Manager**, or **Linux Secret Service** (with manual Recovery Key fallback on any other machine). Decrypts media directly into RAM without leaving plaintext temporary files. Pre-encryption legacy vaults are migrated automatically upon opening/saving, with a visible warning whenever unencrypted legacy data is encountered. Deleting a patient removes both their encrypted database record and local encrypted media folder.

---

## Architecture

```text
crates/
├── orthocraft-core     # Headless f64 geometry: STL I/O, BVH raycast/closest-point, Kabsch+Trimmed ICP,
│                       # crown segmentation (+ optional ONNX), chairside outcome simulator
├── orthocraft-ortho    # Headless orthodontic math: transverse widths, arch discrepancy, Bolton 6/12, evidence.rs
├── orthocraft-ceph     # Headless 2D cephalometry: Steiner, Ricketts (Wang et al. 2023 CL), Björk-Jarabak,
│                       # CEPHA29 ONNX detector, Markdown/PDF export, evidence.rs
├── orthocraft-vault    # Encrypted local patient vault (XChaCha20-Poly1305 + Argon2id + OS Keychain + SQLite)
├── orthocraft-render   # Native wgpu 3D renderer (per-vertex heatmaps & FDI crown colors, Y-Up/Z-Up camera)
├── orthocraft-app      # Thin desktop GUI shell (eframe/egui)
└── orthocraft-cli      # Headless CLI & stdio JSON-RPC 2.0 MCP server
```

---

## Installation (Build from Source)

> **Why build from source in `v0.1.2-preview`?**  
> Pre-built unsigned binaries trigger **macOS Gatekeeper** and **Windows SmartScreen** warnings until notarized releases are published. Compiling locally with Rust takes ~2–3 minutes on the first run and runs natively with zero Gatekeeper warnings.

### macOS (Apple Silicon & Intel)

```bash
# 1. Install Xcode Command Line Tools & Rust (if not installed)
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# 2. Clone & run OrthoCraft (Rust toolchain 1.101.0 is installed automatically via rust-toolchain.toml)
git clone https://github.com/DrParraLabs/OrthoCraft.git
cd OrthoCraft
cargo run --release --bin OrthoCraft
```

### Windows (10 / 11)

1. Install [Rust (`rustup-init.exe`)](https://rustup.rs/) with **Visual Studio C++ Build Tools**.
2. Open PowerShell or Terminal:

```powershell
git clone https://github.com/DrParraLabs/OrthoCraft.git
cd OrthoCraft
cargo run --release --bin OrthoCraft
```

### Linux (Ubuntu / Debian)

```bash
# 1. Install desktop & keyring build headers + Rust
sudo apt-get update && sudo apt-get install -y \
  build-essential pkg-config libdbus-1-dev libgtk-3-dev libxkbcommon-dev libwayland-dev libssl-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# 2. Clone & run OrthoCraft
git clone https://github.com/DrParraLabs/OrthoCraft.git
cd OrthoCraft
cargo run --release --bin OrthoCraft
```

### Optional Build Without Photo AI (`YuNet` + `CLIP`)

```bash
cargo run --release --bin OrthoCraft --no-default-features
```

### Headless CLI & MCP Server

```bash
# Calculate Bolton Anterior 6 & Overall 12
cargo run --bin orthocraft-cli -- bolton 46.0 35.5 94.0 85.8

# Inspect STL geometry
cargo run --bin orthocraft-cli -- stl-info path/to/scan.stl

# Run Trimmed ICP alignment
cargo run --bin orthocraft-cli -- icp moving.stl reference.stl 0.80

# Start stdio JSON-RPC 2.0 MCP server (for AI agents / OpenBot)
cargo run --bin orthocraft-cli -- mcp
```

### Run All Unit & Golden Clinical Tests

```bash
cargo test --workspace
```

---

## Optional External AI Models

No model weights are bundled in this repository. Models are stored locally in your OS app-data folder (`~/Library/Application Support/OrthoCraft/models/` on macOS):

| Module | Model | Format | License & Attribution | How to Install |
|---|---|---|---|---|
| **2D Cephalometry** | `CEPHA29` (HRNet-W32, 29 landmarks) | `.onnx` (~28 MB) | **CC-BY-4.0** · `MuhammadNabeelSh/cephalometry-landmarks` (Aariz dataset) | 1-click download inside **Modelos IA** |
| **3D Crown Segmentation** | `iMeshSegNet` (17 classes FDI) | `.onnx` (~7 MB) | **MIT** · `Tai-Hsien/MeshSegNet` (Lian, Wu et al.) | Export via [scripts/export_imeshsegnet_onnx.py](scripts/export_imeshsegnet_onnx.py) and select in **Modelos IA** |

---

## Roadmap

- [x] **Phase 1**: 3D STL viewer (`wgpu`), 3D caliper, orthodontic analysis (Bolton, discrepancy, widths), 2D Cephalometry (`CEPHA29`, Wang et al. 2023 CL norms, PDF/MD).
- [x] **Phase 2A**: Kabsch + Trimmed ICP registration with mm distance heatmap, `iMeshSegNet` ONNX crown segmentation, guided manual `6–6` crown caliper.
- [x] **Phase 2B**: Chairside outcome simulator (`Antes ↔ Después`), 9-view clinical photography cross montage & full-screen editor (`YuNet` + `CLIP` optional AI), Zero-Knowledge encrypted local patient vault (`XChaCha20-Poly1305` + `Argon2id` + OS Keychain), headless CLI & MCP server.
- [ ] **Phase 3**: STL mesh trimming & 3D-printable model bases (zócalos), staged aligner STL export, automated facial/background AI photo alignment (`YuNet` / `MODNet`), and `Q3DC` 3D cephalometry.

---

## License & Citations

- Licensed under the **[PolyForm Noncommercial License 1.0.0](LICENSE)** (source-available, non-commercial use).
- Clinical norms, geometric algorithms, and third-party model attributions are documented in [SOURCES.md](SOURCES.md) and [NOTICE.md](NOTICE.md).
