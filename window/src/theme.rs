//! The Drabsnarg look: colours, type and spacing, in one place.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
    epaint::text::VariationCoords, vec2,
};
use std::sync::Arc;

/// Deep Water, the ground everything sits on.
pub const DEEP: Color32 = Color32::from_rgb(11, 26, 24);
pub const PANEL: Color32 = Color32::from_rgb(14, 33, 30);
pub const CARD: Color32 = Color32::from_rgb(19, 43, 39);
/// Murk, for what is chosen.
pub const MURK: Color32 = Color32::from_rgb(22, 59, 53);
pub const LINE: Color32 = Color32::from_rgb(36, 74, 66);
/// Sea Glass.
pub const SEA: Color32 = Color32::from_rgb(168, 216, 192);
/// Live Green, the one bright point.
pub const LIVE: Color32 = Color32::from_rgb(61, 240, 160);
pub const CREAM: Color32 = Color32::from_rgb(236, 229, 210);
pub const DIM: Color32 = Color32::from_rgb(127, 165, 150);
pub const TALLY: Color32 = Color32::from_rgb(255, 74, 46);
pub const LAMP: Color32 = Color32::from_rgb(245, 176, 64);

/// Big Shoulders, for names and large numbers.
pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}

fn fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8], weight: Option<f32>| {
        let mut data = FontData::from_static(bytes);
        if let Some(weight) = weight {
            data.tweak.coords = VariationCoords::new([(b"wght", weight)]);
        }
        fonts.font_data.insert(name.into(), Arc::new(data));
    };
    add("inter", include_bytes!("../assets/fonts/Inter-wght.ttf"), Some(430.0));
    add("shoulders", include_bytes!("../assets/fonts/BigShouldersDisplay-wght.ttf"), Some(800.0));
    add("plex", include_bytes!("../assets/fonts/IBMPlexMono-Medium.ttf"), None);
    // The built-in fonts stay behind these, for the signs they lack.
    let family = |fonts: &mut FontDefinitions, family: FontFamily, name: &str| {
        fonts.families.entry(family).or_default().insert(0, name.into());
    };
    family(&mut fonts, FontFamily::Proportional, "inter");
    family(&mut fonts, FontFamily::Monospace, "plex");
    let mut shoulders = vec!["shoulders".to_string()];
    shoulders.extend(fonts.families[&FontFamily::Proportional].clone());
    fonts.families.insert(FontFamily::Name("display".into()), shoulders);
    ctx.set_fonts(fonts);
}

pub fn apply(ctx: &egui::Context) {
    fonts(ctx);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles.insert(TextStyle::Body, FontId::proportional(13.5));
        style.text_styles.insert(TextStyle::Button, FontId::proportional(13.5));
        style.text_styles.insert(TextStyle::Small, FontId::proportional(11.5));
        style.text_styles.insert(TextStyle::Heading, display(26.0));
        style.text_styles.insert(TextStyle::Monospace, FontId::monospace(12.0));
        style.spacing.item_spacing = vec2(8.0, 7.0);
        style.spacing.button_padding = vec2(12.0, 5.0);
        style.interaction.selectable_labels = false;

        let v = &mut style.visuals;
        v.panel_fill = PANEL;
        v.window_fill = CARD;
        v.extreme_bg_color = DEEP;
        v.faint_bg_color = CARD;
        v.override_text_color = Some(CREAM);
        v.hyperlink_color = LIVE;
        v.warn_fg_color = LAMP;
        v.error_fg_color = TALLY;
        v.selection.bg_fill = MURK;
        v.selection.stroke = Stroke::new(1.0, LIVE);
        v.window_stroke = Stroke::new(1.0, LINE);
        v.menu_corner_radius = CornerRadius::same(8);
        v.window_corner_radius = CornerRadius::same(10);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        v.widgets.inactive.weak_bg_fill = CARD;
        v.widgets.inactive.bg_fill = MURK;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, LINE);
        v.widgets.hovered.weak_bg_fill = MURK;
        v.widgets.hovered.bg_fill = MURK;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, LIVE);
        v.widgets.active.weak_bg_fill = MURK;
        v.widgets.active.bg_fill = LINE;
        v.widgets.active.bg_stroke = Stroke::new(1.0, LIVE);
        v.widgets.open.weak_bg_fill = MURK;
        for widget in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            widget.corner_radius = CornerRadius::same(6);
        }
    });
}
