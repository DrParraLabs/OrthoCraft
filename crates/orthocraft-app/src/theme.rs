use eframe::egui::{
    self, Align, Color32, CornerRadius, Layout, RichText, Sense, Shadow, Stroke, Style, Vec2,
    Visuals,
};

pub const BG_VIEWPORT: [f64; 3] = [0.067, 0.075, 0.094]; // #111318
/// Soft clinical daylight 3D stage (`#ECEFF4`-equivalent in linear sRGB for wgpu clear color, Medit-style).
pub const BG_VIEWPORT_LIGHT: [f64; 3] = [0.83, 0.86, 0.90];
pub const BG_PANEL: Color32 = Color32::from_rgb(20, 23, 29);
pub const BG_CARD: Color32 = Color32::from_rgb(28, 32, 41);
pub const BG_SECTION_HEADER: Color32 = Color32::from_rgb(30, 35, 45);
pub const BG_SECTION_BODY: Color32 = Color32::from_rgb(23, 27, 34);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(46, 52, 66);
/// Calibrated clinical accents legible on both Modern Clinical Light (#FFFFFF/#F5F7FA) and Dark Radiology panels.
pub const ACCENT_TEAL: Color32 = Color32::from_rgb(2, 132, 199); // #0284C7
pub const ACCENT_EMERALD: Color32 = Color32::from_rgb(16, 150, 92); // #10965C
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(217, 119, 6); // #D97706
pub const ACCENT_ROSE: Color32 = Color32::from_rgb(225, 29, 72); // #E11D48
pub const TEXT_MUTED: Color32 = Color32::from_rgb(100, 116, 139); // #64748B

/// Installs native OS sans-serif UI typography (San Francisco on macOS, Segoe UI on Windows,
/// Inter/DejaVu on Linux) ahead of egui's fallback fonts so the app looks like a native clinical product.
pub fn install_system_clinical_font(ctx: &egui::Context) {
    let candidates: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/System/Library/Fonts/SFNS.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
        ]
    } else if cfg!(target_os = "windows") {
        &[
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\arial.ttf",
        ]
    } else {
        &[
            "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
            "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ]
    };

    let mut fonts = egui::FontDefinitions::default();
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "clinical_ui_sans".to_owned(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "clinical_ui_sans".to_owned());
            break;
        }
    }

    if cfg!(target_os = "macos")
        && let Ok(bytes) = std::fs::read("/System/Library/Fonts/SFNSMono.ttf")
    {
        fonts.font_data.insert(
            "clinical_ui_mono".to_owned(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .insert(0, "clinical_ui_mono".to_owned());
    }

    ctx.set_fonts(fonts);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClinicalTheme {
    #[default]
    LightClinic,
    DarkRadiology,
}

impl ClinicalTheme {
    pub const ALL: [Self; 2] = [Self::LightClinic, Self::DarkRadiology];

    pub fn label(self) -> &'static str {
        match self {
            Self::LightClinic => "Claro (Consulta)",
            Self::DarkRadiology => "Oscuro (Radiología)",
        }
    }

    pub fn as_id(self) -> &'static str {
        match self {
            Self::LightClinic => "light",
            Self::DarkRadiology => "dark",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "dark" => Self::DarkRadiology,
            _ => Self::LightClinic,
        }
    }
}

