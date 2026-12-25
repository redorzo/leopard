//! Apparence du Finder de macOS : couleurs relevées sur le Finder (thèmes
//! clair et sombre), police San Francisco avec ses graisses, couleur
//! d'accentuation du système.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke, Theme, Visuals, vec2,
};
use eframe::epaint::text::{FontTweak, VariationCoords};
use std::sync::Arc;

/// Graisses de San Francisco utilisées par le Finder.
#[derive(Clone, Copy)]
pub enum Weight {
    Regular,
    Semibold,
    Bold,
}

pub fn font(size: f32, w: Weight) -> FontId {
    let family = match w {
        Weight::Regular => FontFamily::Proportional,
        Weight::Semibold => FontFamily::Name("sf-semibold".into()),
        Weight::Bold => FontFamily::Name("sf-bold".into()),
    };
    FontId::new(size, family)
}

/// Couleurs de l'interface pour le thème courant.
#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    /// Fond de la liste.
    pub bg: Color32,
    /// Une ligne sur deux.
    pub stripe: Color32,
    pub sidebar: Color32,
    pub sidebar_sel: Color32,
    pub toolbar: Color32,
    pub sep: Color32,
    pub text: Color32,
    /// Texte secondaire (dates, tailles, types).
    pub text2: Color32,
    /// Texte tertiaire (titres de section, en-têtes).
    pub text3: Color32,
    pub sidebar_icon: Color32,
    pub capsule: Color32,
    pub capsule_stroke: Color32,
    pub capsule_hover: Color32,
    pub capsule_on: Color32,
    pub accent: Color32,
    /// Sélection dans la liste active.
    pub sel: Color32,
    /// Sélection dans une liste qui n'a pas le focus.
    pub sel_inactive: Color32,
    pub hover: Color32,
}

