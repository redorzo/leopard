//! Intégration macOS : barre de titre unifiée comme le Finder, couleur
//! d'accentuation choisie dans Réglages Système, vraies icônes du Finder
//! (NSWorkspace) et libellés « Type » du système.
//!
//! Tous les appels AppKit se font sur le fil principal (celui de l'interface).

use eframe::egui::{self, Color32, ColorImage, TextureHandle, TextureOptions};
use objc2::rc::Retained;
use objc2::{AllocAnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSBitmapFormat, NSBitmapImageRep, NSColor, NSColorSpace, NSCompositingOperation, NSDeviceRGBColorSpace,
    NSGraphicsContext, NSImage, NSTitlebarSeparatorStyle, NSToolbar, NSView, NSWindowTitleVisibility,
    NSWindowToolbarStyle, NSWorkspace,
};
use objc2_foundation::{NSFileManager, NSPoint, NSRect, NSSize, NSString};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Hauteur de la barre d'outils unifiée (boutons de fenêtre centrés dedans).
pub const TOOLBAR_H: f32 = 52.0;

/// Fenêtre façon Finder : contenu sous la barre de titre transparente, titre
/// masqué, et barre d'outils native vide qui place les boutons de fenêtre
/// au milieu d'une barre haute de 52 points.
pub fn setup_window(cc: &eframe::CreationContext<'_>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Ok(handle) = cc.window_handle() else { return };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return };
    // SAFETY : eframe fournit un pointeur NSView valide tant que la fenêtre
    // existe, et nous sommes sur le fil principal.
    let view: &NSView = unsafe { h.ns_view.cast::<NSView>().as_ref() };
    let Some(window) = view.window() else { return };
    let toolbar = NSToolbar::new(mtm);
    window.setToolbar(Some(&toolbar));
    window.setToolbarStyle(NSWindowToolbarStyle::Unified);
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.setTitlebarAppearsTransparent(true);
    window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
}

/// Couleur d'accentuation du système (bleu par défaut).
pub fn accent() -> Color32 {
    static ACCENT: OnceLock<Color32> = OnceLock::new();
    *ACCENT.get_or_init(|| {
        let c = NSColor::controlAccentColor();
        let Some(c) = c.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()) else {
            return Color32::from_rgb(10, 132, 255);
        };
        let f = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Color32::from_rgb(f(c.redComponent()), f(c.greenComponent()), f(c.blueComponent()))
    })
}

// ------------------------------------------------------------------ icônes

/// Ce qui détermine l'icône d'un élément.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum IconKey {
    /// Icône propre à un chemin local (applications, dossiers spéciaux, disques, alias).
    Path(PathBuf),
    /// Icône d'un type de fichier, par extension.
    Ext(String),
    Folder,
    Document,
    App,
    /// Partage réseau (serveur Ferrite).
    Share,
}

/// Cache d'icônes du Finder, converties en textures egui.
///
/// Une icône n'est produite qu'une fois par clé et par taille. Pour ne jamais
/// figer l'interface (un dossier Applications contient des centaines
/// d'icônes différentes), on en produit au plus quelques-unes par image ; les
/// autres arrivent aux images suivantes.
pub struct Icons {
    cache: HashMap<(IconKey, u32), Option<TextureHandle>>,
    budget: usize,
}

impl Default for Icons {
    fn default() -> Self {
        Icons { cache: HashMap::new(), budget: 0 }
    }
}

const PER_FRAME: usize = 24;

impl Icons {
    /// À appeler une fois par image.
    pub fn begin_frame(&mut self) {
        self.budget = PER_FRAME;
    }

    /// Texture de l'icône pour une taille d'affichage en points (`None` tant
    /// qu'elle n'est pas prête ou si le système n'en fournit pas).
    pub fn get(&mut self, ctx: &egui::Context, key: &IconKey, points: f32) -> Option<egui::TextureId> {
        let px = icon_pixels(points, ctx.pixels_per_point());
        if let Some(t) = self.cache.get(&(key.clone(), px)) {
            return t.as_ref().map(TextureHandle::id);
        }
        if self.budget == 0 {
            ctx.request_repaint();
            return None;
        }
        self.budget -= 1;
        let tex = system_icon(key).and_then(|img| render(&img, px)).map(|ci| {
            let opts = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
            ctx.load_texture(format!("icon-{key:?}-{px}"), ci, opts)
        });
        let id = tex.as_ref().map(TextureHandle::id);
        self.cache.insert((key.clone(), px), tex);
        id
    }
}

