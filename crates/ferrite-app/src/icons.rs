//! Icônes dessinées au painter : pictogrammes au trait de la barre latérale et
//! de la barre d'outils (dans l'esprit des SF Symbols du Finder), et icônes de
//! secours pour les fichiers quand le système n'en fournit pas.
//!
//! Les vraies icônes de fichiers viennent du système : voir `macos::Icons`.

use eframe::egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2};
use ferrite_core::{Entry, EntryKind};
use std::f32::consts::PI;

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

/// Libellé « Type » du Finder : celui du système quand il le connaît.
pub fn kind_label(e: &Entry) -> String {
    match e.kind {
        EntryKind::Dir if e.name.ends_with(".app") => "Application".into(),
        EntryKind::Dir => "Dossier".into(),
        EntryKind::Symlink => "Alias".into(),
        EntryKind::Other => "Spécial".into(),
        EntryKind::File => {
            let ext = e.extension().unwrap_or_default();
            if !ext.is_empty() {
                if let Some(k) = crate::macos::kind_for_ext(&ext) {
                    return k;
                }
            }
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
                FileCat::Generic => "Document",
            };
            if ext.is_empty() || matches!(category(e), FileCat::Pdf) { base.into() } else { format!("{base} {}", ext.to_uppercase()) }
        }
    }
}

// ---------------------------------------------------- icônes de secours

pub const FOLDER_BLUE: Color32 = Color32::from_rgb(84, 166, 247);

/// Dossier bleu : corps arrondi + onglet.
pub fn folder(p: &Painter, r: Rect, color: Color32) {
    let w = r.width();
    let h = r.height();
    let top = r.top() + h * 0.16;
    let body = Rect::from_min_max(pos2(r.left() + w * 0.04, top + h * 0.1), pos2(r.right() - w * 0.04, r.bottom() - h * 0.1));
    let tab = Rect::from_min_size(pos2(body.left(), top), vec2(w * 0.42, h * 0.2));
    let cr = (h * 0.08).max(1.0) as u8;
    p.rect_filled(tab, CornerRadius::same(cr), color.linear_multiply(0.82));
    p.rect_filled(body, CornerRadius::same(cr), color);
    let front = Rect::from_min_max(pos2(body.left(), body.top() + body.height() * 0.18), body.max);
    p.rect_filled(front, CornerRadius::same(cr), color.gamma_multiply(1.08));
}

/// Page avec coin plié et bandeau de couleur selon le type.
pub fn file(p: &Painter, r: Rect, accent: Color32) {
    let w = r.height() * 0.76;
    let r = Rect::from_center_size(r.center(), vec2(w, r.height() * 0.94));
    let fold = w * 0.3;
    let paper = Color32::from_gray(248);
    let edge = Color32::from_gray(170);
    p.add(Shape::convex_polygon(
        vec![r.left_top(), pos2(r.right() - fold, r.top()), pos2(r.right(), r.top() + fold), r.right_bottom(), r.left_bottom()],
        paper,
        Stroke::new(0.6, edge),
    ));
    p.add(Shape::convex_polygon(
        vec![pos2(r.right() - fold, r.top()), pos2(r.right() - fold, r.top() + fold), pos2(r.right(), r.top() + fold)],
        Color32::from_gray(214),
        Stroke::new(0.6, edge),
    ));
    if accent != Color32::TRANSPARENT {
        let band = Rect::from_min_max(pos2(r.left() + 1.0, r.bottom() - r.height() * 0.28), r.right_bottom() - vec2(1.0, 1.0));
        p.rect_filled(band, CornerRadius::ZERO, accent);
    }
}

/// Icône de secours d'une entrée (fichiers distants avant que le système ne réponde).
pub fn entry(p: &Painter, r: Rect, e: &Entry) {
    match e.kind {
        EntryKind::Dir if e.name.ends_with(".app") => app(p, r),
        EntryKind::Dir => folder(p, r, FOLDER_BLUE),
        _ => file(p, r, cat_color(category(e))),
    }
}

