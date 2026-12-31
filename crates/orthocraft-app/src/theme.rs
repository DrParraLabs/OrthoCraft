use eframe::egui::{
    self, Align, Color32, CornerRadius, Layout, RichText, Sense, Stroke, Style, Visuals,
};

pub const BG_VIEWPORT: [f64; 3] = [0.067, 0.075, 0.094]; // #111318
pub const BG_PANEL: Color32 = Color32::from_rgb(20, 23, 29);
pub const BG_CARD: Color32 = Color32::from_rgb(28, 32, 41);
pub const BG_SECTION_HEADER: Color32 = Color32::from_rgb(30, 35, 45);
pub const BG_SECTION_BODY: Color32 = Color32::from_rgb(23, 27, 34);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(46, 52, 66);
pub const ACCENT_TEAL: Color32 = Color32::from_rgb(56, 189, 248);
pub const ACCENT_EMERALD: Color32 = Color32::from_rgb(52, 211, 153);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(251, 191, 36);
pub const ACCENT_ROSE: Color32 = Color32::from_rgb(251, 113, 133);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 184);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClinicalTheme {
    #[default]
    DarkRadiology,
    LightClinic,
}

impl ClinicalTheme {
    pub const ALL: [Self; 2] = [Self::DarkRadiology, Self::LightClinic];

    pub fn label(self) -> &'static str {
        match self {
            Self::DarkRadiology => "Oscuro (Radiología)",
            Self::LightClinic => "Claro (Consulta)",
        }
    }

    pub fn as_id(self) -> &'static str {
        match self {
            Self::DarkRadiology => "dark",
            Self::LightClinic => "light",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "light" => Self::LightClinic,
            _ => Self::DarkRadiology,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub bg_panel: Color32,
    pub bg_card: Color32,
    pub bg_section_header: Color32,
    pub bg_section_body: Color32,
    pub border_subtle: Color32,
    pub text_strong: Color32,
    pub text_muted: Color32,
    pub accent_teal: Color32,
    pub accent_emerald: Color32,
}

pub fn palette_for(theme: ClinicalTheme) -> ThemePalette {
    match theme {
        ClinicalTheme::DarkRadiology => ThemePalette {
            bg_panel: BG_PANEL,
            bg_card: BG_CARD,
            bg_section_header: BG_SECTION_HEADER,
            bg_section_body: BG_SECTION_BODY,
            border_subtle: BORDER_SUBTLE,
            text_strong: Color32::from_rgb(236, 240, 248),
            text_muted: TEXT_MUTED,
            accent_teal: ACCENT_TEAL,
            accent_emerald: ACCENT_EMERALD,
        },
        ClinicalTheme::LightClinic => ThemePalette {
            bg_panel: Color32::from_rgb(242, 245, 250),
            bg_card: Color32::from_rgb(255, 255, 255),
            bg_section_header: Color32::from_rgb(232, 237, 245),
            bg_section_body: Color32::from_rgb(249, 251, 253),
            border_subtle: Color32::from_rgb(203, 213, 225),
            text_strong: Color32::from_rgb(15, 23, 42),
            text_muted: Color32::from_rgb(82, 96, 117),
            accent_teal: Color32::from_rgb(2, 132, 199),
            accent_emerald: Color32::from_rgb(5, 150, 105),
        },
    }
}

pub fn palette(ctx: &egui::Context) -> ThemePalette {
    if ctx.theme() == egui::Theme::Dark {
        palette_for(ClinicalTheme::DarkRadiology)
    } else {
        palette_for(ClinicalTheme::LightClinic)
    }
}

pub fn card_frame(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let pal = palette(ui.ctx());
    egui::Frame::NONE
        .fill(pal.bg_card)
        .stroke(Stroke::new(1.0, pal.border_subtle))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(10))
        .show(ui, add_contents);
}

