use eframe::egui::{self, Color32, CornerRadius, Stroke, Style, Visuals};

pub const BG_VIEWPORT: [f64; 3] = [0.067, 0.075, 0.094]; // #111318
pub const BG_PANEL: Color32 = Color32::from_rgb(20, 23, 29);
pub const BG_CARD: Color32 = Color32::from_rgb(28, 32, 41);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(46, 52, 66);
pub const ACCENT_TEAL: Color32 = Color32::from_rgb(56, 189, 248);
pub const ACCENT_EMERALD: Color32 = Color32::from_rgb(52, 211, 153);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(251, 191, 36);
pub const ACCENT_ROSE: Color32 = Color32::from_rgb(251, 113, 133);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 184);

pub fn apply_clinical_dark_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = Color32::from_rgb(13, 15, 20);
    visuals.faint_bg_color = Color32::from_rgb(24, 28, 36);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = Color32::from_rgb(33, 38, 49);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(42, 49, 64);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT_TEAL);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = Color32::from_rgb(24, 65, 88);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_TEAL);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(56, 189, 248, 55);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT_TEAL);

    let mut style = Style {
        visuals,
        ..Default::default()
    };
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_style_of(egui::Theme::Dark, style);
}
