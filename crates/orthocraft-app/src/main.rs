#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ceph_ui;
#[cfg(feature = "photo-ai")]
mod clip_prototypes;
mod dicom_ui;
#[cfg(feature = "photo-ai")]
mod photo_ai;
mod photos_ui;
mod radiographs_ui;
mod state;
mod theme;
mod ui;
mod updater;

use eframe::egui;

fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../../../assets/icons/icon-rounded-512.png");
    let src = image::load_from_memory(bytes).ok()?;

    // Apple HIG macOS Dock icons use an ~80.5% squircle inside a transparent canvas (824/1024)
    let canvas_size = 256u32;
    let inner_size = if cfg!(target_os = "macos") {
        206u32
    } else {
        256u32
    };
    let resized = src
        .resize_exact(
            inner_size,
            inner_size,
            image::imageops::FilterType::Lanczos3,
        )
        .to_rgba8();

    let mut canvas =
        image::RgbaImage::from_pixel(canvas_size, canvas_size, image::Rgba([0, 0, 0, 0]));
    let offset = ((canvas_size - inner_size) / 2) as i64;
    image::imageops::overlay(&mut canvas, &resized, offset, offset);

    Some(egui::IconData {
        rgba: canvas.into_raw(),
        width: canvas_size,
        height: canvas_size,
    })
}

fn main() -> eframe::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("OrthoCraft — Digital Orthodontics")
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([960.0, 620.0])
        .with_drag_and_drop(true);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };

    eframe::run_native(
        "OrthoCraft",
        options,
        Box::new(|cc| {
            theme::install_system_clinical_font(&cc.egui_ctx);
            theme::apply_clinical_theme(&cc.egui_ctx, theme::ClinicalTheme::default());
            if let Some(ref wgpu_state) = cc.wgpu_render_state {
                orthocraft_render::renderer::init_renderer(wgpu_state);
            }
            Ok(Box::new(ui::OrthoCraftApp::new(
                cc.wgpu_render_state.clone(),
            )))
        }),
    )
}