pub fn pal(ctx: &egui::Context) -> Pal {
    let dark = ctx.global_style().visuals.dark_mode;
    let accent = crate::macos::accent();
    if dark {
        Pal {
            dark,
            bg: Color32::from_rgb(32, 32, 32),
            stripe: Color32::from_rgb(42, 42, 42),
            sidebar: Color32::from_rgb(40, 39, 36),
            sidebar_sel: Color32::from_rgb(57, 56, 52),
            toolbar: Color32::from_rgb(40, 39, 37),
            sep: Color32::from_rgb(58, 57, 55),
            text: Color32::from_rgb(235, 235, 235),
            text2: Color32::from_rgb(178, 178, 178),
            text3: Color32::from_rgb(134, 133, 130),
            sidebar_icon: Color32::from_rgb(205, 204, 200),
            capsule: Color32::from_rgb(58, 57, 55),
            capsule_stroke: Color32::from_rgb(72, 71, 68),
            capsule_hover: Color32::from_rgb(74, 73, 70),
            capsule_on: Color32::from_rgb(92, 91, 88),
            accent,
            sel: mix(accent, Color32::BLACK, 0.18),
            sel_inactive: Color32::from_rgb(70, 70, 70),
            hover: Color32::from_white_alpha(10),
        }
    } else {
        Pal {
            dark,
            bg: Color32::WHITE,
            stripe: Color32::from_rgb(244, 245, 245),
            sidebar: Color32::from_rgb(234, 233, 231),
            sidebar_sel: Color32::from_rgb(211, 210, 207),
            toolbar: Color32::from_rgb(247, 246, 245),
            sep: Color32::from_rgb(224, 223, 221),
            text: Color32::from_rgb(28, 28, 30),
            text2: Color32::from_rgb(110, 110, 113),
            text3: Color32::from_rgb(140, 139, 136),
            sidebar_icon: Color32::from_rgb(88, 88, 92),
            capsule: Color32::WHITE,
            capsule_stroke: Color32::from_rgb(218, 217, 214),
            capsule_hover: Color32::from_rgb(240, 239, 237),
            capsule_on: Color32::from_rgb(225, 224, 221),
            accent,
            sel: mix(accent, Color32::BLACK, 0.06),
            sel_inactive: Color32::from_rgb(220, 220, 220),
            hover: Color32::from_black_alpha(8),
        }
    }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

pub fn apply(ctx: &egui::Context) {
    // FERRITE_THEME=light|dark force un thème (utile pour vérifier les deux).
    ctx.set_theme(match std::env::var("FERRITE_THEME").as_deref() {
        Ok("light") => egui::ThemePreference::Light,
        Ok("dark") => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    });
    install_fonts(ctx);
    let accent = crate::macos::accent();
    for theme in [Theme::Dark, Theme::Light] {
        ctx.style_mut_of(theme, |s| {
            let dark = theme == Theme::Dark;
            s.visuals = if dark { Visuals::dark() } else { Visuals::light() };
            let v = &mut s.visuals;
            let (panel, text, faint) = if dark {
                (Color32::from_rgb(40, 39, 37), Color32::from_rgb(235, 235, 235), Color32::from_rgb(42, 42, 42))
            } else {
                (Color32::from_rgb(247, 246, 245), Color32::from_rgb(28, 28, 30), Color32::from_rgb(244, 245, 245))
            };
            v.panel_fill = panel;
            v.window_fill = if dark { Color32::from_rgb(44, 43, 41) } else { Color32::from_rgb(250, 249, 248) };
            v.extreme_bg_color = if dark { Color32::from_rgb(28, 28, 28) } else { Color32::WHITE };
            v.faint_bg_color = faint;
            v.override_text_color = Some(text);
            v.selection.bg_fill = accent;
            v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
            v.hyperlink_color = accent;
            v.window_corner_radius = CornerRadius::same(14);
            v.menu_corner_radius = CornerRadius::same(10);
            v.window_stroke = Stroke::new(1.0, if dark { Color32::from_rgb(70, 69, 66) } else { Color32::from_rgb(210, 209, 206) });
            v.window_shadow = Shadow { offset: [0, 10], blur: 34, spread: 0, color: Color32::from_black_alpha(if dark { 120 } else { 50 }) };
            v.popup_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if dark { 110 } else { 40 }) };
            for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
                w.corner_radius = CornerRadius::same(6);
            }
            if dark {
                v.widgets.inactive.weak_bg_fill = Color32::from_rgb(64, 63, 60);
                v.widgets.inactive.bg_fill = Color32::from_rgb(64, 63, 60);
                v.widgets.hovered.weak_bg_fill = Color32::from_rgb(76, 75, 72);
                v.widgets.hovered.bg_fill = Color32::from_rgb(76, 75, 72);
                v.widgets.active.weak_bg_fill = Color32::from_rgb(90, 89, 86);
                v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(58, 57, 55));
            } else {
                v.widgets.inactive.weak_bg_fill = Color32::WHITE;
                v.widgets.inactive.bg_fill = Color32::WHITE;
                v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(214, 213, 210));
                v.widgets.hovered.weak_bg_fill = Color32::from_rgb(242, 241, 239);
                v.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(200, 199, 196));
                v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(224, 223, 221));
            }
            s.spacing.item_spacing = vec2(8.0, 5.0);
            s.spacing.button_padding = vec2(10.0, 3.0);
            s.spacing.interact_size.y = 22.0;
            s.spacing.menu_margin = egui::Margin::same(6);
            s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(13.0));
            s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(13.0));
            s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(11.0));
            s.text_styles.insert(egui::TextStyle::Heading, font(15.0, Weight::Bold));
        });
    }
}

/// San Francisco (police variable du système) à plusieurs graisses, puis les
/// polices d'egui en secours (symboles, émojis).
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let Some(bytes) = ["/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/Helvetica.ttc"].iter().find_map(|p| std::fs::read(p).ok()) else {
        ctx.set_fonts(fonts);
        return;
    };
    let blob: eframe::epaint::text::Blob = Arc::new(bytes);
    for (name, wght) in [("sf-regular", 400.0), ("sf-semibold", 590.0), ("sf-bold", 700.0)] {
        let tweak = FontTweak { coords: VariationCoords::new([(b"wght", wght)]), ..Default::default() };
        let data = FontData::from_blob(blob.clone(), 0).tweak(tweak);
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
        let mut family = vec![name.to_owned()];
        family.extend(fallback.iter().cloned());
        if name == "sf-regular" {
            fonts.families.insert(FontFamily::Proportional, family);
        } else {
            fonts.families.insert(FontFamily::Name(name.into()), family);
        }
    }
    ctx.set_fonts(fonts);
}
