use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, TextureHandle,
    TextureOptions, Ui, Vec2,
};
use image::{DynamicImage, Rgba, RgbaImage, imageops};
use orthocraft_vault::{
    ALL_PHOTO_SLOTS, PhotoEditRecord, PhotoSlot, VaultCrypto, read_patient_media_bytes,
};

#[cfg(feature = "photo-ai")]
use crate::photo_ai::{
    CLIP_VISION_URL, FolderImportResult, MODNET_URL, YUNET_URL, analyze_photo_folder,
    compute_portrait_alpha_modnet, default_clip_vision_model_path, default_modnet_model_path,
    default_yunet_model_path, detect_extraoral_yunet_preset, download_file_atomic,
};
use crate::theme::{
    ACCENT_AMBER, ACCENT_EMERALD, ACCENT_ROSE, ACCENT_TEAL, BG_CARD, BORDER_SUBTLE, TEXT_MUTED,
    inspector_section,
};

pub struct LoadedPhoto {
    pub edit: PhotoEditRecord,
    pub original: DynamicImage,
    pub alpha_matte: Option<image::GrayImage>,
    pub texture: TextureHandle,
    pub display_size: [usize; 2],
}

pub struct FolderThumb {
    pub path: PathBuf,
    pub filename: String,
    pub texture: TextureHandle,
    pub size: [usize; 2],
}

pub struct RawFolderThumb {
    pub path: PathBuf,
    pub filename: String,
    pub rgba: Vec<u8>,
    pub size: [usize; 2],
}

pub enum PhotoUndoAction {
    SlotState {
        slot: PhotoSlot,
        prev: Option<PhotoEditRecord>,
    },
    AllSlots(HashMap<PhotoSlot, PhotoEditRecord>),
    SlotsSwapped(PhotoSlot, PhotoSlot),
}

pub struct PhotosUiState {
    pub selected_slot: PhotoSlot,
    pub photos: HashMap<PhotoSlot, LoadedPhoto>,
    pub undo_stack: Vec<PhotoUndoAction>,
    last_slider_undo_at: Option<std::time::Instant>,
    pub show_alignment_grid: bool,
    pub folder_path: Option<PathBuf>,
    pub folder_thumbs: Vec<FolderThumb>,
    pub folder_thumbs_rx: Option<Receiver<Result<Vec<RawFolderThumb>, String>>>,
    pub vault_crypto: Option<VaultCrypto>,
    pub vault_patient_id: Option<i64>,
    pub needs_vault_sync: bool,
    pub picker_modal_slot: Option<PhotoSlot>,
    pub picker_auto_prepare: bool,
    pub fullscreen_slot: Option<PhotoSlot>,
    pub fullscreen_last_nav: Option<std::time::Instant>,
    pub fs_crop_mode: bool,
    pub fs_crop_draft: [f32; 4],
    pub fs_crop_drag_mode: Option<u8>,
    pub fs_uncropped_preview: Option<(PhotoSlot, TextureHandle, [usize; 2])>,
    #[cfg(feature = "photo-ai")]
    pub folder_import_rx: Option<Receiver<Result<FolderImportResult, String>>>,
    #[cfg(feature = "photo-ai")]
    pub model_dl_rx: Option<Receiver<Result<(), String>>>,
    #[cfg(feature = "photo-ai")]
    pub modnet_dl_rx: Option<Receiver<Result<(), String>>>,
    #[cfg(feature = "photo-ai")]
    pub folder_candidates: HashMap<PhotoSlot, Vec<(PhotoEditRecord, f32)>>,
    // 2D Facial Aesthetics analysis (thirds, fifths, convexity G'-Sn-Pog')
    pub show_facial_analysis: bool,
    pub facial_thirds_y: [f32; 4],
    pub facial_fifths_x: [f32; 6],
    pub profile_pts: [[f32; 2]; 3],
    // Before / After longitudinal curtain comparator
    pub compare_visit_id: Option<i64>,
    pub compare_slot: Option<PhotoSlot>,
    pub compare_load_request: Option<i64>,
    pub compare_texture: Option<TextureHandle>,
    pub compare_size: [usize; 2],
    pub compare_label: Option<String>,
    pub compare_curtain_frac: f32,
    pub status: Option<String>,
}