/// Programmatically opens or collapses an `inspector_section` by its `id_salt`.
pub fn set_inspector_section_open(ctx: &egui::Context, id_salt: &str, open: bool) {
    let id = egui::Id::unique(id_salt);
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ctx, id, open);
    state.set_open(open);
    state.store(ctx);
}

/// Photoshop / Blender-style collapsible inspector section with a clean header bar,
/// disclosure triangle, bold title, and optional right-aligned status badge.
pub fn inspector_section(
    ui: &mut egui::Ui,
    id_salt: &str,
    title: &str,
    badge: Option<(&str, Color32)>,
    default_open: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    let pal = palette(ui.ctx());
    let id = egui::Id::unique(id_salt);
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        default_open,
    );
    let is_open = state.is_open();

    // Full-width clickable header strip
    let header_frame = egui::Frame::NONE
        .fill(pal.bg_section_header)
        .stroke(Stroke::new(1.0, pal.border_subtle))
        .corner_radius(if is_open {
            CornerRadius {
                nw: 6,
                ne: 6,
                sw: 0,
                se: 0,
            }
        } else {
            CornerRadius::same(6)
        })
        .inner_margin(egui::Margin::symmetric(10, 6));

    let resp = header_frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let arrow = if is_open { "▾" } else { "▸" };
            ui.label(RichText::new(arrow).size(11.5).color(pal.text_muted));
            ui.label(
                RichText::new(title)
                    .strong()
                    .size(12.5)
                    .color(pal.text_strong),
            );
            if let Some((badge_txt, badge_col)) = badge {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(badge_txt).size(11.0).color(badge_col));
                });
            }
        });
    });

    if resp.response.interact(Sense::click()).clicked() {
        state.toggle(ui);
    }

    if state.is_open() {
        egui::Frame::NONE
            .fill(pal.bg_section_body)
            .stroke(Stroke::new(1.0, pal.border_subtle))
            .corner_radius(CornerRadius {
                nw: 0,
                ne: 0,
                sw: 6,
                se: 6,
            })
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                body(ui);
            });
    }

    state.store(ui.ctx());
    ui.add_space(5.0);
}

pub fn apply_clinical_theme(ctx: &egui::Context, theme: ClinicalTheme) {
    match theme {
        ClinicalTheme::DarkRadiology => {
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
        ClinicalTheme::LightClinic => {
            let pal = palette_for(ClinicalTheme::LightClinic);
            let mut visuals = Visuals::light();
            visuals.panel_fill = pal.bg_panel;
            visuals.window_fill = pal.bg_card;
            visuals.extreme_bg_color = Color32::from_rgb(255, 255, 255);
            visuals.faint_bg_color = Color32::from_rgb(236, 240, 246);
            visuals.override_text_color = Some(pal.text_strong);

            visuals.widgets.noninteractive.bg_fill = pal.bg_card;
            visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.border_subtle);
            visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

            visuals.widgets.inactive.bg_fill = Color32::from_rgb(230, 236, 244);
            visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.border_subtle);
            visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

            visuals.widgets.hovered.bg_fill = Color32::from_rgb(218, 228, 240);
            visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.accent_teal);
            visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

            visuals.widgets.active.bg_fill = Color32::from_rgb(200, 225, 245);
            visuals.widgets.active.bg_stroke = Stroke::new(1.0, pal.accent_teal);
            visuals.widgets.active.corner_radius = CornerRadius::same(6);

            visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(2, 132, 199, 42);
            visuals.selection.stroke = Stroke::new(1.0, pal.accent_teal);

            let mut style = Style {
                visuals,
                ..Default::default()
            };
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            style.spacing.button_padding = egui::vec2(10.0, 5.0);
            ctx.set_theme(egui::Theme::Light);
            ctx.set_style_of(egui::Theme::Light, style);
        }
    }
}

pub fn apply_clinical_dark_theme(ctx: &egui::Context) {
    apply_clinical_theme(ctx, ClinicalTheme::DarkRadiology);
}
