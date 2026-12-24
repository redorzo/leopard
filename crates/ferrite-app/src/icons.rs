//! Icônes vectorielles dessinées au painter : nettes à toutes les tailles,
//! aucune image à charger, coût de rendu négligeable.

use eframe::egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};
use ferrite_core::{Entry, EntryKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileCat {
    Generic,
    Image,
    Video,
    Audio,
    Archive,
    Code,
    Text,
    Pdf,
    App,
    Document,
    DiskImage,
}

pub fn category(e: &Entry) -> FileCat {
    let Some(ext) = e.extension() else { return FileCat::Generic };
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "tif" | "tiff" | "bmp" | "svg" | "raw" | "cr2"
        | "nef" | "arw" | "dng" | "avif" | "psd" => FileCat::Image,
        "mp4" | "mov" | "m4v" | "mkv" | "avi" | "webm" | "hevc" | "mts" => FileCat::Video,
        "mp3" | "m4a" | "aac" | "wav" | "flac" | "aiff" | "ogg" | "opus" | "alac" => FileCat::Audio,
        "zip" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "tar" | "lz4" => FileCat::Archive,
        "rs" | "c" | "h" | "cpp" | "hpp" | "swift" | "m" | "py" | "js" | "ts" | "tsx" | "jsx" | "go" | "java" | "kt"
        | "rb" | "php" | "sh" | "zsh" | "toml" | "json" | "yaml" | "yml" | "xml" | "html" | "css" | "sql" | "lua" => {
            FileCat::Code
        }
        "txt" | "md" | "log" | "csv" | "rtf" | "ini" | "conf" => FileCat::Text,
        "pdf" => FileCat::Pdf,
        "app" | "pkg" => FileCat::App,
        "doc" | "docx" | "pages" | "xls" | "xlsx" | "numbers" | "ppt" | "pptx" | "key" | "odt" | "ods" => {
            FileCat::Document
        }
        "dmg" | "iso" | "img" | "sparsebundle" => FileCat::DiskImage,
        _ => FileCat::Generic,
    }
}

fn cat_color(c: FileCat) -> Color32 {
    match c {
        FileCat::Generic => Color32::from_rgb(142, 142, 147),
        FileCat::Image => Color32::from_rgb(175, 82, 222),
        FileCat::Video => Color32::from_rgb(255, 69, 58),
        FileCat::Audio => Color32::from_rgb(255, 55, 135),
        FileCat::Archive => Color32::from_rgb(172, 142, 104),
        FileCat::Code => Color32::from_rgb(48, 176, 99),
        FileCat::Text => Color32::from_rgb(100, 116, 139),
        FileCat::Pdf => Color32::from_rgb(230, 57, 70),
        FileCat::App => Color32::from_rgb(10, 132, 255),
        FileCat::Document => Color32::from_rgb(0, 122, 255),
        FileCat::DiskImage => Color32::from_rgb(120, 120, 128),
    }
}

/// Libellé « Type » façon Finder.
pub fn kind_label(e: &Entry) -> String {
    match e.kind {
        EntryKind::Dir if e.name.ends_with(".app") => "Application".into(),
        EntryKind::Dir => "Dossier".into(),
        EntryKind::Symlink => "Alias (lien)".into(),
        EntryKind::Other => "Spécial".into(),
        EntryKind::File => {
            let ext = e.extension().unwrap_or_default();
            let base = match category(e) {
                FileCat::Image => "Image",
                FileCat::Video => "Vidéo",
                FileCat::Audio => "Audio",
                FileCat::Archive => "Archive",
                FileCat::Code => "Code source",
                FileCat::Text => "Texte",
                FileCat::Pdf => "Document PDF",
                FileCat::App => "Paquet",
                FileCat::Document => "Document",
                FileCat::DiskImage => "Image disque",
                FileCat::Generic if ext.is_empty() => return "Document".into(),
                FileCat::Generic => "Fichier",
            };
            if ext.is_empty() || matches!(category(e), FileCat::Pdf) {
                base.into()
            } else {
                format!("{base} {}", ext.to_uppercase())
            }
        }
    }
}

pub const FOLDER_BLUE: Color32 = Color32::from_rgb(84, 166, 247);

/// Dossier : corps arrondi + onglet.
pub fn folder(p: &Painter, r: Rect, color: Color32) {
    let w = r.width();
    let h = r.height();
    let top = r.top() + h * 0.18;
    let body = Rect::from_min_max(pos2(r.left(), top + h * 0.08), r.right_bottom() - vec2(0.0, h * 0.06));
    let tab = Rect::from_min_size(pos2(r.left(), top), vec2(w * 0.45, h * 0.2));
    let dark = color.linear_multiply(0.85);
    p.rect_filled(tab, CornerRadius::same(2), dark);
    p.rect_filled(body, CornerRadius::same(2), color);
    // Reflet supérieur.
    let shine = Rect::from_min_size(body.min, vec2(body.width(), body.height() * 0.22));
    p.rect_filled(shine, CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 }, Color32::from_white_alpha(40));
}

