use std::path::Path;

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, TextureHandle,
    TextureOptions, Ui, Vec2,
};
use egui_wgpu::{Callback, RenderState};
use orthocraft_core::{ArchKind, MeshBvh, TriangleMesh, trimmed_icp};
use orthocraft_dicom::{
    AirwayAnalysis, DicomVolume, MprPlane, PanoramicProjectionMode, VolumeRenderMode, WindowPreset,
    compute_airway_analysis, estimate_auto_arch_curve_at_z_mm, eval_catmull_rom_2d,
    extract_cbct_surface_points, generate_demo_cbct, load_dicom_path,
    panoramic_curve_point_and_normal, project_xy_onto_panoramic_curve, raycast_volume_3d_mm,
    reconstruct_cross_section_tilted_rgba, reconstruct_panoramic_rgba, render_mpr_slice_rgba,
    render_volume_3d_rgba,
};
use orthocraft_render::{VolumeRenderParams, VolumeViewportCallback, remove_volume, upload_volume};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DicomToolMode {
    #[default]
    Navigate,
    MeasureMm,
    MeasureAngle,
}

#[derive(Debug, Clone)]
pub struct DicomMeasure2D {
    pub plane: MprPlane,
    pub pts_mm: Vec<[f64; 2]>,
}

impl DicomMeasure2D {
    pub fn display_value(&self) -> Option<String> {
        match self.pts_mm.len() {
            2 => {
                let dx = self.pts_mm[1][0] - self.pts_mm[0][0];
                let dy = self.pts_mm[1][1] - self.pts_mm[0][1];
                Some(format!("{:.2} mm", (dx * dx + dy * dy).sqrt()))
            }
            3 => {
                let a = [
                    self.pts_mm[0][0] - self.pts_mm[1][0],
                    self.pts_mm[0][1] - self.pts_mm[1][1],
                ];
                let b = [
                    self.pts_mm[2][0] - self.pts_mm[1][0],
                    self.pts_mm[2][1] - self.pts_mm[1][1],
                ];
                let la = (a[0] * a[0] + a[1] * a[1]).sqrt();
                let lb = (b[0] * b[0] + b[1] * b[1]).sqrt();
                if la < 1e-6 || lb < 1e-6 {
                    return None;
                }
                let cos_t = ((a[0] * b[0] + a[1] * b[1]) / (la * lb)).clamp(-1.0, 1.0);
                Some(format!("{:.1}°", cos_t.acos().to_degrees()))
            }
            _ => None,
        }
    }
}

fn draw_slice_measurements(
    painter: &egui::Painter,
    plane: MprPlane,
    measures: &[DicomMeasure2D],
    pending: Option<&DicomMeasure2D>,
    to_screen: impl Fn([f64; 2]) -> Pos2,
) {
    for m in measures.iter().chain(pending) {
        if m.plane != plane || m.pts_mm.is_empty() {
            continue;
        }
        let spts: Vec<Pos2> = m.pts_mm.iter().map(|&p| to_screen(p)).collect();
        for w in spts.windows(2) {
            painter.line_segment([w[0], w[1]], Stroke::new(2.0, ACCENT_AMBER));
        }
        for &sp in &spts {
            painter.circle_filled(sp, 3.5, ACCENT_AMBER);
            painter.circle_stroke(sp, 4.5, Stroke::new(1.0, Color32::WHITE));
        }
        if let (Some(txt), Some(&last_pt)) = (m.display_value(), spts.last()) {
            let anchor = last_pt + Vec2::new(6.0, -8.0);
            painter.text(
                anchor,
                egui::Align2::LEFT_BOTTOM,
                txt,
                egui::FontId::proportional(11.0),
                ACCENT_AMBER,
            );
        }
    }
}

use crate::theme::{
    ACCENT_AMBER, ACCENT_EMERALD, ACCENT_ROSE, ACCENT_TEAL, BORDER_SUBTLE, TEXT_MUTED, card_frame,
    inspector_section,
};

#[derive(Debug, Clone, Copy)]
struct SliceView2D {
    zoom: f32,
    pan: Vec2,
}

impl Default for SliceView2D {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: Vec2::ZERO,
        }
    }
}

fn fit_image_rect_view(bounds: Rect, tex_size: Vec2, view: SliceView2D) -> Rect {
    let base = fit_image_rect(bounds, tex_size);
    let size = base.size() * view.zoom.clamp(1.0, 8.0);
    Rect::from_center_size(base.center() + view.pan, size)
}

fn handle_mpr_zoom_pan_slice(
    ui: &Ui,
    resp: &egui::Response,
    view: &mut SliceView2D,
    slice_idx: &mut usize,
    max_slice: usize,
    dirty: &mut bool,
    allow_pan_drag: bool,
) {
    if resp.double_clicked() {
        *view = SliceView2D::default();
    }
    if allow_pan_drag && resp.dragged_by(egui::PointerButton::Primary) {
        view.pan += resp.drag_delta();
    }
    if resp.hovered() {
        let (scroll_delta, pinch, modifiers, has_line_wheel) = ui.input(|i| {
            let line_wheel = i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Line,
                        ..
                    }
                )
            });
            (
                i.smooth_scroll_delta,
                i.zoom_delta(),
                i.modifiers,
                line_wheel,
            )
        });
        if (pinch - 1.0).abs() > 1e-4 {
            view.zoom = (view.zoom * pinch).clamp(1.0, 8.0);
            if view.zoom <= 1.01 {
                view.pan = Vec2::ZERO;
            }
        } else if scroll_delta.y.abs() > 1.5 {
            if has_line_wheel || modifiers.command || modifiers.ctrl {
                let factor = (scroll_delta.y * 0.0025).exp();
                view.zoom = (view.zoom * factor).clamp(1.0, 8.0);
                if view.zoom <= 1.01 {
                    view.pan = Vec2::ZERO;
                }
            } else {
                let delta = if scroll_delta.y > 0.0 {
                    1isize
                } else {
                    -1isize
                };
                let next = (*slice_idx as isize + delta).clamp(0, max_slice as isize) as usize;
                if next != *slice_idx {
                    *slice_idx = next;
                    *dirty = true;
                }
            }
        }
    }
}

pub struct DicomUiState {
    pub volume: Option<DicomVolume>,
    pub axial_idx: usize,
    pub coronal_idx: usize,
    pub sagittal_idx: usize,
    pub preset: WindowPreset,
    pub window_width: f32,
    pub window_level: f32,
    pub pano_slab_mm: f64,
    pub pano_projection: PanoramicProjectionMode,
    pub arch_curve_mm: Vec<[f64; 2]>,
    pub dragging_curve_pt: Option<usize>,
    pub show_crosshair: bool,
    pub show_pano_curve: bool,
    pub quadrant4_3d: bool,
    pub maximized_quadrant: Option<usize>,
    pub vol_mode: VolumeRenderMode,
    pub vol_yaw: f32,
    pub vol_pitch: f32,
    pub vol_zoom: f32,
    pub vol_pan_mm: [f32; 2],
    pub vol_thresh_offset: f32,
    pub vol_is_dragging: bool,
    pub clip_min: [f32; 3],
    pub clip_max: [f32; 3],
    pub cross_pos_frac: f64,
    pub cross_width_mm: f64,
    /// Cross-section obliquity tilt rotated around the arch tangent, clamped to ±30°.
    pub cross_tilt_deg: f64,
    pub airway_result: Option<AirwayAnalysis>,
    pub tool_mode: DicomToolMode,
    pub pending_measure: Option<DicomMeasure2D>,
    pub measurements: Vec<DicomMeasure2D>,
    pub icp_target_arch: ArchKind,
    pub icp_status: Option<String>,
    view_axial: SliceView2D,
    view_coronal: SliceView2D,
    view_sagittal: SliceView2D,
    pub status: Option<String>,
    pub status_is_error: bool,
    pub auto_arch_hint: Option<String>,
    /// Configured external drive root folder for DICOM series (persisted in `preferences.json`).
    pub dicom_root_dir: Option<String>,
    pub dicom_root_changed: bool,
    /// Path reference linked to the active patient visit (relative to `dicom_root_dir` when inside
    /// it, otherwise absolute). Heavy DICOM bytes are NEVER copied into the encrypted vault.
    pub linked_dicom_ref: Option<String>,
    /// Set when the active visit links a DICOM path that is currently unreachable (e.g. external
    /// drive unplugged or moved).
    pub linked_dicom_missing: Option<std::path::PathBuf>,

    // Cached GPU textures (re-rendered only when dirty)
    tex_axial: Option<TextureHandle>,
    tex_coronal: Option<TextureHandle>,
    tex_sagittal: Option<TextureHandle>,
    tex_pano: Option<TextureHandle>,
    tex_cross: Option<TextureHandle>,
    tex_vol3d: Option<TextureHandle>,
    gpu_uploaded: bool,
    pub gpu_needs_release: bool,
    dirty_axial: bool,
    dirty_coronal: bool,
    dirty_sagittal: bool,
    dirty_pano: bool,
    dirty_cross: bool,
    dirty_vol3d: bool,
}

