//! Un panneau de fichiers : en-tête (navigation, fil d'Ariane, filtre), liste
//! virtualisée à lignes peintes (seules les lignes visibles sont dessinées,
//! 1 million d'entrées ne coûtent pas plus cher que 30), barre d'état.

use crate::icons;
use crate::location::Location;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, Event, FontId, Key, Rect, RichText, Sense, Stroke, TextEdit, Ui, UiBuilder,
    pos2, vec2,
};
use ferrite_core::util::format_size;
use ferrite_core::{Entry, EntryKind};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const ROW_H: f32 = 22.0;
const HEADER_H: f32 = 22.0;
const STATUS_H: f32 = 22.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Modified,
    Kind,
}

/// Charge utile d'un glisser-déposer interne.
#[derive(Debug, Clone)]
pub struct DragItems {
    pub from: usize,
    pub items: Vec<Location>,
}

/// Ce que le panneau demande à l'application.
#[derive(Debug, Clone)]
pub enum PaneAction {
    Focus,
    Open(Vec<String>),
    Navigate(Location),
    Back,
    Forward,
    Up,
    Refresh,
    QuickLook,
    Copy,
    Cut,
    Paste { mv: bool },
    Delete,
    Rename(String),
    NewFolder,
    TransferToOther { mv: bool },
    Drop { items: Vec<Location>, target: Location, mv: bool },
    Search(String),
    Reveal(String),
    CopyPath,
    Reconnect,
    ToggleHidden,
}

/// Contexte de rendu fourni par l'application.
pub struct PaneCtx<'a> {
    pub idx: usize,
    pub active: bool,
    pub keyboard: bool,
    pub show_hidden: bool,
    pub server_names: &'a [String],
    pub dual: bool,
}

pub struct Pane {
    pub loc: Location,
    pub back: Vec<Location>,
    pub fwd: Vec<Location>,
    pub entries: Vec<Entry>,
    pub view: Vec<usize>,
    pub selected: HashSet<String>,
    pub cursor: Option<usize>,
    anchor: Option<usize>,
    pub filter: String,
    pub sort: SortKey,
    pub asc: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub seq: u64,
    pub load_started: Instant,
    pub load_time: Option<Duration>,
    pub free_space: Option<u64>,
    /// Nom à sélectionner à l'arrivée du prochain listing.
    pub reselect: Option<String>,
    pub focus_filter: bool,
    type_ahead: (String, Instant),
    scroll_to_cursor: bool,
    last_scroll: (f32, f32),
    view_hidden: bool,
}

impl Pane {
    pub fn new(loc: Location) -> Self {
        Pane {
            loc,
            back: Vec::new(),
            fwd: Vec::new(),
            entries: Vec::new(),
            view: Vec::new(),
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            filter: String::new(),
            sort: SortKey::Name,
            asc: true,
            loading: false,
            error: None,
            seq: 0,
            load_started: Instant::now(),
            load_time: None,
            free_space: None,
            reselect: None,
            focus_filter: false,
            type_ahead: (String::new(), Instant::now()),
            scroll_to_cursor: false,
            last_scroll: (0.0, 0.0),
            view_hidden: false,
        }
    }

    /// Change d'emplacement (l'application lance ensuite le listing).
    pub fn go(&mut self, loc: Location) {
        if loc == self.loc {
            return;
        }
        let old = std::mem::replace(&mut self.loc, loc);
        // En remontant, on resélectionne le dossier d'où l'on vient.
        if old.parent().as_ref() == Some(&self.loc) {
            self.reselect = Some(old.name());
        }
        self.back.push(old);
        self.fwd.clear();
        self.reset_for_new_location();
    }

    pub fn go_back(&mut self) -> bool {
        let Some(prev) = self.back.pop() else { return false };
        let cur = std::mem::replace(&mut self.loc, prev);
        self.reselect = Some(cur.name());
        self.fwd.push(cur);
        self.reset_for_new_location();
        true
    }

    pub fn go_forward(&mut self) -> bool {
        let Some(next) = self.fwd.pop() else { return false };
        let cur = std::mem::replace(&mut self.loc, next);
        self.back.push(cur);
        self.reset_for_new_location();
        true
    }

