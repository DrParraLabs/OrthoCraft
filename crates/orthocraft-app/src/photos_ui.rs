use std::collections::HashMap;
use std::path::Path;

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, TextureHandle,
    TextureOptions, Ui, Vec2,
};
use image::{DynamicImage, GenericImageView, Rgba, RgbaImage, imageops};
use orthocraft_vault::{ALL_PHOTO_SLOTS, PhotoEditRecord, PhotoSlot};

use crate::theme::{ACCENT_EMERALD, ACCENT_TEAL, BG_CARD, BORDER_SUBTLE, TEXT_MUTED};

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
    pub status: Option<String>,
}

impl Default for PhotosUiState {
    fn default() -> Self {
        Self {
            selected_slot: PhotoSlot::ExtraoralFrontalSmile,
            photos: HashMap::new(),
            show_alignment_grid: true,
            status: None,
        }
    }
}

impl PhotosUiState {
    pub fn load_photo_into_slot(
        &mut self,
        ctx: &egui::Context,
        slot: PhotoSlot,
        path: &Path,
        edit_override: Option<PhotoEditRecord>,
    ) {
        match image::open(path) {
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

fn apply_photo_edits(src: &DynamicImage, edit: &PhotoEditRecord) -> RgbaImage {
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
    let mut rgba = img.to_rgba8();
    if edit.brightness.abs() > 0.005 || (edit.contrast - 1.0).abs() > 0.005 {
        let b_shift = edit.brightness * 255.0;
        let c = edit.contrast;
        for px in rgba.pixels_mut() {
            for ch in 0..3 {
                let v = ((px.0[ch] as f32 - 128.0) * c + 128.0 + b_shift).clamp(0.0, 255.0);
                px.0[ch] = v as u8;
            }
        }
    }
    rgba
}

pub fn draw_photos_side_panel(ui: &mut Ui, state: &mut PhotosUiState) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Fotografías Clínicas").strong().size(14.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(!state.photos.is_empty(), egui::Button::new("Exportar Collage…"))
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
        });
    });
    ui.separator();

    egui::ScrollArea::vertical().show(ui, |ui| {
        let slot = state.selected_slot;

        card_frame(ui, |ui| {
            ui.label(RichText::new(slot.label()).strong().size(13.0).color(ACCENT_TEAL));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("Cargar foto…").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_title(format!("Seleccionar fotografía — {}", slot.label()))
                        .add_filter("Imágenes", &["png", "jpg", "jpeg", "PNG", "JPG", "JPEG"])
                        .pick_file()
                {
                    state.load_photo_into_slot(ui.ctx(), slot, &path, None);
                }
                if state.photos.contains_key(&slot) && ui.small_button("Quitar").clicked() {
                    state.photos.remove(&slot);
                }
            });
            ui.checkbox(&mut state.show_alignment_grid, "Mostrar grilla de horizonte / plano oclusal");
        });

        ui.add_space(8.0);

        if state.photos.contains_key(&slot) {
            let mut changed = false;
            card_frame(ui, |ui| {
                ui.label(RichText::new("Edición no destructiva").strong().size(12.5));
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

                    if ui.small_button("Restablecer ajustes").clicked() {
                        let path = photo.edit.path.clone();
                        photo.edit = PhotoEditRecord {
                            path,
                            ..Default::default()
                        };
                        changed = true;
                    }
                }
            });
            if changed {
                state.refresh_slot_texture(ui.ctx(), slot);
            }
        }

        ui.add_space(8.0);

        // Quick 8-slot checklist
        card_frame(ui, |ui| {
            ui.label(
                RichText::new(format!("Set fotográfico ({}/8)", state.photos.len()))
                    .strong()
                    .size(12.5),
            );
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
        });

        if let Some(ref msg) = state.status {
            ui.add_space(6.0);
            ui.label(RichText::new(msg).size(11.0).color(ACCENT_TEAL));
        }
    });
}

pub fn draw_photos_workspace(ui: &mut Ui, state: &mut PhotosUiState) {
    // Handle drag & drop onto the currently selected slot
    let dropped = ui.ctx().input(|i| i.raw.dropped_files.clone());
    for file in dropped {
        let path = file.path();
        let is_img = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"));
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
        painter.rect_stroke(cell_rect, CornerRadius::same(8), border, egui::StrokeKind::Inside);
    }
}

fn card_frame(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(10))
        .show(ui, add_contents);
}
