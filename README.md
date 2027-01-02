<p align="center">
  <img src="assets/icons/icon-rounded-512.png" alt="OrthoCraft Logo" width="128" />
</p>

<h1 align="center">OrthoCraft</h1>

<p align="center">
  <strong>Local-first digital orthodontics desktop, CLI &amp; MCP suite written in Rust.</strong><br/>
  3D intraoral STL viewer · CBCT/DICOM MPR, OPG &amp; GPU 3D volume raymarching · Orthodontics (Bolton &amp; arch discrepancy) · Kabsch + Trimmed ICP · Crown segmentation · Chairside outcome simulator · 2D Cephalometry · 9-view Clinical photography · Encrypted local patient vault (<code>XChaCha20-Poly1305</code>).
</p>

<p align="center">
  <a href="https://github.com/sponsors/Croxz3669"><img src="https://img.shields.io/badge/Sponsor-Croxz3669-ea4aaa?style=for-the-badge&logo=github-sponsors" alt="Sponsor OrthoCraft on GitHub Sponsors" /></a>
  <a href="https://github.com/DrParraLabs/OrthoCraft/actions"><img src="https://img.shields.io/github/actions/workflow/status/DrParraLabs/OrthoCraft/ci.yml?branch=main&style=for-the-badge&label=CI" alt="CI Status" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-PolyForm_Noncommercial_1.0.0-blue?style=for-the-badge" alt="License" /></a>
</p>

---

> [!CAUTION]
> **MEDICAL DISCLAIMER — NOT A MEDICAL DEVICE**  
> OrthoCraft has **no** CE mark, FDA 510(k), ISP, or other regulatory clearance. It is provided strictly for **research, educational, and non-commercial use** under the [PolyForm Noncommercial License 1.0.0](LICENSE). **Do not use OrthoCraft for clinical diagnosis, treatment planning, or patient-care decisions.** See [NOTICE.md](NOTICE.md).

---

## Preview Status (`v0.1.15-preview`)

- **Platforms**: Actively tested on **macOS (Apple Silicon `arm64`, Metal)**. **Windows** and **Linux** are built and verified continuously in GitHub Actions CI (`fmt`, `clippy -D warnings`, `cargo test --workspace`), with native OS keychain backends configured per platform (`macOS Keychain`, `Windows Credential Manager`, `Linux Secret Service`) and Recovery Key fallback when no keyring daemon is available.
- **ONNX Runtime**: Optional local AI inference (`CEPHA29`, `iMeshSegNet`, `YuNet`, `CLIP`) currently uses `ort 2.0.0-rc.15` (release candidate) and will migrate to `ort 2.0` stable upon release.

---

## Support OrthoCraft