    fn reset_for_new_location(&mut self) {
        self.entries.clear();
        self.view.clear();
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.error = None;
        self.load_time = None;
        if !matches!(self.loc, Location::Search { .. }) {
            self.filter.clear();
        }
        self.last_scroll = (0.0, 0.0);
    }

    /// Nouveau listing reçu.
    pub fn set_entries(&mut self, entries: Vec<Entry>, show_hidden: bool) {
        self.entries = entries;
        self.loading = false;
        self.error = None;
        self.load_time = Some(self.load_started.elapsed());
        let names: HashSet<&str> = self.entries.iter().map(|e| e.name.as_str()).collect();
        self.selected.retain(|n| names.contains(n.as_str()));
        if let Some(name) = self.reselect.take() {
            if names.contains(name.as_str()) {
                self.selected = HashSet::from([name]);
            }
        }
        self.rebuild_view(show_hidden);
        if let Some(name) = self.selected.iter().next().cloned() {
            self.cursor = self.view.iter().position(|&i| self.entries[i].name == name);
            self.scroll_to_cursor = true;
        }
    }

    pub fn rebuild_view(&mut self, show_hidden: bool) {
        self.view_hidden = show_hidden;
        // Un chemin en cours de saisie (« aller au dossier ») ne filtre pas la liste.
        let needle = if self.filter.starts_with('/') || self.filter.starts_with('~') { String::new() } else { self.filter.to_lowercase() };
        let searching = matches!(self.loc, Location::Search { .. });
        let mut view: Vec<usize> = (0..self.entries.len())
            .filter(|&i| {
                let e = &self.entries[i];
                (show_hidden || !e.hidden) && (needle.is_empty() || searching || e.name.to_lowercase().contains(&needle))
            })
            .collect();
        let entries = &self.entries;
        let (sort, asc) = (self.sort, self.asc);
        view.sort_by(|&a, &b| {
            let (ea, eb) = (&entries[a], &entries[b]);
            // Dossiers en premier, comme dans un explorateur pensé pour le travail.
            let dirs = eb.is_dir().cmp(&ea.is_dir());
            if dirs != Ordering::Equal {
                return dirs;
            }
            let ord = match sort {
                SortKey::Name => natural_cmp(&ea.name, &eb.name),
                SortKey::Size => ea.size.cmp(&eb.size).then_with(|| ea.items.cmp(&eb.items)),
                SortKey::Modified => ea.mtime.cmp(&eb.mtime),
                SortKey::Kind => icons::kind_label(ea).cmp(&icons::kind_label(eb)),
            }
            .then_with(|| natural_cmp(&ea.name, &eb.name));
            if asc { ord } else { ord.reverse() }
        });
        self.view = view;
        if let Some(c) = self.cursor {
            if c >= self.view.len() {
                self.cursor = self.view.len().checked_sub(1);
            }
        }
    }

    pub fn selected_names(&self) -> Vec<String> {
        // Dans l'ordre d'affichage.
        self.view.iter().map(|&i| &self.entries[i].name).filter(|n| self.selected.contains(*n)).cloned().collect()
    }

