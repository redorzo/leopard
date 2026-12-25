//! Ferrite — gestionnaire de fichiers macOS ultra-rapide, pensé pour le réseau.

mod app;
mod icons;
mod jobs;
mod location;
mod macos;
mod pane;
mod servers;
mod settings;
mod theme;

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Ferrite")
            .with_app_id("fr.ferrite.app")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([760.0, 440.0])
            .with_drag_and_drop(true)
            // Comme le Finder : le contenu passe sous la barre de titre transparente.
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false),
        ..Default::default()
    };
    eframe::run_native("Ferrite", options, Box::new(|cc| Ok(Box::new(app::FerriteApp::new(cc)))))
}
