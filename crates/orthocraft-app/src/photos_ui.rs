use std::collections::HashMap;
use std::path::Path;
#[cfg(feature = "photo-ai")]
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, TextureHandle,
    TextureOptions, Ui, Vec2,
};
use image::{DynamicImage, Rgba, RgbaImage, imageops};
use orthocraft_vault::{ALL_PHOTO_SLOTS, PhotoEditRecord, PhotoSlot};

#[cfg(feature = "photo-ai")]
use crate::photo_ai::{
    CLIP_VISION_URL, FolderImportResult, YUNET_URL, analyze_photo_folder,
    default_clip_vision_model_path, default_yunet_model_path, download_file_atomic,
};
use crate::theme::{
    ACCENT_EMERALD, ACCENT_TEAL, BG_CARD, BORDER_SUBTLE, TEXT_MUTED, inspector_section,
};

pub struct LoadedPhoto {
    pub edit: PhotoEditRecord,
    pub original: DynamicImage,
    pub texture: TextureHandle,
    pub display_size: [usize; 2],
}

pub struct PhotosUiState {
    pub selected_slot: PhotoSlot,
    pub photos: HashMap<PhotoSlot, LoadedPhoto>,
    pub show_alignment_grid: bool,
    #[cfg(feature = "photo-ai")]
    pub folder_import_rx: Option<Receiver<Result<FolderImportResult, String>>>,
    #[cfg(feature = "photo-ai")]
    pub model_dl_rx: Option<Receiver<Result<(), String>>>,
    #[cfg(feature = "photo-ai")]
    pub folder_candidates: HashMap<PhotoSlot, Vec<(PhotoEditRecord, f32)>>,
    pub status: Option<String>,
}

impl Default for PhotosUiState {
    fn default() -> Self {
        Self {
            selected_slot: PhotoSlot::ExtraoralFrontalSmile,
            photos: HashMap::new(),
            show_alignment_grid: true,
            #[cfg(feature = "photo-ai")]
            folder_import_rx: None,
            #[cfg(feature = "photo-ai")]
            model_dl_rx: None,
            #[cfg(feature = "photo-ai")]
            folder_candidates: HashMap::new(),
            status: None,
        }
    }
}

/// Reads an image file into memory. For `.heic` / `.heif` (iPhone/iPad clinical photos),
/// converts natively on macOS via `/usr/bin/sips` (respecting EXIF orientation) into PNG bytes.
pub fn read_image_bytes_supporting_heic(path: &Path) -> Result<Vec<u8>, String> {
    let is_heic = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "heic" | "heif"));

    if is_heic {
        #[cfg(target_os = "macos")]
        {
            let tmp = std::env::temp_dir().join(format!(
                "orthocraft_heic_{}_{}.png",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos())
            ));
            let status = std::process::Command::new("/usr/bin/sips")
                .args(["-s", "format", "png"])
                .arg(path)
                .arg("--out")
                .arg(&tmp)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map_err(|e| format!("Error ejecutando sips para HEIC: {e}"))?;
            if !status.success() {
                let _ = std::fs::remove_file(&tmp);
                return Err("No se pudo convertir el archivo HEIC/HEIF.".into());
            }
            let bytes = std::fs::read(&tmp)
                .map_err(|e| format!("Error leyendo PNG temporal desde HEIC: {e}"))?;
            let _ = std::fs::remove_file(&tmp);
            return Ok(bytes);
        }
        #[cfg(not(target_os = "macos"))]
        {
            return Err(
                "El formato HEIC/HEIF requiere macOS o convertir previamente a JPG/PNG.".into(),
            );
        }
    }

    std::fs::read(path).map_err(|e| format!("No se pudo leer la imagen: {e}"))
}

impl PhotosUiState {
    #[cfg(feature = "photo-ai")]
    pub fn are_ai_models_ready(&self) -> bool {
        default_yunet_model_path().exists() && default_clip_vision_model_path().exists()
    }