impl Default for PhotosUiState {
    fn default() -> Self {
        Self {
            selected_slot: PhotoSlot::ExtraoralFrontalSmile,
            photos: HashMap::new(),
            undo_stack: Vec::new(),
            last_slider_undo_at: None,
            show_alignment_grid: true,
            folder_path: None,
            folder_thumbs: Vec::new(),
            folder_thumbs_rx: None,
            vault_crypto: None,
            vault_patient_id: None,
            needs_vault_sync: false,
            picker_modal_slot: None,
            picker_auto_prepare: true,
            fullscreen_slot: None,
            fullscreen_last_nav: None,
            fs_crop_mode: false,
            fs_crop_draft: [0.1, 0.1, 0.8, 0.8],
            fs_crop_drag_mode: None,
            fs_uncropped_preview: None,
            #[cfg(feature = "photo-ai")]
            folder_import_rx: None,
            #[cfg(feature = "photo-ai")]
            model_dl_rx: None,
            #[cfg(feature = "photo-ai")]
            modnet_dl_rx: None,
            #[cfg(feature = "photo-ai")]
            folder_candidates: HashMap::new(),
            show_facial_analysis: false,
            facial_thirds_y: [0.16, 0.40, 0.62, 0.86],
            facial_fifths_x: [0.15, 0.29, 0.43, 0.57, 0.71, 0.85],
            profile_pts: [[0.56, 0.34], [0.64, 0.52], [0.58, 0.72]],
            compare_visit_id: None,
            compare_slot: None,
            compare_load_request: None,
            compare_texture: None,
            compare_size: [0, 0],
            compare_label: None,
            compare_curtain_frac: 0.5,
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
            use std::sync::atomic::{AtomicU64, Ordering};
            static HEIC_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
            let seq = HEIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let tmp = std::env::temp_dir().join(format!(
                "orthocraft_heic_{}_{}_{}.png",
                std::process::id(),
                seq,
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
            let read_res = std::fs::read(&tmp)
                .map_err(|e| format!("Error leyendo PNG temporal desde HEIC: {e}"));
            let _ = std::fs::remove_file(&tmp);
            return read_res;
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
    pub fn clear_case(&mut self) {
        self.photos.clear();
        self.undo_stack.clear();
        self.last_slider_undo_at = None;
        self.folder_path = None;
        self.folder_thumbs.clear();
        self.folder_thumbs_rx = None;
        self.needs_vault_sync = false;
        self.picker_modal_slot = None;
        self.fullscreen_slot = None;
        self.fullscreen_last_nav = None;
        self.fs_crop_mode = false;
        self.fs_crop_draft = [0.1, 0.1, 0.8, 0.8];
        self.fs_crop_drag_mode = None;
        self.fs_uncropped_preview = None;
        self.show_facial_analysis = false;
        self.compare_visit_id = None;
        self.compare_slot = None;
        self.compare_load_request = None;
        self.compare_texture = None;
        self.compare_size = [0, 0];
        self.compare_label = None;
        #[cfg(feature = "photo-ai")]
        {
            self.folder_import_rx = None;
            self.folder_candidates.clear();
        }
        self.status = None;
    }

    #[cfg(feature = "photo-ai")]
    pub fn is_modnet_ready(&self) -> bool {
        default_modnet_model_path().exists()
    }

    #[cfg(feature = "photo-ai")]
    pub fn start_modnet_download(&mut self, ctx: &egui::Context) {
        if self.modnet_dl_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.modnet_dl_rx = Some(rx);
        self.status = Some("Descargando MODNet (6.6 MB · Apache-2.0)…".into());
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let dest = default_modnet_model_path();
            let res = download_file_atomic(MODNET_URL, &dest).map(|_| ());
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    /// Scans a folder of clinical photos (`.heic/.heif/.jpg/.png`) on a background thread
    /// and generates lightweight thumbnails for the visual mini-visor picker.
    pub fn start_load_folder_gallery(&mut self, ctx: &egui::Context, folder: PathBuf) {
        self.folder_path = Some(folder.clone());
        let (tx, rx) = mpsc::channel();
        self.folder_thumbs_rx = Some(rx);
        self.status = Some("Cargando miniaturas de la carpeta…".into());
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            let res = (|| -> Result<Vec<RawFolderThumb>, String> {
                let mut paths = Vec::new();
                let entries = std::fs::read_dir(&folder)
                    .map_err(|e| format!("Error leyendo carpeta: {e}"))?;
                for entry in entries.flatten() {
                    let p = entry.path();
                    if !p.is_file() {
                        continue;
                    }
                    let is_img = p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                        matches!(
                            e.to_ascii_lowercase().as_str(),
                            "png" | "jpg" | "jpeg" | "heic" | "heif"
                        )
                    });
                    if is_img {
                        paths.push(p);
                    }
                }
                paths.sort();
                if paths.is_empty() {
                    return Err(
                        "No se encontraron imágenes (.heic, .jpg, .png) en la carpeta.".into(),
                    );
                }

                let mut thumbs = Vec::with_capacity(paths.len());
                for p in paths {
                    let Ok(bytes) = read_image_bytes_supporting_heic(&p) else {
                        continue;
                    };
                    let Ok(img) = image::load_from_memory(&bytes) else {
                        continue;
                    };
                    let small = img
                        .resize(240, 240, imageops::FilterType::Triangle)
                        .to_rgba8();
                    let size = [small.width() as usize, small.height() as usize];
                    let filename = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("foto")
                        .to_string();
                    thumbs.push(RawFolderThumb {
                        path: p,
                        filename,
                        rgba: small.into_raw(),
                        size,
                    });
                }
                Ok(thumbs)
            })();
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    /// Loads thumbnails for an explicit list of saved vault photo paths (decrypting `.enc` blobs
    /// transparently into RAM) so the folder Mini-Visor works immediately when reopening a patient.
    pub fn start_load_folder_gallery_from_paths(
        &mut self,
        ctx: &egui::Context,
        paths: Vec<PathBuf>,
    ) {
        self.folder_thumbs.clear();
        self.folder_thumbs_rx = None;
        if paths.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.folder_thumbs_rx = Some(rx);
        let crypto = self.vault_crypto.clone();
        let pid = self.vault_patient_id;
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            let mut thumbs = Vec::with_capacity(paths.len());
            for (idx, p) in paths.into_iter().enumerate() {
                let bytes = if p.extension().and_then(|e| e.to_str()) == Some("enc") {
                    match read_patient_media_bytes(&p, crypto.as_ref(), pid, "photos") {
                        Ok(b) => b,
                        Err(_) => continue,
                    }
                } else {
                    match read_image_bytes_supporting_heic(&p) {
                        Ok(b) => b,
                        Err(_) => continue,
                    }
                };
                let Ok(img) = image::load_from_memory(&bytes) else {
                    continue;
                };
                let small = img
                    .resize(240, 240, imageops::FilterType::Triangle)
                    .to_rgba8();
                let size = [small.width() as usize, small.height() as usize];
                let filename = if p.extension().and_then(|e| e.to_str()) == Some("enc") {
                    format!("Foto {:02}", idx + 1)
                } else {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("foto")
                        .to_string()
                };
                thumbs.push(RawFolderThumb {
                    path: p,
                    filename,
                    rgba: small.into_raw(),
                    size,
                });
            }
            let _ = tx.send(Ok(thumbs));
            ctx.request_repaint();
        });
    }

    pub fn poll_background_tasks(&mut self, ctx: &egui::Context) {
        if self.folder_thumbs_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
        #[cfg(feature = "photo-ai")]
        if let Some(ref rx) = self.modnet_dl_rx {
            match rx.try_recv() {
                Ok(Ok(())) => {
                    self.modnet_dl_rx = None;
                    self.status =
                        Some("✓ Modelo MODNet descargado (fondo clínico retrato listo).".into());
                }
                Ok(Err(e)) => {
                    self.modnet_dl_rx = None;
                    self.status = Some(format!("Error descargando MODNet: {e}"));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.modnet_dl_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(150));
                }
            }
        }
        if let Some(ref rx) = self.folder_thumbs_rx {
            match rx.try_recv() {
                Ok(res) => {
                    self.folder_thumbs_rx = None;
                    match res {
                        Ok(raws) => {
                            let has_unencrypted = raws.iter().any(|r| {
                                r.path.extension().and_then(|e| e.to_str()) != Some("enc")
                            });
                            self.folder_thumbs.clear();
                            for (idx, r) in raws.into_iter().enumerate() {
                                let color_img = ColorImage::from_rgba_unmultiplied(r.size, &r.rgba);
                                let tex = ctx.load_texture(
                                    format!("folder_thumb_{idx}_{}", r.filename),
                                    color_img,
                                    TextureOptions::LINEAR,
                                );
                                self.folder_thumbs.push(FolderThumb {
                                    path: r.path,
                                    filename: r.filename,
                                    texture: tex,
                                    size: r.size,
                                });
                            }
                            if has_unencrypted {
                                self.needs_vault_sync = true;
                            }
                            self.status = Some(format!(
                                "{} fotos cargadas en el mini-visor. Pulsa '⇄' en cualquier vista para elegir/reemplazar.",
                                self.folder_thumbs.len()
                            ));
                        }
                        Err(err) => {
                            self.status = Some(err);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.folder_thumbs_rx = None;
                    self.status =
                        Some("La carga de miniaturas en segundo plano se interrumpió.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        #[cfg(feature = "photo-ai")]
        self.poll_photo_ai_tasks(ctx);
    }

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
        self.start_load_folder_gallery(ctx, folder.clone());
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
    fn poll_photo_ai_tasks(&mut self, ctx: &egui::Context) {
        if self.folder_import_rx.is_some() || self.model_dl_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
        if let Some(ref rx) = self.model_dl_rx {
            match rx.try_recv() {
                Ok(res) => {
                    self.model_dl_rx = None;
                    match res {
                        Ok(()) => {
                            self.status = Some("Modelos YuNet + CLIP instalados y listos.".into());
                        }
                        Err(e) => {
                            self.status =
                                Some(format!("Error descargando modelos IA de fotos: {e}"));
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.model_dl_rx = None;
                    self.status = Some("La descarga de modelos IA de fotos se interrumpió.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(ref rx) = self.folder_import_rx {
            match rx.try_recv() {
                Ok(res) => {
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
                            self.needs_vault_sync = true;
                            self.status = Some(format!(
                                "IA: {count}/9 vistas seleccionadas y recortadas desde {total} fotos."
                            ));
                        }
                        Err(err) => {
                            self.status = Some(err);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.folder_import_rx = None;
                    self.status = Some("El análisis IA de la carpeta se interrumpió.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    pub fn push_undo(&mut self, action: PhotoUndoAction) {
        self.undo_stack.push(action);
        if self.undo_stack.len() > 40 {
            self.undo_stack.remove(0);
        }
    }

    pub fn push_slot_undo(&mut self, slot: PhotoSlot) {
        let prev = self.photos.get(&slot).map(|p| p.edit.clone());
        self.push_undo(PhotoUndoAction::SlotState { slot, prev });
    }

    pub fn push_slider_undo_debounced(&mut self, slot: PhotoSlot, prev: PhotoEditRecord) {
        let now = std::time::Instant::now();
        let should_push = self
            .last_slider_undo_at
            .is_none_or(|t| now.duration_since(t) >= std::time::Duration::from_millis(600));
        self.last_slider_undo_at = Some(now);
        if should_push {
            self.push_undo(PhotoUndoAction::SlotState {
                slot,
                prev: Some(prev),
            });
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn undo(&mut self, ctx: &egui::Context) {
        let Some(action) = self.undo_stack.pop() else {
            return;
        };
        match action {
            PhotoUndoAction::SlotState { slot, prev } => {
                match prev {
                    Some(edit) => {
                        let same_path = self
                            .photos
                            .get(&slot)
                            .is_some_and(|p| p.edit.path == edit.path);
                        if same_path {
                            if let Some(p) = self.photos.get_mut(&slot) {
                                p.edit = edit;
                            }
                            self.refresh_slot_texture(ctx, slot);
                            if self.fs_crop_mode {
                                refresh_fs_uncropped_preview(ctx, self, slot);
                            }
                        } else {
                            let p = PathBuf::from(&edit.path);
                            self.load_photo_into_slot(ctx, slot, &p, Some(edit));
                        }
                        self.selected_slot = slot;
                    }
                    None => {
                        self.photos.remove(&slot);
                        if self.fullscreen_slot == Some(slot) {
                            self.fullscreen_slot = None;
                        }
                    }
                }
                self.status = Some("Deshacer aplicado en Fotografías.".into());
            }
            PhotoUndoAction::AllSlots(prev_map) => {
                let to_remove: Vec<PhotoSlot> = self
                    .photos
                    .keys()
                    .copied()
                    .filter(|s| !prev_map.contains_key(s))
                    .collect();
                for s in to_remove {
                    self.photos.remove(&s);
                }
                for (slot, edit) in prev_map {
                    let same_path = self
                        .photos
                        .get(&slot)
                        .is_some_and(|p| p.edit.path == edit.path);
                    if same_path {
                        if let Some(p) = self.photos.get_mut(&slot) {
                            p.edit = edit;
                        }
                        self.refresh_slot_texture(ctx, slot);
                    } else {
                        let p = PathBuf::from(&edit.path);
                        self.load_photo_into_slot(ctx, slot, &p, Some(edit));
                    }
                }
                self.status = Some("Deshacer aplicado en todas las fotografías.".into());
            }
            PhotoUndoAction::SlotsSwapped(a, b) => {
                let pa = self.photos.remove(&a);
                let pb = self.photos.remove(&b);
                if let Some(p) = pa {
                    self.photos.insert(b, p);
                }
                if let Some(p) = pb {
                    self.photos.insert(a, p);
                }
                self.selected_slot = a;
                self.status = Some("Intercambio de vistas deshecho.".into());
            }
        }
    }

    pub fn swap_slots(&mut self, a: PhotoSlot, b: PhotoSlot) {
        if a == b {
            return;
        }
        self.push_undo(PhotoUndoAction::SlotsSwapped(a, b));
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
        let bytes_res = if path.extension().and_then(|e| e.to_str()) == Some("enc") {
            read_patient_media_bytes(
                path,
                self.vault_crypto.as_ref(),
                self.vault_patient_id,
                "photos",
            )
            .map_err(|e| format!("Error descifrando foto del vault: {e}"))
        } else {
            read_image_bytes_supporting_heic(path)
        };
        match bytes_res {
            Ok(bytes) => {
                self.load_photo_from_bytes_into_slot(
                    ctx,
                    slot,
                    &path.display().to_string(),
                    &bytes,
                    edit_override,
                );
            }
            Err(err) => {
                self.status = Some(format!("Error cargando foto: {err}"));
            }
        }
    }

    pub fn load_photo_from_bytes_into_slot(
        &mut self,
        ctx: &egui::Context,
        slot: PhotoSlot,
        path_str: &str,
        bytes: &[u8],
        edit_override: Option<PhotoEditRecord>,
    ) {
        match image::load_from_memory(bytes) {
            Ok(img) => {
                // Keep in-memory working copy capped at 1600px max side for snappy live editing
                let working = if img.width().max(img.height()) > 1600 {
                    img.resize(1600, 1600, imageops::FilterType::Triangle)
                } else {
                    img
                };
                let mut edit = edit_override.unwrap_or_default();
                edit.path = path_str.to_string();
                #[cfg(feature = "photo-ai")]
                let alpha_matte = if edit.bg_mode != 0 && slot.is_extraoral() {
                    compute_portrait_alpha_modnet(&working).ok()
                } else {
                    None
                };
                #[cfg(not(feature = "photo-ai"))]
                let alpha_matte: Option<image::GrayImage> = None;
                let rendered = apply_photo_edits(&working, &edit, alpha_matte.as_ref());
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
                        alpha_matte,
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
            #[cfg(feature = "photo-ai")]
            if photo.edit.bg_mode != 0 && slot.is_extraoral() && photo.alpha_matte.is_none() {
                match compute_portrait_alpha_modnet(&photo.original) {
                    Ok(matte) => {
                        photo.alpha_matte = Some(matte);
                    }
                    Err(err) => {
                        photo.edit.bg_mode = 0;
                        self.status = Some(err);
                    }
                }
            }
            let rendered =
                apply_photo_edits(&photo.original, &photo.edit, photo.alpha_matte.as_ref());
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

    pub fn prepare_slot_clinical(&mut self, ctx: &egui::Context, slot: PhotoSlot) {
        if let Some(photo) = self.photos.get_mut(&slot) {
            #[cfg(feature = "photo-ai")]
            if slot.is_extraoral()
                && let Some((angle, crop)) = detect_extraoral_yunet_preset(&photo.original, slot)
            {
                photo.edit.rotate_90_steps = 0;
                photo.edit.flip_horizontal = false;
                photo.edit.flip_vertical = false;
                photo.edit.fine_angle_deg = angle;
                photo.edit.crop_rect = Some(crop);
                self.refresh_slot_texture(ctx, slot);
                self.status = Some(format!(
                    "{} encuadrada con YuNet IA (carnet 3:4).",
                    slot.label()
                ));
                return;
            }

            let (rot90, flip_h, crop) = compute_clinical_preset(slot, &photo.original);
            photo.edit.rotate_90_steps = rot90;
            photo.edit.flip_horizontal = flip_h;
            photo.edit.flip_vertical = false;
            photo.edit.crop_rect = crop;
            self.refresh_slot_texture(ctx, slot);
            self.status = Some(format!("{} preparada con protocolo clínico.", slot.label()));
        }
    }

    pub fn prepare_all_clinical(&mut self, ctx: &egui::Context) {
        let slots: Vec<PhotoSlot> = self.photos.keys().copied().collect();
        let count = slots.len();
        for s in slots {
            self.prepare_slot_clinical(ctx, s);
        }
        if count > 0 {
            self.status = Some(format!(
                "{count} fotografías preparadas (espejo / rotación / encuadre carnet)."
            ));
        }
    }

    pub fn export_collage_png(&self, dest: &Path) -> Result<(), String> {
        // Clinical orthodontic montage:
        // Top row: 4 extraoral carnet portraits (3:4)
        // Bottom block: 3x3 intraoral cross (Upper Occlusal / Right - Frontal - Left / Lower Occlusal)
        let pad = 20u32;
        let intra_w = 520u32;
        let intra_h = 390u32; // 4:3
        let total_w = 3 * intra_w + 4 * pad; // 1640 px

        let extra_w = (total_w - 5 * pad) / 4; // 385 px
        let extra_h = (extra_w * 4) / 3; // 513 px (3:4 carnet)
        let section_gap = 28u32;
        let total_h = pad + extra_h + section_gap + 3 * intra_h + 3 * pad;

        let mut canvas = RgbaImage::from_pixel(total_w, total_h, Rgba([17, 19, 24, 255]));

        let draw_cell =
            |canvas: &mut RgbaImage, slot: PhotoSlot, x0: u32, y0: u32, cw: u32, ch: u32| {
                if let Some(photo) = self.photos.get(&slot) {
                    let edited =
                        apply_photo_edits(&photo.original, &photo.edit, photo.alpha_matte.as_ref());
                    let dyn_img = DynamicImage::ImageRgba8(edited);
                    let fitted = dyn_img
                        .resize(cw, ch, imageops::FilterType::Lanczos3)
                        .to_rgba8();
                    let ox = x0 + (cw - fitted.width()) / 2;
                    let oy = y0 + (ch - fitted.height()) / 2;
                    imageops::overlay(canvas, &fitted, ox as i64, oy as i64);
                }
            };

        // Top row: 4 Extraoral carnet views
        let extra_slots = [
            PhotoSlot::ExtraoralFrontalRest,
            PhotoSlot::ExtraoralFrontalSmile,
            PhotoSlot::ExtraoralProfile,
            PhotoSlot::ExtraoralProfile34,
        ];
        for (i, slot) in extra_slots.into_iter().enumerate() {
            let x0 = pad + i as u32 * (extra_w + pad);
            draw_cell(&mut canvas, slot, x0, pad, extra_w, extra_h);
        }

        // Bottom block: Intraoral Cross (3x3)
        let intra_y0 = pad + extra_h + section_gap;
        let cross: [(PhotoSlot, u32, u32); 5] = [
            (PhotoSlot::IntraoralUpperOcclusal, 1, 0),
            (PhotoSlot::IntraoralRightLateral, 0, 1),
            (PhotoSlot::IntraoralFrontal, 1, 1),
            (PhotoSlot::IntraoralLeftLateral, 2, 1),
            (PhotoSlot::IntraoralLowerOcclusal, 1, 2),
        ];
        for (slot, col, row) in cross {
            let x0 = pad + col * (intra_w + pad);
            let y0 = intra_y0 + row * (intra_h + pad);
            draw_cell(&mut canvas, slot, x0, y0, intra_w, intra_h);
        }

        canvas.save(dest).map_err(|e| e.to_string())
    }
}

/// Applies clinical orthodontic preparation rules (non-destructive) for a given `PhotoSlot`:
/// - Extraorals (carnet 3:4): taller than wide, showing shoulders, facial midline centered.
/// - Laterals with mirror: mirror reflection crop (4:3) + horizontal mirror flip (`flip_h = true`).
/// - Occlusals with mirror: 180° rotation + horizontal flip + midline-centered 4:3 crop.
/// - Intraoral frontal: centered 4:3 dental-arch crop without flip.
fn compute_clinical_preset(slot: PhotoSlot, src: &DynamicImage) -> (u8, bool, Option<[f32; 4]>) {
    let (rot90, flip_h) = match slot {
        PhotoSlot::IntraoralRightLateral | PhotoSlot::IntraoralLeftLateral => (0u8, true),
        PhotoSlot::IntraoralUpperOcclusal | PhotoSlot::IntraoralLowerOcclusal => (2u8, true),
        _ => (0u8, false),
    };

    // Transform a lightweight copy to compute the crop in post-rotation/flip coordinates
    let mut work = src.resize(240, 240, imageops::FilterType::Triangle);
    if rot90 == 2 {
        work = work.rotate180();
    }
    if flip_h {
        work = work.fliph();
    }
    let rgb = work.to_rgb8();
    let (w, h) = rgb.dimensions();
    if w < 16 || h < 16 {
        return (rot90, flip_h, None);
    }

    if slot.is_extraoral() {
        // Estimate horizontal facial midline via warm skin-tone pixels in upper 75% of frame
        let mut sum_x = 0.0_f64;
        let mut count = 0u64;
        for y in 0..((h * 3) / 4) {
            for x in 0..w {
                let px = rgb.get_pixel(x, y);
                let (r, g, b) = (px[0] as f32, px[1] as f32, px[2] as f32);
                if r > 85.0 && g > 45.0 && b > 30.0 && r > g * 1.08 && r > b * 1.18 {
                    sum_x += x as f64 / w as f64;
                    count += 1;
                }
            }
        }
        let cx = if count > 40 {
            (sum_x / count as f64) as f32
        } else {
            0.5
        };
        // Carnet 3:4 portrait aspect ratio (taller than wide, showing shoulders)
        let aspect = w as f32 / h as f32;
        let target = 0.75_f32;
        let (cw, ch) = if aspect > target {
            (target / aspect, 1.0_f32)
        } else {
            (1.0_f32, (aspect / target).min(1.0))
        };
        let x0 = (cx - cw * 0.5).clamp(0.0, (1.0 - cw).max(0.0));
        let y0 = 0.0_f32.clamp(0.0, (1.0 - ch).max(0.0));
        return (rot90, flip_h, Some([x0, y0, cw, ch]));
    }

    // Intraoral: detect enamel + mucosa region (and ignore dark mirror borders)
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let px = rgb.get_pixel(x, y);
            let (r, g, b) = (px[0] as f32, px[1] as f32, px[2] as f32);
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let sat = if max_c > 1.0 {
                (max_c - min_c) / max_c
            } else {
                0.0
            };
            let is_enamel = max_c > 145.0 && sat < 0.30 && r >= b * 0.95;
            let is_mucosa = r > 110.0 && r > g * 1.18 && r > b * 1.15 && max_c < 245.0;
            if is_enamel || is_mucosa {
                xs.push(x as f32 / w as f32);
                ys.push(y as f32 / h as f32);
            }
        }
    }
    if xs.len() < (w * h) as usize / 20 {
        return (rot90, flip_h, None);
    }
    xs.sort_by(|a, b| a.total_cmp(b));
    ys.sort_by(|a, b| a.total_cmp(b));
    let p05 = xs.len() / 20;
    let p95 = (xs.len() * 19 / 20).min(xs.len() - 1);
    let bw = (xs[p95] - xs[p05]).max(0.30);
    let bh = (ys[p95] - ys[p05]).max(0.30);
    let cx = 0.5 * (xs[p05] + xs[p95]);
    let cy = 0.5 * (ys[p05] + ys[p95]);

    let aspect = w as f32 / h as f32;
    let target = 4.0 / 3.0;
    let mut cw = (bw * 1.18).clamp(0.45, 1.0);
    let mut ch = (cw * aspect / target).clamp(0.35, 1.0);
    if ch < bh * 1.18 {
        ch = (bh * 1.18).min(1.0);
        cw = (ch * target / aspect).min(1.0);
    }
    let x0 = (cx - cw * 0.5).clamp(0.0, (1.0 - cw).max(0.0));
    let y0 = (cy - ch * 0.5).clamp(0.0, (1.0 - ch).max(0.0));
    (rot90, flip_h, Some([x0, y0, cw, ch]))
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

pub(crate) fn apply_photo_edits(
    src: &DynamicImage,
    edit: &PhotoEditRecord,
    alpha_matte: Option<&image::GrayImage>,
) -> RgbaImage {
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

    if edit.bg_mode != 0
        && let Some(matte_src) = alpha_matte
    {
        let mut matte_dyn = DynamicImage::ImageLuma8(matte_src.clone());
        match edit.rotate_90_steps % 4 {
            1 => matte_dyn = matte_dyn.rotate90(),
            2 => matte_dyn = matte_dyn.rotate180(),
            3 => matte_dyn = matte_dyn.rotate270(),
            _ => {}
        }
        if edit.flip_horizontal {
            matte_dyn = matte_dyn.fliph();
        }
        if edit.flip_vertical {
            matte_dyn = matte_dyn.flipv();
        }
        let mut matte = matte_dyn.to_luma8();
        if matte.dimensions() != rgba.dimensions() {
            matte = imageops::resize(
                &matte,
                rgba.width(),
                rgba.height(),
                imageops::FilterType::Triangle,
            );
        }
        let bg: [f32; 3] = match edit.bg_mode {
            1 => [248.0, 250.0, 252.0], // Blanco clínico
            2 => [214.0, 219.0, 226.0], // Gris neutro
            3 => [26.0, 30.0, 38.0],    // Estudio oscuro
            _ => [248.0, 250.0, 252.0],
        };
        for (px, m) in rgba.pixels_mut().zip(matte.pixels()) {
            let a = (m.0[0] as f32 / 255.0).clamp(0.0, 1.0);
            for ch in 0..3 {
                px.0[ch] = (px.0[ch] as f32 * a + bg[ch] * (1.0 - a)).clamp(0.0, 255.0) as u8;
            }
        }
    }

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

pub fn draw_photos_side_panel(
    ui: &mut Ui,
    state: &mut PhotosUiState,
    saved_visits: &[(i64, String)],
) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        let slot = state.selected_slot;
        let has_photo = state.photos.contains_key(&slot);

        // 0. Unified Folder Import (AI auto-selection + visual Mini-Visor for 1-click replacements)
        let loading_gallery = state.folder_thumbs_rx.is_some();
        #[cfg(feature = "photo-ai")]
        let importing_ai = state.folder_import_rx.is_some();
        #[cfg(not(feature = "photo-ai"))]
        let importing_ai = false;
        #[cfg(feature = "photo-ai")]
        let downloading_ai = state.model_dl_rx.is_some();
        #[cfg(not(feature = "photo-ai"))]
        let downloading_ai = false;
        let busy = loading_gallery || importing_ai || downloading_ai;

        let folder_badge = if importing_ai {
            "IA analizando…".to_string()
        } else if loading_gallery {
            "Miniaturas…".to_string()
        } else if !state.folder_thumbs.is_empty() {
            format!("{} fotos", state.folder_thumbs.len())
        } else {
            "Sin carpeta".to_string()
        };

        inspector_section(
            ui,
            "photos_sec_folder",
            "Carpeta de Fotografías (IA)",
            Some((
                &folder_badge,
                if busy {
                    ACCENT_TEAL
                } else if !state.folder_thumbs.is_empty() {
                    ACCENT_EMERALD
                } else {
                    TEXT_MUTED
                },
            )),
            true,
            |ui| {
                if busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        let txt = if downloading_ai {
                            "Descargando modelos YuNet + CLIP…"
                        } else if importing_ai {
                            "IA seleccionando vistas y cargando mini-visor…"
                        } else {
                            "Cargando miniaturas de la carpeta…"
                        };
                        ui.label(RichText::new(txt).size(11.0).color(ACCENT_TEAL));
                    });
                } else {
                    #[cfg(feature = "photo-ai")]
                    let ai_ready = state.are_ai_models_ready();
                    #[cfg(not(feature = "photo-ai"))]
                    let ai_ready = false;

                    ui.horizontal(|ui| {
                        let btn_lbl = if ai_ready {
                            "Importar carpeta (IA)…"
                        } else {
                            "Abrir carpeta…"
                        };
                        if ui
                            .button(btn_lbl)
                            .on_hover_text(
                                "La IA selecciona y prepara automáticamente las vistas y carga todas las fotos en el mini-visor para reemplazar cualquiera en 1 clic.",
                            )
                            .clicked()
                            && let Some(folder) = rfd::FileDialog::new()
                                .set_title("Seleccionar carpeta con fotografías clínicas")
                                .pick_folder()
                        {
                            #[cfg(feature = "photo-ai")]
                            if ai_ready {
                                state.start_ai_folder_import(ui.ctx(), folder);
                            } else {
                                state.start_load_folder_gallery(ui.ctx(), folder);
                                state.picker_modal_slot = Some(slot);
                            }
                            #[cfg(not(feature = "photo-ai"))]
                            {
                                state.start_load_folder_gallery(ui.ctx(), folder);
                                state.picker_modal_slot = Some(slot);
                            }
                        }

                        if !state.folder_thumbs.is_empty()
                            && ui
                                .button("Mini-visor ⇄")
                                .on_hover_text("Abrir mini-visor de la carpeta para cambiar la vista activa")
                                .clicked()
                        {
                            state.picker_modal_slot = Some(slot);
                        }
                    });

                    #[cfg(feature = "photo-ai")]
                    if !ai_ready
                        && ui
                            .small_button("Descargar modelos IA (~85 MB, MIT)")
                            .clicked()
                    {
                        state.start_photo_models_download(ui.ctx());
                    }

                    ui.label(
                        RichText::new(
                            "Pulsa '⇄' en cualquier foto del montaje para cambiarla desde el mini-visor.",
                        )
                        .size(10.5)
                        .color(TEXT_MUTED),
                    );
                }
            },
        );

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
                        state.push_slot_undo(slot);
                        state.load_photo_into_slot(ui.ctx(), slot, &path, None);
                    }
                    if has_photo
                        && ui
                            .button(RichText::new("Eliminar").color(ACCENT_ROSE))
                            .on_hover_text("Elimina la fotografía de esta vista")
                            .clicked()
                    {
                        state.push_slot_undo(slot);
                        state.photos.remove(&slot);
                        state.status = Some(format!("{} eliminada.", slot.label()));
                    }
                    if !state.photos.is_empty()
                        && ui
                            .small_button("Borrar todas")
                            .on_hover_text("Elimina las fotografías de las 9 vistas")
                            .clicked()
                    {
                        let snapshot = state.export_records();
                        state.push_undo(PhotoUndoAction::AllSlots(snapshot));
                        state.photos.clear();
                        state.status = Some("Todas las fotografías fueron eliminadas.".into());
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
        let mut changed_via_slider = false;
        let mut run_prepare_slot = false;
        let mut run_prepare_all = false;
        #[cfg(feature = "photo-ai")]
        let (modnet_ready, modnet_busy) = (state.is_modnet_ready(), state.modnet_dl_rx.is_some());
        #[cfg(feature = "photo-ai")]
        let mut trigger_modnet_dl = false;
        let prev_slot_edit = state.photos.get(&slot).map(|p| p.edit.clone());
        inspector_section(
            ui,
            "photos_sec_edits",
            "Ajustes (No destructivos)",
            None,
            true,
            |ui| {
                ui.horizontal(|ui| {
                    let preset_lbl = if slot.is_extraoral() {
                        "Encuadre Carnet 3:4"
                    } else if matches!(
                        slot,
                        PhotoSlot::IntraoralRightLateral | PhotoSlot::IntraoralLeftLateral
                    ) {
                        "Preparar Lateral (Espejo)"
                    } else if matches!(
                        slot,
                        PhotoSlot::IntraoralUpperOcclusal | PhotoSlot::IntraoralLowerOcclusal
                    ) {
                        "Preparar Oclusal (180° + ↔)"
                    } else {
                        "Auto-recorte 4:3"
                    };
                    if ui
                        .add_enabled(has_photo, egui::Button::new(preset_lbl))
                        .on_hover_text(
                            "Aplica el protocolo clínico no destructivo a esta vista (el archivo original queda intacto)",
                        )
                        .clicked()
                    {
                        run_prepare_slot = true;
                    }
                    if !state.photos.is_empty()
                        && ui
                            .small_button("Todas")
                            .on_hover_text("Prepara todas las fotografías cargadas según su tipo de vista")
                            .clicked()
                    {
                        run_prepare_all = true;
                    }
                });
                ui.add_space(4.0);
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
                        changed_via_slider = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut photo.edit.brightness, -0.4..=0.4).text("Brillo"))
                        .changed()
                    {
                        changed = true;
                        changed_via_slider = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut photo.edit.contrast, 0.5..=1.8).text("Contraste"))
                        .changed()
                    {
                        changed = true;
                        changed_via_slider = true;
                    }

                    if slot.is_extraoral() {
                        ui.separator();
                        let bg_labels = [
                            "Original",
                            "Blanco clínico",
                            "Gris neutro",
                            "Estudio oscuro",
                        ];
                        let cur_bg = (photo.edit.bg_mode as usize).min(3);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Fondo estudio:").size(11.0).color(TEXT_MUTED));
                            egui::ComboBox::from_id_salt("photo_bg_mode_combo")
                                .selected_text(bg_labels[cur_bg])
                                .width(125.0)
                                .show_ui(ui, |ui| {
                                    for (idx, lbl) in bg_labels.iter().enumerate() {
                                        if ui
                                            .selectable_label(photo.edit.bg_mode == idx as u8, *lbl)
                                            .clicked()
                                        {
                                            photo.edit.bg_mode = idx as u8;
                                            changed = true;
                                        }
                                    }
                                });
                        });
                        #[cfg(feature = "photo-ai")]
                        if !modnet_ready
                            && ui
                                .add_enabled(
                                    !modnet_busy,
                                    egui::Button::new(if modnet_busy {
                                        "Descargando MODNet…"
                                    } else {
                                        "Descargar MODNet (~6.6 MB)"
                                    })
                                    .small(),
                                )
                                .clicked()
                        {
                            trigger_modnet_dl = true;
                        }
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
        #[cfg(feature = "photo-ai")]
        if trigger_modnet_dl {
            state.start_modnet_download(ui.ctx());
        }
        if run_prepare_slot {
            state.push_slot_undo(slot);
            state.prepare_slot_clinical(ui.ctx(), slot);
        } else if run_prepare_all {
            let snap = state.export_records();
            state.push_undo(PhotoUndoAction::AllSlots(snap));
            state.prepare_all_clinical(ui.ctx());
        } else if changed {
            if let Some(prev) = prev_slot_edit {
                if changed_via_slider {
                    state.push_slider_undo_debounced(slot, prev);
                } else {
                    state.push_undo(PhotoUndoAction::SlotState {
                        slot,
                        prev: Some(prev),
                    });
                }
            }
            state.refresh_slot_texture(ui.ctx(), slot);
        }

        // 3. Set fotográfico (collapsed by default since clinical montage is already visible)
        let set_badge = format!("{}/{}", state.photos.len(), ALL_PHOTO_SLOTS.len());
        inspector_section(
            ui,
            "photos_sec_set",
            "Set Fotográfico",
            Some((
                &set_badge,
                if state.photos.len() == ALL_PHOTO_SLOTS.len() {
                    ACCENT_EMERALD
                } else {
                    TEXT_MUTED
                },
            )),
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

        // 4. Análisis Facial Estético 2D (Tercios, Quintos y Convexidad)
        inspector_section(
            ui,
            "photos_sec_facial_2d",
            "Análisis Facial Estético 2D",
            if state.show_facial_analysis {
                Some(("Activo", ACCENT_TEAL))
            } else {
                None
            },
            false,
            |ui| {
                ui.checkbox(
                    &mut state.show_facial_analysis,
                    "Mostrar guías de tercios, quintos y convexidad",
                );
                let ys = state.facial_thirds_y;
                let h_tot = (ys[3] - ys[0]).max(1e-4);
                ui.label(
                    RichText::new(format!(
                        "Tercios (sup/med/inf): {:.0}% / {:.0}% / {:.0}%",
                        (ys[1] - ys[0]) * 100.0 / h_tot,
                        (ys[2] - ys[1]) * 100.0 / h_tot,
                        (ys[3] - ys[2]) * 100.0 / h_tot,
                    ))
                    .size(11.0)
                    .color(ACCENT_TEAL),
                );
                let xs = state.facial_fifths_x;
                let w_tot = (xs[5] - xs[0]).max(1e-4);
                ui.label(
                    RichText::new(format!(
                        "Quintos: {:.0}% | {:.0}% | {:.0}% | {:.0}% | {:.0}%",
                        (xs[1] - xs[0]) * 100.0 / w_tot,
                        (xs[2] - xs[1]) * 100.0 / w_tot,
                        (xs[3] - xs[2]) * 100.0 / w_tot,
                        (xs[4] - xs[3]) * 100.0 / w_tot,
                        (xs[5] - xs[4]) * 100.0 / w_tot,
                    ))
                    .size(10.5)
                    .color(TEXT_MUTED),
                );
                let [g, sn, pog] = state.profile_pts;
                let v1 = [g[0] - sn[0], g[1] - sn[1]];
                let v2 = [pog[0] - sn[0], pog[1] - sn[1]];
                let denom = (v1[0].hypot(v1[1]) * v2[0].hypot(v2[1])).max(1e-5);
                let ang = ((v1[0] * v2[0] + v1[1] * v2[1]) / denom)
                    .clamp(-1.0, 1.0)
                    .acos()
                    .to_degrees();
                ui.label(
                    RichText::new(format!("Ángulo convexidad (G'–Sn–Pog'): {ang:.1}°"))
                        .size(11.0)
                        .color(ACCENT_EMERALD),
                );
                ui.label(
                    RichText::new("Ajuste manual (y₁..y₄):")
                        .size(10.0)
                        .color(TEXT_MUTED),
                );
                ui.horizontal(|ui| {
                    for (i, y) in state.facial_thirds_y.iter_mut().enumerate() {
                        ui.add(
                            egui::DragValue::new(y)
                                .speed(0.005)
                                .range(0.02..=0.98)
                                .prefix(format!("T{}:", i + 1))
                                .max_decimals(2),
                        );
                    }
                });
                ui.label(
                    RichText::new("Sugerencia: abre la foto en pantalla completa para ver las líneas sobre el retrato.")
                        .size(9.5)
                        .color(TEXT_MUTED),
                );
            },
        );

        // 5. Comparador Antes / Después (Cortina)
        if let Some(vid) = state.compare_visit_id
            && state.compare_slot != Some(slot)
            && state.compare_load_request.is_none()
        {
            state.compare_load_request = Some(vid);
        }
        inspector_section(
            ui,
            "photos_sec_compare",
            "Comparador Antes / Después",
            if state.compare_texture.is_some() {
                Some(("Activo", ACCENT_AMBER))
            } else {
                None
            },
            false,
            |ui| {
                if saved_visits.is_empty() {
                    ui.label(
                        RichText::new("Guarda al menos 2 visitas de un paciente para comparar la misma vista en el tiempo.")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                } else {
                    let sel_lbl = state
                        .compare_visit_id
                        .and_then(|vid| saved_visits.iter().find(|(id, _)| *id == vid))
                        .map(|(_, l)| l.as_str())
                        .unwrap_or("Elegir visita previa…");
                    egui::ComboBox::from_id_salt("photo_cmp_visit_combo")
                        .selected_text(sel_lbl)
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            for (vid, label) in saved_visits {
                                if ui
                                    .selectable_label(state.compare_visit_id == Some(*vid), label)
                                    .clicked()
                                {
                                    state.compare_load_request = Some(*vid);
                                }
                            }
                        });
                    if let (Some(before_tex), Some(after_photo)) =
                        (state.compare_texture.as_ref(), state.photos.get(&slot))
                    {
                        ui.add(
                            egui::Slider::new(&mut state.compare_curtain_frac, 0.0..=1.0)
                                .text("Cortina Antes/Después"),
                        );
                        let w = ui.available_width().max(180.0);
                        let h = w * 0.78;
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
                        let painter = ui.painter_at(r);
                        let split_x = r.left() + r.width() * state.compare_curtain_frac.clamp(0.0, 1.0);
                        // Right side: current (Después)
                        painter.image(
                            after_photo.texture.id(),
                            r,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        // Left side clipped: previous visit (Antes)
                        let left_rect = Rect::from_min_max(r.min, Pos2::new(split_x, r.max.y));
                        painter.with_clip_rect(left_rect).image(
                            before_tex.id(),
                            r,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        painter.line_segment(
                            [Pos2::new(split_x, r.top()), Pos2::new(split_x, r.bottom())],
                            Stroke::new(2.0, ACCENT_AMBER),
                        );
                        if let Some(ref lbl) = state.compare_label {
                            painter.text(
                                r.left_top() + Vec2::new(6.0, 6.0),
                                egui::Align2::LEFT_TOP,
                                lbl,
                                egui::FontId::proportional(10.0),
                                ACCENT_AMBER,
                            );
                        }
                        if ui
                            .small_button(RichText::new("Cerrar comparador").color(ACCENT_ROSE))
                            .clicked()
                        {
                            state.compare_visit_id = None;
                            state.compare_slot = None;
                            state.compare_texture = None;
                            state.compare_label = None;
                        }
                    }
                }
            },
        );

        // 6. Exportar Collage
        inspector_section(
            ui,
            "photos_sec_export",
            "Exportar Collage",
            Some(("Montaje PNG", TEXT_MUTED)),
            false,
            |ui| {
                if ui
                    .add_enabled(!state.photos.is_empty(), egui::Button::new("Exportar Montaje Clínico (PNG)…"))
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
    let gap = 8.0;
    let section_gap = 14.0;

    // Spatial clinical montage:
    // - Top band (~32% height): 4 Extraoral carnet portraits (3:4, taller than wide)
    // - Bottom band (~68% height): 3×3 Intraoral Cross
    //     Row 0, Col 1: Oclusal Superior
    //     Row 1, Col 0..2: Lateral Der. | Intraoral Frontal | Lateral Izq.
    //     Row 2, Col 1: Oclusal Inferior
    let extra_band_h = ((rect.height() - section_gap) * 0.33).max(120.0);
    let extra_cell_w = ((rect.width() - gap * 3.0) / 4.0)
        .min(extra_band_h * 0.78)
        .max(95.0);
    let extra_row_w = extra_cell_w * 4.0 + gap * 3.0;
    let extra_x0 = rect.center().x - extra_row_w * 0.5;

    let intra_y0 = rect.min.y + extra_band_h + section_gap;
    let intra_band_h = (rect.max.y - intra_y0).max(240.0);
    let intra_cell_h = ((intra_band_h - gap * 2.0) / 3.0).max(75.0);
    let intra_cell_w = ((rect.width() - gap * 2.0) / 3.0)
        .min(intra_cell_h * 1.45)
        .max(115.0);
    let intra_grid_w = intra_cell_w * 3.0 + gap * 2.0;
    let intra_x0 = rect.center().x - intra_grid_w * 0.5;

    let mut placements: Vec<(PhotoSlot, Rect)> = Vec::with_capacity(9);
    for (i, slot) in [
        PhotoSlot::ExtraoralFrontalRest,
        PhotoSlot::ExtraoralFrontalSmile,
        PhotoSlot::ExtraoralProfile,
        PhotoSlot::ExtraoralProfile34,
    ]
    .into_iter()
    .enumerate()
    {
        let min = Pos2::new(extra_x0 + i as f32 * (extra_cell_w + gap), rect.min.y);
        placements.push((
            slot,
            Rect::from_min_size(min, Vec2::new(extra_cell_w, extra_band_h)),
        ));
    }
    for (slot, col, row) in [
        (PhotoSlot::IntraoralUpperOcclusal, 1usize, 0usize),
        (PhotoSlot::IntraoralRightLateral, 0, 1),
        (PhotoSlot::IntraoralFrontal, 1, 1),
        (PhotoSlot::IntraoralLeftLateral, 2, 1),
        (PhotoSlot::IntraoralLowerOcclusal, 1, 2),
    ] {
        let min = Pos2::new(
            intra_x0 + col as f32 * (intra_cell_w + gap),
            intra_y0 + row as f32 * (intra_cell_h + gap),
        );
        placements.push((
            slot,
            Rect::from_min_size(min, Vec2::new(intra_cell_w, intra_cell_h)),
        ));
    }

    for (slot_val, cell_rect) in placements {
        let slot = &slot_val;
        let has_photo = state.photos.contains_key(slot);

        // Allocate cell background FIRST so top-left overlay buttons sit ON TOP in z-order!
        let resp = ui.allocate_rect(cell_rect, Sense::click());

        let del_rect = Rect::from_min_size(
            Pos2::new(cell_rect.min.x + 6.0, cell_rect.min.y + 6.0),
            Vec2::new(22.0, 20.0),
        );
        let swap_rect = Rect::from_min_size(
            Pos2::new(
                if has_photo {
                    del_rect.max.x + 4.0
                } else {
                    cell_rect.min.x + 6.0
                },
                cell_rect.min.y + 6.0,
            ),
            Vec2::new(26.0, 20.0),
        );

        let mut del_clicked = false;
        let mut del_hovered = false;
        if has_photo {
            let del_resp = ui
                .interact(
                    del_rect,
                    egui::Id::unique(("photo_del_btn", *slot)),
                    Sense::click(),
                )
                .on_hover_text("Eliminar fotografía");
            del_clicked = del_resp.clicked();
            del_hovered = del_resp.hovered();
        }

        let swap_resp = ui
            .interact(
                swap_rect,
                egui::Id::unique(("photo_swap_btn", *slot)),
                Sense::click(),
            )
            .on_hover_text("Cambiar / elegir fotografía desde la carpeta");
        let swap_clicked = swap_resp.clicked();
        let swap_hovered = swap_resp.hovered();

        if del_clicked {
            state.push_slot_undo(*slot);
            state.photos.remove(slot);
            state.status = Some(format!("{} eliminada.", slot.label()));
        } else if swap_clicked {
            state.selected_slot = *slot;
            if state.folder_thumbs.is_empty() && state.folder_thumbs_rx.is_none() {
                if let Some(folder) = rfd::FileDialog::new()
                    .set_title("Seleccionar carpeta de fotografías clínicas")
                    .pick_folder()
                {
                    state.start_load_folder_gallery(ui.ctx(), folder);
                    state.picker_modal_slot = Some(*slot);
                }
            } else {
                state.picker_modal_slot = Some(*slot);
            }
        } else if resp.double_clicked() {
            state.selected_slot = *slot;
            if has_photo {
                state.fullscreen_slot = Some(*slot);
            } else if !state.folder_thumbs.is_empty() {
                state.picker_modal_slot = Some(*slot);
            } else if let Some(path) = rfd::FileDialog::new()
                .set_title(format!("Seleccionar fotografía — {}", slot.label()))
                .add_filter(
                    "Imágenes",
                    &[
                        "png", "jpg", "jpeg", "heic", "heif", "PNG", "JPG", "JPEG", "HEIC", "HEIF",
                    ],
                )
                .pick_file()
            {
                state.load_photo_into_slot(ui.ctx(), *slot, &path, None);
            }
        } else if resp.clicked() {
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
            // Full-bleed inside the card (cover-fit with centered UV crop, zero black bars!)
            let card_area = Rect::from_min_max(
                cell_rect.min,
                Pos2::new(cell_rect.max.x, cell_rect.max.y - 22.0),
            );
            let card_aspect = card_area.width() / card_area.height().max(1.0);
            let img_aspect = iw / ih;
            let uv = if img_aspect > card_aspect {
                let keep = card_aspect / img_aspect;
                let margin = (1.0 - keep) * 0.5;
                Rect::from_min_max(Pos2::new(margin, 0.0), Pos2::new(1.0 - margin, 1.0))
            } else {
                let keep = img_aspect / card_aspect;
                let margin = (1.0 - keep) * 0.5;
                Rect::from_min_max(Pos2::new(0.0, margin), Pos2::new(1.0, 1.0 - margin))
            };
            let img_rect = card_area;
            painter.image(photo.texture.id(), img_rect, uv, Color32::WHITE);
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
            // Wrap placeholder cleanly so narrow extraoral cells never clip on either side (B7)
            let wrap_w = (cell_rect.width() - 16.0).max(40.0);
            let font_sz = if cell_rect.width() < 130.0 {
                10.0
            } else {
                11.0
            };
            let galley = painter.layout(
                "Doble clic o\narrastra una foto".to_string(),
                egui::FontId::proportional(font_sz),
                TEXT_MUTED,
                wrap_w,
            );
            let pos = Pos2::new(
                cell_rect.center().x - galley.size().x * 0.5,
                cell_rect.center().y - galley.size().y * 0.5 - 8.0,
            );
            painter.galley(pos, galley, TEXT_MUTED);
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

        // Draw top-left action buttons (`✕` delete + `⇄` change from folder mini-visor)
        let show_controls = resp.hovered()
            || selected
            || del_hovered
            || swap_hovered
            || ui
                .ctx()
                .pointer_hover_pos()
                .is_some_and(|p| cell_rect.contains(p));
        if show_controls {
            if state.photos.contains_key(slot) {
                painter.rect_filled(
                    del_rect,
                    CornerRadius::same(5),
                    if del_hovered {
                        ACCENT_ROSE
                    } else {
                        Color32::from_rgba_unmultiplied(15, 20, 28, 220)
                    },
                );
                painter.rect_stroke(
                    del_rect,
                    CornerRadius::same(5),
                    Stroke::new(1.0, ACCENT_ROSE),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    del_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "×",
                    egui::FontId::proportional(14.0),
                    if del_hovered {
                        Color32::WHITE
                    } else {
                        ACCENT_ROSE
                    },
                );
            }

            painter.rect_filled(
                swap_rect,
                CornerRadius::same(5),
                if swap_hovered {
                    ACCENT_TEAL
                } else {
                    Color32::from_rgba_unmultiplied(15, 20, 28, 220)
                },
            );
            painter.rect_stroke(
                swap_rect,
                CornerRadius::same(5),
                Stroke::new(1.0, ACCENT_TEAL),
                egui::StrokeKind::Inside,
            );
            painter.text(
                swap_rect.center(),
                egui::Align2::CENTER_CENTER,
                "⇄",
                egui::FontId::proportional(12.0),
                if swap_hovered {
                    Color32::BLACK
                } else {
                    ACCENT_TEAL
                },
            );
        }
    }

    // Mini-Visor modal window for picking/replacing a slot from the loaded folder
    if let Some(target_slot) = state.picker_modal_slot {
        draw_folder_picker_modal(ui.ctx(), state, target_slot);
    }

    // Full-screen lightbox viewer on double-click of any loaded photo
    if let Some(fs_slot) = state.fullscreen_slot {
        draw_fullscreen_photo_modal(ui.ctx(), state, fs_slot);
    }
}

fn refresh_fs_uncropped_preview(ctx: &egui::Context, state: &mut PhotosUiState, slot: PhotoSlot) {
    if let Some(photo) = state.photos.get(&slot) {
        let mut no_crop = photo.edit.clone();
        no_crop.crop_rect = None;
        let rendered = apply_photo_edits(&photo.original, &no_crop, photo.alpha_matte.as_ref());
        let size = [rendered.width() as usize, rendered.height() as usize];
        let color_img = ColorImage::from_rgba_unmultiplied(size, rendered.as_raw());
        let tex = ctx.load_texture(
            format!("clinical_photo_fs_uncropped_{slot:?}"),
            color_img,
            TextureOptions::LINEAR,
        );
        state.fs_uncropped_preview = Some((slot, tex, size));
    }
}

fn draw_fullscreen_photo_modal(ctx: &egui::Context, state: &mut PhotosUiState, slot: PhotoSlot) {
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        if state.fs_crop_mode {
            state.fs_crop_mode = false;
            state.fs_crop_drag_mode = None;
        } else {
            state.fullscreen_slot = None;
            state.fs_uncropped_preview = None;
        }
        return;
    }

    if !state.photos.contains_key(&slot) {
        state.fullscreen_slot = None;
        state.fs_crop_mode = false;
        state.fs_uncropped_preview = None;
        return;
    }

    // Ensure uncropped preview matches current slot when in crop mode
    if state.fs_crop_mode
        && state
            .fs_uncropped_preview
            .as_ref()
            .is_none_or(|(s, _, _)| *s != slot)
    {
        refresh_fs_uncropped_preview(ctx, state, slot);
    }

    let (tex_id, iw, ih) = if state.fs_crop_mode
        && let Some((_, ref tex, sz)) = state.fs_uncropped_preview
    {
        (tex.id(), sz[0].max(1) as f32, sz[1].max(1) as f32)
    } else {
        let Some(photo) = state.photos.get(&slot) else {
            return;
        };
        (
            photo.texture.id(),
            photo.display_size[0].max(1) as f32,
            photo.display_size[1].max(1) as f32,
        )
    };

    let screen = ctx.content_rect();
    let loaded_slots: Vec<PhotoSlot> = ALL_PHOTO_SLOTS
        .into_iter()
        .filter(|s| state.photos.contains_key(s))
        .collect();
    let cur_idx = loaded_slots.iter().position(|&s| s == slot).unwrap_or(0);
    let can_cycle = loaded_slots.len() > 1 && !state.fs_crop_mode;

    let mut close = false;
    let mut step_dir: i32 = 0;

    egui::Area::new(egui::Id::unique("photo_fullscreen_lightbox"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            let painter = ui.painter_at(rect);
            painter.rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(10, 12, 16, 246),
            );

            // Leave clean room for top caption (44px) and bottom edit toolbar (68px)
            let avail = Rect::from_min_max(
                Pos2::new(rect.min.x + 68.0, rect.min.y + 44.0),
                Pos2::new(rect.max.x - 68.0, rect.max.y - 74.0),
            );
            let scale = (avail.width() / iw).min(avail.height() / ih).max(0.05);
            let img_rect =
                Rect::from_center_size(avail.center(), Vec2::new(iw * scale, ih * scale));
            painter.image(
                tex_id,
                img_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );

            // Optional 2D Facial Aesthetics overlay (thirds / fifths / profile convexity)
            if state.show_facial_analysis && slot.is_extraoral() && !state.fs_crop_mode {
                let s_t = Stroke::new(1.1, Color32::from_rgba_unmultiplied(56, 189, 248, 190));
                for yf in state.facial_thirds_y {
                    let y = img_rect.min.y + yf * img_rect.height();
                    painter.line_segment(
                        [Pos2::new(img_rect.min.x, y), Pos2::new(img_rect.max.x, y)],
                        s_t,
                    );
                }
                let s_f = Stroke::new(0.9, Color32::from_rgba_unmultiplied(245, 158, 11, 150));
                for xf in state.facial_fifths_x {
                    let x = img_rect.min.x + xf * img_rect.width();
                    painter.line_segment(
                        [Pos2::new(x, img_rect.min.y), Pos2::new(x, img_rect.max.y)],
                        s_f,
                    );
                }
                let [g, sn, pog] = state.profile_pts;
                let map_p = |p: [f32; 2]| {
                    Pos2::new(
                        img_rect.min.x + p[0] * img_rect.width(),
                        img_rect.min.y + p[1] * img_rect.height(),
                    )
                };
                let (pg, psn, ppog) = (map_p(g), map_p(sn), map_p(pog));
                painter.line_segment([pg, psn], Stroke::new(1.5, ACCENT_EMERALD));
                painter.line_segment([psn, ppog], Stroke::new(1.5, ACCENT_EMERALD));
            }

            // Interactive crop overlay when `fs_crop_mode` is active
            if state.fs_crop_mode {
                let [cx, cy, cw, ch] = state.fs_crop_draft;
                let crop_screen = Rect::from_min_size(
                    Pos2::new(
                        img_rect.min.x + cx * img_rect.width(),
                        img_rect.min.y + cy * img_rect.height(),
                    ),
                    Vec2::new(cw * img_rect.width(), ch * img_rect.height()),
                );

                // Darken outside crop region (4 bands around crop_screen)
                let dim = Color32::from_rgba_unmultiplied(0, 0, 0, 155);
                painter.rect_filled(
                    Rect::from_min_max(img_rect.min, Pos2::new(img_rect.max.x, crop_screen.min.y)),
                    CornerRadius::ZERO,
                    dim,
                );
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(img_rect.min.x, crop_screen.max.y), img_rect.max),
                    CornerRadius::ZERO,
                    dim,
                );
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(img_rect.min.x, crop_screen.min.y),
                        Pos2::new(crop_screen.min.x, crop_screen.max.y),
                    ),
                    CornerRadius::ZERO,
                    dim,
                );
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(crop_screen.max.x, crop_screen.min.y),
                        Pos2::new(img_rect.max.x, crop_screen.max.y),
                    ),
                    CornerRadius::ZERO,
                    dim,
                );

                // Crop border + center cross + 4 corner handles
                painter.rect_stroke(
                    crop_screen,
                    CornerRadius::ZERO,
                    Stroke::new(2.0, ACCENT_TEAL),
                    egui::StrokeKind::Inside,
                );
                let grid_col = Color32::from_rgba_unmultiplied(56, 189, 248, 120);
                painter.line_segment(
                    [
                        Pos2::new(crop_screen.min.x, crop_screen.center().y),
                        Pos2::new(crop_screen.max.x, crop_screen.center().y),
                    ],
                    Stroke::new(1.0, grid_col),
                );
                painter.line_segment(
                    [
                        Pos2::new(crop_screen.center().x, crop_screen.min.y),
                        Pos2::new(crop_screen.center().x, crop_screen.max.y),
                    ],
                    Stroke::new(1.0, grid_col),
                );

                let corners = [
                    crop_screen.left_top(),
                    crop_screen.right_top(),
                    crop_screen.left_bottom(),
                    crop_screen.right_bottom(),
                ];
                for c in corners {
                    painter.circle_filled(c, 6.5, ACCENT_TEAL);
                    painter.circle_stroke(c, 7.5, Stroke::new(1.5, Color32::WHITE));
                }

                // Handle pointer drag on corners or inside crop rect
                let (ptr_pos, primary_pressed, primary_down) = ctx.input(|i| {
                    (
                        i.pointer.hover_pos(),
                        i.pointer.primary_pressed(),
                        i.pointer.primary_down(),
                    )
                });
                if primary_pressed
                    && let Some(pos) = ptr_pos
                    && img_rect.contains(pos)
                {
                    let mut hit_corner = None;
                    for (ci, c) in corners.iter().enumerate() {
                        if pos.distance(*c) <= 16.0 {
                            hit_corner = Some(ci as u8);
                            break;
                        }
                    }
                    if let Some(ci) = hit_corner {
                        state.fs_crop_drag_mode = Some(ci);
                    } else if crop_screen.contains(pos) {
                        state.fs_crop_drag_mode = Some(4);
                    }
                }
                if !primary_down {
                    state.fs_crop_drag_mode = None;
                }
                if let Some(mode) = state.fs_crop_drag_mode
                    && let Some(pos) = ptr_pos
                {
                    let nx = ((pos.x - img_rect.min.x) / img_rect.width()).clamp(0.0, 1.0);
                    let ny = ((pos.y - img_rect.min.y) / img_rect.height()).clamp(0.0, 1.0);
                    let [mut x0, mut y0, mut w0, mut h0] = state.fs_crop_draft;
                    let mut x1 = x0 + w0;
                    let mut y1 = y0 + h0;
                    const MIN_SZ: f32 = 0.08;
                    match mode {
                        0 => {
                            x0 = nx.min(x1 - MIN_SZ);
                            y0 = ny.min(y1 - MIN_SZ);
                        }
                        1 => {
                            x1 = nx.max(x0 + MIN_SZ);
                            y0 = ny.min(y1 - MIN_SZ);
                        }
                        2 => {
                            x0 = nx.min(x1 - MIN_SZ);
                            y1 = ny.max(y0 + MIN_SZ);
                        }
                        3 => {
                            x1 = nx.max(x0 + MIN_SZ);
                            y1 = ny.max(y0 + MIN_SZ);
                        }
                        4 => {
                            let delta = ctx.input(|i| i.pointer.delta());
                            let dx = delta.x / img_rect.width();
                            let dy = delta.y / img_rect.height();
                            x0 = (x0 + dx).clamp(0.0, 1.0 - w0);
                            y0 = (y0 + dy).clamp(0.0, 1.0 - h0);
                            x1 = x0 + w0;
                            y1 = y0 + h0;
                        }
                        _ => {}
                    }
                    w0 = (x1 - x0).clamp(MIN_SZ, 1.0);
                    h0 = (y1 - y0).clamp(MIN_SZ, 1.0);
                    state.fs_crop_draft = [x0, y0, w0, h0];
                }
            } else if state.show_alignment_grid {
                let grid_col = Color32::from_rgba_unmultiplied(56, 189, 248, 100);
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

            // Top bar caption + close button
            let caption = if state.fs_crop_mode {
                format!(
                    "{}  ·  Arrastra las esquinas o el centro para recortar",
                    slot.label()
                )
            } else {
                format!(
                    "{}  ({}/{})  ·  ←/→ o swipe · Esc para cerrar",
                    slot.label(),
                    cur_idx + 1,
                    loaded_slots.len().max(1)
                )
            };
            painter.text(
                Pos2::new(rect.center().x, rect.min.y + 22.0),
                egui::Align2::CENTER_CENTER,
                caption,
                egui::FontId::proportional(13.0),
                Color32::WHITE,
            );

            let close_rect = Rect::from_min_size(
                Pos2::new(rect.max.x - 46.0, rect.min.y + 10.0),
                Vec2::new(32.0, 28.0),
            );
            let close_resp = ui.interact(
                close_rect,
                egui::Id::unique("photo_fs_close"),
                Sense::click(),
            );
            painter.rect_filled(
                close_rect,
                CornerRadius::same(6),
                if close_resp.hovered() {
                    ACCENT_ROSE
                } else {
                    BG_CARD
                },
            );
            painter.text(
                close_rect.center(),
                egui::Align2::CENTER_CENTER,
                "×",
                egui::FontId::proportional(18.0),
                Color32::WHITE,
            );

            // Previous (`‹`) and Next (`›`) buttons on the left and right edges
            let mut prev_clicked = false;
            let mut next_clicked = false;
            if can_cycle {
                let btn_sz = Vec2::new(40.0, 56.0);
                let prev_rect =
                    Rect::from_center_size(Pos2::new(rect.min.x + 30.0, rect.center().y), btn_sz);
                let next_rect =
                    Rect::from_center_size(Pos2::new(rect.max.x - 30.0, rect.center().y), btn_sz);

                let prev_resp =
                    ui.interact(prev_rect, egui::Id::unique("photo_fs_prev"), Sense::click());
                let next_resp =
                    ui.interact(next_rect, egui::Id::unique("photo_fs_next"), Sense::click());

                for (r, h, sym) in [
                    (prev_rect, prev_resp.hovered(), "‹"),
                    (next_rect, next_resp.hovered(), "›"),
                ] {
                    painter.rect_filled(
                        r,
                        CornerRadius::same(8),
                        if h {
                            Color32::from_rgba_unmultiplied(56, 189, 248, 220)
                        } else {
                            Color32::from_rgba_unmultiplied(28, 32, 41, 210)
                        },
                    );
                    painter.rect_stroke(
                        r,
                        CornerRadius::same(8),
                        Stroke::new(1.0, if h { ACCENT_TEAL } else { BORDER_SUBTLE }),
                        egui::StrokeKind::Inside,
                    );
                    painter.text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        sym,
                        egui::FontId::proportional(28.0),
                        if h { Color32::BLACK } else { Color32::WHITE },
                    );
                }

                prev_clicked = prev_resp.clicked();
                next_clicked = next_resp.clicked();
            }

            // Trackpad horizontal swipe or mouse drag swipe (disabled while cropping)
            let cooldown_ok = state
                .fullscreen_last_nav
                .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(280));
            let scroll_x = ctx.input(|i| i.smooth_scroll_delta.x);
            let drag_x = if !state.fs_crop_mode && resp.dragged() {
                resp.drag_delta().x
            } else {
                0.0
            };

            let toolbar_safe_zone = rect.max.y - 72.0;
            if close_resp.clicked() {
                close = true;
            } else if prev_clicked
                || (!state.fs_crop_mode && ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)))
            {
                step_dir = -1;
            } else if next_clicked
                || (!state.fs_crop_mode && ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)))
            {
                step_dir = 1;
            } else if can_cycle && cooldown_ok {
                if scroll_x < -22.0 || drag_x < -28.0 {
                    step_dir = 1;
                } else if scroll_x > 22.0 || drag_x > 28.0 {
                    step_dir = -1;
                }
            } else if !state.fs_crop_mode
                && resp.clicked()
                && ui
                    .ctx()
                    .pointer_hover_pos()
                    .is_none_or(|p| !img_rect.contains(p) && p.y < toolbar_safe_zone)
            {
                close = true;
            }
        });

    // Bottom floating editing toolbar (Rotate by degrees, 90°, Mirror H/V, Interactive Crop, Grid)
    let mut edited_photo = false;
    let mut edited_via_slider = false;
    let mut enter_crop = false;
    let mut apply_crop = false;
    let mut clear_crop = false;
    let fs_prev_edit = state.photos.get(&slot).map(|p| p.edit.clone());
    egui::Area::new(egui::Id::unique("photo_fs_toolbar"))
        .order(egui::Order::Tooltip)
        .pivot(egui::Align2::CENTER_BOTTOM)
        .fixed_pos(Pos2::new(screen.center().x, screen.max.y - 14.0))
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(Color32::from_rgba_unmultiplied(20, 24, 32, 238))
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                        if let Some(photo) = state.photos.get_mut(&slot) {
                            ui.label(RichText::new("Girar:").size(12.0).color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::Slider::new(&mut photo.edit.fine_angle_deg, -45.0..=45.0)
                                        .suffix("°")
                                        .step_by(0.5),
                                )
                                .changed()
                            {
                                edited_photo = true;
                                edited_via_slider = true;
                            }
                            if ui.button("↻ 90°").clicked() {
                                photo.edit.rotate_90_steps = (photo.edit.rotate_90_steps + 1) % 4;
                                edited_photo = true;
                            }
                            if ui
                                .selectable_label(photo.edit.flip_horizontal, "↔")
                                .on_hover_text("Espejo horizontal")
                                .clicked()
                            {
                                photo.edit.flip_horizontal = !photo.edit.flip_horizontal;
                                edited_photo = true;
                            }
                            if ui
                                .selectable_label(photo.edit.flip_vertical, "↕")
                                .on_hover_text("Espejo vertical")
                                .clicked()
                            {
                                photo.edit.flip_vertical = !photo.edit.flip_vertical;
                                edited_photo = true;
                            }

                            ui.separator();

                            if state.fs_crop_mode {
                                if ui
                                    .button(
                                        RichText::new("✓ Aplicar recorte").color(ACCENT_EMERALD),
                                    )
                                    .clicked()
                                {
                                    apply_crop = true;
                                }
                                if ui.button("Cancelar").clicked() {
                                    state.fs_crop_mode = false;
                                    state.fs_crop_drag_mode = None;
                                }
                            } else {
                                if ui.button("✂ Recortar").clicked() {
                                    enter_crop = true;
                                }
                                if photo.edit.crop_rect.is_some()
                                    && ui.small_button("Sin recorte").clicked()
                                {
                                    clear_crop = true;
                                }
                            }

                            ui.separator();
                            ui.checkbox(&mut state.show_alignment_grid, "Grilla");
                        }
                    });
                });
        });

    if enter_crop {
        let initial = state
            .photos
            .get(&slot)
            .and_then(|p| p.edit.crop_rect)
            .unwrap_or([0.08, 0.08, 0.84, 0.84]);
        state.fs_crop_draft = initial;
        state.fs_crop_mode = true;
        state.fs_crop_drag_mode = None;
        refresh_fs_uncropped_preview(ctx, state, slot);
    } else if apply_crop {
        state.push_slot_undo(slot);
        if let Some(photo) = state.photos.get_mut(&slot) {
            photo.edit.crop_rect = Some(state.fs_crop_draft);
        }
        state.fs_crop_mode = false;
        state.fs_crop_drag_mode = None;
        state.refresh_slot_texture(ctx, slot);
    } else if clear_crop {
        state.push_slot_undo(slot);
        if let Some(photo) = state.photos.get_mut(&slot) {
            photo.edit.crop_rect = None;
        }
        state.refresh_slot_texture(ctx, slot);
    } else if edited_photo {
        if let Some(prev) = fs_prev_edit {
            if edited_via_slider {
                state.push_slider_undo_debounced(slot, prev);
            } else {
                state.push_undo(PhotoUndoAction::SlotState {
                    slot,
                    prev: Some(prev),
                });
            }
        }
        state.refresh_slot_texture(ctx, slot);
        if state.fs_crop_mode {
            refresh_fs_uncropped_preview(ctx, state, slot);
        }
    }

    if close {
        state.fullscreen_slot = None;
        state.fs_crop_mode = false;
        state.fs_crop_drag_mode = None;
        state.fs_uncropped_preview = None;
    } else if step_dir != 0 && can_cycle {
        let len = loaded_slots.len();
        let next_idx = if step_dir > 0 {
            (cur_idx + 1) % len
        } else {
            (cur_idx + len - 1) % len
        };
        let ns = loaded_slots[next_idx];
        state.fullscreen_slot = Some(ns);
        state.selected_slot = ns;
        state.fs_crop_mode = false;
        state.fs_crop_drag_mode = None;
        state.fs_uncropped_preview = None;
        state.fullscreen_last_nav = Some(std::time::Instant::now());
    }
}

fn draw_folder_picker_modal(
    ctx: &egui::Context,
    state: &mut PhotosUiState,
    target_slot: PhotoSlot,
) {
    let mut open = true;
    let mut picked_path: Option<PathBuf> = None;
    let mut open_new_folder = false;
    let mut pick_single_file = false;

    egui::Window::new(format!("Cambiar fotografía — {}", target_slot.label()))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .default_size(Vec2::new(760.0, 520.0))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Abrir otra carpeta…").clicked() {
                    open_new_folder = true;
                }
                if ui.button("Archivo individual…").clicked() {
                    pick_single_file = true;
                }
                ui.separator();
                ui.checkbox(
                    &mut state.picker_auto_prepare,
                    "Auto-preparar vista al elegir (espejo / carnet)",
                );
            });
            ui.separator();

            if state.folder_thumbs_rx.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("Cargando miniaturas de la carpeta…")
                            .size(12.0)
                            .color(ACCENT_TEAL),
                    );
                });
                return;
            }

            if state.folder_thumbs.is_empty() {
                ui.label(
                    RichText::new("No hay fotografías cargadas en el mini-visor. Pulsa 'Abrir otra carpeta…'.")
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
                return;
            }

            let cur_path = state
                .photos
                .get(&target_slot)
                .map(|p| p.edit.path.clone());

            egui::ScrollArea::vertical()
                .id_salt("folder_mini_visor_scroll")
                .show(ui, |ui| {
                    let cols = 4usize;
                    let gap = 10.0;
                    let avail_w = ui.available_width().max(400.0);
                    let tile_w = ((avail_w - gap * (cols - 1) as f32) / cols as f32).max(120.0);
                    let tile_h = tile_w * 0.82;

                    for row_thumbs in state.folder_thumbs.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                            for thumb in row_thumbs {
                                let (rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(tile_w, tile_h),
                                    Sense::click(),
                                );
                                let is_cur = cur_path
                                    .as_deref()
                                    .is_some_and(|p| p == thumb.path.to_string_lossy());
                                let used_elsewhere = state
                                    .photos
                                    .iter()
                                    .find(|&(&s, p)| {
                                        s != target_slot
                                            && p.edit.path == thumb.path.to_string_lossy()
                                    })
                                    .map(|(&s, _)| s);

                                let border_col = if is_cur {
                                    ACCENT_EMERALD
                                } else if resp.hovered() {
                                    ACCENT_TEAL
                                } else {
                                    BORDER_SUBTLE
                                };
                                let painter = ui.painter_at(rect);
                                painter.rect_filled(rect, CornerRadius::same(6), BG_CARD);

                                let inner = rect.shrink2(Vec2::new(4.0, 4.0));
                                let img_area = Rect::from_min_max(
                                    inner.min,
                                    Pos2::new(inner.max.x, inner.max.y - 20.0),
                                );
                                let tw = thumb.size[0].max(1) as f32;
                                let th = thumb.size[1].max(1) as f32;
                                let scale = (img_area.width() / tw).min(img_area.height() / th);
                                let draw_sz = Vec2::new(tw * scale, th * scale);
                                let img_rect = Rect::from_center_size(img_area.center(), draw_sz);
                                painter.image(
                                    thumb.texture.id(),
                                    img_rect,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );

                                // Filename caption
                                let cap_rect = Rect::from_min_max(
                                    Pos2::new(rect.min.x, rect.max.y - 20.0),
                                    rect.max,
                                );
                                painter.rect_filled(
                                    cap_rect,
                                    CornerRadius::same(4),
                                    Color32::from_rgba_unmultiplied(13, 15, 20, 215),
                                );
                                painter.text(
                                    cap_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    &thumb.filename,
                                    egui::FontId::proportional(10.0),
                                    if is_cur { ACCENT_EMERALD } else { TEXT_MUTED },
                                );

                                // Small badge if already assigned to another slot
                                if let Some(other) = used_elsewhere {
                                    let b_rect = Rect::from_min_size(
                                        Pos2::new(rect.min.x + 5.0, rect.min.y + 5.0),
                                        Vec2::new((rect.width() - 10.0).min(115.0), 16.0),
                                    );
                                    painter.rect_filled(
                                        b_rect,
                                        CornerRadius::same(4),
                                        Color32::from_rgba_unmultiplied(15, 20, 28, 210),
                                    );
                                    painter.text(
                                        b_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        other.label(),
                                        egui::FontId::proportional(9.0),
                                        ACCENT_TEAL,
                                    );
                                }

                                painter.rect_stroke(
                                    rect,
                                    CornerRadius::same(6),
                                    Stroke::new(if is_cur || resp.hovered() { 2.0 } else { 1.0 }, border_col),
                                    egui::StrokeKind::Inside,
                                );

                                if resp.clicked() {
                                    picked_path = Some(thumb.path.clone());
                                }
                            }
                        });
                        ui.add_space(gap);
                    }
                });
        });

    if open_new_folder
        && let Some(folder) = rfd::FileDialog::new()
            .set_title("Seleccionar carpeta de fotografías clínicas")
            .pick_folder()
    {
        state.start_load_folder_gallery(ctx, folder);
    }
    if pick_single_file
        && let Some(path) = rfd::FileDialog::new()
            .set_title(format!("Seleccionar fotografía — {}", target_slot.label()))
            .add_filter(
                "Imágenes",
                &[
                    "png", "jpg", "jpeg", "heic", "heif", "PNG", "JPG", "JPEG", "HEIC", "HEIF",
                ],
            )
            .pick_file()
    {
        picked_path = Some(path);
    }

    if let Some(path) = picked_path {
        state.push_slot_undo(target_slot);
        state.load_photo_into_slot(ctx, target_slot, &path, None);
        if state.picker_auto_prepare {
            state.prepare_slot_clinical(ctx, target_slot);
        }
        state.picker_modal_slot = None;
    } else if !open {
        state.picker_modal_slot = None;
    }
}