If OrthoCraft helps your research, education, or open-source orthodontics workflow, consider supporting ongoing development via **[GitHub Sponsors](https://github.com/sponsors/Croxz3669)**. Sponsorships directly support cross-platform builds/signing, validation against real anonymized cases, and new open orthodontic tools.

---

## Core Principles

- **100% Local & Privacy-First (Zero-Knowledge Encrypted Vault)**: Runs entirely on your machine with no cloud uploads and no telemetry. In **Quick Analysis** (no active patient), everything stays in memory with zero patient files written to disk. When a case is created or selected for a patient, OrthoCraft encrypts all patient records, STLs, radiographs, photos, and segmentation caches at rest using **XChaCha20-Poly1305** (AEAD) + **Argon2id** Recovery Key wrapping + native OS Keychain (**macOS Keychain**, **Windows Credential Manager**, **Linux Secret Service**), decrypting directly into RAM with zero plaintext temp files. Large **CBCT/DICOM** series stay outside the vault by design — **linked by external reference path** (ideal for an external SSD/HDD) so `.orthovault` backups stay compact. For real patient data on external drives, encrypt the drive itself (**FileVault** on macOS / **BitLocker** on Windows).
- **Double-Precision Geometry (`f64`)**: All mesh operations, BVH raycasting, 3D caliper distances, Kabsch/ICP registration, and orthodontic calculations run in `f64` for numerical stability, converting to `f32` only for GPU rendering.
- **Native GPU Performance (`wgpu`)**: Built with `eframe` / `egui` and a native `wgpu` renderer (Metal on macOS Apple Silicon, Vulkan on Linux/Windows, DX12 on Windows) powering both 1.4M+ triangle intraoral STL scans and **60 fps native-resolution 3D CBCT volume raymarching** with minimal RAM overhead.
- **Unidirectional Headless Architecture (`GUI = CLI = MCP`)**: Geometry, orthodontic math, cephalometry, DICOM parsing, and SQLite persistence live in headless Rust crates with zero UI/GPU dependencies—invocable identically from the desktop app, CLI, or stdio MCP server.
- **Traceable Clinical Evidence**: Every default clinical norm and formula is documented alongside its primary publication in [SOURCES.md](SOURCES.md) and `evidence.rs`.

---

## Features

### 1. 3D Intraoral Models (`Modelos 3D`)
- **Drag & Drop / File Picker STL Loading**: Supports binary and ASCII `.stl` scans with automatic vertex welding, smooth area-weighted normals, and automatic **Y-Up** (Medit / iTero) vs. **Z-Up** (3Shape / CAD) detection.
- **Date-Separated STL Storage & Historical Preview**: Visits save STLs separately by SHA-256 hash so newer scans never overwrite earlier dates; **`Ver fechas previas…`** opens past models read-only without affecting the active visit.
- **3D-Printable Orthodontic Bases (`Zócalos 3D`)**: Watertight **Horseshoe** and **Study** bases (solid or hollowed for resin savings) with optional embossed text.
- **Interactive Viewport & Chairside Presentation Mode (`F11`)**: Orbit, pan, pinch-to-zoom, persistent visibility & opacity HUD (`Sup.` / `Inf.`), camera presets, **3D Surface Caliper (`Regla 3D`, shortcut `M`)**, multi-step **Undo (`⌘Z` / `Ctrl+Z`)**, **live case-pipeline status tabs** & active-step guidance bar, selectable **Dark (Radiology) / Light (Clinic)** theme, and clean full-screen **Presentation Mode (`Presentar` / `F11`)** with floating HUD for patients.

### 2. Orthodontic Analysis (`Ortodoncia`)
- **Calibrated Mesiodistal Extraction & Editable Crowns (`6–6`)**: Connected-component filtering eliminates stray segmentation specks on neighboring teeth. Extracted chords are fully draggable on the STL surface alongside a manual 2-click caliper mode.
- **Editable Arch Perimeter Curve**: Smooth Ridge-regularized arch perimeter with **7 draggable control points** (Catmull-Rom spline) updating available space in real time.
- **Configurable Clinical Criteria (Persisted in `preferences.json`)**:
  - **Intermolar Width Criterion**: `Fosa central (6–6)`, `Cúspide mesiovestibular (6–6)`, or `McNamara palatal/lingual (6–6)`, measured horizontally on the occlusal plane (canine cusp tips for `3–3`).
  - **Missing-Tooth Policy (Bolton & Discrepancy)**: `Bloquear hasta completar` (strict `6/6`, `10/10`, `12/12` with missing FDI warnings) or `Estimar con homólogo contralateral` (with scaled reference fallback and estimation notes).
  - Automatic calculations are labeled with a manual-review clinical disclaimer.
- **Bolton Index**: Anterior (6) (`77.2 ± 1.65%`) and Overall (12) (`91.3 ± 1.91%`) with excess in mm ([Bolton, 1958](SOURCES.md)).
- **Mixed Dentition Space Analysis**: **Tanaka–Johnston (1974)**, **Moyers (1988, P50/P75/P85)**, and **Nance (1947)** leeway space with 1-click import of the lower 4 incisors from the 3D arch model.
- **3D Occlusogram (Opposing-Arch Contacts)**: Per-vertex clearance color map (`< 0.2 mm` heavy, `0.2–0.5 mm` light, `0.5–1.0 mm` close) with summary contact percentages for Upper and Lower arches.

### 3. CBCT / DICOM Viewer (`CBCT / DICOM`)
- **Single-File & Folder Loading**: Open mono-frame or **multi-frame `.dcm` files** or recursively load full DICOM series folders (plus drag & drop and a built-in synthetic **Demo CBCT** phantom).
- **External-Drive DICOM Support (No Vault Bloat)**: Configure a **DICOM root folder** (e.g., an external SSD/HDD) once in the CBCT panel; visits store only a portable relative reference inside the encrypted snapshot. If the drive is unplugged, the rest of the patient record opens normally and shows a clean reconnect/relocate prompt. *(Recommend **FileVault** / **BitLocker** on external drives storing real patient data.)*
- **Synchronized 4-Quadrant MPR**: **Axial**, **Coronal**, **Sagittal**, and **Curved Panoramic (OPG MIP)** with **1:1 mm arc-length resampling** and **7 draggable curve control points**.
- **GPU 3D Volume Raymarching (`wgpu` / WGSL)**: Native-resolution 60 fps rendering (with CPU fallback) featuring **4-step sub-voxel bisection**, **Blinn-Phong shading**, **7 modes** (**Hueso 3D**, **Dientes / Esmalte**, **Densidad ósea (HU)**, **MIP**, **Radiográfico**, **Tejido blando**, **Vía aérea**), and live **X / Y / Z Clip Box** slicing planes.
- **Dental CBCT Analysis Tools**:
  - **Perpendicular Cross-Sections** along the panoramic curve (linked live to the Axial view).
  - **Airway Analysis**: Total volume (`cm³`), minimum cross-sectional area (`mm²`), and jump-to-narrowest-slice button.
  - **2D Ruler (mm) & Angle (°)** directly on Axial/Coronal/Sagittal using real DICOM `PixelSpacing`.
  - **STL + CBCT ICP Alignment**: Registers loaded Upper/Lower STLs onto extracted cortical/enamel CBCT surface points via `trimmed_icp`.
  - **3D ↔ MPR Raycast Sync & FDI Sector Bar**: Double-clicking on the 3D CBCT volume snaps Axial, Coronal, Sagittal, and the perpendicular cross-section straight to that voxel; quick-jump FDI sector buttons (`18-17` … `27-28`) navigate along the panoramic curve.
- **Full Trackpad Ergonomics & Fullscreen (`⛶`)**: Pinch/wheel zoom, 3-finger/drag pan, 2-finger/right-drag orbit in 3D, 2-finger slice scrolling in MPR, double-click reset, and maximize/restore (`⛶` / `↙ 4 vistas` / `Esc`) on every quadrant.

### 4. 3D Registration (`ICP`) & Longitudinal Comparison
- **Date-to-Date Same-Arch Comparison**: Select any two saved visit dates to compare `Antes (Referencia)` vs. `Después (Móvil)`.
- **Initial 3-Point Kabsch + Trimmed ICP Refinement**: Configurable inlier ratio (default `80%`) with RMSE and **per-vertex mm distance heatmap**.

### 5. Crown Segmentation (`Coronas`) & Chairside Outcome Simulator (`Simulador`)
- **Native ONNX Segmentation (`iMeshSegNet`)**: 17-class FDI segmentation via ONNX Runtime (`ort`) cached permanently per STL content SHA-256 (`.seg.bin`), with adjacency smoothing and a 3D **FDI Correction Brush**.
- **Chairside Outcome Simulator & Multi-Plan Variants**: Rigid alignment plans along **Ovoide**, **Cuadrada**, or **Triangular** arch forms, optional **3D anatomical crown+root template matching** (University of Dundee CC-BY atlas), up to **4 switchable plan variants** per arch without duplicating the base STL or root meshes, and live **Antes (0%) ↔ Después (100%)** animation.

### 6. 2D Cephalometry (`Cefalometría 2D`)
- **In-Memory Radiograph Viewer**: PNG/JPG lateral cephalograms, panoramic & PA radiographs with cursor-anchored zoom, pan, ruler calibration (`px/mm`), **4× point-locator magnifier loupe**, **guided step-by-step digitization** by analysis with anatomical hints, explicit **AI low-confidence review alerts**, and optional 1-click **`CEPHA29`** auto-tracing.
- **Clinical Panels, Custom Wizard, Profilogram & Multi-Page Export**: **Steiner**, **Ricketts**, **Palatal & Soft Tissue (E-Line)**, **Björk–Jarabak**, **McNamara (1984)**, **Tweed & Wits (AO–BO)**, and **Downs & Kim (ODI/APDI)** using **Chilean-Latin norms (Wang et al., 2023)** alongside classical norms, a persistent **Custom Cephalometric Analysis Wizard** (4 formula types), and an interactive **SD Profilogram (Wigglegram)**. Exports to **Markdown** and multi-page **PDF** with configurable **Clinic / Doctor letterhead**.
- **ABO Longitudinal Superimposition (`T0 vs T1`)**: Regional and cranial-base registration (`S–N`, `Ba–N`, `ANS–PNS`, `Go–Gn`) across saved visits (or manual `T0` snapshot) with `Δ` summary table and amber overlay.
- **Interactive 2D VTO / STO Simulator**: Educational profile displacement sliders (`Maxilar`, `Mandíbula`, `U1`, `L1`), up to **4 saved plan variants with side-by-side overlay comparison** (`verde` vs. `celeste`), and live `24×16` mesh morphing of the overlaid profile photograph.

### 7. Clinical Photography (`Fotografías`)
- **9-View Orthodontic Cross Montage**: 4 extraoral 3:4 views + 5 intraoral views with native `.heic`/`.heif` support, non-destructive edits, full-screen lightbox, optional local AI (`YuNet` + `CLIP`), optional **uniform studio background matting** (`Xenova/modnet`, Apache-2.0, ~6.6 MB), **2D facial aesthetics guides** (thirds, fifths & `G'–Sn–Pog'` convexity), **Before/After curtain comparator** across saved visits, and **PNG montage export**.

### 8. Dataset & Research Tools (`tools/md_labeler` & `scripts/`)
- **Anonymous M–D Dataset Export**: Export normalized 512-point crown clouds + adjusted mesiodistal endpoints directly from OrthoCraft with zero patient metadata.
- **Standalone Browser Labeler** ([tools/md_labeler/](tools/md_labeler/README.md)): Zero-dependency Three.js web tool for rapid batch annotation of STL scans.
- **Colab Training Notebook**: [scripts/train_crown_md_landmarks.ipynb](scripts/train_crown_md_landmarks.ipynb) for training and exporting `MiniPointNetMD` ONNX models.

---

## Architecture

```text
crates/
├── orthocraft-core     # Headless f64 geometry: STL I/O, BVH, Kabsch+Trimmed ICP, 3D bases,
│                       # crown segmentation (+ optional ONNX), outcome simulator, M–D dataset export
├── orthocraft-ortho    # Headless orthodontic math: transverse widths, arch discrepancy, Bolton 6/12
├── orthocraft-ceph     # Headless 2D cephalometry: Steiner, Ricketts, Björk-Jarabak, CEPHA29, MD/PDF export
├── orthocraft-dicom    # Headless CBCT/DICOM parser (mono/multi-frame & folder), MPR, OPG, cross-sections,
│                       # airway analysis, bone density & CPU 3D raymarching fallback
├── orthocraft-vault    # Encrypted local patient vault (XChaCha20-Poly1305 + Argon2id + OS Keychain + SQLite)
├── orthocraft-render   # Native wgpu 3D mesh & GPU CBCT volume raymarching renderer (WGSL)
├── orthocraft-app      # Thin desktop GUI shell (eframe/egui) + persistent clinician preferences
└── orthocraft-cli      # Headless CLI & stdio JSON-RPC 2.0 MCP server
```

---

## Installation (Build from Source)

> **Why build from source in `v0.1.15-preview`?**  
> Pre-built unsigned binaries trigger **macOS Gatekeeper** and **Windows SmartScreen** warnings until notarized releases are published. Compiling locally with Rust takes ~2–3 minutes on the first run and runs natively with zero Gatekeeper warnings.

### Quick Install with AI (Recommended for Non-Developers)

Don't want to type terminal commands? Install **[OpenCode](https://opencode.ai)** (recommended for fast local setup) — or use any AI coding assistant (Claude Code, Codex, Antigravity, Cursor) — and paste this prompt:

```text
Install and run OrthoCraft (https://github.com/DrParraLabs/OrthoCraft) on my computer so I can open it like a normal app (no terminal needed afterwards).
1. Detect my OS (macOS, Windows, or Linux) and architecture.
2. Check if Git, Rust (cargo/rustup), and the required native build dependencies are installed; install anything missing (on macOS: Xcode Command Line Tools; on Windows: Visual Studio C++ Build Tools; on Linux: build-essential, pkg-config, libdbus-1-dev, libgtk-3-dev, libxkbcommon-dev, libwayland-dev, libssl-dev).
3. Clone https://github.com/DrParraLabs/OrthoCraft.git into a sensible folder (e.g., ~/OrthoCraft) or update it if it already exists.
4. Build the release binary once with: cargo build --release --bin OrthoCraft
5. Create a native app launcher so I never need to use the terminal again:
   - On macOS: run ./scripts/install_macos_app.sh to install /Applications/OrthoCraft.app (with icon, Spotlight & Dock support).
   - On Windows: run .\scripts\install_windows_app.ps1 to create Desktop and Start Menu shortcuts (with icon) pointing to target\release\OrthoCraft.exe.
   - On Linux: run ./scripts/install_linux_app.sh to install ~/.local/share/applications/orthocraft.desktop (with icon) pointing to target/release/OrthoCraft.
6. Launch OrthoCraft and tell me briefly that future updates can be installed from inside the app using the "Actualizar" button (top bar).
```

<details>
<summary><strong>Prompt en español</strong></summary>

```text
Instala OrthoCraft (https://github.com/DrParraLabs/OrthoCraft) en mi computador para que quede como una app normal (sin volver a usar la terminal).
1. Detecta mi sistema operativo (macOS, Windows o Linux) y arquitectura.
2. Verifica si tengo instalados Git, Rust (cargo/rustup) y las dependencias nativas necesarias; instala lo que falte (en macOS: Xcode Command Line Tools; en Windows: Visual Studio C++ Build Tools; en Linux: build-essential, pkg-config, libdbus-1-dev, libgtk-3-dev, libxkbcommon-dev, libwayland-dev, libssl-dev).
3. Clona https://github.com/DrParraLabs/OrthoCraft.git en una carpeta ordenada (por ejemplo ~/OrthoCraft) o actualízala si ya existe.
4. Compila el binario release una sola vez con: cargo build --release --bin OrthoCraft
5. Crea un acceso nativo para abrirla como cualquier programa:
   - En macOS: ejecuta ./scripts/install_macos_app.sh para instalar /Applications/OrthoCraft.app (con ícono, Spotlight y Dock).
   - En Windows: ejecuta .\scripts\install_windows_app.ps1 para crear los accesos directos en Escritorio y Menú Inicio (con ícono) hacia target\release\OrthoCraft.exe.
   - En Linux: ejecuta ./scripts/install_linux_app.sh para instalar ~/.local/share/applications/orthocraft.desktop (con ícono) apuntando a target/release/OrthoCraft.
6. Abre OrthoCraft y recuérdame brevemente que las próximas actualizaciones se instalan desde dentro de la app con el botón "Actualizar" (barra superior).
```

</details>

### One-Command Install (Auto-Installs Rust & Dependencies)

- **macOS & Linux:**
  ```bash
  curl -fsSL https://orthocraft.drparra.app/install.sh | bash
  ```
- **Windows (PowerShell):**
  ```powershell
  irm https://orthocraft.drparra.app/install.ps1 | iex
  ```

Both scripts ([`scripts/install.sh`](scripts/install.sh) / [`scripts/install.ps1`](scripts/install.ps1)) install missing dependencies (Rust/Git and native build libraries on Linux), clone into `~/OrthoCraft`, build the release binary once, and install the native app launcher (`/Applications/OrthoCraft.app`, Desktop/Start Menu shortcut, or `.desktop` entry). Future updates work in **1 click** inside the app via the **«Actualizar»** button.

### macOS (Apple Silicon & Intel)

```bash
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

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
sudo apt-get update && sudo apt-get install -y \
  build-essential pkg-config libdbus-1-dev libgtk-3-dev libxkbcommon-dev libwayland-dev libssl-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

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

# Start stdio JSON-RPC 2.0 MCP server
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
- [x] **Phase 2A**: Kabsch + Trimmed ICP registration with mm distance heatmap, `iMeshSegNet` ONNX crown segmentation, editable `6–6` crown caliper.
- [x] **Phase 2B**: Chairside outcome simulator (`Antes ↔ Después`), 9-view clinical photography cross montage & editor, Zero-Knowledge encrypted local patient vault (`XChaCha20-Poly1305` + `Argon2id` + OS Keychain), headless CLI & MCP server.
- [x] **Phase 3A**: 3D-printable model bases (`Zócalos 3D`), date-separated STLs & longitudinal ICP, configurable intermolar/Bolton policies & persistent clinician preferences, standalone `M–D` labeler & Colab notebook.
- [x] **Phase 3B**: Native **CBCT / DICOM** viewer (MPR, isotropic OPG, **60 fps GPU 3D volume raymarching** with 7 modes, Clip Box, cross-sections, airway volume, 2D ruler/angle, STL+CBCT ICP).
- [ ] **Phase 4**: CBCT reference path persistence in visits, interactive visual STL+CBCT overlay in 3D, staged aligner STL export, automated facial/background AI photo alignment, and `Q3DC` 3D cephalometry.

---

## License & Citations

- Licensed under the **[PolyForm Noncommercial License 1.0.0](LICENSE)** (source-available, non-commercial use).
- Clinical norms, geometric algorithms, and third-party model attributions are documented in [SOURCES.md](SOURCES.md) and [NOTICE.md](NOTICE.md).
- Support ongoing open development via **[GitHub Sponsors](https://github.com/sponsors/Croxz3669)**.