    #[cfg(feature = "photo-ai")]
    pub fn start_photo_models_download(&mut self, ctx: &egui::Context) {
        if self.model_dl_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.model_dl_rx = Some(rx);
        self.status = Some("Descargando YuNet (~230 KB) + CLIP ViT-B/32 (~85 MB)…".into());
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            let res = (|| -> Result<(), String> {
                let yunet = default_yunet_model_path();
                if !yunet.exists() {
                    download_file_atomic(YUNET_URL, &yunet)?;
                }
                let clip = default_clip_vision_model_path();
                if !clip.exists() {
                    download_file_atomic(CLIP_VISION_URL, &clip)?;
                }
                Ok(())
            })();
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    #[cfg(feature = "photo-ai")]
    pub fn start_ai_folder_import(&mut self, ctx: &egui::Context, folder: std::path::PathBuf) {
        if self.folder_import_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.folder_import_rx = Some(rx);
        self.status = Some("Analizando carpeta con IA (YuNet + CLIP) y recortando vistas…".into());
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            let res = analyze_photo_folder(&folder);
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    #[cfg(feature = "photo-ai")]
    pub fn poll_background_tasks(&mut self, ctx: &egui::Context) {
        if self.folder_import_rx.is_some() || self.model_dl_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
        if let Some(ref rx) = self.model_dl_rx
            && let Ok(res) = rx.try_recv()
        {
            self.model_dl_rx = None;
            match res {
                Ok(()) => {
                    self.status = Some("Modelos YuNet + CLIP instalados y listos.".into());
                }
                Err(e) => {
                    self.status = Some(format!("Error descargando modelos IA de fotos: {e}"));
                }
            }
        }
        if let Some(ref rx) = self.folder_import_rx
            && let Ok(res) = rx.try_recv()
        {
            self.folder_import_rx = None;
            match res {
                Ok(imported) => {
                    let count = imported.assignments.len();
                    let total = imported.total_scanned;
                    self.folder_candidates.clear();
                    for (slot, cands) in imported.candidates_by_slot {
                        self.folder_candidates.insert(slot, cands);
                    }
                    for (slot, edit, _score) in imported.assignments {
                        let p = std::path::PathBuf::from(&edit.path);
                        self.load_photo_into_slot(ctx, slot, &p, Some(edit));
                    }
                    self.status = Some(format!(
                        "IA: {count}/8 vistas seleccionadas y recortadas desde {total} fotos."
                    ));
                }
                Err(err) => {
                    self.status = Some(err);
                }
            }
        }
    }

    #[cfg(not(feature = "photo-ai"))]
    pub fn poll_background_tasks(&mut self, _ctx: &egui::Context) {}

    pub fn swap_slots(&mut self, a: PhotoSlot, b: PhotoSlot) {
        if a == b {
            return;
        }
        let pa = self.photos.remove(&a);
        let pb = self.photos.remove(&b);
        if let Some(p) = pa {
            self.photos.insert(b, p);
        }
        if let Some(p) = pb {
            self.photos.insert(a, p);
        }
        self.selected_slot = b;
    }

    pub fn load_photo_into_slot(
        &mut self,
        ctx: &egui::Context,
        slot: PhotoSlot,
        path: &Path,
        edit_override: Option<PhotoEditRecord>,
    ) {
        let loaded_img = read_image_bytes_supporting_heic(path)
            .and_then(|bytes| image::load_from_memory(&bytes).map_err(|e| e.to_string()));
        match loaded_img {
            Ok(img) => {
                // Keep in-memory working copy capped at 1600px max side for snappy live editing
                let working = if img.width().max(img.height()) > 1600 {
                    img.resize(1600, 1600, imageops::FilterType::Triangle)
                } else {
                    img
                };
                let mut edit = edit_override.unwrap_or_default();
                edit.path = path.display().to_string();
                let rendered = apply_photo_edits(&working, &edit);
                let size = [rendered.width() as usize, rendered.height() as usize];
                let color_img = ColorImage::from_rgba_unmultiplied(size, rendered.as_raw());
                let tex = ctx.load_texture(
                    format!("clinical_photo_{slot:?}"),
                    color_img,
                    TextureOptions::LINEAR,
                );
                self.photos.insert(
                    slot,
                    LoadedPhoto {
                        edit,
                        original: working,
                        texture: tex,
                        display_size: size,
                    },
                );
                self.selected_slot = slot;
                self.status = Some(format!("{} cargada en memoria.", slot.label()));
            }
            Err(err) => {
                self.status = Some(format!("Error cargando foto: {err}"));
            }
        }
    }

    pub fn refresh_slot_texture(&mut self, ctx: &egui::Context, slot: PhotoSlot) {
        if let Some(photo) = self.photos.get_mut(&slot) {
            let rendered = apply_photo_edits(&photo.original, &photo.edit);
            let size = [rendered.width() as usize, rendered.height() as usize];
            let color_img = ColorImage::from_rgba_unmultiplied(size, rendered.as_raw());
            photo.texture = ctx.load_texture(
                format!("clinical_photo_{slot:?}"),
                color_img,
                TextureOptions::LINEAR,
            );
            photo.display_size = size;
        }
    }

    pub fn export_records(&self) -> HashMap<PhotoSlot, PhotoEditRecord> {
        self.photos
            .iter()
            .map(|(&slot, p)| (slot, p.edit.clone()))
            .collect()
    }

    pub fn export_collage_png(&self, dest: &Path) -> Result<(), String> {
        let cell_w = 460u32;
        let cell_h = 340u32;
        let pad = 16u32;
        let cols = 4u32;
        let rows = 2u32;
        let total_w = cols * cell_w + (cols + 1) * pad;
        let total_h = rows * cell_h + (rows + 1) * pad;

        let mut canvas = RgbaImage::from_pixel(total_w, total_h, Rgba([17, 19, 24, 255]));

        for (idx, slot) in ALL_PHOTO_SLOTS.iter().enumerate() {
            let col = (idx as u32) % cols;
            let row = (idx as u32) / cols;
            let x0 = pad + col * (cell_w + pad);
            let y0 = pad + row * (cell_h + pad);

            if let Some(photo) = self.photos.get(slot) {
                let edited = apply_photo_edits(&photo.original, &photo.edit);
                let dyn_img = DynamicImage::ImageRgba8(edited);
                let fitted = dyn_img
                    .resize(cell_w, cell_h, imageops::FilterType::Lanczos3)
                    .to_rgba8();
                let ox = x0 + (cell_w - fitted.width()) / 2;
                let oy = y0 + (cell_h - fitted.height()) / 2;
                imageops::overlay(&mut canvas, &fitted, ox as i64, oy as i64);
            }
        }

        canvas.save(dest).map_err(|e| e.to_string())
    }
}

fn rotate_rgba_bilinear(src: &RgbaImage, angle_deg: f32) -> RgbaImage {
    let (w, h) = src.dimensions();
    let rad = angle_deg.to_radians();
    let cos_a = rad.cos();
    let sin_a = rad.sin();
    let cx = (w as f32 - 1.0) * 0.5;
    let cy = (h as f32 - 1.0) * 0.5;
    let mut dst = RgbaImage::from_pixel(w, h, Rgba([17, 19, 24, 255]));

    for y in 0..h {
        let dy = y as f32 - cy;
        for x in 0..w {
            let dx = x as f32 - cx;
            let sx = dx * cos_a + dy * sin_a + cx;
            let sy = -dx * sin_a + dy * cos_a + cy;
            let x0 = sx.floor() as i32;
            let y0 = sy.floor() as i32;
            if x0 < 0 || y0 < 0 || x0 + 1 >= w as i32 || y0 + 1 >= h as i32 {
                continue;
            }
            let fx = sx - x0 as f32;
            let fy = sy - y0 as f32;
            let p00 = src.get_pixel(x0 as u32, y0 as u32).0;
            let p10 = src.get_pixel((x0 + 1) as u32, y0 as u32).0;
            let p01 = src.get_pixel(x0 as u32, (y0 + 1) as u32).0;
            let p11 = src.get_pixel((x0 + 1) as u32, (y0 + 1) as u32).0;
            let mut out = [0u8; 4];
            for ch in 0..4 {
                let top = p00[ch] as f32 * (1.0 - fx) + p10[ch] as f32 * fx;
                let bot = p01[ch] as f32 * (1.0 - fx) + p11[ch] as f32 * fx;
                out[ch] = (top * (1.0 - fy) + bot * fy).clamp(0.0, 255.0) as u8;
            }
            dst.put_pixel(x, y, Rgba(out));
        }
    }
    dst
}

fn apply_photo_edits(src: &DynamicImage, edit: &PhotoEditRecord) -> RgbaImage {
    let mut rgba = if edit.rotate_90_steps % 4 == 0 && !edit.flip_horizontal && !edit.flip_vertical
    {
        src.to_rgba8()
    } else {
        let mut img = src.clone();
        match edit.rotate_90_steps % 4 {
            1 => img = img.rotate90(),
            2 => img = img.rotate180(),
            3 => img = img.rotate270(),
            _ => {}
        }
        if edit.flip_horizontal {
            img = img.fliph();
        }
        if edit.flip_vertical {
            img = img.flipv();
        }
        img.to_rgba8()
    };

    if edit.fine_angle_deg.abs() > 0.05 {
        rgba = rotate_rgba_bilinear(&rgba, edit.fine_angle_deg);
    }

    if let Some([cx, cy, cw, ch]) = edit.crop_rect {
        let (w, h) = rgba.dimensions();
        let x0 = (cx.clamp(0.0, 0.95) * w as f32).round() as u32;
        let y0 = (cy.clamp(0.0, 0.95) * h as f32).round() as u32;
        let rw = ((cw.clamp(0.05, 1.0) * w as f32).round() as u32)
            .min(w.saturating_sub(x0))
            .max(1);
        let rh = ((ch.clamp(0.05, 1.0) * h as f32).round() as u32)
            .min(h.saturating_sub(y0))
            .max(1);
        rgba = imageops::crop_imm(&rgba, x0, y0, rw, rh).to_image();
    }

    if edit.brightness.abs() > 0.005 || (edit.contrast - 1.0).abs() > 0.005 {
        let b_shift = edit.brightness * 255.0;
        let c = edit.contrast;
        for px in rgba.pixels_mut() {
            for ch in px.0.iter_mut().take(3) {
                let v = ((*ch as f32 - 128.0) * c + 128.0 + b_shift).clamp(0.0, 255.0);
                *ch = v as u8;
            }
        }
    }
    rgba
}

pub fn draw_photos_side_panel(ui: &mut Ui, state: &mut PhotosUiState) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        let slot = state.selected_slot;
        let has_photo = state.photos.contains_key(&slot);

        // 0. Importación automática por carpeta (IA: YuNet + CLIP, feature-gated)
        #[cfg(feature = "photo-ai")]
        {
            let importing = state.folder_import_rx.is_some();
            let downloading = state.model_dl_rx.is_some();
            let ai_ready = state.are_ai_models_ready();
            inspector_section(
                ui,
                "photos_sec_ai_import",
                "Importación Inteligente (IA)",
                Some((
                    if importing {
                        "Analizando…"
                    } else if ai_ready {
                        "Listo ✓"
                    } else {
                        "Descargar"
                    },
                    if importing {
                        ACCENT_TEAL
                    } else if ai_ready {
                        ACCENT_EMERALD
                    } else {
                        TEXT_MUTED
                    },
                )),
                true,
                |ui| {
                    if importing || downloading {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new(if importing {
                                    "Clasificando y recortando fotos con IA…"
                                } else {
                                    "Descargando modelos YuNet + CLIP…"
                                })
                                .size(11.0)
                                .color(ACCENT_TEAL),
                            );
                        });
                    } else if ai_ready {
                        if ui
                            .button("Importar carpeta de fotos (IA)…")
                            .on_hover_text(
                                "Analiza todas las fotos (.heic/.jpg/.png), selecciona las mejores 8 vistas y las nivela/recorta automáticamente.",
                            )
                            .clicked()
                            && let Some(folder) = rfd::FileDialog::new()
                                .set_title("Seleccionar carpeta con fotografías clínicas")
                                .pick_folder()
                        {
                            state.start_ai_folder_import(ui.ctx(), folder);
                        }
                        ui.label(
                            RichText::new("Selecciona automáticamente las 8 vistas, nivela ojos (YuNet) y recorta cada toma.")
                                .size(10.5)
                                .color(TEXT_MUTED),
                        )
                        .on_hover_text(
                            "Palabras clave opcionales en nombres de archivo: reposo, sonrisa, perfil, intra front, der, izq, oclus sup, oclus inf.",
                        );
                    } else {
                        if ui.button("Descargar modelos IA (~85 MB, MIT)").clicked() {
                            state.start_photo_models_download(ui.ctx());
                        }
                        ui.label(
                            RichText::new("YuNet (rostro/ojos) + CLIP ViT-B/32 (8 vistas). 100% local.")
                                .size(10.5)
                                .color(TEXT_MUTED),
                        );
                    }
                },
            );
        }

        // 1. Vista seleccionada
        inspector_section(
            ui,
            "photos_sec_slot",
            "Vista Seleccionada",
            Some((
                if has_photo { "Cargada" } else { "Vacía" },
                if has_photo { ACCENT_EMERALD } else { TEXT_MUTED },
            )),
            true,
            |ui| {
                ui.label(RichText::new(slot.label()).strong().size(12.0).color(ACCENT_TEAL));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Cargar foto…").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .set_title(format!("Seleccionar fotografía — {}", slot.label()))
                            .add_filter(
                                "Imágenes",
                                &["png", "jpg", "jpeg", "heic", "heif", "PNG", "JPG", "JPEG", "HEIC", "HEIF"],
                            )
                            .pick_file()
                    {
                        state.load_photo_into_slot(ui.ctx(), slot, &path, None);
                    }
                    if has_photo && ui.small_button("Quitar").clicked() {
                        state.photos.remove(&slot);
                    }
                });
                #[cfg(feature = "photo-ai")]
                if let Some(cands) = state.folder_candidates.get(&slot).cloned()
                    && !cands.is_empty()
                {
                    let mut chosen_edit: Option<PhotoEditRecord> = None;
                    egui::ComboBox::from_id_salt("photo_folder_candidates")
                        .selected_text("Elegir otra foto de la carpeta…")
                        .width(230.0)
                        .show_ui(ui, |ui| {
                            for (rank, (edit, _sc)) in cands.iter().enumerate() {
                                let fname = Path::new(&edit.path)
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(&edit.path);
                                let is_cur = state
                                    .photos
                                    .get(&slot)
                                    .is_some_and(|p| p.edit.path == edit.path);
                                if ui
                                    .selectable_label(is_cur, format!("#{} {fname}", rank + 1))
                                    .clicked()
                                {
                                    chosen_edit = Some(edit.clone());
                                }
                            }
                        });
                    if let Some(edit) = chosen_edit {
                        let p = std::path::PathBuf::from(&edit.path);
                        state.load_photo_into_slot(ui.ctx(), slot, &p, Some(edit));
                    }
                }
                if has_photo {
                    let mut swap_target = None;
                    egui::ComboBox::from_id_salt("photo_swap_slot")
                        .selected_text("Mover / Intercambiar vista…")
                        .width(230.0)
                        .show_ui(ui, |ui| {
                            for s in ALL_PHOTO_SLOTS {
                                if s != slot && ui.selectable_label(false, s.label()).clicked() {
                                    swap_target = Some(s);
                                }
                            }
                        });
                    if let Some(target) = swap_target {
                        state.swap_slots(slot, target);
                    }
                }
                ui.checkbox(&mut state.show_alignment_grid, "Grilla de horizonte / plano oclusal");
            },
        );

        // 2. Ajustes no destructivos
        let mut changed = false;
        inspector_section(
            ui,
            "photos_sec_edits",
            "Ajustes (No destructivos)",
            None,
            true,
            |ui| {
                if let Some(photo) = state.photos.get_mut(&slot) {
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(photo.edit.flip_horizontal, "Espejo H")
                            .on_hover_text("Volteo horizontal (útil para fotos intraorales con espejo)")
                            .clicked()
                        {
                            photo.edit.flip_horizontal = !photo.edit.flip_horizontal;
                            changed = true;
                        }
                        if ui
                            .selectable_label(photo.edit.flip_vertical, "Espejo V")
                            .on_hover_text("Volteo vertical (útil para fotos oclusales con espejo)")
                            .clicked()
                        {
                            photo.edit.flip_vertical = !photo.edit.flip_vertical;
                            changed = true;
                        }
                        if ui.button("Rotar 90°").clicked() {
                            photo.edit.rotate_90_steps = (photo.edit.rotate_90_steps + 1) % 4;
                            changed = true;
                        }
                    });

                    ui.add_space(4.0);
                    if ui
                        .add(
                            egui::Slider::new(&mut photo.edit.fine_angle_deg, -15.0..=15.0)
                                .text("Nivelar")
                                .suffix("°"),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut photo.edit.brightness, -0.4..=0.4).text("Brillo"))
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut photo.edit.contrast, 0.5..=1.8).text("Contraste"))
                        .changed()
                    {
                        changed = true;
                    }

                    ui.horizontal(|ui| {
                        if photo.edit.crop_rect.is_some() && ui.small_button("Quitar recorte").clicked() {
                            photo.edit.crop_rect = None;
                            changed = true;
                        }
                        if ui.small_button("Restablecer").clicked() {
                            let path = photo.edit.path.clone();
                            photo.edit = PhotoEditRecord {
                                path,
                                ..Default::default()
                            };
                            changed = true;
                        }
                    });
                } else {
                    ui.label(
                        RichText::new("Carga una foto en la vista seleccionada para editarla.")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                }
            },
        );
        if changed {
            state.refresh_slot_texture(ui.ctx(), slot);
        }

        // 3. Set fotográfico (collapsed by default since 4x2 grid is already visible)
        let set_badge = format!("{}/8", state.photos.len());
        inspector_section(
            ui,
            "photos_sec_set",
            "Set Fotográfico",
            Some((&set_badge, if state.photos.len() == 8 { ACCENT_EMERALD } else { TEXT_MUTED })),
            false,
            |ui| {
                for s in ALL_PHOTO_SLOTS {
                    let loaded = state.photos.contains_key(&s);
                    let mark = if loaded { "✓ " } else { "○ " };
                    let color = if loaded { ACCENT_EMERALD } else { TEXT_MUTED };
                    if ui
                        .selectable_label(
                            state.selected_slot == s,
                            RichText::new(format!("{mark}{}", s.label())).size(11.5).color(color),
                        )
                        .clicked()
                    {
                        state.selected_slot = s;
                    }
                }
            },
        );

        // 4. Exportar Collage
        inspector_section(
            ui,
            "photos_sec_export",
            "Exportar Collage",
            Some(("PNG 4×2", TEXT_MUTED)),
            false,
            |ui| {
                if ui
                    .add_enabled(!state.photos.is_empty(), egui::Button::new("Exportar Collage 4×2 (PNG)…"))
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name("collage_clinico.png")
                        .add_filter("PNG", &["png"])
                        .save_file()
                {
                    match state.export_collage_png(&path) {
                        Ok(()) => state.status = Some("Collage clínico PNG exportado.".into()),
                        Err(e) => state.status = Some(format!("Error exportando collage: {e}")),
                    }
                }
            },
        );

        if let Some(ref msg) = state.status {
            ui.add_space(4.0);
            ui.label(RichText::new(msg).size(10.5).color(ACCENT_TEAL));
        }
    });
}