/// Taille de rendu en pixels : quelques paliers seulement (les représentations
/// de petite taille des icônes macOS sont dessinées à la main, plus nettes).
fn icon_pixels(points: f32, ppp: f32) -> u32 {
    let want = (points * ppp).ceil() as u32;
    [16, 32, 64, 128, 256, 512].into_iter().find(|&s| s >= want).unwrap_or(512)
}

fn system_icon(key: &IconKey) -> Option<Retained<NSImage>> {
    let ws = NSWorkspace::sharedWorkspace();
    #[allow(deprecated)]
    let by_type = |t: &str| ws.iconForFileType(&NSString::from_str(t));
    Some(match key {
        IconKey::Path(p) => match special_icns(p) {
            // Icône du dossier spécial lue dans le système : pas besoin de
            // l'accès au dossier lui-même (Bureau, Documents sont protégés).
            Some(file) => NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(&format!("{CORE_TYPES}/{file}")))?,
            None => ws.iconForFile(&NSString::from_str(p.to_str()?)),
        },
        IconKey::Ext(e) => by_type(e),
        IconKey::Folder => by_type("public.folder"),
        IconKey::Document => by_type("public.data"),
        IconKey::App => by_type("com.apple.application-bundle"),
        IconKey::Share => by_type("public.volume"),
    })
}

const CORE_TYPES: &str = "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources";

/// Fichier d'icône du système pour les dossiers spéciaux.
fn special_icns(path: &Path) -> Option<&'static str> {
    let home = dirs::home_dir()?;
    if path == home || path.parent() == Some(Path::new("/Users")) {
        return Some("HomeFolderIcon.icns");
    }
    if let Ok(rel) = path.strip_prefix(&home) {
        return match rel.to_str()? {
            "Desktop" => Some("DesktopFolderIcon.icns"),
            "Documents" => Some("DocumentsFolderIcon.icns"),
            "Downloads" => Some("DownloadsFolder.icns"),
            "Movies" => Some("MovieFolderIcon.icns"),
            "Music" => Some("MusicFolderIcon.icns"),
            "Pictures" => Some("PicturesFolderIcon.icns"),
            "Public" => Some("PublicFolderIcon.icns"),
            "Library" => Some("LibraryFolderIcon.icns"),
            "Sites" => Some("SitesFolderIcon.icns"),
            "Applications" => Some("ApplicationsFolderIcon.icns"),
            "Developer" => Some("DeveloperFolderIcon.icns"),
            _ => None,
        };
    }
    match path.to_str()? {
        "/Applications" => Some("ApplicationsFolderIcon.icns"),
        "/Applications/Utilities" => Some("UtilitiesFolder.icns"),
        "/Library" => Some("LibraryFolderIcon.icns"),
        "/System" => Some("SystemFolderIcon.icns"),
        "/Users" => Some("UsersFolderIcon.icns"),
        _ => None,
    }
}

/// Dessine une NSImage dans un tampon RVBA (sRVB, alpha prémultiplié).
fn render(image: &NSImage, px: u32) -> Option<ColorImage> {
    let side = px as isize;
    // SAFETY : tampon alloué par AppKit (planes = null), 8 bits × 4 canaux.
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            side,
            side,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            NSBitmapFormat::empty(),
            side * 4,
            32,
        )?
    };
    // Couleurs converties en sRVB, l'espace attendu par egui.
    let rep = rep.bitmapImageRepByRetaggingWithColorSpace(&NSColorSpace::sRGBColorSpace())?;
    let gc = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&gc));
    let r = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(px as f64, px as f64));
    image.drawInRect_fromRect_operation_fraction(r, NSRect::ZERO, NSCompositingOperation::Copy, 1.0);
    gc.flushGraphics();
    NSGraphicsContext::restoreGraphicsState_class();

    let data = rep.bitmapData();
    let stride = rep.bytesPerRow() as usize;
    if data.is_null() || stride < px as usize * 4 {
        return None;
    }
    let mut rgba = Vec::with_capacity(px as usize * px as usize * 4);
    for y in 0..px as usize {
        // SAFETY : `bitmapData` couvre `bytesPerRow × hauteur` octets.
        let row = unsafe { std::slice::from_raw_parts(data.add(y * stride), px as usize * 4) };
        rgba.extend_from_slice(row);
    }
    Some(ColorImage::from_rgba_premultiplied([px as usize, px as usize], &rgba))
}