/// Page avec coin plié et bandeau de couleur selon le type.
pub fn file(p: &Painter, r: Rect, accent: Color32, dark_mode: bool) {
    let w = r.height() * 0.78;
    let r = Rect::from_center_size(r.center(), vec2(w, r.height() * 0.96));
    let fold = w * 0.32;
    let paper = if dark_mode { Color32::from_gray(225) } else { Color32::from_gray(250) };
    let edge = Color32::from_gray(150);
    let pts: Vec<Pos2> = vec![
        r.left_top(),
        pos2(r.right() - fold, r.top()),
        pos2(r.right(), r.top() + fold),
        r.right_bottom(),
        r.left_bottom(),
    ];
    p.add(Shape::convex_polygon(pts, paper, Stroke::new(0.8, edge)));
    p.add(Shape::convex_polygon(
        vec![pos2(r.right() - fold, r.top()), pos2(r.right() - fold, r.top() + fold), pos2(r.right(), r.top() + fold)],
        Color32::from_gray(200),
        Stroke::new(0.8, edge),
    ));
    let band = Rect::from_min_max(pos2(r.left() + 1.0, r.bottom() - r.height() * 0.32), r.right_bottom() - vec2(1.0, 1.0));
    p.rect_filled(band, CornerRadius::ZERO, accent);
}

pub fn entry(p: &Painter, r: Rect, e: &Entry, dark_mode: bool) {
    match e.kind {
        EntryKind::Dir if e.name.ends_with(".app") => app(p, r),
        EntryKind::Dir => folder(p, r, FOLDER_BLUE),
        EntryKind::Symlink => {
            file(p, r, Color32::from_gray(120), dark_mode);
            arrow_badge(p, r);
        }
        _ => file(p, r, cat_color(category(e)), dark_mode),
    }
}

fn app(p: &Painter, r: Rect) {
    let s = r.height() * 0.9;
    let rr = Rect::from_center_size(r.center(), vec2(s, s));
    p.rect_filled(rr, CornerRadius::same((s * 0.25) as u8), Color32::from_rgb(10, 132, 255));
    p.circle_stroke(rr.center(), s * 0.28, Stroke::new(1.5, Color32::WHITE));
}

fn arrow_badge(p: &Painter, r: Rect) {
    let c = pos2(r.left() + r.height() * 0.3, r.bottom() - r.height() * 0.3);
    p.circle_filled(c, r.height() * 0.22, Color32::WHITE);
    p.line_segment([c + vec2(-2.5, 2.5), c + vec2(2.5, -2.5)], Stroke::new(1.4, Color32::BLACK));
    p.line_segment([c + vec2(2.5, -2.5), c + vec2(-0.5, -2.5)], Stroke::new(1.4, Color32::BLACK));
    p.line_segment([c + vec2(2.5, -2.5), c + vec2(2.5, 0.5)], Stroke::new(1.4, Color32::BLACK));
}

/// Serveur : deux tiroirs empilés avec voyants.
pub fn server(p: &Painter, r: Rect, color: Color32) {
    let h = r.height() * 0.38;
    for i in 0..2 {
        let top = r.top() + r.height() * 0.08 + i as f32 * (h + r.height() * 0.08);
        let unit = Rect::from_min_size(pos2(r.left() + 1.0, top), vec2(r.width() - 2.0, h));
        p.rect_filled(unit, CornerRadius::same(2), color);
        p.circle_filled(pos2(unit.right() - h * 0.5, unit.center().y), h * 0.16, Color32::from_rgb(52, 199, 89));
    }
}

/// Disque : boîtier arrondi avec voyant.
pub fn drive(p: &Painter, r: Rect, color: Color32) {
    let rr = Rect::from_center_size(r.center(), vec2(r.width(), r.height() * 0.6));
    p.rect_filled(rr, CornerRadius::same(3), color);
    p.circle_filled(pos2(rr.right() - 4.0, rr.center().y), 1.6, Color32::from_rgb(52, 199, 89));
}

/// Maison (dossier personnel).
pub fn home(p: &Painter, r: Rect, color: Color32) {
    let c = r.center();
    let s = r.height() * 0.45;
    p.add(Shape::convex_polygon(
        vec![pos2(c.x, c.y - s), pos2(c.x + s, c.y), pos2(c.x - s, c.y)],
        color,
        Stroke::NONE,
    ));
    p.rect_filled(Rect::from_min_max(pos2(c.x - s * 0.7, c.y), pos2(c.x + s * 0.7, c.y + s * 0.9)), CornerRadius::ZERO, color);
}

/// Pastille d'état (vert/orange/gris/rouge).
pub fn status_dot(p: &Painter, center: Pos2, color: Color32) {
    p.circle_filled(center, 3.5, color);
}
