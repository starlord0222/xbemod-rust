//! Modern obsidian-slate + Clash Gold egui theme & design tokens for the xbeMod GUI.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Rounding, Stroke, TextStyle, Visuals};

// Surface hierarchy (deep obsidian canvas -> chrome -> elevated card -> recessed input well)
pub const BG_APP: Color32 = Color32::from_rgb(8, 10, 15);
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(13, 16, 23);
pub const BG_CARD: Color32 = Color32::from_rgb(18, 22, 31);
pub const BG_INPUT: Color32 = Color32::from_rgb(11, 14, 20);
pub const BG_HOVER: Color32 = Color32::from_rgb(28, 34, 48);
pub const BG_ACTIVE: Color32 = Color32::from_rgb(35, 42, 60);
pub const BG_CONTROL: Color32 = Color32::from_rgb(24, 29, 41);

// Borders & specular depth highlights
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(32, 38, 52);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(49, 58, 78);
pub const SPECULAR_TOP: Color32 = Color32::from_rgba_premultiplied(255, 255, 255, 16);
pub const CARD_SHADOW: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 110);

// Typography colors
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(242, 244, 248);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(168, 177, 194);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(112, 122, 144);
pub const TEXT_ON_ACCENT: Color32 = Color32::from_rgb(15, 18, 25);

// Brand & semantic accents (Clash Gold palette aligned with coc-stats)
pub const ACCENT: Color32 = Color32::from_rgb(245, 158, 11);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(251, 191, 36);
pub const SUCCESS: Color32 = Color32::from_rgb(16, 185, 129);
pub const SUCCESS_SOLID: Color32 = Color32::from_rgb(5, 150, 105);
pub const WARNING: Color32 = Color32::from_rgb(251, 191, 36);
pub const DANGER: Color32 = Color32::from_rgb(248, 113, 113);
pub const DANGER_SOLID: Color32 = Color32::from_rgb(220, 38, 38);
pub const INFO: Color32 = Color32::from_rgb(56, 189, 248);

// CoC resource tokens
pub const COC_GOLD: Color32 = Color32::from_rgb(245, 158, 11);
pub const COC_ELIXIR: Color32 = Color32::from_rgb(224, 86, 253);
pub const COC_DARK_ELIXIR: Color32 = Color32::from_rgb(129, 140, 248);
pub const COC_GEMS: Color32 = Color32::from_rgb(16, 185, 129);

fn load_system_font(path: &str) -> Option<FontData> {
    std::fs::read(path).ok().map(FontData::from_owned)
}

fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    // Prefer modern Windows variable/UI fonts, keeping egui defaults as fallback.
    let sans_font = load_system_font(r"C:\Windows\Fonts\SegUIVar.ttf")
        .or_else(|| load_system_font(r"C:\Windows\Fonts\segoeui.ttf"));
    if let Some(sans) = sans_font {
        fonts.font_data.insert("ui_sans".into(), sans);
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
            fam.insert(0, "ui_sans".into());
        }
    }

    let mono_font = load_system_font(r"C:\Windows\Fonts\CascadiaMono.ttf")
        .or_else(|| load_system_font(r"C:\Windows\Fonts\consola.ttf"));
    if let Some(mono) = mono_font {
        fonts.font_data.insert("ui_mono".into(), mono);
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
            fam.insert(0, "ui_mono".into());
        }
    }

    // Add Phosphor regular icons as fallback in both Proportional and Monospace families.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
        fam.push("phosphor".into());
    }

    ctx.set_fonts(fonts);
}

/// Apply a dark, obsidian-slate + Clash Gold theme (fonts, icons, colors, depth, spacing).
pub fn apply_modern_theme(ctx: &egui::Context) {
    configure_fonts(ctx);

    let mut visuals = Visuals::dark();

    visuals.window_fill = BG_CARD;
    visuals.panel_fill = BG_APP;
    visuals.faint_bg_color = BG_SIDEBAR;
    visuals.extreme_bg_color = BG_INPUT;
    visuals.override_text_color = Some(TEXT_PRIMARY);

    visuals.window_rounding = Rounding::same(12.0);
    visuals.menu_rounding = Rounding::same(10.0);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.window_shadow = egui::epaint::Shadow {
        offset: egui::vec2(0.0, 12.0),
        blur: 28.0,
        spread: 0.0,
        color: Color32::from_rgba_premultiplied(0, 0, 0, 160),
    };
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: egui::vec2(0.0, 8.0),
        blur: 20.0,
        spread: 0.0,
        color: Color32::from_rgba_premultiplied(0, 0, 0, 150),
    };

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_SECONDARY);
    visuals.widgets.noninteractive.rounding = Rounding::same(8.0);

    visuals.widgets.inactive.bg_fill = BG_CONTROL;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.rounding = Rounding::same(7.0);

    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT.linear_multiply(0.75));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.2_f32, Color32::WHITE);
    visuals.widgets.hovered.rounding = Rounding::same(7.0);

    visuals.widgets.active.bg_fill = BG_ACTIVE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_HOVER);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, Color32::WHITE);
    visuals.widgets.active.rounding = Rounding::same(7.0);

    visuals.widgets.open.bg_fill = BG_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, ACCENT.linear_multiply(0.8));
    visuals.widgets.open.rounding = Rounding::same(7.0);

    visuals.selection.bg_fill = ACCENT.linear_multiply(0.24);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_HOVER);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(7.0, 6.0);
    style.spacing.button_padding = egui::vec2(9.0, 4.0);
    style.spacing.interact_size.y = 24.0;
    style.spacing.window_margin = egui::Margin::same(12.0);
    style.spacing.combo_height = 240.0;

    style.text_styles.insert(TextStyle::Heading, FontId::proportional(16.0));
    style.text_styles.insert(TextStyle::Body, FontId::proportional(12.0));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(11.8));
    style.text_styles.insert(TextStyle::Small, FontId::proportional(10.5));
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(11.5));

    ctx.set_style(style);
}