impl Default for DicomUiState {
    fn default() -> Self {
        let (w, l) = WindowPreset::Bone.window_level();
        Self {
            volume: None,
            axial_idx: 0,
            coronal_idx: 0,
            sagittal_idx: 0,
            preset: WindowPreset::Bone,
            window_width: w,
            window_level: l,
            pano_slab_mm: 8.0,
            pano_projection: PanoramicProjectionMode::Mip,
            arch_curve_mm: Vec::new(),
            dragging_curve_pt: None,
            show_crosshair: true,
            show_pano_curve: true,
            quadrant4_3d: false,
            maximized_quadrant: None,
            vol_mode: VolumeRenderMode::Bone3D,
            vol_yaw: 0.35,
            vol_pitch: 0.12,
            vol_zoom: 1.0,
            vol_pan_mm: [0.0, 0.0],
            vol_thresh_offset: 0.0,
            vol_is_dragging: false,
            clip_min: [0.0, 0.0, 0.0],
            clip_max: [1.0, 1.0, 1.0],
            cross_pos_frac: 0.5,
            cross_width_mm: 24.0,
            cross_tilt_deg: 0.0,
            airway_result: None,
            tool_mode: DicomToolMode::Navigate,
            pending_measure: None,
            measurements: Vec::new(),
            icp_target_arch: ArchKind::Upper,
            icp_status: None,
            view_axial: SliceView2D::default(),
            view_coronal: SliceView2D::default(),
            view_sagittal: SliceView2D::default(),
            status: None,
            status_is_error: false,
            auto_arch_hint: None,
            dicom_root_dir: None,
            dicom_root_changed: false,
            linked_dicom_ref: None,
            linked_dicom_missing: None,
            tex_axial: None,
            tex_coronal: None,
            tex_sagittal: None,
            tex_pano: None,
            tex_cross: None,
            tex_vol3d: None,
            gpu_uploaded: false,
            gpu_needs_release: false,
            dirty_axial: true,
            dirty_coronal: true,
            dirty_sagittal: true,
            dirty_pano: true,
            dirty_cross: true,
            dirty_vol3d: true,
        }
    }
}

impl DicomUiState {
    pub fn clear_case(&mut self) {
        self.volume = None;
        self.axial_idx = 0;
        self.coronal_idx = 0;
        self.sagittal_idx = 0;
        self.arch_curve_mm.clear();
        self.dragging_curve_pt = None;
        self.tex_axial = None;
        self.tex_coronal = None;
        self.tex_sagittal = None;
        self.tex_pano = None;
        self.tex_cross = None;
        self.tex_vol3d = None;
        self.gpu_uploaded = false;
        self.gpu_needs_release = true;
        self.vol_is_dragging = false;
        self.maximized_quadrant = None;
        self.clip_min = [0.0, 0.0, 0.0];
        self.clip_max = [1.0, 1.0, 1.0];
        self.cross_tilt_deg = 0.0;
        self.airway_result = None;
        self.pending_measure = None;
        self.measurements.clear();
        self.icp_status = None;
        self.view_axial = SliceView2D::default();
        self.view_coronal = SliceView2D::default();
        self.view_sagittal = SliceView2D::default();
        self.status = None;
        self.status_is_error = false;
        self.auto_arch_hint = None;
        self.linked_dicom_ref = None;
        self.linked_dicom_missing = None;
    }

    pub fn set_volume(&mut self, vol: DicomVolume) {
        self.axial_idx = vol.dims[2] / 2;
        self.coronal_idx = vol.dims[1] / 2;
        self.sagittal_idx = vol.dims[0] / 2;
        self.arch_curve_mm = vol.default_panoramic_curve_mm();
        self.status = Some(format!(
            "CBCT cargado: {} × {} × {} vóxeles ({:.2} mm)",
            vol.dims[0], vol.dims[1], vol.dims[2], vol.spacing_mm[0]
        ));
        self.status_is_error = false;
        self.volume = Some(vol);
        self.gpu_uploaded = false;
        self.gpu_needs_release = true;
        self.mark_all_dirty();
    }

    pub fn make_dicom_ref(root: Option<&str>, path: &Path) -> String {
        if let Some(root_str) = root
            && !root_str.trim().is_empty()
        {
            let root_path = Path::new(root_str.trim());
            if let Ok(rel) = path.strip_prefix(root_path) {
                return rel.to_string_lossy().to_string();
            }
        }
        path.display().to_string()
    }

    pub fn resolve_dicom_ref(root: Option<&str>, raw_ref: &str) -> std::path::PathBuf {
        let p = Path::new(raw_ref);
        if p.is_absolute() {
            return p.to_path_buf();
        }
        if let Some(root_str) = root
            && !root_str.trim().is_empty()
        {
            return Path::new(root_str.trim()).join(p);
        }
        p.to_path_buf()
    }

    pub fn load_from_path(&mut self, path: &Path) {
        match load_dicom_path(path) {
            Ok(vol) => {
                self.linked_dicom_ref =
                    Some(Self::make_dicom_ref(self.dicom_root_dir.as_deref(), path));
                self.linked_dicom_missing = None;
                self.set_volume(vol);
            }
            Err(err) => {
                self.status = Some(err.to_string());
                self.status_is_error = true;
            }
        }
    }

    pub fn restore_external_ref(&mut self, raw_ref: Option<&str>) {
        self.clear_case();
        let Some(r) = raw_ref.map(str::trim).filter(|s| !s.is_empty()) else {
            return;
        };
        self.linked_dicom_ref = Some(r.to_string());
        let resolved = Self::resolve_dicom_ref(self.dicom_root_dir.as_deref(), r);
        if resolved.exists() {
            match load_dicom_path(&resolved) {
                Ok(vol) => {
                    self.linked_dicom_missing = None;
                    self.set_volume(vol);
                }
                Err(err) => {
                    self.linked_dicom_missing = Some(resolved);
                    self.status = Some(err.to_string());
                    self.status_is_error = true;
                }
            }
        } else {
            self.linked_dicom_missing = Some(resolved);
        }
    }

    pub fn load_demo(&mut self) {
        self.set_volume(generate_demo_cbct());
    }

    pub fn mark_all_dirty(&mut self) {
        self.dirty_axial = true;
        self.dirty_coronal = true;
        self.dirty_sagittal = true;
        self.dirty_pano = true;
        self.dirty_cross = true;
        self.dirty_vol3d = true;
    }

    pub fn align_stl_to_cbct(&mut self, arch_mesh: &TriangleMesh) {
        let Some(ref vol) = self.volume else {
            self.icp_status = Some("Carga primero un CBCT / DICOM.".into());
            return;
        };
        let range = (vol.max_hu as f32 - vol.min_hu as f32).max(1.0);
        let thr_enamel = (vol.min_hu as f32 + range * 0.62).clamp(600.0, 1800.0);
        let surf_pts = extract_cbct_surface_points(vol, thr_enamel, 2400);
        if surf_pts.len() < 40 {
            self.icp_status = Some("No se encontraron suficientes puntos óseos/dentales.".into());
            return;
        }
        let mut cbct_pos = Vec::with_capacity(surf_pts.len() * 3);
        let mut cbct_idx = Vec::with_capacity(surf_pts.len() * 3);
        let e = vol.spacing_mm[0].max(0.25) * 0.5;
        for (i, &[x, y, z]) in surf_pts.iter().enumerate() {
            let b = (i * 3) as u32;
            cbct_pos.push(glam::DVec3::new(x, y, z));
            cbct_pos.push(glam::DVec3::new(x + e, y, z));
            cbct_pos.push(glam::DVec3::new(x, y + e, z));
            cbct_idx.extend_from_slice(&[b, b + 1, b + 2]);
        }
        let Ok(cbct_mesh) = TriangleMesh::from_indexed("CBCT_Surface", cbct_pos, cbct_idx) else {
            self.icp_status = Some("No se pudo construir malla proxy del CBCT.".into());
            return;
        };
        let cbct_bvh = MeshBvh::build(&cbct_mesh);
        let res = trimmed_icp(
            arch_mesh,
            &cbct_mesh,
            &cbct_bvh,
            glam::DMat4::IDENTITY,
            orthocraft_core::IcpConfig {
                trim_ratio: 0.70,
                max_iterations: 20,
                ..Default::default()
            },
        );
        match res {
            Some(icp) => {
                self.icp_status = Some(format!(
                    "✓ ICP STL→CBCT ({}): RMSE {:.2} mm · {} pts ({} iter.)",
                    self.icp_target_arch.label(),
                    icp.rmse_mm,
                    surf_pts.len(),
                    icp.iterations
                ));
            }
            None => {
                self.icp_status = Some("ICP no convergió; alinea manualmente el origen.".into());
            }
        }
    }

    pub fn add_measure_click(&mut self, plane: MprPlane, pt_mm: [f64; 2]) {
        let needed = match self.tool_mode {
            DicomToolMode::MeasureMm => 2,
            DicomToolMode::MeasureAngle => 3,
            DicomToolMode::Navigate => return,
        };
        let entry = self.pending_measure.get_or_insert_with(|| DicomMeasure2D {
            plane,
            pts_mm: Vec::new(),
        });
        if entry.plane != plane {
            *entry = DicomMeasure2D {
                plane,
                pts_mm: vec![pt_mm],
            };
            return;
        }
        entry.pts_mm.push(pt_mm);
        if entry.pts_mm.len() >= needed
            && let Some(done) = self.pending_measure.take()
        {
            self.measurements.push(done);
        }
    }