pub fn viewport_3d_clear_color(theme: ClinicalTheme) -> [f64; 3] {
    match theme {
        ClinicalTheme::LightClinic => BG_VIEWPORT_LIGHT,
        ClinicalTheme::DarkRadiology => BG_VIEWPORT,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub bg_panel: Color32,
    pub bg_card: Color32,
    pub bg_subtle: Color32,
    pub bg_section_header: Color32,
    pub bg_section_body: Color32,
    pub bg_hud: Color32,
    pub border_subtle: Color32,
    pub text_strong: Color32,
    pub text_muted: Color32,
    pub accent_teal: Color32,
    pub accent_tonal: Color32,
    pub accent_emerald: Color32,
    pub accent_amber: Color32,
    pub accent_rose: Color32,
    pub shadow_card: Shadow,
    pub shadow_hud: Shadow,
}

pub fn palette_for(theme: ClinicalTheme) -> ThemePalette {
    match theme {
        ClinicalTheme::DarkRadiology => ThemePalette {
            bg_panel: BG_PANEL,
            bg_card: BG_CARD,
            bg_subtle: Color32::from_rgb(31, 36, 48),
            bg_section_header: BG_SECTION_HEADER,
            bg_section_body: BG_SECTION_BODY,
            bg_hud: Color32::from_rgba_unmultiplied(20, 23, 29, 232),
            border_subtle: BORDER_SUBTLE,
            text_strong: Color32::from_rgb(236, 240, 248),
            text_muted: Color32::from_rgb(148, 163, 184),
            accent_teal: Color32::from_rgb(56, 189, 248),
            accent_tonal: Color32::from_rgba_unmultiplied(56, 189, 248, 45),
            accent_emerald: Color32::from_rgb(52, 211, 153),
            accent_amber: Color32::from_rgb(251, 191, 36),
            accent_rose: Color32::from_rgb(251, 113, 133),
            shadow_card: Shadow::NONE,
            shadow_hud: Shadow {
                offset: [0, 4],
                blur: 14,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(0, 0, 0, 90),
            },
        },
        ClinicalTheme::LightClinic => ThemePalette {
            bg_panel: Color32::from_rgb(245, 247, 250),  // #F5F7FA
            bg_card: Color32::from_rgb(255, 255, 255),   // #FFFFFF
            bg_subtle: Color32::from_rgb(238, 242, 247), // #EEF2F7
            bg_section_header: Color32::from_rgb(241, 245, 249), // #F1F5F9
            bg_section_body: Color32::from_rgb(255, 255, 255), // #FFFFFF
            bg_hud: Color32::from_rgba_unmultiplied(255, 255, 255, 238),
            border_subtle: Color32::from_rgb(226, 232, 240), // #E2E8F0
            text_strong: Color32::from_rgb(15, 23, 42),      // #0F172A
            text_muted: Color32::from_rgb(71, 85, 105),      // #475569
            accent_teal: Color32::from_rgb(26, 115, 232),    // #1A73E8 Clinical Blue
            accent_tonal: Color32::from_rgb(232, 240, 254),  // #E8F0FE
            accent_emerald: Color32::from_rgb(30, 142, 62),  // #1E8E3E
            accent_amber: Color32::from_rgb(217, 119, 6),    // #D97706
            accent_rose: Color32::from_rgb(217, 48, 37),     // #D93025
            shadow_card: Shadow {
                offset: [0, 2],
                blur: 10,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(15, 23, 42, 14),
            },
            shadow_hud: Shadow {
                offset: [0, 4],
                blur: 16,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(15, 23, 42, 24),
            },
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
        .corner_radius(CornerRadius::same(12))
        .shadow(pal.shadow_card)
        .inner_margin(egui::Margin::same(12))
        .show(ui, add_contents);
}

/// Translucent floating HUD surface adapting cleanly to Light Clinic and Dark Radiology themes.
pub fn floating_hud_frame(ctx: &egui::Context) -> egui::Frame {
    let pal = palette(ctx);
    egui::Frame::NONE
        .fill(pal.bg_hud)
        .stroke(Stroke::new(1.0, pal.border_subtle))
        .corner_radius(CornerRadius::same(12))
        .shadow(pal.shadow_hud)
        .inner_margin(egui::Margin::symmetric(10, 7))
}

/// Rounded primary pill CTA filled with the clinical accent blue.
pub fn primary_pill_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let pal = palette(ui.ctx());
    let btn = egui::Button::new(RichText::new(text).strong().color(Color32::WHITE))
        .fill(pal.accent_teal)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(18));
    ui.add(btn)
}

/// Apple/Google-style capsule container for segmented controls.
pub fn segmented_container(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let pal = palette(ui.ctx());
    egui::Frame::NONE
        .fill(pal.bg_subtle)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(3, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(2.0, 0.0);
                add_contents(ui);
            });
        });
}

/// Individual tab button inside a `segmented_container`.
pub fn segmented_tab(
    ui: &mut egui::Ui,
    selected: bool,
    label: &str,
    dot_color: Option<Color32>,
) -> egui::Response {
    let pal = palette(ui.ctx());
    let text_color = if selected {
        pal.accent_teal
    } else {
        pal.text_muted
    };
    let text = if selected {
        RichText::new(label).strong().size(12.0).color(text_color)
    } else {
        RichText::new(label).size(12.0).color(text_color)
    };
    let btn = egui::Button::new(text)
        .fill(if selected {
            pal.bg_card
        } else {
            Color32::TRANSPARENT
        })
        .stroke(if selected {
            Stroke::new(0.8, pal.border_subtle)
        } else {
            Stroke::NONE
        })
        .corner_radius(CornerRadius::same(8))
        .min_size(Vec2::new(0.0, 24.0));
    let resp = ui.add(btn);
    if let Some(dot_col) = dot_color {
        let dot_pos = egui::pos2(resp.rect.right() - 6.0, resp.rect.top() + 6.0);
        ui.painter().circle_filled(dot_pos, 2.7, dot_col);
    }
    resp
}

/// Programmatically opens or collapses an `inspector_section` by its `id_salt`.
pub fn set_inspector_section_open(ctx: &egui::Context, id_salt: &str, open: bool) {
    let id = egui::Id::unique(id_salt);
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ctx, id, open);
    state.set_open(open);
    state.store(ctx);
}