fn app(p: &Painter, r: Rect) {
    let s = r.height() * 0.86;
    let rr = Rect::from_center_size(r.center(), vec2(s, s));
    p.rect_filled(rr, CornerRadius::same((s * 0.24) as u8), Color32::from_rgb(10, 132, 255));
    p.circle_stroke(rr.center(), s * 0.26, Stroke::new((s * 0.08).max(1.0), Color32::WHITE));
}

/// Pastille d'état (vert/orange/gris/rouge).
pub fn status_dot(p: &Painter, center: Pos2, color: Color32) {
    p.circle_filled(center, 3.2, color);
}

// ------------------------------------------------ pictogrammes au trait

/// Pictogrammes de la barre latérale et de la barre d'outils.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Home,
    Desktop,
    Documents,
    Downloads,
    Pictures,
    Movies,
    Music,
    Applications,
    Drive,
    ExternalDrive,
    Server,
    Plus,
    ChevronLeft,
    ChevronRight,
    List,
    Grid,
    Dual,
    Transfers,
    Ellipsis,
    Search,
    Eject,
}

/// Dessine un pictogramme au trait dans `r` (carré conseillé).
pub fn glyph(p: &Painter, r: Rect, g: Glyph, color: Color32) {
    let s = r.width().min(r.height());
    let c = r.center();
    let lw = (s * 0.085).clamp(1.1, 1.8);
    let st = Stroke::new(lw, color);
    let u = s / 16.0; // unité : la grille de 16 points des SF Symbols
    let at = |x: f32, y: f32| pos2(c.x + (x - 8.0) * u, c.y + (y - 8.0) * u);
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(at(x0, y0), at(x1, y1));
    let line = |a: (f32, f32), b: (f32, f32)| p.line_segment([at(a.0, a.1), at(b.0, b.1)], st);
    let poly = |pts: &[(f32, f32)]| p.add(Shape::line(pts.iter().map(|&(x, y)| at(x, y)).collect(), st));
    let round = |r: Rect, cr: f32| p.rect_stroke(r, CornerRadius::same((cr * u) as u8), st, StrokeKind::Middle);
    match g {
        Glyph::Home => {
            poly(&[(1.5, 8.0), (8.0, 2.0), (14.5, 8.0)]);
            poly(&[(3.5, 6.5), (3.5, 14.0), (12.5, 14.0), (12.5, 6.5)]);
            poly(&[(6.6, 14.0), (6.6, 10.0), (9.4, 10.0), (9.4, 14.0)]);
        }
        Glyph::Desktop => {
            round(rect(1.5, 2.5, 14.5, 11.5), 1.5);
            line((1.5, 9.3), (14.5, 9.3));
            line((6.0, 14.0), (10.0, 14.0));
            line((8.0, 11.5), (8.0, 14.0));
        }
        Glyph::Documents => {
            poly(&[(3.5, 1.5), (9.5, 1.5), (12.5, 4.5), (12.5, 14.5), (3.5, 14.5), (3.5, 1.5)]);
            poly(&[(9.5, 1.5), (9.5, 4.5), (12.5, 4.5)]);
            line((5.8, 8.0), (10.2, 8.0));
            line((5.8, 10.5), (10.2, 10.5));
        }
        Glyph::Downloads => {
            p.circle_stroke(at(8.0, 8.0), 6.6 * u, st);
            line((8.0, 4.4), (8.0, 11.0));
            poly(&[(5.2, 8.4), (8.0, 11.2), (10.8, 8.4)]);
        }
        Glyph::Pictures => {
            round(rect(1.5, 3.0, 14.5, 13.0), 1.6);
            poly(&[(2.0, 12.0), (6.0, 8.0), (9.0, 11.0), (11.0, 9.0), (14.0, 12.0)]);
            p.circle_stroke(at(10.8, 6.0), 1.1 * u, st);
        }
        Glyph::Movies => {
            round(rect(2.0, 2.0, 14.0, 14.0), 1.6);
            line((5.0, 2.0), (5.0, 14.0));
            line((11.0, 2.0), (11.0, 14.0));
            line((2.0, 8.0), (5.0, 8.0));
            line((11.0, 8.0), (14.0, 8.0));
            line((2.0, 5.0), (5.0, 5.0));
            line((11.0, 5.0), (14.0, 5.0));
            line((2.0, 11.0), (5.0, 11.0));
            line((11.0, 11.0), (14.0, 11.0));
        }
        Glyph::Music => {
            poly(&[(6.0, 12.0), (6.0, 3.0), (13.0, 1.8), (13.0, 10.8)]);
            p.circle_stroke(at(4.4, 12.4), 1.7 * u, st);
            p.circle_stroke(at(11.4, 11.2), 1.7 * u, st);
        }
        Glyph::Applications => {
            // « A » des Applications.
            poly(&[(3.0, 14.0), (8.0, 2.0), (13.0, 14.0)]);
            line((4.8, 10.0), (11.2, 10.0));
        }
        Glyph::Drive | Glyph::ExternalDrive => {
            round(rect(1.5, 5.0, 14.5, 11.5), 1.8);
            p.circle_filled(at(12.0, 8.25), 0.9 * u, color);
            if g == Glyph::ExternalDrive {
                line((3.6, 8.25), (8.5, 8.25));
            }
        }
        Glyph::Server => {
            round(rect(2.0, 2.0, 14.0, 7.0), 1.4);
            round(rect(2.0, 9.0, 14.0, 14.0), 1.4);
            p.circle_filled(at(11.6, 4.5), 0.85 * u, color);
            p.circle_filled(at(11.6, 11.5), 0.85 * u, color);
        }
        Glyph::Plus => {
            p.circle_stroke(at(8.0, 8.0), 6.6 * u, st);
            line((8.0, 5.0), (8.0, 11.0));
            line((5.0, 8.0), (11.0, 8.0));
        }
        Glyph::ChevronLeft => {
            poly(&[(10.0, 2.5), (5.0, 8.0), (10.0, 13.5)]);
        }
        Glyph::ChevronRight => {
            poly(&[(6.0, 2.5), (11.0, 8.0), (6.0, 13.5)]);
        }
        Glyph::List => {
            for y in [4.0, 8.0, 12.0] {
                p.circle_filled(at(2.6, y), 0.95 * u, color);
                line((5.2, y), (14.0, y));
            }
        }
        Glyph::Grid => {
            round(rect(2.0, 2.0, 7.0, 7.0), 1.2);
            round(rect(9.0, 2.0, 14.0, 7.0), 1.2);
            round(rect(2.0, 9.0, 7.0, 14.0), 1.2);
            round(rect(9.0, 9.0, 14.0, 14.0), 1.2);
        }
        Glyph::Dual => {
            round(rect(1.5, 2.5, 14.5, 13.5), 1.8);
            line((8.0, 2.5), (8.0, 13.5));
        }
        Glyph::Transfers => {
            line((5.5, 2.5), (5.5, 13.0));
            poly(&[(2.8, 5.2), (5.5, 2.5), (8.2, 5.2)]);
            line((10.5, 3.0), (10.5, 13.5));
            poly(&[(7.8, 10.8), (10.5, 13.5), (13.2, 10.8)]);
        }
        Glyph::Ellipsis => {
            for x in [3.5, 8.0, 12.5] {
                p.circle_filled(at(x, 8.0), 1.15 * u, color);
            }
        }
        Glyph::Search => {
            p.circle_stroke(at(6.8, 6.8), 4.6 * u, st);
            line((10.2, 10.2), (14.0, 14.0));
        }
        Glyph::Eject => {
            p.add(Shape::convex_polygon(vec![at(8.0, 3.0), at(13.0, 9.0), at(3.0, 9.0)], color, Stroke::NONE));
            p.rect_filled(rect(3.0, 11.0, 13.0, 13.0), CornerRadius::same(1), color);
        }
    }
}

/// Anneau de progression (bouton Transferts de la barre d'outils).
pub fn progress_ring(p: &Painter, center: Pos2, radius: f32, frac: f32, track: Color32, color: Color32) {
    p.circle_stroke(center, radius, Stroke::new(2.0, track));
    let n = 48;
    let end = frac.clamp(0.0, 1.0) * 2.0 * PI;
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| {
            let a = -PI / 2.0 + end * i as f32 / n as f32;
            pos2(center.x + radius * a.cos(), center.y + radius * a.sin())
        })
        .collect();
    if frac > 0.0 {
        p.add(Shape::line(pts, Stroke::new(2.0, color)));
    }
}