    pub fn focus_mpr_at_mm(&mut self, p_mm: [f64; 3]) {
        let Some(ref vol) = self.volume else {
            return;
        };
        let [nx, ny, nz] = vol.dims;
        let sp = vol.spacing_mm;
        self.sagittal_idx = ((p_mm[0] / sp[0].max(1e-6)).round() as isize)
            .clamp(0, nx.saturating_sub(1) as isize) as usize;
        self.coronal_idx = ((p_mm[1] / sp[1].max(1e-6)).round() as isize)
            .clamp(0, ny.saturating_sub(1) as isize) as usize;
        self.axial_idx = ((p_mm[2] / sp[2].max(1e-6)).round() as isize)
            .clamp(0, nz.saturating_sub(1) as isize) as usize;
        self.dirty_axial = true;
        self.dirty_coronal = true;
        self.dirty_sagittal = true;
        if let Some(frac) = project_xy_onto_panoramic_curve(&self.arch_curve_mm, [p_mm[0], p_mm[1]])
        {
            self.cross_pos_frac = frac;
            self.dirty_cross = true;
        }
        self.status = Some(format!(
            "Cortes MPR centrados en ({:.1}, {:.1}, {:.1} mm)",
            p_mm[0], p_mm[1], p_mm[2]
        ));
        self.status_is_error = false;
    }

    pub fn jump_to_arch_fraction(&mut self, frac: f64) {
        let f = frac.clamp(0.0, 1.0);
        self.cross_pos_frac = f;
        self.dirty_cross = true;
        if let (Some(vol), Some((xy, _))) = (
            self.volume.as_ref(),
            panoramic_curve_point_and_normal(&self.arch_curve_mm, f),
        ) {
            let z_mm = self.axial_idx as f64 * vol.spacing_mm[2];
            let [nx, ny, _] = vol.dims;
            let sp = vol.spacing_mm;
            self.sagittal_idx = ((xy[0] / sp[0].max(1e-6)).round() as isize)
                .clamp(0, nx.saturating_sub(1) as isize) as usize;
            self.coronal_idx = ((xy[1] / sp[1].max(1e-6)).round() as isize)
                .clamp(0, ny.saturating_sub(1) as isize) as usize;
            self.dirty_axial = true;
            self.dirty_coronal = true;
            self.dirty_sagittal = true;
            self.status = Some(format!(
                "Sector dental en ({:.1}, {:.1}, {:.1} mm)",
                xy[0], xy[1], z_mm
            ));
            self.status_is_error = false;
        }
    }

    fn ensure_textures(&mut self, ctx: &egui::Context) {
        let Some(ref vol) = self.volume else {
            return;
        };
        if self.dirty_axial {
            let (w, h, rgba) = render_mpr_slice_rgba(
                vol,
                MprPlane::Axial,
                self.axial_idx,
                self.window_width,
                self.window_level,
            );
            let img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            self.tex_axial = Some(ctx.load_texture("cbct_axial", img, TextureOptions::LINEAR));
            self.dirty_axial = false;
        }
        if self.dirty_coronal {
            let (w, h, rgba) = render_mpr_slice_rgba(
                vol,
                MprPlane::Coronal,
                self.coronal_idx,
                self.window_width,
                self.window_level,
            );
            let img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            self.tex_coronal = Some(ctx.load_texture("cbct_coronal", img, TextureOptions::LINEAR));
            self.dirty_coronal = false;
        }
        if self.dirty_sagittal {
            let (w, h, rgba) = render_mpr_slice_rgba(
                vol,
                MprPlane::Sagittal,
                self.sagittal_idx,
                self.window_width,
                self.window_level,
            );
            let img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            self.tex_sagittal =
                Some(ctx.load_texture("cbct_sagittal", img, TextureOptions::LINEAR));
            self.dirty_sagittal = false;
        }
        if !self.quadrant4_3d && self.dirty_pano {
            let (w, h, rgba) = reconstruct_panoramic_rgba(
                vol,
                &self.arch_curve_mm,
                self.pano_slab_mm,
                self.pano_projection,
                self.window_width,
                self.window_level,
            );
            let img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            self.tex_pano = Some(ctx.load_texture("cbct_pano", img, TextureOptions::LINEAR));
            self.dirty_pano = false;
        }
        if self.dirty_cross {
            let (w, h, rgba) = reconstruct_cross_section_tilted_rgba(
                vol,
                &self.arch_curve_mm,
                self.cross_pos_frac,
                self.cross_width_mm,
                self.cross_tilt_deg,
                self.window_width,
                self.window_level,
            );
            let img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            self.tex_cross = Some(ctx.load_texture("cbct_cross", img, TextureOptions::LINEAR));
            self.dirty_cross = false;
        }
        if self.quadrant4_3d && !self.gpu_uploaded && self.dirty_vol3d {
            let res = if self.vol_is_dragging {
                172
            } else if self.maximized_quadrant == Some(3) {
                560
            } else {
                420
            };
            let rgba = render_volume_3d_rgba(
                vol,
                self.vol_mode,
                self.vol_yaw,
                self.vol_pitch,
                self.vol_zoom,
                self.vol_pan_mm,
                res,
                res,
                self.vol_thresh_offset,
            );
            let img = ColorImage::from_rgba_unmultiplied([res, res], &rgba);
            self.tex_vol3d = Some(ctx.load_texture("cbct_vol3d", img, TextureOptions::LINEAR));
            self.dirty_vol3d = false;
        }
    }
}

/// Ordered 16-position FDI odontogram along the panoramic arch curve
/// (`right posterior -> midline -> left posterior`), pairing upper and lower homologues.
pub const CBCT_ODONTOGRAM_16: [(u8, u8, f64); 16] = [
    (18, 48, 0.04),
    (17, 47, 0.10),
    (16, 46, 0.16),
    (15, 45, 0.22),
    (14, 44, 0.28),
    (13, 43, 0.34),
    (12, 42, 0.40),
    (11, 41, 0.46),
    (21, 31, 0.54),
    (22, 32, 0.60),
    (23, 33, 0.66),
    (24, 34, 0.72),
    (25, 35, 0.78),
    (26, 36, 0.84),
    (27, 37, 0.90),
    (28, 38, 0.96),
];

/// Interactive 16-tooth visual FDI odontogram strip that highlights the tooth nearest
/// `dicom.cross_pos_frac` and jumps synchronized MPR + cross-section slices on click.
fn draw_cbct_odontogram_strip(ui: &mut Ui, dicom: &mut DicomUiState) {
    let pal = crate::theme::palette(ui.ctx());
    let avail_w = ui.available_width().max(220.0);
    let height = 44.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, height), Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CornerRadius::same(6), pal.bg_card);
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0, pal.border_subtle),
        egui::StrokeKind::Inside,
    );

    let cell_w = rect.width() / 16.0;
    let midline_x = rect.left() + cell_w * 8.0;
    painter.line_segment(
        [
            Pos2::new(midline_x, rect.top() + 3.0),
            Pos2::new(midline_x, rect.bottom() - 3.0),
        ],
        Stroke::new(1.0, ACCENT_TEAL.gamma_multiply(0.55)),
    );

    let nearest_idx = CBCT_ODONTOGRAM_16
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            (a.2 - dicom.cross_pos_frac)
                .abs()
                .total_cmp(&(b.2 - dicom.cross_pos_frac).abs())
        })
        .map(|(i, _)| i);

    let mut clicked_tooth: Option<(u8, u8, f64)> = None;
    for (i, &(sup, inf, frac)) in CBCT_ODONTOGRAM_16.iter().enumerate() {
        let cell = Rect::from_min_size(
            Pos2::new(rect.left() + i as f32 * cell_w, rect.top()),
            Vec2::new(cell_w, rect.height()),
        );
        let resp = ui.interact(
            cell,
            ui.scope_id().with(("cbct_odo_cell", sup)),
            Sense::click(),
        );
        let active = nearest_idx == Some(i) && (dicom.cross_pos_frac - frac).abs() <= 0.06;
        let hovered = resp.hovered();

        let crown_h = match sup % 10 {
            6..=8 => 17.0,
            4..=5 => 15.0,
            3 => 16.0,
            _ => 14.0,
        };
        let crown_w = (cell_w - 2.6).max(6.0);
        let crown_rect = Rect::from_center_size(
            Pos2::new(cell.center().x, rect.top() + 18.0),
            Vec2::new(crown_w, crown_h),
        );
        let fill = if active {
            Color32::from_rgba_unmultiplied(16, 185, 129, 95)
        } else if hovered {
            Color32::from_rgba_unmultiplied(56, 189, 248, 65)
        } else {
            Color32::from_rgba_unmultiplied(203, 213, 225, 32)
        };
        let border = if active {
            Stroke::new(1.3, ACCENT_EMERALD)
        } else if hovered {
            Stroke::new(1.1, ACCENT_TEAL)
        } else {
            Stroke::new(0.7, pal.border_subtle)
        };
        let radius = if sup % 10 == 3 { 4 } else { 3 };
        painter.rect_filled(crown_rect, CornerRadius::same(radius), fill);
        painter.rect_stroke(
            crown_rect,
            CornerRadius::same(radius),
            border,
            egui::StrokeKind::Inside,
        );

        let txt_col = if active {
            ACCENT_EMERALD
        } else if hovered {
            Color32::WHITE
        } else {
            pal.text_muted
        };
        painter.text(
            crown_rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("{sup}"),
            egui::FontId::proportional(if cell_w >= 17.0 { 8.0 } else { 6.8 }),
            txt_col,
        );
        painter.text(
            Pos2::new(cell.center().x, rect.bottom() - 6.5),
            egui::Align2::CENTER_CENTER,
            format!("{inf}"),
            egui::FontId::proportional(if cell_w >= 17.0 { 6.8 } else { 5.8 }),
            pal.text_muted.gamma_multiply(0.7),
        );

        if resp
            .on_hover_text(format!(
                "FDI {sup} / {inf} — Clic para centrar cortes MPR y transversal"
            ))
            .clicked()
        {
            clicked_tooth = Some((sup, inf, frac));
        }
    }

    if let Some((sup, inf, frac)) = clicked_tooth {
        dicom.jump_to_arch_fraction(frac);
        dicom.status = Some(format!(
            "Pieza FDI {sup}/{inf} centrada en MPR y corte transversal"
        ));
        dicom.status_is_error = false;
    }
}