/// Modern collapsible inspector section with a clean rounded header bar,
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
                nw: 10,
                ne: 10,
                sw: 0,
                se: 0,
            }
        } else {
            CornerRadius::same(10)
        })
        .inner_margin(egui::Margin::symmetric(12, 8));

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
                sw: 10,
                se: 10,
            })
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                body(ui);
            });
    }

    state.store(ui.ctx());
    ui.add_space(6.0);
}

pub fn apply_clinical_theme(ctx: &egui::Context, theme: ClinicalTheme) {
    match theme {
        ClinicalTheme::DarkRadiology => {
            let pal = palette_for(ClinicalTheme::DarkRadiology);
            let mut visuals = Visuals::dark();
            visuals.panel_fill = pal.bg_panel;
            visuals.window_fill = pal.bg_card;
            visuals.window_corner_radius = CornerRadius::same(12);
            visuals.window_shadow = pal.shadow_hud;
            visuals.extreme_bg_color = Color32::from_rgb(13, 15, 20);
            visuals.faint_bg_color = Color32::from_rgb(24, 28, 36);

            visuals.widgets.noninteractive.bg_fill = pal.bg_card;
            visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.border_subtle);
            visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

            visuals.widgets.inactive.bg_fill = Color32::from_rgb(33, 38, 49);
            visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.border_subtle);
            visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

            visuals.widgets.hovered.bg_fill = Color32::from_rgb(42, 49, 64);
            visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.accent_teal);
            visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

            visuals.widgets.active.bg_fill = Color32::from_rgb(24, 65, 88);
            visuals.widgets.active.bg_stroke = Stroke::new(1.0, pal.accent_teal);
            visuals.widgets.active.corner_radius = CornerRadius::same(8);

            visuals.selection.bg_fill = pal.accent_tonal;
            visuals.selection.stroke = Stroke::new(1.0, pal.accent_teal);

            let mut style = Style {
                visuals,
                ..Default::default()
            };
            style.spacing.item_spacing = egui::vec2(8.0, 7.0);
            style.spacing.button_padding = egui::vec2(12.0, 6.0);
            ctx.set_theme(egui::Theme::Dark);
            ctx.set_style_of(egui::Theme::Dark, style);
        }
        ClinicalTheme::LightClinic => {
            let pal = palette_for(ClinicalTheme::LightClinic);
            let mut visuals = Visuals::light();
            visuals.panel_fill = pal.bg_panel;
            visuals.window_fill = pal.bg_card;
            visuals.window_corner_radius = CornerRadius::same(12);
            visuals.window_shadow = pal.shadow_hud;
            visuals.extreme_bg_color = Color32::from_rgb(255, 255, 255);
            visuals.faint_bg_color = pal.bg_subtle;
            visuals.override_text_color = Some(pal.text_strong);

            visuals.widgets.noninteractive.bg_fill = pal.bg_card;
            visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.border_subtle);
            visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

            visuals.widgets.inactive.bg_fill = Color32::from_rgb(255, 255, 255);
            visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.border_subtle);
            visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

            visuals.widgets.hovered.bg_fill = Color32::from_rgb(241, 245, 249);
            visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.accent_teal);
            visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

            visuals.widgets.active.bg_fill = pal.accent_tonal;
            visuals.widgets.active.bg_stroke = Stroke::new(1.0, pal.accent_teal);
            visuals.widgets.active.corner_radius = CornerRadius::same(8);

            visuals.selection.bg_fill = pal.accent_tonal;
            visuals.selection.stroke = Stroke::new(1.0, pal.accent_teal);

            let mut style = Style {
                visuals,
                ..Default::default()
            };
            style.spacing.item_spacing = egui::vec2(8.0, 7.0);
            style.spacing.button_padding = egui::vec2(12.0, 6.0);
            ctx.set_theme(egui::Theme::Light);
            ctx.set_style_of(egui::Theme::Light, style);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_theme_is_light_clinic_with_bright_3d_stage() {
        assert_eq!(ClinicalTheme::default(), ClinicalTheme::LightClinic);
        assert_eq!(ClinicalTheme::from_id("dark"), ClinicalTheme::DarkRadiology);
        assert_eq!(
            ClinicalTheme::from_id("unknown"),
            ClinicalTheme::LightClinic
        );
        let light_clear = viewport_3d_clear_color(ClinicalTheme::LightClinic);
        let dark_clear = viewport_3d_clear_color(ClinicalTheme::DarkRadiology);
        assert!(light_clear[0] > 0.7 && light_clear[1] > 0.7 && light_clear[2] > 0.7);
        assert!(dark_clear[0] < 0.15);
    }
}
