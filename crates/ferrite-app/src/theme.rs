//! Apparence proche de macOS : police système, accent bleu, coins arrondis,
//! thème clair/sombre qui suit le système.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke, vec2};
use std::sync::Arc;

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::System);
    install_fonts(ctx);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 5.0);
        s.spacing.button_padding = vec2(8.0, 3.0);
        s.spacing.interact_size.y = 22.0;
        let accent = Color32::from_rgb(10, 110, 230);
        s.visuals.selection.bg_fill = accent;
        s.visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        s.visuals.hyperlink_color = Color32::from_rgb(64, 156, 255);
        for w in [
            &mut s.visuals.widgets.noninteractive,
            &mut s.visuals.widgets.inactive,
            &mut s.visuals.widgets.hovered,
            &mut s.visuals.widgets.active,
            &mut s.visuals.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(6);
        }
        s.visuals.window_corner_radius = CornerRadius::same(12);
        s.visuals.menu_corner_radius = CornerRadius::same(8);
    });
}

/// Police d'interface de macOS (San Francisco) en priorité, si elle est lisible.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for path in ["/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/Helvetica.ttc"] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert("system-ui".to_owned(), Arc::new(FontData::from_owned(bytes)));
            if let Some(f) = fonts.families.get_mut(&FontFamily::Proportional) {
                f.insert(0, "system-ui".to_owned());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
}