/// Clé d'icône d'un élément local.
pub fn local_icon_key(path: &Path, is_dir: bool, is_symlink: bool, ext: Option<String>) -> IconKey {
    if is_symlink || (is_dir && (has_own_icon(path))) {
        return IconKey::Path(path.to_path_buf());
    }
    if is_dir {
        return IconKey::Folder;
    }
    match ext {
        Some(e) => IconKey::Ext(e),
        None => IconKey::Document,
    }
}

/// Dossiers dont le Finder affiche une icône particulière.
fn has_own_icon(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.ends_with(".app") || name.ends_with(".bundle") || name.ends_with(".framework") || name.ends_with(".prefPane") {
        return true;
    }
    if path.parent() == Some(Path::new("/Volumes")) || path.parent() == Some(Path::new("/Users")) || path == Path::new("/") {
        return true;
    }
    static SPECIAL: OnceLock<Vec<PathBuf>> = OnceLock::new();
    SPECIAL
        .get_or_init(|| {
            let mut v = vec![PathBuf::from("/Applications"), PathBuf::from("/Applications/Utilities"), PathBuf::from("/Library"), PathBuf::from("/System"), PathBuf::from("/Users")];
            if let Some(h) = dirs::home_dir() {
                for d in ["Desktop", "Documents", "Downloads", "Movies", "Music", "Pictures", "Public", "Library", "Applications", "Sites"] {
                    v.push(h.join(d));
                }
                v.push(h);
            }
            v
        })
        .iter()
        .any(|p| p == path)
}

/// Nom affiché par le Finder pour un dossier particulier : nom traduit
/// (« Téléchargements » pour Downloads) ou application sans « .app ».
pub fn display_name(path: &Path) -> Option<String> {
    if !has_own_icon(path) {
        return None;
    }
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(v) = cache.lock().ok()?.get(path) {
        return Some(v.clone());
    }
    let name = NSFileManager::defaultManager().displayNameAtPath(&NSString::from_str(path.to_str()?)).to_string();
    cache.lock().ok()?.insert(path.to_path_buf(), name.clone());
    Some(name)
}

// ------------------------------------------------------- libellés « Type »

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn UTTypeCreatePreferredIdentifierForTag(tag_class: *const NSString, tag: *const NSString, conforming: *const NSString) -> *mut NSString;
    static kUTTagClassFilenameExtension: *const NSString;
}

/// Libellé du système pour une extension (« Image JPEG », « Film QuickTime »…).
pub fn kind_for_ext(ext: &str) -> Option<String> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(v) = cache.lock().ok()?.get(ext) {
        return v.clone();
    }
    let value = (|| {
        let tag = NSString::from_str(ext);
        // SAFETY : fonction C de CoreServices ; NSString est interchangeable avec
        // CFString, et la valeur rendue (+1) est reprise par `Retained`.
        let uti = unsafe {
            let raw = UTTypeCreatePreferredIdentifierForTag(kUTTagClassFilenameExtension, &*tag, std::ptr::null());
            Retained::from_raw(raw)?
        };
        if uti.to_string().starts_with("dyn.") {
            return None;
        }
        #[allow(deprecated)]
        let desc = NSWorkspace::sharedWorkspace().localizedDescriptionForType(&uti)?;
        let s = desc.to_string();
        (!s.is_empty()).then_some(s)
    })();
    cache.lock().ok()?.insert(ext.to_string(), value.clone());
    value
}

/// Auto-test (compilations de développement) : poste un vrai événement souris
/// dans la file d'événements d'AppKit, routé comme un geste physique.
#[cfg(debug_assertions)]
pub fn post_test_event(frame: &eframe::Frame, kind: u8, x: f64, y: f64) {
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Ok(handle) = frame.window_handle() else { return };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return };
    // SAFETY : voir `setup_window`.
    let view: &NSView = unsafe { h.ns_view.cast::<NSView>().as_ref() };
    let Some(window) = view.window() else { return };
    let height = window.frame().size.height;
    let ty = match kind {
        0 => NSEventType::MouseMoved,
        1 => NSEventType::LeftMouseDown,
        3 => NSEventType::LeftMouseDragged,
        _ => NSEventType::LeftMouseUp,
    };
    let ev = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        ty,
        NSPoint::new(x, height - y),
        NSEventModifierFlags::empty(),
        0.0,
        window.windowNumber(),
        None,
        0,
        1,
        if kind == 0 { 0.0 } else { 1.0 },
    );
    if let Some(ev) = ev {
        NSApplication::sharedApplication(mtm).postEvent_atStart(&ev, false);
    }
}