    pub fn selected_entries(&self) -> Vec<&Entry> {
        self.view.iter().map(|&i| &self.entries[i]).filter(|e| self.selected.contains(&e.name)).collect()
    }

    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name == name)
    }

    fn select_only(&mut self, view_idx: usize) {
        if let Some(&i) = self.view.get(view_idx) {
            self.selected = HashSet::from([self.entries[i].name.clone()]);
            self.cursor = Some(view_idx);
            self.anchor = Some(view_idx);
        }
    }

    fn select_range(&mut self, to: usize) {
        let from = self.anchor.unwrap_or(to);
        let (a, b) = if from <= to { (from, to) } else { (to, from) };
        self.selected = (a..=b).filter_map(|v| self.view.get(v)).map(|&i| self.entries[i].name.clone()).collect();
        self.cursor = Some(to);
    }

    fn move_cursor(&mut self, delta: isize, extend: bool) {
        if self.view.is_empty() {
            return;
        }
        let cur = self.cursor.map(|c| c as isize).unwrap_or(if delta > 0 { -1 } else { self.view.len() as isize });
        let next = (cur + delta).clamp(0, self.view.len() as isize - 1) as usize;
        if extend {
            if self.anchor.is_none() {
                self.anchor = self.cursor.or(Some(next));
            }
            self.select_range(next);
        } else {
            self.select_only(next);
        }
        self.scroll_to_cursor = true;
    }

    fn visible_rows(&self) -> isize {
        ((self.last_scroll.1 / ROW_H) as isize - 1).max(1)
    }

    // ------------------------------------------------------------------ rendu

    pub fn ui(&mut self, ui: &mut Ui, pc: &PaneCtx) -> Vec<PaneAction> {
        let mut actions = Vec::new();
        if self.view_hidden != pc.show_hidden {
            self.rebuild_view(pc.show_hidden);
        }
        let full = ui.available_rect_before_wrap();
        let bg = ui.interact(full, ui.scope_id().with(("pane-bg", pc.idx)), Sense::click());
        if bg.clicked() || bg.secondary_clicked() {
            actions.push(PaneAction::Focus);
        }

        // Liseré de focus en double panneau.
        if pc.dual && pc.active {
            ui.painter().rect_stroke(
                full.shrink(1.0),
                CornerRadius::same(4),
                Stroke::new(1.5, ui.visuals().selection.bg_fill.linear_multiply(0.6)),
                egui::StrokeKind::Inside,
            );
        }

        let header_rect = Rect::from_min_size(full.min, vec2(full.width(), 34.0));
        let status_rect = Rect::from_min_max(pos2(full.left(), full.bottom() - STATUS_H), full.right_bottom());
        let list_rect = Rect::from_min_max(pos2(full.left(), header_rect.bottom()), pos2(full.right(), status_rect.top()));

        ui.scope_builder(UiBuilder::new().max_rect(header_rect.shrink2(vec2(6.0, 5.0))), |ui| {
            self.header_ui(ui, pc, &mut actions);
        });
        ui.scope_builder(UiBuilder::new().max_rect(list_rect), |ui| {
            self.list_ui(ui, pc, &mut actions);
        });
        ui.scope_builder(UiBuilder::new().max_rect(status_rect.shrink2(vec2(8.0, 0.0))), |ui| {
            self.status_ui(ui);
        });
        ui.allocate_rect(full, Sense::hover());

        if pc.keyboard {
            self.handle_keys(ui, pc, &mut actions);
        }
        actions
    }

    fn header_ui(&mut self, ui: &mut Ui, pc: &PaneCtx, actions: &mut Vec<PaneAction>) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let nav = |t: &str| egui::Button::new(RichText::new(t).size(17.0)).frame(false).min_size(vec2(24.0, 24.0));
            if ui.add_enabled(!self.back.is_empty(), nav("‹")).on_hover_text("Précédent (⌘[)").clicked() {
                actions.push(PaneAction::Back);
            }
            if ui.add_enabled(!self.fwd.is_empty(), nav("›")).on_hover_text("Suivant (⌘])").clicked() {
                actions.push(PaneAction::Forward);
            }
            if ui.add_enabled(self.loc.parent().is_some(), nav("↑")).on_hover_text("Dossier parent (⌘↑)").clicked() {
                actions.push(PaneAction::Up);
            }
            ui.add_space(6.0);

            // Filtre à droite, fil d'Ariane dans l'espace restant.
            let filter_w = 170.0_f32.min(ui.available_width() * 0.4);
            let crumbs_w = (ui.available_width() - filter_w - 8.0).max(40.0);
            let names = pc.server_names;
            let crumbs = self.loc.breadcrumb(|i| names.get(i).cloned().unwrap_or_else(|| format!("serveur {i}")));
            ui.allocate_ui(vec2(crumbs_w, 22.0), |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt(("crumbs", pc.idx))
                    .stick_to_right(true)
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let n = crumbs.len();
                            for (i, (label, loc)) in crumbs.into_iter().enumerate() {
                                let last = i + 1 == n;
                                let text = if last { RichText::new(label).strong() } else { RichText::new(label).weak() };
                                let resp = ui.add(egui::Button::new(text).frame(false));
                                if resp.clicked() && !last {
                                    actions.push(PaneAction::Navigate(loc.clone()));
                                }
                                // Déposer sur un élément du fil d'Ariane.
                                if loc.is_container() && !last {
                                    if let Some(p) = resp.dnd_release_payload::<DragItems>() {
                                        let mv = ui.input(|i| i.modifiers.command);
                                        actions.push(PaneAction::Drop { items: p.items.clone(), target: loc.clone(), mv });
                                    }
                                }
                                if !last {
                                    ui.label(RichText::new("›").weak());
                                }
                            }
                        });
                    });
            });
            let id = ui.scope_id().with(("filter", pc.idx));
            let resp = ui.add(
                TextEdit::singleline(&mut self.filter)
                    .id(id)
                    .hint_text("Filtrer · Entrée : partout · / : aller à")
                    .desired_width(filter_w),
            );
            if self.focus_filter {
                resp.request_focus();
                self.focus_filter = false;
            }
            if resp.changed() {
                self.rebuild_view(pc.show_hidden);
            }
            if resp.has_focus() || resp.lost_focus() {
                actions.push(PaneAction::Focus);
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !self.filter.trim().is_empty() {
                actions.push(PaneAction::Search(self.filter.trim().to_string()));
            }
            if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                self.filter.clear();
                self.rebuild_view(pc.show_hidden);
                resp.surrender_focus();
            }
        });
    }

    fn column_layout(width: f32) -> (f32, f32, f32, f32) {
        // (nom, taille, date, type) ; on masque des colonnes si c'est étroit.
        let kind = if width > 640.0 { 130.0 } else { 0.0 };
        let date = if width > 420.0 { 150.0 } else { 0.0 };
        let size = 86.0;
        let name = (width - kind - date - size).max(80.0);
        (name, size, date, kind)
    }

    fn list_ui(&mut self, ui: &mut Ui, pc: &PaneCtx, actions: &mut Vec<PaneAction>) {
        let rect = ui.available_rect_before_wrap();
        let (wn, ws, wd, wk) = Self::column_layout(rect.width());
        let dark = ui.visuals().dark_mode;
        let accent = ui.visuals().selection.bg_fill;
        let text_color = ui.visuals().text_color();
        let weak = ui.visuals().weak_text_color();

        // Arrière-plan de la liste : clic dans le vide, menu contextuel, dépôt.
        let bg = ui.interact(rect, ui.scope_id().with(("list-bg", pc.idx)), Sense::click());
        if bg.clicked() {
            self.selected.clear();
            self.cursor = None;
            actions.push(PaneAction::Focus);
        }
        let container = self.loc.is_container();
        bg.context_menu(|ui| {
            if container {
                if ui.button("Nouveau dossier").clicked() {
                    actions.push(PaneAction::NewFolder);
                    ui.close();
                }
                if ui.button("Coller").clicked() {
                    actions.push(PaneAction::Paste { mv: false });
                    ui.close();
                }
            }
            if ui.button("Actualiser").clicked() {
                actions.push(PaneAction::Refresh);
                ui.close();
            }
            if ui.button(if pc.show_hidden { "Masquer les fichiers cachés" } else { "Afficher les fichiers cachés" }).clicked() {
                actions.push(PaneAction::ToggleHidden);
                ui.close();
            }
        });

        // En-têtes de colonnes cliquables (tri).
        let hdr = Rect::from_min_size(rect.min, vec2(rect.width(), HEADER_H));
        ui.painter().line_segment([hdr.left_bottom(), hdr.right_bottom()], Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color));
        let mut x = hdr.left();
        for (key, label, w, right) in [
            (SortKey::Name, "Nom", wn, false),
            (SortKey::Size, "Taille", ws, true),
            (SortKey::Modified, "Modifié le", wd, false),
            (SortKey::Kind, "Type", wk, false),
        ] {
            if w <= 0.0 {
                continue;
            }
            let r = Rect::from_min_size(pos2(x, hdr.top()), vec2(w, HEADER_H));
            let resp = ui.interact(r, ui.scope_id().with(("col", pc.idx, label)), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, CornerRadius::ZERO, ui.visuals().widgets.hovered.weak_bg_fill);
            }
            let arrow = if self.sort == key { if self.asc { " ▲" } else { " ▼" } } else { "" };
            let (pos, align) = if right { (pos2(r.right() - 10.0, r.center().y), Align2::RIGHT_CENTER) } else { (pos2(r.left() + 8.0, r.center().y), Align2::LEFT_CENTER) };
            ui.painter().text(pos, align, format!("{label}{arrow}"), FontId::proportional(11.5), weak);
            if resp.clicked() {
                if self.sort == key {
                    self.asc = !self.asc;
                } else {
                    self.sort = key;
                    self.asc = key == SortKey::Name || key == SortKey::Kind;
                }
                self.rebuild_view(pc.show_hidden);
            }
            x += w;
        }

        let body = Rect::from_min_max(pos2(rect.left(), hdr.bottom()), rect.right_bottom());
        let mut body_ui = ui.new_child(UiBuilder::new().max_rect(body));
        let ui = &mut body_ui;
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

        if self.view.is_empty() {
            let msg = if let Some(err) = &self.error {
                format!("⚠ {err}")
            } else if self.loading {
                "Chargement…".into()
            } else if !self.filter.is_empty() && !matches!(self.loc, Location::Search { .. }) {
                "Aucun élément ne correspond au filtre (Entrée pour chercher partout)".into()
            } else {
                "Dossier vide".into()
            };
            ui.painter().text(body.center() - vec2(0.0, 20.0), Align2::CENTER_CENTER, msg, FontId::proportional(13.0), weak);
            if self.error.is_some() && self.loc.server().is_some() {
                let r = Rect::from_center_size(body.center() + vec2(0.0, 12.0), vec2(120.0, 24.0));
                if ui.put(r, egui::Button::new("Reconnecter")).clicked() {
                    actions.push(PaneAction::Reconnect);
                }
            }
            if let Some(p) = bg.dnd_release_payload::<DragItems>() {
                if container && p.from != pc.idx {
                    let mv = ui.input(|i| i.modifiers.command);
                    actions.push(PaneAction::Drop { items: p.items.clone(), target: self.loc.clone(), mv });
                }
            }
            return;
        }

        let mut scroll = egui::ScrollArea::vertical().id_salt(("list", pc.idx, self.seq)).auto_shrink(false);
        if self.scroll_to_cursor {
            if let Some(c) = self.cursor {
                let (off, h) = self.last_scroll;
                let y = c as f32 * ROW_H;
                if y < off {
                    scroll = scroll.vertical_scroll_offset(y);
                } else if h > 0.0 && y + ROW_H > off + h {
                    scroll = scroll.vertical_scroll_offset(y + ROW_H - h);
                }
            }
            self.scroll_to_cursor = false;
        }

        let n = self.view.len();
        let mut clicked: Option<(usize, egui::Modifiers)> = None;
        let mut double: Option<usize> = None;
        let mut secondary: Option<usize> = None;
        let mut drag_start: Option<usize> = None;
        let mut drop_on: Option<(usize, std::sync::Arc<DragItems>)> = None;
        let mut menu_actions: Vec<PaneAction> = Vec::new();
        let dragging_payload = egui::DragAndDrop::has_payload_of_type::<DragItems>(ui.ctx());

        let out = scroll.show_rows(ui, ROW_H, n, |ui, range| {
            for vi in range {
                let e = &self.entries[self.view[vi]];
                let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click_and_drag());
                let selected = self.selected.contains(&e.name);
                let p = ui.painter();
                if selected {
                    let fill = if pc.active { accent } else { ui.visuals().widgets.inactive.bg_fill };
                    p.rect_filled(row.shrink2(vec2(4.0, 0.0)), CornerRadius::same(4), fill);
                } else if vi % 2 == 1 {
                    p.rect_filled(row, CornerRadius::ZERO, ui.visuals().faint_bg_color);
                }
                if resp.hovered() && !selected {
                    p.rect_filled(row.shrink2(vec2(4.0, 0.0)), CornerRadius::same(4), ui.visuals().widgets.hovered.weak_bg_fill.gamma_multiply(0.5));
                }
                if dragging_payload && e.is_dir() && resp.dnd_hover_payload::<DragItems>().is_some() {
                    p.rect_stroke(row.shrink2(vec2(4.0, 1.0)), CornerRadius::same(4), Stroke::new(2.0, accent), egui::StrokeKind::Inside);
                }
                let fg = if selected && pc.active { Color32::WHITE } else if e.hidden { weak } else { text_color };
                let sub = if selected && pc.active { Color32::from_white_alpha(200) } else { weak };

                let icon = Rect::from_min_size(pos2(row.left() + 10.0, row.top() + 3.0), vec2(16.0, 16.0));
                icons::entry(p, icon, e, dark);
                let name_r = Rect::from_min_max(pos2(icon.right() + 6.0, row.top()), pos2(row.left() + wn - 6.0, row.bottom()));
                p.with_clip_rect(name_r).text(pos2(name_r.left(), row.center().y), Align2::LEFT_CENTER, &e.name, FontId::proportional(13.0), fg);
                let mut x = row.left() + wn;
                let size_txt = match e.kind {
                    EntryKind::Dir => match e.items {
                        Some(1) => "1 élément".to_string(),
                        Some(k) => format!("{k} éléments"),
                        None => "—".into(),
                    },
                    _ => format_size(e.size),
                };
                p.text(pos2(x + ws - 10.0, row.center().y), Align2::RIGHT_CENTER, size_txt, FontId::proportional(12.0), sub);
                x += ws;
                if wd > 0.0 {
                    let r = Rect::from_min_size(pos2(x + 8.0, row.top()), vec2(wd - 10.0, ROW_H));
                    p.with_clip_rect(r).text(pos2(r.left(), row.center().y), Align2::LEFT_CENTER, format_date(e.mtime), FontId::proportional(12.0), sub);
                    x += wd;
                }
                if wk > 0.0 {
                    let r = Rect::from_min_size(pos2(x + 8.0, row.top()), vec2(wk - 10.0, ROW_H));
                    p.with_clip_rect(r).text(pos2(r.left(), row.center().y), Align2::LEFT_CENTER, icons::kind_label(e), FontId::proportional(12.0), sub);
                }

                if resp.double_clicked() {
                    double = Some(vi);
                } else if resp.clicked() {
                    clicked = Some((vi, ui.input(|i| i.modifiers)));
                }
                if resp.secondary_clicked() {
                    secondary = Some(vi);
                }
                if resp.drag_started() {
                    drag_start = Some(vi);
                }
                if e.is_dir() {
                    if let Some(p) = resp.dnd_release_payload::<DragItems>() {
                        drop_on = Some((vi, p));
                    }
                }
                let name = e.name.clone();
                let is_dir = e.is_dir();
                let local = self.loc.is_local();
                resp.context_menu(|ui| {
                    if ui.button("Ouvrir").clicked() {
                        menu_actions.push(PaneAction::Open(vec![]));
                        ui.close();
                    }
                    if !is_dir && ui.button("Coup d'œil (Espace)").clicked() {
                        menu_actions.push(PaneAction::QuickLook);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Copier (⌘C)").clicked() {
                        menu_actions.push(PaneAction::Copy);
                        ui.close();
                    }
                    if pc.dual {
                        if ui.button("Copier vers l'autre panneau (F5)").clicked() {
                            menu_actions.push(PaneAction::TransferToOther { mv: false });
                            ui.close();
                        }
                        if ui.button("Déplacer vers l'autre panneau (F6)").clicked() {
                            menu_actions.push(PaneAction::TransferToOther { mv: true });
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.button("Renommer (F2)").clicked() {
                        menu_actions.push(PaneAction::Rename(name.clone()));
                        ui.close();
                    }
                    if local {
                        if ui.button("Afficher dans le Finder").clicked() {
                            menu_actions.push(PaneAction::Reveal(name.clone()));
                            ui.close();
                        }
                        if ui.button("Copier le chemin").clicked() {
                            menu_actions.push(PaneAction::CopyPath);
                            ui.close();
                        }
                    }
                    ui.separator();
                    let label = if local { "Placer dans la corbeille (⌘⌫)" } else { "Supprimer du serveur (⌘⌫)" };
                    if ui.button(RichText::new(label).color(Color32::from_rgb(255, 69, 58))).clicked() {
                        menu_actions.push(PaneAction::Delete);
                        ui.close();
                    }
                });
            }
        });
        self.last_scroll = (out.state.clamped_offset().y, out.inner_rect.height());

        if let Some((vi, mods)) = clicked {
            actions.push(PaneAction::Focus);
            if mods.command {
                let name = self.entries[self.view[vi]].name.clone();
                if !self.selected.remove(&name) {
                    self.selected.insert(name);
                }
                self.cursor = Some(vi);
                self.anchor = Some(vi);
            } else if mods.shift {
                self.select_range(vi);
            } else {
                self.select_only(vi);
            }
        }
        if let Some(vi) = secondary {
            actions.push(PaneAction::Focus);
            let name = &self.entries[self.view[vi]].name;
            if !self.selected.contains(name) {
                self.select_only(vi);
            }
        }
        if let Some(vi) = double {
            actions.push(PaneAction::Focus);
            self.select_only(vi);
            actions.push(PaneAction::Open(vec![self.entries[self.view[vi]].name.clone()]));
        }
        if let Some(vi) = drag_start {
            let name = &self.entries[self.view[vi]].name;
            if !self.selected.contains(name) {
                self.select_only(vi);
            }
            let items: Vec<Location> = self.selected_names().iter().map(|n| self.loc.child(n)).collect();
            egui::DragAndDrop::set_payload(ui.ctx(), DragItems { from: pc.idx, items });
        }
        for a in menu_actions {
            actions.push(match a {
                PaneAction::Open(_) => PaneAction::Open(self.selected_names()),
                other => other,
            });
        }
        let mv = ui.input(|i| i.modifiers.command);
        if let Some((vi, payload)) = drop_on {
            let target = self.loc.child(&self.entries[self.view[vi]].name);
            if !payload.items.contains(&target) {
                actions.push(PaneAction::Drop { items: payload.items.clone(), target, mv });
            }
        } else if let Some(p) = bg.dnd_release_payload::<DragItems>() {
            if container && p.from != pc.idx {
                actions.push(PaneAction::Drop { items: p.items.clone(), target: self.loc.clone(), mv });
            }
        }
    }

    fn status_ui(&self, ui: &mut Ui) {
        let mut parts = vec![match self.view.len() {
            0 | 1 => format!("{} élément", self.view.len()),
            n => format!("{n} éléments"),
        }];
        let sel = self.selected_entries();
        if !sel.is_empty() {
            let bytes: u64 = sel.iter().map(|e| e.size).sum();
            parts.push(format!("{} sélectionné(s), {}", sel.len(), format_size(bytes)));
        }
        if let Some(t) = self.load_time {
            let ms = t.as_secs_f64() * 1000.0;
            parts.push(if ms < 10.0 { format!("listé en {ms:.1} ms") } else { format!("listé en {ms:.0} ms") });
        }
        if let Some(free) = self.free_space {
            parts.push(format!("{} disponibles", format_size(free)));
        }
        ui.horizontal_centered(|ui| {
            if self.loading {
                ui.add(egui::Spinner::new().size(11.0));
            }
            ui.label(RichText::new(parts.join("  ·  ")).size(11.5).weak());
        });
    }

    // --------------------------------------------------------------- clavier

    fn handle_keys(&mut self, ui: &mut Ui, pc: &PaneCtx, actions: &mut Vec<PaneAction>) {
        let events = ui.input(|i| i.events.clone());
        for ev in events {
            match ev {
                Event::Copy => actions.push(PaneAction::Copy),
                Event::Cut => actions.push(PaneAction::Cut),
                Event::Paste(_) | Event::PasteImage(_) => actions.push(PaneAction::Paste { mv: false }),
                Event::Text(t) => {
                    // Sélection par frappe : « rap » saute à « rapport.pdf ».
                    if t.trim().is_empty() {
                        continue;
                    }
                    if self.type_ahead.1.elapsed() > Duration::from_millis(900) {
                        self.type_ahead.0.clear();
                    }
                    self.type_ahead.0.push_str(&t.to_lowercase());
                    self.type_ahead.1 = Instant::now();
                    let prefix = self.type_ahead.0.clone();
                    if let Some(vi) = self.view.iter().position(|&i| self.entries[i].name.to_lowercase().starts_with(&prefix)) {
                        self.select_only(vi);
                        self.scroll_to_cursor = true;
                    }
                }
                Event::Key { key, pressed: true, modifiers: m, .. } => {
                    let cmd = m.command;
                    match key {
                        Key::ArrowDown if cmd => actions.push(PaneAction::Open(self.selected_names())),
                        Key::ArrowUp if cmd => actions.push(PaneAction::Up),
                        Key::ArrowDown => self.move_cursor(1, m.shift),
                        Key::ArrowUp => self.move_cursor(-1, m.shift),
                        Key::PageDown => self.move_cursor(self.visible_rows(), m.shift),
                        Key::PageUp => self.move_cursor(-self.visible_rows(), m.shift),
                        Key::Home => self.move_cursor(-(self.view.len() as isize), m.shift),
                        Key::End => self.move_cursor(self.view.len() as isize, m.shift),
                        Key::Enter => actions.push(PaneAction::Open(self.selected_names())),
                        Key::Backspace | Key::Delete if cmd => actions.push(PaneAction::Delete),
                        Key::Backspace => actions.push(PaneAction::Up),
                        Key::OpenBracket if cmd => actions.push(PaneAction::Back),
                        Key::CloseBracket if cmd => actions.push(PaneAction::Forward),
                        Key::ArrowLeft if cmd => actions.push(PaneAction::Back),
                        Key::ArrowRight if cmd => actions.push(PaneAction::Forward),
                        Key::Space => actions.push(PaneAction::QuickLook),
                        Key::A if cmd => {
                            self.selected = self.view.iter().map(|&i| self.entries[i].name.clone()).collect();
                        }
                        Key::V if cmd && m.alt => actions.push(PaneAction::Paste { mv: true }),
                        Key::F if cmd => self.focus_filter = true,
                        // « Aller au dossier » : on pré-remplit le chemin courant.
                        Key::G if cmd && m.shift => {
                            self.filter = match &self.loc {
                                Location::Local(p) => format!("{}/", p.display()).replace("//", "/"),
                                _ => "/".into(),
                            };
                            self.focus_filter = true;
                        }
                        Key::N if cmd && m.shift => actions.push(PaneAction::NewFolder),
                        Key::R if cmd => actions.push(PaneAction::Refresh),
                        Key::Period if cmd && m.shift => actions.push(PaneAction::ToggleHidden),
                        Key::F2 => {
                            if let Some(n) = self.selected_names().into_iter().next() {
                                actions.push(PaneAction::Rename(n));
                            }
                        }
                        Key::F5 if pc.dual => actions.push(PaneAction::TransferToOther { mv: false }),
                        Key::F6 if pc.dual => actions.push(PaneAction::TransferToOther { mv: true }),
                        Key::Escape => {
                            if !self.filter.is_empty() {
                                self.filter.clear();
                                self.rebuild_view(pc.show_hidden);
                            } else {
                                self.selected.clear();
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    /// Chemin local d'une entrée (si l'emplacement est local).
    pub fn local_path_of(&self, name: &str) -> Option<PathBuf> {
        match self.loc.child(name) {
            Location::Local(p) => Some(p),
            _ => None,
        }
    }
}

/// Tri « naturel » : fichier2 < fichier10, insensible à la casse.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(ca), Some(cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ai.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    ai.next();
                }
                let mut nb = String::new();
                while let Some(c) = bi.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    bi.next();
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(ca), Some(cb)) => {
                let ord = ca.to_lowercase().cmp(cb.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

pub fn format_date(mtime: Option<i64>) -> String {
    use chrono::{Local, TimeZone};
    let Some(secs) = mtime else { return "—".into() };
    let Some(dt) = Local.timestamp_opt(secs, 0).single() else { return "—".into() };
    let today = Local::now().date_naive();
    let d = dt.date_naive();
    if d == today {
        format!("Aujourd'hui à {}", dt.format("%H:%M"))
    } else if today.pred_opt() == Some(d) {
        format!("Hier à {}", dt.format("%H:%M"))
    } else {
        dt.format("%d/%m/%Y %H:%M").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_sort() {
        let mut v = vec!["fichier10", "Fichier2", "fichier1", "a", "B"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["a", "B", "fichier1", "Fichier2", "fichier10"]);
    }
}
