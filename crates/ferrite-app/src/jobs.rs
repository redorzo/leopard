//! Travaux de transfert affichés dans le panneau du bas.

use crate::location::Location;
use eframe::egui::{self, Color32, RichText, Ui};
use ferrite_core::util::{format_duration, format_rate, format_size};
use ferrite_core::{Phase, Progress};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;

/// Action à mener quand un travail se termine avec succès.
#[derive(Debug, Clone)]
pub enum After {
    Open(PathBuf),
    QuickLook(PathBuf),
}

pub struct Job {
    pub id: u64,
    pub title: String,
    pub progress: Arc<Progress>,
    pub started: Instant,
    pub finished: Option<Instant>,
    /// Débit lissé (moyenne glissante exponentielle), octets/s.
    pub rate: f64,
    sample: (Instant, u64),
    /// Emplacements à rafraîchir à la fin.
    pub refresh: Vec<Location>,
    pub after: Option<After>,
    pub show_errors: bool,
}

impl Job {
    pub fn new(id: u64, title: String, progress: Arc<Progress>, refresh: Vec<Location>, after: Option<After>) -> Self {
        Job {
            id,
            title,
            progress,
            started: Instant::now(),
            finished: None,
            rate: 0.0,
            sample: (Instant::now(), 0),
            refresh,
            after,
            show_errors: false,
        }
    }

    pub fn running(&self) -> bool {
        self.finished.is_none()
    }

    /// Met à jour le débit ; renvoie `true` à l'instant où le travail se termine.
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.sample.0).as_secs_f64();
        if dt >= 0.25 {
            let done = self.progress.done_bytes.load(Relaxed);
            let inst = done.saturating_sub(self.sample.1) as f64 / dt;
            self.rate = if self.rate == 0.0 { inst } else { self.rate * 0.75 + inst * 0.25 };
            self.sample = (now, done);
        }
        if self.finished.is_none() && self.progress.is_finished() {
            self.finished = Some(now);
            return true;
        }
        false
    }

    fn average_rate(&self) -> f64 {
        let end = self.finished.unwrap_or_else(Instant::now);
        let secs = end.duration_since(self.started).as_secs_f64().max(1e-3);
        self.progress.done_bytes.load(Relaxed) as f64 / secs
    }

    pub fn ui(&mut self, ui: &mut Ui) -> JobUiAction {
        let mut action = JobUiAction::None;
        let p = self.progress.clone();
        let done = p.done_bytes.load(Relaxed);
        let total = p.total_bytes.load(Relaxed);
        let files = (p.done_files.load(Relaxed), p.total_files.load(Relaxed));
        let skipped = p.skipped_files.load(Relaxed);
        let errors = p.error_count();
        let phase = p.phase();
        let frac = if total > 0 { done as f32 / total as f32 } else if phase == Phase::Done { 1.0 } else { 0.0 };

        ui.horizontal(|ui| {
            // Pastille d'état dessinée (les symboles Unicode manquent dans SF Pro).
            let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
            let (c, p) = (r.center(), ui.painter());
            let white = egui::Stroke::new(1.6, Color32::WHITE);
            match phase {
                Phase::Done => {
                    p.circle_filled(c, 7.5, Color32::from_rgb(52, 199, 89));
                    p.line_segment([c + egui::vec2(-3.4, 0.2), c + egui::vec2(-1.0, 2.6)], white);
                    p.line_segment([c + egui::vec2(-1.0, 2.6), c + egui::vec2(3.6, -2.4)], white);
                }
                Phase::Failed => {
                    p.circle_filled(c, 7.5, Color32::from_rgb(255, 159, 10));
                    p.line_segment([c + egui::vec2(0.0, -3.6), c + egui::vec2(0.0, 1.0)], white);
                    p.circle_filled(c + egui::vec2(0.0, 3.4), 1.0, Color32::WHITE);
                }
                Phase::Cancelled => {
                    p.circle_filled(c, 7.5, Color32::from_gray(140));
                    p.rect_filled(egui::Rect::from_center_size(c, egui::vec2(5.0, 5.0)), 1.0, Color32::WHITE);
                }
                _ => egui::Spinner::new().size(14.0).paint_at(ui, r),
            }
            ui.label(RichText::new(&self.title).font(crate::theme::font(13.0, crate::theme::Weight::Semibold)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.running() {
                    if ui.small_button("Annuler").clicked() {
                        self.progress.cancel();
                    }
                } else {
                    // Bouton rond « × », comme dans les fenêtres de progression de macOS.
                    let (r, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
                    let resp = resp.on_hover_text("Retirer de la liste");
                    let p = ui.painter();
                    let fg = ui.visuals().weak_text_color();
                    if resp.hovered() {
                        p.circle_filled(r.center(), 9.0, ui.visuals().widgets.hovered.weak_bg_fill);
                    }
                    let (c, s) = (r.center(), egui::Stroke::new(1.4, fg));
                    p.line_segment([c + egui::vec2(-3.5, -3.5), c + egui::vec2(3.5, 3.5)], s);
                    p.line_segment([c + egui::vec2(3.5, -3.5), c + egui::vec2(-3.5, 3.5)], s);
                    if resp.clicked() {
                        action = JobUiAction::Remove;
                    }
                }
                if errors > 0 {
                    let label = format!("{errors} erreur(s)");
                    if ui.link(RichText::new(label).color(Color32::from_rgb(255, 159, 10))).clicked() {
                        self.show_errors = !self.show_errors;
                    }
                }
            });
        });

        let bar_text = match phase {
            Phase::Scanning => "Analyse…".to_string(),
            _ => format!("{:.0} %  —  {} / {}", frac * 100.0, format_size(done), format_size(total)),
        };
        ui.add(egui::ProgressBar::new(frac.clamp(0.0, 1.0)).text(bar_text).desired_height(14.0).animate(self.running() && phase == Phase::Scanning));

        let mut parts = Vec::new();
        if self.running() {
            parts.push(format_rate(self.rate));
            if self.rate > 1.0 && total > done {
                parts.push(format!("reste {}", format_duration((total - done) as f64 / self.rate)));
            }
        } else {
            let secs = self.finished.unwrap().duration_since(self.started).as_secs_f64();
            if skipped > 0 && skipped >= files.0 {
                // Rien n'a circulé : un débit n'aurait aucun sens.
                parts.push(format!("déjà à jour (vérifié en {})", format_duration(secs)));
            } else {
                parts.push(format!("terminé en {} ({} en moyenne)", format_duration(secs), format_rate(self.average_rate())));
            }
        }
        parts.push(format!("{}/{} {}", files.0, files.1, if files.1 > 1 { "fichiers" } else { "fichier" }));
        if skipped > 0 {
            parts.push(if skipped > 1 { format!("{skipped} identiques ignorés") } else { "1 identique ignoré".into() });
        }
        if self.running() {
            let cur = p.current();
            if !cur.is_empty() {
                parts.push(cur);
            }
        }
        ui.label(RichText::new(parts.join("  ·  ")).small().weak());

        if self.show_errors {
            egui::ScrollArea::vertical().id_salt(("errors", self.id)).max_height(120.0).show(ui, |ui| {
                for e in p.errors().iter().take(200) {
                    ui.label(RichText::new(e).small().color(Color32::from_rgb(255, 159, 10)));
                }
            });
        }
        action
    }
}

pub enum JobUiAction {
    None,
    Remove,
}