pub fn draw_dicom_side_panel(
    ui: &mut Ui,
    dicom: &mut DicomUiState,
    upper_mesh: Option<&TriangleMesh>,
    lower_mesh: Option<&TriangleMesh>,
) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.label(RichText::new("CBCT / DICOM").strong().size(15.0));
        ui.label(
            RichText::new("MPR sincronizado + reconstrucción panorámica curva (OPG).")
                .size(11.0)
                .color(TEXT_MUTED),
        );
        ui.add_space(8.0);

        // Load card
        card_frame(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Abrir .dcm…").clicked()
                        && let Some(file) = rfd::FileDialog::new()
                            .set_title("Seleccionar archivo CBCT / DICOM (.dcm)")
                            .add_filter("DICOM", &["dcm", "DCM", "dicom", "DICOM", "ima", "IMA"])
                            .pick_file()
                    {
                        dicom.load_from_path(&file);
                    }
                    if ui.button("Abrir carpeta…").clicked()
                        && let Some(dir) = rfd::FileDialog::new()
                            .set_title("Seleccionar carpeta de serie CBCT / DICOM")
                            .pick_folder()
                    {
                        dicom.load_from_path(&dir);
                    }
                    if ui.button("Demo CBCT").clicked() {
                        dicom.load_demo();
                    }
                });
                if let Some(ref vol) = dicom.volume {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "{} ({}) · {}×{}×{} · {:.2}×{:.2}×{:.2} mm",
                            vol.series_label,
                            vol.modality,
                            vol.dims[0],
                            vol.dims[1],
                            vol.dims[2],
                            vol.spacing_mm[0],
                            vol.spacing_mm[1],
                            vol.spacing_mm[2],
                        ))
                        .size(10.5)
                        .color(ACCENT_TEAL),
                    );
                    ui.label(
                        RichText::new(format!("Rango HU: {} .. {}", vol.min_hu, vol.max_hu))
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                    if ui
                        .small_button(RichText::new("Limpiar serie").color(ACCENT_ROSE))
                        .clicked()
                    {
                        dicom.clear_case();
                    }
                }
                if let Some(ref msg) = dicom.status {
                    ui.label(RichText::new(msg).size(10.5).color(
                        if dicom.status_is_error {
                            ACCENT_ROSE
                        } else {
                            ACCENT_EMERALD
                        },
                    ));
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Disco externo:").size(10.5).color(TEXT_MUTED));
                    if ui.small_button("Elegir raíz…").clicked()
                        && let Some(dir) = rfd::FileDialog::new()
                            .set_title("Carpeta raíz DICOM (disco externo)")
                            .pick_folder()
                    {
                        dicom.dicom_root_dir = Some(dir.display().to_string());
                        dicom.dicom_root_changed = true;
                        // Re-try opening a previously missing ref if one is linked
                        if let Some(raw) = dicom.linked_dicom_ref.clone()
                            && dicom.linked_dicom_missing.is_some()
                        {
                            dicom.restore_external_ref(Some(&raw));
                        }
                    }
                    if dicom.dicom_root_dir.is_some()
                        && ui
                            .small_button(RichText::new("Quitar").color(TEXT_MUTED))
                            .clicked()
                    {
                        dicom.dicom_root_dir = None;
                        dicom.dicom_root_changed = true;
                    }
                });
                if let Some(ref root) = dicom.dicom_root_dir {
                    ui.label(RichText::new(root).size(9.5).color(ACCENT_TEAL));
                }
                ui.label(
                    RichText::new(
                        "Los DICOM se leen directo del disco (no se copian al vault). Para datos reales, cifra el disco externo (FileVault / BitLocker).",
                    )
                    .size(9.5)
                    .color(TEXT_MUTED),
                );
                if let Some(ref missing) = dicom.linked_dicom_missing {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "⚠ Disco externo no conectado o movido: {}",
                            missing.display()
                        ))
                        .size(10.0)
                        .color(ACCENT_AMBER),
                    );
                }
            });

        if let Some(vol_dims) = dicom.volume.as_ref().map(|v| v.dims) {
            ui.add_space(10.0);

            // Window / Level presets
            inspector_section(
                ui,
                "dicom_sec_wl",
                "Window / Level (HU)",
                Some((dicom.preset.label(), ACCENT_TEAL)),
                true,
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for preset in WindowPreset::ALL {
                            if ui
                                .selectable_label(dicom.preset == preset, preset.label())
                                .clicked()
                            {
                                dicom.preset = preset;
                                let (w, l) = preset.window_level();
                                dicom.window_width = w;
                                dicom.window_level = l;
                                dicom.mark_all_dirty();
                            }
                        }
                    });
                    if ui
                        .add(egui::Slider::new(&mut dicom.window_width, 100.0..=5000.0).text("W"))
                        .changed()
                    {
                        dicom.mark_all_dirty();
                    }
                    if ui
                        .add(egui::Slider::new(&mut dicom.window_level, -1000.0..=2500.0).text("L"))
                        .changed()
                    {
                        dicom.mark_all_dirty();
                    }
                },
            );

            // Slice sliders & panoramic curve
            inspector_section(
                ui,
                "dicom_sec_mpr",
                "Cortes MPR & Panorámica OPG",
                None,
                true,
                |ui| {
                    let max_z = vol_dims[2].saturating_sub(1);
                    let max_y = vol_dims[1].saturating_sub(1);
                    let max_x = vol_dims[0].saturating_sub(1);
                    if ui
                        .add(egui::Slider::new(&mut dicom.axial_idx, 0..=max_z).text("Axial"))
                        .changed()
                    {
                        dicom.dirty_axial = true;
                        dicom.auto_arch_hint = None;
                    }
                    if ui
                        .add(egui::Slider::new(&mut dicom.coronal_idx, 0..=max_y).text("Coronal"))
                        .changed()
                    {
                        dicom.dirty_coronal = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut dicom.sagittal_idx, 0..=max_x).text("Sagital"))
                        .changed()
                    {
                        dicom.dirty_sagittal = true;
                    }
                    ui.separator();
                    ui.checkbox(&mut dicom.show_crosshair, "Mostrar cruceta sincronizada");
                    ui.checkbox(
                        &mut dicom.show_pano_curve,
                        "Mostrar curva panorámica (Axial)",
                    );
                    if ui
                        .add(
                            egui::Slider::new(&mut dicom.pano_slab_mm, 1.0..=24.0)
                                .text("Grosor OPG")
                                .suffix(" mm"),
                        )
                        .changed()
                    {
                        dicom.dirty_pano = true;
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Proyección:").size(11.0).color(TEXT_MUTED));
                        for proj in PanoramicProjectionMode::ALL {
                            if ui
                                .selectable_label(dicom.pano_projection == proj, proj.label())
                                .clicked()
                            {
                                dicom.pano_projection = proj;
                                dicom.dirty_pano = true;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.small_button("Restablecer curva OPG").clicked()
                            && let Some(ref vol) = dicom.volume
                        {
                            dicom.arch_curve_mm = vol.default_panoramic_curve_mm();
                            dicom.auto_arch_hint = None;
                            dicom.dirty_pano = true;
                            dicom.dirty_cross = true;
                        }
                        if ui
                            .small_button("Auto-arco")
                            .on_hover_text("Estima la curva desde el corte Axial actual ±6 mm")
                            .clicked()
                            && let Some(ref vol) = dicom.volume
                        {
                            if let Some(auto_curve) =
                                estimate_auto_arch_curve_at_z_mm(vol, Some(dicom.axial_idx), 6.0)
                            {
                                dicom.arch_curve_mm = auto_curve;
                                dicom.auto_arch_hint =
                                    Some("✓ Curva ajustada desde este corte Axial.".into());
                                dicom.dirty_pano = true;
                                dicom.dirty_cross = true;
                            } else {
                                dicom.auto_arch_hint = Some(
                                    "No se detectó banda dentaria en este corte; prueba otro Axial."
                                        .into(),
                                );
                            }
                        }
                    });
                    if let Some(ref hint) = dicom.auto_arch_hint {
                        let col = if hint.starts_with('✓') {
                            ACCENT_EMERALD
                        } else {
                            ACCENT_AMBER
                        };
                        ui.label(RichText::new(hint).size(10.0).color(col));
                    }
                    ui.separator();
                    ui.label(
                        RichText::new("Odontograma FDI (clic para centrar MPR y corte):")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                    draw_cbct_odontogram_strip(ui, dicom);
                },
            );

            // 4th Quadrant mode: Panoramic vs 3D Volume Rendering
            let q4_badge = if dicom.quadrant4_3d {
                ("3D GPU", ACCENT_TEAL)
            } else {
                ("OPG", ACCENT_EMERALD)
            };
            inspector_section(
                ui,
                "dicom_sec_q4",
                "Vista 4 / Render 3D CBCT",
                Some(q4_badge),
                true,
                |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(!dicom.quadrant4_3d, "Panorámica OPG")
                            .clicked()
                        {
                            dicom.quadrant4_3d = false;
                            dicom.dirty_pano = true;
                        }
                        if ui
                            .selectable_label(dicom.quadrant4_3d, "3D Volumétrico")
                            .clicked()
                        {
                            dicom.quadrant4_3d = true;
                            dicom.dirty_vol3d = true;
                        }
                    });
                    if dicom.quadrant4_3d {
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            for mode in VolumeRenderMode::ALL {
                                if ui
                                    .selectable_label(dicom.vol_mode == mode, mode.label())
                                    .clicked()
                                {
                                    dicom.vol_mode = mode;
                                    dicom.dirty_vol3d = true;
                                }
                            }
                        });
                        if ui
                            .add(
                                egui::Slider::new(&mut dicom.vol_thresh_offset, -800.0..=800.0)
                                    .text("Umbral HU"),
                            )
                            .changed()
                        {
                            dicom.dirty_vol3d = true;
                        }
                        ui.horizontal(|ui| {
                            if ui.small_button("Frontal").clicked() {
                                dicom.vol_yaw = 0.0;
                                dicom.vol_pitch = 0.0;
                                dicom.vol_zoom = 1.0;
                                dicom.vol_pan_mm = [0.0, 0.0];
                                dicom.dirty_vol3d = true;
                            }
                            if ui.small_button("3/4").clicked() {
                                dicom.vol_yaw = 0.45;
                                dicom.vol_pitch = 0.12;
                                dicom.vol_zoom = 1.0;
                                dicom.vol_pan_mm = [0.0, 0.0];
                                dicom.dirty_vol3d = true;
                            }
                            if ui.small_button("Lateral").clicked() {
                                dicom.vol_yaw = std::f32::consts::FRAC_PI_2;
                                dicom.vol_pitch = 0.0;
                                dicom.vol_zoom = 1.0;
                                dicom.vol_pan_mm = [0.0, 0.0];
                                dicom.dirty_vol3d = true;
                            }
                            if ui.small_button("Superior").clicked() {
                                dicom.vol_yaw = 0.0;
                                dicom.vol_pitch = -1.52;
                                dicom.vol_zoom = 1.0;
                                dicom.vol_pan_mm = [0.0, 0.0];
                                dicom.dirty_vol3d = true;
                            }
                        });
                        ui.label(
                            RichText::new("Arrastrar: Pan · 2 dedos/Shift/Der.: Rotar · Rueda: Zoom · Doble clic: Centrar MPR")
                                .size(10.0)
                                .color(TEXT_MUTED),
                        );
                        if dicom.vol_mode == VolumeRenderMode::BoneDensity {
                            ui.label(
                                RichText::new("■ Azul D4  ■ Verde D3  ■ Amarillo D2  ■ Rojo D1/Esmalte")
                                    .size(10.0)
                                    .color(ACCENT_TEAL),
                            );
                        }
                        ui.separator();
                        ui.label(RichText::new("Planos de corte 3D (Clip Box)").strong().size(11.0));
                        for (axis, label) in [(0usize, "X:"), (1usize, "Y:"), (2usize, "Z:")] {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(label).size(10.5).color(TEXT_MUTED));
                                let min_changed = ui
                                    .add(
                                        egui::Slider::new(&mut dicom.clip_min[axis], 0.0..=0.95)
                                            .show_value(false),
                                    )
                                    .changed();
                                let max_changed = ui
                                    .add(
                                        egui::Slider::new(&mut dicom.clip_max[axis], 0.05..=1.0)
                                            .show_value(false),
                                    )
                                    .changed();
                                if min_changed {
                                    if dicom.clip_min[axis] > dicom.clip_max[axis] - 0.05 {
                                        dicom.clip_max[axis] =
                                            (dicom.clip_min[axis] + 0.05).clamp(0.05, 1.0);
                                    }
                                    dicom.dirty_vol3d = true;
                                }
                                if max_changed {
                                    if dicom.clip_max[axis] < dicom.clip_min[axis] + 0.05 {
                                        dicom.clip_min[axis] =
                                            (dicom.clip_max[axis] - 0.05).clamp(0.0, 0.95);
                                    }
                                    dicom.dirty_vol3d = true;
                                }
                            });
                        }
                        if ui.small_button("Resetear cortes").clicked() {
                            dicom.clip_min = [0.0, 0.0, 0.0];
                            dicom.clip_max = [1.0, 1.0, 1.0];
                            dicom.dirty_vol3d = true;
                        }
                    }
                },
            );

            inspector_section(
                ui,
                "dicom_sec_cross",
                "Corte transversal (Cross-Section)",
                None,
                false,
                |ui| {
                    draw_cbct_odontogram_strip(ui, dicom);
                    ui.add_space(2.0);
                    if ui
                        .add(
                            egui::Slider::new(&mut dicom.cross_pos_frac, 0.0..=1.0)
                                .text("Posición")
                                .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                        )
                        .changed()
                    {
                        dicom.dirty_cross = true;
                    }
                    if ui
                        .add(
                            egui::Slider::new(&mut dicom.cross_width_mm, 10.0..=45.0)
                                .text("Ancho")
                                .suffix(" mm"),
                        )
                        .changed()
                    {
                        dicom.dirty_cross = true;
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Slider::new(
                                    &mut dicom.cross_tilt_deg,
                                    -orthocraft_dicom::MAX_CROSS_SECTION_TILT_DEG
                                        ..=orthocraft_dicom::MAX_CROSS_SECTION_TILT_DEG,
                                )
                                .text("Inclinación")
                                .suffix("°"),
                            )
                            .changed()
                        {
                            dicom.dirty_cross = true;
                        }
                        if dicom.cross_tilt_deg.abs() > 0.1 && ui.small_button("0°").clicked() {
                            dicom.cross_tilt_deg = 0.0;
                            dicom.dirty_cross = true;
                        }
                    });
                    if let Some(ref tex) = dicom.tex_cross {
                        let avail_w = ui.available_width().clamp(120.0, 260.0);
                        let sz = tex.resolution_vec2();
                        let aspect = sz.y / sz.x.max(1.0);
                        let h = (avail_w * aspect).clamp(90.0, 190.0);
                        ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::new(avail_w, h)));
                    }
                },
            );

            inspector_section(
                ui,
                "dicom_sec_airway",
                "Análisis de vía aérea",
                None,
                false,
                |ui| {
                    if ui.button("Calcular vía aérea").clicked()
                        && let Some(ref vol) = dicom.volume
                    {
                        dicom.airway_result =
                            Some(compute_airway_analysis(vol, 0.15, 0.85, -450.0));
                    }
                    if let Some(ref aw) = dicom.airway_result {
                        ui.label(
                            RichText::new(format!(
                                "Volumen: {:.2} cm³ · Área mín.: {:.1} mm²",
                                aw.volume_cm3, aw.min_area_mm2
                            ))
                            .size(11.0)
                            .color(ACCENT_TEAL),
                        );
                        if ui
                            .small_button(format!(
                                "Ir a zona más estrecha (corte {})",
                                aw.min_area_slice_z + 1
                            ))
                            .clicked()
                        {
                            dicom.axial_idx = aw.min_area_slice_z;
                            dicom.dirty_axial = true;
                        }
                    }
                },
            );

            let tool_badge = match dicom.tool_mode {
                DicomToolMode::Navigate => None,
                DicomToolMode::MeasureMm => Some(("Regla", ACCENT_AMBER)),
                DicomToolMode::MeasureAngle => Some(("Ángulo", ACCENT_AMBER)),
            };
            inspector_section(
                ui,
                "dicom_sec_meas",
                "Mediciones (mm / °)",
                tool_badge,
                false,
                |ui| {
                    ui.horizontal(|ui| {
                        ui.selectable_value(
                            &mut dicom.tool_mode,
                            DicomToolMode::Navigate,
                            "Navegar",
                        );
                        ui.selectable_value(
                            &mut dicom.tool_mode,
                            DicomToolMode::MeasureMm,
                            "Regla (mm)",
                        );
                        ui.selectable_value(
                            &mut dicom.tool_mode,
                            DicomToolMode::MeasureAngle,
                            "Ángulo (°)",
                        );
                    });
                    if dicom.tool_mode != DicomToolMode::Navigate {
                        ui.label(
                            RichText::new(
                                if dicom.tool_mode == DicomToolMode::MeasureMm {
                                    "Haz 2 clics sobre Axial, Coronal o Sagital."
                                } else {
                                    "Haz 3 clics (el 2.º es el vértice)."
                                },
                            )
                            .size(10.0)
                            .color(ACCENT_AMBER),
                        );
                    }
                    let mut remove_i = None;
                    for (i, m) in dicom.measurements.iter().enumerate() {
                        if let Some(val) = m.display_value() {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("{}: {val}", m.plane.label()))
                                        .size(11.0)
                                        .color(ACCENT_AMBER),
                                );
                                if ui.small_button("✕").clicked() {
                                    remove_i = Some(i);
                                }
                            });
                        }
                    }
                    if let Some(i) = remove_i {
                        dicom.measurements.remove(i);
                    }
                    if !dicom.measurements.is_empty()
                        && ui
                            .small_button(RichText::new("Limpiar mediciones").color(ACCENT_ROSE))
                            .clicked()
                    {
                        dicom.measurements.clear();
                        dicom.pending_measure = None;
                    }
                },
            );

            inspector_section(
                ui,
                "dicom_sec_icp",
                "Superposición STL + CBCT (ICP)",
                None,
                false,
                |ui| {
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut dicom.icp_target_arch, ArchKind::Upper, "Superior");
                        ui.radio_value(&mut dicom.icp_target_arch, ArchKind::Lower, "Inferior");
                    });
                    let target_mesh = match dicom.icp_target_arch {
                        ArchKind::Upper => upper_mesh,
                        ArchKind::Lower => lower_mesh,
                    };
                    if ui
                        .add_enabled(
                            target_mesh.is_some(),
                            egui::Button::new("Alinear STL sobre CBCT (ICP)"),
                        )
                        .clicked()
                        && let Some(m) = target_mesh
                    {
                        dicom.align_stl_to_cbct(m);
                    }
                    if target_mesh.is_none() {
                        ui.label(
                            RichText::new("Carga primero un STL en la pestaña Modelos 3D.")
                                .size(10.0)
                                .color(TEXT_MUTED),
                        );
                    }
                    if let Some(ref st) = dicom.icp_status {
                        ui.label(RichText::new(st).size(10.5).color(ACCENT_EMERALD));
                    }
                },
            );

            ui.add_space(10.0);
            ui.label(
                RichText::new(
                    "⚠ Visualizador CBCT de apoyo educativo/investigación. Verifica siempre en el software certificado del equipo antes de decidir tratamientos.",
                )
                .size(10.0)
                .color(ACCENT_AMBER),
            );
        }
    });
}