pub fn draw_photos_workspace(ui: &mut Ui, state: &mut PhotosUiState) {
    // Handle drag & drop onto the currently selected slot
    let dropped = ui.ctx().input(|i| i.raw.dropped_files.clone());
    for file in dropped {
        let path = file.path();
        let is_img = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "heic" | "heif"
            )
        });
        if is_img {
            let slot = state.selected_slot;
            state.load_photo_into_slot(ui.ctx(), slot, path, None);
        }
    }

    let rect = ui.available_rect_before_wrap().shrink(12.0);
    let cols = 4usize;
    let rows = 2usize;
    let gap = 10.0;
    let cell_w = ((rect.width() - gap * (cols - 1) as f32) / cols as f32).max(120.0);
    let cell_h = ((rect.height() - gap * (rows - 1) as f32) / rows as f32).max(110.0);

    for (idx, slot) in ALL_PHOTO_SLOTS.iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let min = Pos2::new(
            rect.min.x + col as f32 * (cell_w + gap),
            rect.min.y + row as f32 * (cell_h + gap),
        );
        let cell_rect = Rect::from_min_size(min, Vec2::new(cell_w, cell_h));
        let resp = ui.allocate_rect(cell_rect, Sense::click());
        if resp.clicked() {
            state.selected_slot = *slot;
        }

        let selected = state.selected_slot == *slot;
        let border = if selected {
            Stroke::new(2.0, ACCENT_TEAL)
        } else {
            Stroke::new(1.0, BORDER_SUBTLE)
        };

        let painter = ui.painter_at(cell_rect);
        painter.rect_filled(cell_rect, CornerRadius::same(8), BG_CARD);

        if let Some(photo) = state.photos.get(slot) {
            let iw = photo.display_size[0].max(1) as f32;
            let ih = photo.display_size[1].max(1) as f32;
            let inner = cell_rect.shrink(4.0);
            let scale = (inner.width() / iw).min(inner.height() / ih);
            let draw_sz = Vec2::new(iw * scale, ih * scale);
            let img_rect = Rect::from_center_size(inner.center(), draw_sz);
            painter.image(
                photo.texture.id(),
                img_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            if state.show_alignment_grid {
                let grid_col = Color32::from_rgba_unmultiplied(56, 189, 248, 90);
                painter.line_segment(
                    [
                        Pos2::new(img_rect.min.x, img_rect.center().y),
                        Pos2::new(img_rect.max.x, img_rect.center().y),
                    ],
                    Stroke::new(1.0, grid_col),
                );
                painter.line_segment(
                    [
                        Pos2::new(img_rect.center().x, img_rect.min.y),
                        Pos2::new(img_rect.center().x, img_rect.max.y),
                    ],
                    Stroke::new(1.0, grid_col),
                );
            }

            // Top-right transform indicator pill (mirror, 90° rotation, fine leveling, auto-crop)
            let mut tags: Vec<String> = Vec::new();
            if photo.edit.flip_horizontal {
                tags.push("↔".to_string());
            }
            if photo.edit.flip_vertical {
                tags.push("↕".to_string());
            }
            let rot90 = (photo.edit.rotate_90_steps % 4) as u32 * 90;
            if rot90 != 0 {
                tags.push(format!("↻{rot90}°"));
            }
            if photo.edit.fine_angle_deg.abs() > 0.2 {
                tags.push(format!("∠{:+.1}°", photo.edit.fine_angle_deg));
            }
            if photo.edit.crop_rect.is_some() {
                tags.push("✂".to_string());
            }
            if !tags.is_empty() {
                let label = tags.join(" · ");
                let pill_w =
                    (label.chars().count() as f32 * 6.8 + 14.0).min(cell_rect.width() - 12.0);
                let pill_rect = Rect::from_min_size(
                    Pos2::new(cell_rect.max.x - pill_w - 6.0, cell_rect.min.y + 6.0),
                    Vec2::new(pill_w, 19.0),
                );
                painter.rect_filled(
                    pill_rect,
                    CornerRadius::same(5),
                    Color32::from_rgba_unmultiplied(15, 20, 28, 215),
                );
                painter.rect_stroke(
                    pill_rect,
                    CornerRadius::same(5),
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(56, 189, 248, 120)),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    pill_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    label,
                    egui::FontId::proportional(10.5),
                    ACCENT_TEAL,
                );
            }
        } else {
            painter.text(
                cell_rect.center(),
                egui::Align2::CENTER_CENTER,
                "Arrastra foto o pulsa 'Cargar foto…'",
                egui::FontId::proportional(11.0),
                TEXT_MUTED,
            );
        }

        // Bottom caption badge
        let badge_rect = Rect::from_min_max(
            Pos2::new(cell_rect.min.x, cell_rect.max.y - 22.0),
            cell_rect.max,
        );
        painter.rect_filled(
            badge_rect,
            CornerRadius::same(4),
            Color32::from_rgba_unmultiplied(13, 15, 20, 200),
        );
        painter.text(
            badge_rect.center(),
            egui::Align2::CENTER_CENTER,
            slot.label(),
            egui::FontId::proportional(11.0),
            if selected { Color32::WHITE } else { TEXT_MUTED },
        );
        painter.rect_stroke(
            cell_rect,
            CornerRadius::same(8),
            border,
            egui::StrokeKind::Inside,
        );
    }
}