fn fit_image_rect(bounds: Rect, tex_size: Vec2) -> Rect {
    let inner = bounds.shrink(8.0);
    let scale = (inner.width() / tex_size.x.max(1.0))
        .min(inner.height() / tex_size.y.max(1.0))
        .max(0.01);
    let size = tex_size * scale;
    Rect::from_center_size(inner.center(), size)
}

pub fn draw_dicom_workspace(
    ui: &mut Ui,
    dicom: &mut DicomUiState,
    wgpu_state: Option<&RenderState>,
) {
    let ctx = ui.ctx().clone();
    if dicom.volume.is_none() {
        if let Some(rs) = wgpu_state {
            remove_volume(rs);
        }
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(120.0);
                ui.label(
                    RichText::new("Visor CBCT / DICOM")
                        .strong()
                        .size(20.0)
                        .color(Color32::WHITE),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Abre un archivo .dcm (mono o multi-frame), una carpeta de serie DICOM o arrastra los archivos directamente aquí.",
                    )
                    .size(12.5)
                    .color(TEXT_MUTED),
                );
                if let Some(ref missing) = dicom.linked_dicom_missing {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!(
                            "⚠ CBCT vinculado en disco externo no disponible:\n{}",
                            missing.display()
                        ))
                        .size(11.5)
                        .color(ACCENT_AMBER),
                    );
                    ui.add_space(6.0);
                    if ui.button("Reubicar / Conectar carpeta…").clicked()
                        && let Some(dir) = rfd::FileDialog::new()
                            .set_title("Seleccionar carpeta de serie CBCT / DICOM")
                            .pick_folder()
                    {
                        dicom.load_from_path(&dir);
                    }
                    ui.add_space(10.0);
                }
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui.button("Abrir .dcm…").clicked()
                        && let Some(file) = rfd::FileDialog::new()
                            .set_title("Seleccionar archivo CBCT / DICOM (.dcm)")
                            .add_filter("DICOM", &["dcm", "DCM", "dicom", "DICOM", "ima", "IMA"])
                            .pick_file()
                    {
                        dicom.load_from_path(&file);
                    }
                    if ui.button("Abrir carpeta…").clicked()
                        && let Some(dir) = rfd::FileDialog::new()
                            .set_title("Seleccionar carpeta de serie CBCT / DICOM")
                            .pick_folder()
                    {
                        dicom.load_from_path(&dir);
                    }
                    if ui.button("Cargar Demo CBCT").clicked() {
                        dicom.load_demo();
                    }
                });
            });
        });
        return;
    }

    // Lazily upload volume to GPU once for 60fps native-resolution 3D raymarching
    if dicom.quadrant4_3d
        && !dicom.gpu_uploaded
        && let (Some(rs), Some(vol)) = (wgpu_state, dicom.volume.as_ref())
    {
        dicom.gpu_uploaded = upload_volume(rs, vol);
    }
    dicom.ensure_textures(&ctx);
    let Some((dims, size_mm, spacing_mm, min_hu, max_hu)) = dicom.volume.as_ref().map(|vol| {
        (
            vol.dims,
            vol.size_mm(),
            vol.spacing_mm,
            vol.min_hu as f32,
            vol.max_hu as f32,
        )
    }) else {
        return;
    };
    let [nx, ny, nz] = dims;

    let full = ui.available_rect_before_wrap();
    let half_w = full.width() * 0.5;
    let half_h = full.height() * 0.5;
    let quadrants = match dicom.maximized_quadrant {
        Some(_) => [full, full, full, full],
        None => [
            Rect::from_min_size(full.min, Vec2::new(half_w, half_h)), // Axial
            Rect::from_min_size(
                Pos2::new(full.min.x + half_w, full.min.y),
                Vec2::new(half_w, half_h),
            ), // Coronal
            Rect::from_min_size(
                Pos2::new(full.min.x, full.min.y + half_h),
                Vec2::new(half_w, half_h),
            ), // Sagittal
            Rect::from_min_size(
                Pos2::new(full.min.x + half_w, full.min.y + half_h),
                Vec2::new(half_w, half_h),
            ), // Panoramic / 3D
        ],
    };

    if dicom.maximized_quadrant.is_some() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        dicom.maximized_quadrant = None;
        if dicom.quadrant4_3d {
            dicom.dirty_vol3d = true;
        }
    }

    let max_q = dicom.maximized_quadrant;
    let show_q = |idx: usize| -> bool { max_q.is_none() || max_q == Some(idx) };

    let painter = ui.painter();
    for (idx, &q) in quadrants.iter().enumerate() {
        if !show_q(idx) {
            continue;
        }
        painter.rect_filled(q, CornerRadius::ZERO, Color32::from_rgb(10, 12, 16));
        painter.rect_stroke(
            q,
            CornerRadius::ZERO,
            Stroke::new(1.0, BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );
    }

    // 1. AXIAL (interactive crosshair + draggable 7-point panoramic spline + zoom/pan)
    if show_q(0)
        && let Some(ref tex) = dicom.tex_axial
    {
        let img_rect = fit_image_rect_view(quadrants[0], tex.resolution_vec2(), dicom.view_axial);
        let resp = ui.allocate_rect(quadrants[0], Sense::click_and_drag());
        let ax_painter = ui.painter().with_clip_rect(quadrants[0]);
        ax_painter.image(
            tex.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );

        let to_screen = |xy: [f64; 2]| -> Pos2 {
            Pos2::new(
                img_rect.min.x + (xy[0] / size_mm[0].max(1e-6)) as f32 * img_rect.width(),
                img_rect.min.y + (xy[1] / size_mm[1].max(1e-6)) as f32 * img_rect.height(),
            )
        };
        let to_mm = |sp: Pos2| -> [f64; 2] {
            let u = ((sp.x - img_rect.min.x) / img_rect.width().max(1.0)).clamp(0.0, 1.0) as f64;
            let v = ((sp.y - img_rect.min.y) / img_rect.height().max(1.0)).clamp(0.0, 1.0) as f64;
            [u * size_mm[0], v * size_mm[1]]
        };

        if dicom.show_crosshair {
            let cx = img_rect.min.x
                + (dicom.sagittal_idx as f32 / (nx.saturating_sub(1).max(1)) as f32)
                    * img_rect.width();
            let cy = img_rect.min.y
                + (dicom.coronal_idx as f32 / (ny.saturating_sub(1).max(1)) as f32)
                    * img_rect.height();
            ax_painter.line_segment(
                [Pos2::new(img_rect.min.x, cy), Pos2::new(img_rect.max.x, cy)],
                Stroke::new(1.0, ACCENT_TEAL),
            );
            ax_painter.line_segment(
                [Pos2::new(cx, img_rect.min.y), Pos2::new(cx, img_rect.max.y)],
                Stroke::new(1.0, ACCENT_AMBER),
            );
        }

        if dicom.show_pano_curve && dicom.arch_curve_mm.len() >= 2 {
            let dense = eval_catmull_rom_2d(&dicom.arch_curve_mm, 10);
            for seg in dense.windows(2) {
                ax_painter.line_segment(
                    [to_screen(seg[0]), to_screen(seg[1])],
                    Stroke::new(2.0, ACCENT_EMERALD),
                );
            }
            for &cp in &dicom.arch_curve_mm {
                let sp = to_screen(cp);
                ax_painter.circle_filled(sp, 4.5, ACCENT_EMERALD);
                ax_painter.circle_stroke(sp, 5.5, Stroke::new(1.0, Color32::WHITE));
            }
            if let Some((p, n)) =
                panoramic_curve_point_and_normal(&dicom.arch_curve_mm, dicom.cross_pos_frac)
            {
                let hw = dicom.cross_width_mm * 0.5;
                let a = [p[0] - n[0] * hw, p[1] - n[1] * hw];
                let b = [p[0] + n[0] * hw, p[1] + n[1] * hw];
                ax_painter.line_segment(
                    [to_screen(a), to_screen(b)],
                    Stroke::new(2.0, Color32::from_rgb(250, 204, 21)),
                );
            }
        }

        let (down, pressed, hover_pos) = ui.input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.primary_pressed(),
                i.pointer.hover_pos(),
            )
        });
        if pressed
            && dicom.show_pano_curve
            && let Some(p) = hover_pos
            && quadrants[0].contains(p)
        {
            let mut hit = None;
            for (i, &cp) in dicom.arch_curve_mm.iter().enumerate() {
                if to_screen(cp).distance(p) <= 10.0 {
                    hit = Some(i);
                    break;
                }
            }
            dicom.dragging_curve_pt = hit;
        }
        if !down {
            dicom.dragging_curve_pt = None;
        }
        handle_mpr_zoom_pan_slice(
            ui,
            &resp,
            &mut dicom.view_axial,
            &mut dicom.axial_idx,
            nz.saturating_sub(1),
            &mut dicom.dirty_axial,
            dicom.dragging_curve_pt.is_none(),
        );
        if let Some(i) = dicom.dragging_curve_pt
            && let Some(p) = hover_pos
        {
            dicom.arch_curve_mm[i] = to_mm(p);
            dicom.dirty_pano = true;
            dicom.dirty_cross = true;
        } else if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
            && img_rect.contains(p)
        {
            if dicom.tool_mode == DicomToolMode::Navigate {
                let u = ((p.x - img_rect.min.x) / img_rect.width()).clamp(0.0, 1.0);
                let v = ((p.y - img_rect.min.y) / img_rect.height()).clamp(0.0, 1.0);
                dicom.sagittal_idx = (u * (nx.saturating_sub(1) as f32)).round() as usize;
                dicom.coronal_idx = (v * (ny.saturating_sub(1) as f32)).round() as usize;
                dicom.dirty_sagittal = true;
                dicom.dirty_coronal = true;
            } else {
                dicom.add_measure_click(MprPlane::Axial, to_mm(p));
            }
        }
        draw_slice_measurements(
            &ax_painter,
            MprPlane::Axial,
            &dicom.measurements,
            dicom.pending_measure.as_ref(),
            to_screen,
        );

        ax_painter.text(
            quadrants[0].min + Vec2::new(8.0, 6.0),
            egui::Align2::LEFT_TOP,
            format!(
                "Axial  {}/{}  ({:.1}×)",
                dicom.axial_idx + 1,
                nz,
                dicom.view_axial.zoom
            ),
            egui::FontId::proportional(11.5),
            ACCENT_TEAL,
        );
    }

    // 2. CORONAL
    if show_q(1)
        && let Some(ref tex) = dicom.tex_coronal
    {
        let img_rect = fit_image_rect_view(quadrants[1], tex.resolution_vec2(), dicom.view_coronal);
        let resp = ui.allocate_rect(quadrants[1], Sense::click_and_drag());
        let cor_painter = ui.painter().with_clip_rect(quadrants[1]);
        cor_painter.image(
            tex.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        if dicom.show_crosshair {
            let cx = img_rect.min.x
                + (dicom.sagittal_idx as f32 / (nx.saturating_sub(1).max(1)) as f32)
                    * img_rect.width();
            let cy = img_rect.min.y
                + ((nz.saturating_sub(1) - dicom.axial_idx) as f32
                    / (nz.saturating_sub(1).max(1)) as f32)
                    * img_rect.height();
            cor_painter.line_segment(
                [Pos2::new(img_rect.min.x, cy), Pos2::new(img_rect.max.x, cy)],
                Stroke::new(1.0, ACCENT_EMERALD),
            );
            cor_painter.line_segment(
                [Pos2::new(cx, img_rect.min.y), Pos2::new(cx, img_rect.max.y)],
                Stroke::new(1.0, ACCENT_AMBER),
            );
        }
        handle_mpr_zoom_pan_slice(
            ui,
            &resp,
            &mut dicom.view_coronal,
            &mut dicom.coronal_idx,
            ny.saturating_sub(1),
            &mut dicom.dirty_coronal,
            true,
        );
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
            && img_rect.contains(p)
        {
            let u = ((p.x - img_rect.min.x) / img_rect.width()).clamp(0.0, 1.0);
            let v = ((p.y - img_rect.min.y) / img_rect.height()).clamp(0.0, 1.0);
            if dicom.tool_mode == DicomToolMode::Navigate {
                dicom.sagittal_idx = (u * (nx.saturating_sub(1) as f32)).round() as usize;
                dicom.axial_idx = ((1.0 - v) * (nz.saturating_sub(1) as f32)).round() as usize;
                dicom.dirty_sagittal = true;
                dicom.dirty_axial = true;
            } else {
                dicom.add_measure_click(
                    MprPlane::Coronal,
                    [u as f64 * size_mm[0], v as f64 * size_mm[2]],
                );
            }
        }
        draw_slice_measurements(
            &cor_painter,
            MprPlane::Coronal,
            &dicom.measurements,
            dicom.pending_measure.as_ref(),
            |xy| {
                Pos2::new(
                    img_rect.min.x + (xy[0] / size_mm[0].max(1e-6)) as f32 * img_rect.width(),
                    img_rect.min.y + (xy[1] / size_mm[2].max(1e-6)) as f32 * img_rect.height(),
                )
            },
        );
        cor_painter.text(
            quadrants[1].min + Vec2::new(8.0, 6.0),
            egui::Align2::LEFT_TOP,
            format!(
                "Coronal  {}/{}  ({:.1}×)",
                dicom.coronal_idx + 1,
                ny,
                dicom.view_coronal.zoom
            ),
            egui::FontId::proportional(11.5),
            ACCENT_AMBER,
        );
    }

    // 3. SAGITTAL
    if show_q(2)
        && let Some(ref tex) = dicom.tex_sagittal
    {
        let img_rect =
            fit_image_rect_view(quadrants[2], tex.resolution_vec2(), dicom.view_sagittal);
        let resp = ui.allocate_rect(quadrants[2], Sense::click_and_drag());
        let sag_painter = ui.painter().with_clip_rect(quadrants[2]);
        sag_painter.image(
            tex.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        if dicom.show_crosshair {
            let cx = img_rect.min.x
                + (dicom.coronal_idx as f32 / (ny.saturating_sub(1).max(1)) as f32)
                    * img_rect.width();
            let cy = img_rect.min.y
                + ((nz.saturating_sub(1) - dicom.axial_idx) as f32
                    / (nz.saturating_sub(1).max(1)) as f32)
                    * img_rect.height();
            sag_painter.line_segment(
                [Pos2::new(img_rect.min.x, cy), Pos2::new(img_rect.max.x, cy)],
                Stroke::new(1.0, ACCENT_EMERALD),
            );
            sag_painter.line_segment(
                [Pos2::new(cx, img_rect.min.y), Pos2::new(cx, img_rect.max.y)],
                Stroke::new(1.0, ACCENT_TEAL),
            );
        }
        handle_mpr_zoom_pan_slice(
            ui,
            &resp,
            &mut dicom.view_sagittal,
            &mut dicom.sagittal_idx,
            nx.saturating_sub(1),
            &mut dicom.dirty_sagittal,
            true,
        );
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
            && img_rect.contains(p)
        {
            let u = ((p.x - img_rect.min.x) / img_rect.width()).clamp(0.0, 1.0);
            let v = ((p.y - img_rect.min.y) / img_rect.height()).clamp(0.0, 1.0);
            if dicom.tool_mode == DicomToolMode::Navigate {
                dicom.coronal_idx = (u * (ny.saturating_sub(1) as f32)).round() as usize;
                dicom.axial_idx = ((1.0 - v) * (nz.saturating_sub(1) as f32)).round() as usize;
                dicom.dirty_coronal = true;
                dicom.dirty_axial = true;
            } else {
                dicom.add_measure_click(
                    MprPlane::Sagittal,
                    [u as f64 * size_mm[1], v as f64 * size_mm[2]],
                );
            }
        }
        draw_slice_measurements(
            &sag_painter,
            MprPlane::Sagittal,
            &dicom.measurements,
            dicom.pending_measure.as_ref(),
            |xy| {
                Pos2::new(
                    img_rect.min.x + (xy[0] / size_mm[1].max(1e-6)) as f32 * img_rect.width(),
                    img_rect.min.y + (xy[1] / size_mm[2].max(1e-6)) as f32 * img_rect.height(),
                )
            },
        );
        sag_painter.text(
            quadrants[2].min + Vec2::new(8.0, 6.0),
            egui::Align2::LEFT_TOP,
            format!(
                "Sagital  {}/{}  ({:.1}×)",
                dicom.sagittal_idx + 1,
                nx,
                dicom.view_sagittal.zoom
            ),
            egui::FontId::proportional(11.5),
            Color32::from_rgb(192, 132, 252),
        );
    }

    // 4. PANORAMIC CURVE RECONSTRUCTION (OPG MIP) OR 3D VOLUME RENDERING
    if show_q(3) && dicom.quadrant4_3d {
        let resp = ui.allocate_rect(quadrants[3], Sense::click_and_drag());
        let shift = ui.input(|i| i.modifiers.shift);
        let mut interacting = false;

        // Trackpad / mouse ergonomics matching 3D STL viewport:
        // - Left-click / 3-finger drag: Pan
        // - 2-finger slide / Right-click / Middle-click / Shift+drag: Orbit
        // - Pinch / Cmd+scroll / Mouse wheel: Zoom
        if resp.dragged_by(egui::PointerButton::Primary) && !shift {
            let delta = resp.drag_delta();
            let max_dim = size_mm[0].max(size_mm[1]).max(size_mm[2]).max(1.0) as f32;
            let mm_per_px = (max_dim * 1.24 / dicom.vol_zoom.max(0.35))
                / quadrants[3].width().min(quadrants[3].height()).max(1.0);
            dicom.vol_pan_mm[0] -= delta.x * mm_per_px;
            dicom.vol_pan_mm[1] += delta.y * mm_per_px;
            interacting = true;
            dicom.dirty_vol3d = true;
        } else if resp.dragged_by(egui::PointerButton::Secondary)
            || resp.dragged_by(egui::PointerButton::Middle)
            || (resp.dragged_by(egui::PointerButton::Primary) && shift)
        {
            let delta = resp.drag_delta();
            dicom.vol_yaw += delta.x * 0.012;
            dicom.vol_pitch = (dicom.vol_pitch + delta.y * 0.012).clamp(-1.55, 1.55);
            interacting = true;
            dicom.dirty_vol3d = true;
        }

        if resp.hovered() {
            let (scroll_delta, pinch, modifiers, has_line_wheel) = ui.input(|i| {
                let line_wheel = i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Line,
                            ..
                        }
                    )
                });
                (
                    i.smooth_scroll_delta,
                    i.zoom_delta(),
                    i.modifiers,
                    line_wheel,
                )
            });

            if (pinch - 1.0).abs() > 1e-4 {
                dicom.vol_zoom = (dicom.vol_zoom * pinch).clamp(0.35, 5.0);
                interacting = true;
                dicom.dirty_vol3d = true;
            } else if scroll_delta.length_sq() > 0.0 {
                if has_line_wheel || modifiers.command || modifiers.ctrl {
                    let factor = (scroll_delta.y * 0.0025).exp();
                    dicom.vol_zoom = (dicom.vol_zoom * factor).clamp(0.35, 5.0);
                } else {
                    dicom.vol_yaw += scroll_delta.x * 0.010;
                    dicom.vol_pitch = (dicom.vol_pitch - scroll_delta.y * 0.010).clamp(-1.55, 1.55);
                }
                interacting = true;
                dicom.dirty_vol3d = true;
            }
        }

        if resp.double_clicked()
            && let Some(pos) = resp.interact_pointer_pos()
            && !(pos.x > quadrants[3].max.x - 84.0 && pos.y < quadrants[3].min.y + 30.0)
        {
            let target_uv_aspect = if dicom.gpu_uploaded && wgpu_state.is_some() {
                let q = quadrants[3];
                Some((
                    [
                        ((pos.x - q.min.x) / q.width().max(1.0)).clamp(0.0, 1.0),
                        ((pos.y - q.min.y) / q.height().max(1.0)).clamp(0.0, 1.0),
                    ],
                    q.width() / q.height().max(1.0),
                ))
            } else {
                dicom.tex_vol3d.as_ref().map(|tex| {
                    let ir = fit_image_rect(quadrants[3], tex.resolution_vec2());
                    (
                        [
                            ((pos.x - ir.min.x) / ir.width().max(1.0)).clamp(0.0, 1.0),
                            ((pos.y - ir.min.y) / ir.height().max(1.0)).clamp(0.0, 1.0),
                        ],
                        ir.width() / ir.height().max(1.0),
                    )
                })
            };
            if let Some((uv, aspect)) = target_uv_aspect
                && let Some(hit_mm) = dicom.volume.as_ref().and_then(|vol| {
                    raycast_volume_3d_mm(
                        vol,
                        dicom.vol_mode,
                        dicom.vol_yaw,
                        dicom.vol_pitch,
                        dicom.vol_zoom,
                        dicom.vol_pan_mm,
                        dicom.vol_thresh_offset,
                        dicom.clip_min,
                        dicom.clip_max,
                        uv,
                        aspect,
                    )
                })
            {
                dicom.focus_mpr_at_mm(hit_mm);
            }
        }

        if interacting {
            dicom.vol_is_dragging = true;
        } else if dicom.vol_is_dragging {
            dicom.vol_is_dragging = false;
            dicom.dirty_vol3d = true;
        }
        if dicom.gpu_uploaded && wgpu_state.is_some() {
            let ppp = ui.ctx().pixels_per_point();
            let qrect = quadrants[3];
            let vw = (qrect.width() * ppp).round().max(1.0) as u32;
            let vh = (qrect.height() * ppp).round().max(1.0) as u32;
            let cb = VolumeViewportCallback {
                params: VolumeRenderParams {
                    mode: dicom.vol_mode,
                    yaw_rad: dicom.vol_yaw,
                    pitch_rad: dicom.vol_pitch,
                    zoom: dicom.vol_zoom,
                    pan_mm: dicom.vol_pan_mm,
                    threshold_offset_hu: dicom.vol_thresh_offset,
                    clip_min: dicom.clip_min,
                    clip_max: dicom.clip_max,
                    size_mm: [size_mm[0] as f32, size_mm[1] as f32, size_mm[2] as f32],
                    spacing_mm: [
                        spacing_mm[0] as f32,
                        spacing_mm[1] as f32,
                        spacing_mm[2] as f32,
                    ],
                    min_hu,
                    max_hu,
                },
                viewport_size_px: [vw, vh],
            };
            ui.painter().add(Callback::new_paint_callback(qrect, cb));
        } else if let Some(ref tex) = dicom.tex_vol3d {
            let img_rect = fit_image_rect(quadrants[3], tex.resolution_vec2());
            ui.painter().image(
                tex.id(),
                img_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let gpu_tag = if dicom.gpu_uploaded && wgpu_state.is_some() {
            " · GPU"
        } else {
            ""
        };
        ui.painter().text(
            quadrants[3].min + Vec2::new(8.0, 6.0),
            egui::Align2::LEFT_TOP,
            format!("3D Volumétrico · {}{gpu_tag}", dicom.vol_mode.label()),
            egui::FontId::proportional(11.5),
            ACCENT_TEAL,
        );
    } else if show_q(3)
        && let Some(ref tex) = dicom.tex_pano
    {
        let img_rect = fit_image_rect(quadrants[3], tex.resolution_vec2());
        ui.painter().image(
            tex.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        ui.painter().text(
            quadrants[3].min + Vec2::new(8.0, 6.0),
            egui::Align2::LEFT_TOP,
            format!(
                "Panorámica curva ({} {:.0} mm)",
                dicom.pano_projection.label(),
                dicom.pano_slab_mm
            ),
            egui::FontId::proportional(11.5),
            ACCENT_EMERALD,
        );
    }

    // Top-right maximize / restore button overlay on every visible quadrant
    let mut toggle_quad: Option<usize> = None;
    for (idx, &q) in quadrants.iter().enumerate() {
        if !show_q(idx) {
            continue;
        }
        let is_max = dicom.maximized_quadrant == Some(idx);
        let btn_size = if is_max {
            Vec2::new(76.0, 22.0)
        } else {
            Vec2::new(26.0, 22.0)
        };
        let btn_rect = Rect::from_min_size(
            Pos2::new(q.max.x - btn_size.x - 6.0, q.min.y + 5.0),
            btn_size,
        );
        let btn_resp = ui.interact(
            btn_rect,
            egui::Id::unique(("cbct_quad_max_btn", idx)),
            Sense::click(),
        );
        let bg = if btn_resp.hovered() {
            Color32::from_rgba_unmultiplied(45, 55, 72, 235)
        } else {
            Color32::from_rgba_unmultiplied(20, 24, 32, 200)
        };
        ui.painter()
            .rect_filled(btn_rect, CornerRadius::same(5), bg);
        ui.painter().rect_stroke(
            btn_rect,
            CornerRadius::same(5),
            Stroke::new(1.0, BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            btn_rect.center(),
            egui::Align2::CENTER_CENTER,
            if is_max { "↙ 4 vistas" } else { "⛶" },
            egui::FontId::proportional(11.5),
            Color32::WHITE,
        );
        if btn_resp.clicked() {
            toggle_quad = Some(idx);
        }
    }
    if let Some(idx) = toggle_quad {
        dicom.maximized_quadrant = if dicom.maximized_quadrant == Some(idx) {
            None
        } else {
            Some(idx)
        };
        if idx == 3 && dicom.quadrant4_3d {
            dicom.dirty_vol3d = true;
        }
    }
}
