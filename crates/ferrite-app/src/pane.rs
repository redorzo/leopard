//! Un panneau de fichiers façon Finder : présentation en liste (Nom, Date de
//! modification, Taille, Type) ou par icônes, barre du chemin et barre d'état.
//! Seuls les éléments visibles sont dessinés : un million d'entrées ne coûtent
//! pas plus cher que trente.

use crate::icons;
use crate::location::Location;
use crate::macos::{self, IconKey, Icons};
use crate::settings::ViewMode;
use crate::theme::{self, Pal, Weight};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Event, FontId, Key, Rect, RichText, Sense, Stroke, TextFormat, Ui,
    UiBuilder, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};
use ferrite_core::{Entry, EntryKind};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const ROW_H: f32 = 20.0;
const HEADER_H: f32 = 26.0;
const PATHBAR_H: f32 = 24.0;
const STATUS_H: f32 = 22.0;
/// Retrait des noms dans la liste (place de l'icône).
const NAME_X: f32 = 38.0;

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
    pub view: ViewMode,
    pub icon_size: f32,
    pub pal: Pal,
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
    /// Demande de focus du champ de recherche (⌘F), lue par la barre d'outils.
    pub focus_filter: bool,
    type_ahead: (String, Instant),
    scroll_to_cursor: bool,
    /// (décalage, hauteur visible) du défilement à l'image précédente.
    last_scroll: (f32, f32),
    view_hidden: bool,
    /// Colonnes de la présentation par icônes à l'image précédente.
    grid_cols: usize,
    mode: ViewMode,
}

/// Événements d'une image, appliqués après le dessin (le dessin n'emprunte
/// la liste qu'en lecture).
#[derive(Default)]
struct Hits {
    clicked: Option<(usize, egui::Modifiers)>,
    double: Option<usize>,
    secondary: Option<usize>,
    drag_start: Option<usize>,
    drop_on: Option<(usize, Arc<DragItems>)>,
    menu: Vec<PaneAction>,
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
            grid_cols: 1,
            mode: ViewMode::List,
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
        let kinds: Vec<String> = if sort == SortKey::Kind { entries.iter().map(icons::kind_label).collect() } else { Vec::new() };
        view.sort_by(|&a, &b| {
            let (ea, eb) = (&entries[a], &entries[b]);
            // Dossiers en premier, comme l'option « Garder les dossiers en haut » du Finder.
            let dirs = eb.is_dir().cmp(&ea.is_dir());
            if dirs != Ordering::Equal {
                return dirs;
            }
            let ord = match sort {
                SortKey::Name => natural_cmp(&ea.name, &eb.name),
                SortKey::Size => ea.size.cmp(&eb.size).then_with(|| ea.items.cmp(&eb.items)),
                SortKey::Modified => ea.mtime.cmp(&eb.mtime),
                SortKey::Kind => kinds[a].cmp(&kinds[b]),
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

    /// Icône d'un élément : celle du Finder pour un chemin local, celle du
    /// type de fichier pour un élément distant.
    fn icon_key(&self, e: &Entry) -> IconKey {
        if matches!(self.loc, Location::ServerHome { .. }) {
            return IconKey::Share;
        }
        match self.loc.child(&e.name) {
            Location::Local(p) => macos::local_icon_key(&p, e.is_dir(), e.kind == EntryKind::Symlink, e.extension()),
            _ => match e.kind {
                EntryKind::Dir if e.name.ends_with(".app") => IconKey::App,
                EntryKind::Dir => IconKey::Folder,
                _ => e.extension().map(IconKey::Ext).unwrap_or(IconKey::Document),
            },
        }
    }

    /// Nom affiché : nom traduit des dossiers spéciaux, applications sans « .app ».
    fn display_name<'e>(&self, e: &'e Entry) -> std::borrow::Cow<'e, str> {
        if e.is_dir() {
            if let Location::Local(p) = self.loc.child(&e.name) {
                if let Some(n) = macos::display_name(&p) {
                    return n.into();
                }
            }
        }
        e.name.as_str().into()
    }

    // ------------------------------------------------------------------ rendu

    pub fn ui(&mut self, ui: &mut Ui, pc: &PaneCtx, icons: &mut Icons) -> Vec<PaneAction> {
        let mut actions = Vec::new();
        if self.view_hidden != pc.show_hidden {
            self.rebuild_view(pc.show_hidden);
        }
        if self.mode != pc.view {
            self.mode = pc.view;
            self.scroll_to_cursor = true;
        }
        let full = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full, CornerRadius::ZERO, pc.pal.bg);

        let status = Rect::from_min_max(pos2(full.left(), full.bottom() - STATUS_H), full.right_bottom());
        let pathbar = Rect::from_min_max(pos2(full.left(), status.top() - PATHBAR_H), pos2(full.right(), status.top()));
        let body = Rect::from_min_max(full.min, pos2(full.right(), pathbar.top()));

        ui.scope_builder(UiBuilder::new().max_rect(body).id_salt("body"), |ui| match pc.view {
            ViewMode::List => self.list_ui(ui, pc, icons, &mut actions),
            ViewMode::Icons => self.grid_ui(ui, pc, icons, &mut actions),
        });
        ui.scope_builder(UiBuilder::new().max_rect(pathbar).id_salt("pathbar"), |ui| self.path_bar_ui(ui, pc, icons, &mut actions));
        ui.scope_builder(UiBuilder::new().max_rect(status).id_salt("status"), |ui| self.status_ui(ui, pc));
        ui.allocate_rect(full, Sense::hover());

        if pc.keyboard {
            self.handle_keys(ui, pc, &mut actions);
        }
        actions
    }

    /// Fond de la zone des éléments : clic dans le vide, menu, dépôt.
    fn background(&mut self, ui: &mut Ui, rect: Rect, pc: &PaneCtx, actions: &mut Vec<PaneAction>) -> egui::Response {
        let bg = ui.interact(rect, ui.scope_id().with(("items-bg", pc.idx)), Sense::click());
        if bg.clicked() {
            self.selected.clear();
            self.cursor = None;
            actions.push(PaneAction::Focus);
        }
        if bg.secondary_clicked() {
            actions.push(PaneAction::Focus);
        }
        let container = self.loc.is_container();
        bg.context_menu(|ui| {
            if container {
                if ui.button("Nouveau dossier").clicked() {
                    actions.push(PaneAction::NewFolder);
                    ui.close();
                }
                if ui.button("Coller l'élément").clicked() {
                    actions.push(PaneAction::Paste { mv: false });
                    ui.close();
                }
                ui.separator();
            }
            if ui.button("Actualiser").clicked() {
                actions.push(PaneAction::Refresh);
                ui.close();
            }
            if ui.button(if pc.show_hidden { "Masquer les fichiers invisibles" } else { "Afficher les fichiers invisibles" }).clicked() {
                actions.push(PaneAction::ToggleHidden);
                ui.close();
            }
        });
        bg
    }

    /// Message centré (chargement, erreur) quand il n'y a rien à afficher.
    fn empty_state(&self, ui: &mut Ui, body: Rect, pc: &PaneCtx, actions: &mut Vec<PaneAction>) {
        let msg = if let Some(err) = &self.error {
            Some(err.clone())
        } else if self.loading && self.load_started.elapsed() > Duration::from_millis(150) {
            Some("Chargement…".into())
        } else if !self.filter.is_empty() && !matches!(self.loc, Location::Search { .. }) {
            Some("Aucun résultat dans ce dossier. Entrée pour chercher dans les sous-dossiers.".into())
        } else {
            None
        };
        if let Some(msg) = msg {
            let galley = ui.painter().layout(msg, FontId::proportional(13.0), pc.pal.text3, (body.width() - 40.0).max(80.0));
            let pos = body.center() - vec2(galley.size().x / 2.0, 30.0);
            ui.painter().galley(pos, galley, pc.pal.text3);
        }
        if self.loading {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        if self.error.is_some() && self.loc.server().is_some() {
            let r = Rect::from_center_size(body.center() + vec2(0.0, 6.0), vec2(120.0, 24.0));
            if ui.put(r, egui::Button::new("Reconnecter")).clicked() {
                actions.push(PaneAction::Reconnect);
            }
        }
    }

    fn column_layout(width: f32) -> [f32; 4] {
        // (nom, date, taille, type) ; des colonnes disparaissent si c'est étroit.
        let kind = if width > 760.0 { 160.0 } else if width > 540.0 { 112.0 } else { 0.0 };
        let date = if width > 700.0 { 176.0 } else if width > 420.0 { 150.0 } else { 0.0 };
        let size = if width > 300.0 { 84.0 } else { 0.0 };
        let name = (width - kind - date - size).max(110.0);
        [name, date, size, kind]
    }

    fn list_ui(&mut self, ui: &mut Ui, pc: &PaneCtx, icons: &mut Icons, actions: &mut Vec<PaneAction>) {
        let pal = pc.pal;
        let rect = ui.available_rect_before_wrap();
        let [wn, wd, ws, wk] = Self::column_layout(rect.width());
        let bg = self.background(ui, rect, pc, actions);

        // En-têtes de colonnes (clic : tri ; colonne triée en gras avec chevron).
        let hdr = Rect::from_min_size(rect.min, vec2(rect.width(), HEADER_H));
        let painter = ui.painter().clone();
        painter.line_segment([hdr.left_bottom() + vec2(0.0, -0.5), hdr.right_bottom() + vec2(0.0, -0.5)], Stroke::new(1.0, pal.sep));
        let mut x = hdr.left();
        for (i, (key, label, w)) in [
            (SortKey::Name, "Nom", wn),
            (SortKey::Modified, "Date de modification", wd),
            (SortKey::Size, "Taille", ws),
            (SortKey::Kind, "Type", wk),
        ]
        .into_iter()
        .enumerate()
        {
            if w <= 0.0 {
                continue;
            }
            let r = Rect::from_min_size(pos2(x, hdr.top()), vec2(w, HEADER_H));
            let resp = ui.interact(r, ui.scope_id().with(("col", pc.idx, i)), Sense::click());
            let sorted = self.sort == key;
            if i > 0 {
                painter.line_segment([pos2(r.left() + 0.5, r.top() + 7.0), pos2(r.left() + 0.5, r.bottom() - 7.0)], Stroke::new(1.0, pal.sep));
            }
            let tx = if i == 0 { r.left() + NAME_X } else { r.left() + 8.0 };
            let (font, color) = if sorted { (theme::font(12.0, Weight::Bold), pal.text) } else { (theme::font(12.0, Weight::Regular), pal.text3) };
            painter.with_clip_rect(r.shrink2(vec2(2.0, 0.0))).text(pos2(tx, r.center().y), Align2::LEFT_CENTER, label, font, color);
            if sorted {
                let c = pos2(r.right() - 13.0, r.center().y);
                let d = if self.asc { -1.0 } else { 1.0 };
                painter.add(egui::Shape::line(
                    vec![c + vec2(-3.5, -1.8 * d), c + vec2(0.0, 1.8 * d), c + vec2(3.5, -1.8 * d)],
                    Stroke::new(1.3, pal.text2),
                ));
            }
            if resp.clicked() {
                if sorted {
                    self.asc = !self.asc;
                } else {
                    self.sort = key;
                    self.asc = matches!(key, SortKey::Name | SortKey::Kind);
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
            stripes(&painter, body, 0, 0.0, pal);
            self.empty_state(ui, body, pc, actions);
            self.drop_on_background(ui, &bg, pc, actions);
            return;
        }

        let mut scroll = egui::ScrollArea::vertical().id_salt(("list", pc.idx, self.seq)).auto_shrink(false);
        if self.scroll_to_cursor {
            if let Some(c) = self.cursor {
                scroll = self.scroll_into_view(scroll, c as f32 * ROW_H, ROW_H);
            }
            self.scroll_to_cursor = false;
        }

        let n = self.view.len();
        let mut hits = Hits::default();
        let dragging = egui::DragAndDrop::has_payload_of_type::<DragItems>(ui.ctx());
        let ctx = ui.ctx().clone();
        let out = scroll.show_rows(ui, ROW_H, n, |ui, range| {
            for vi in range {
                let e = &self.entries[self.view[vi]];
                let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click_and_drag());
                let selected = self.selected.contains(&e.name);
                let p = ui.painter();
                if vi % 2 == 1 {
                    p.rect_filled(row, CornerRadius::ZERO, pal.stripe);
                }
                if selected {
                    p.rect_filled(row.shrink2(vec2(6.0, 0.0)), CornerRadius::same(5), if pc.active { pal.sel } else { pal.sel_inactive });
                }
                if dragging && e.is_dir() && resp.dnd_hover_payload::<DragItems>().is_some() {
                    p.rect_stroke(row.shrink2(vec2(6.0, 1.0)), CornerRadius::same(5), Stroke::new(2.0, pal.accent), egui::StrokeKind::Inside);
                }
                let on_accent = selected && pc.active;
                let fg = if on_accent { Color32::WHITE } else if e.hidden { pal.text3 } else { pal.text };
                let sub = if on_accent { Color32::from_white_alpha(225) } else { pal.text2 };

                let icon = Rect::from_center_size(pos2(row.left() + NAME_X - 13.0, row.center().y), vec2(16.0, 16.0));
                paint_icon(p, &ctx, icons, &self.icon_key(e), icon, e, e.hidden);
                let name_w = wn - NAME_X - 8.0;
                let name = elide_middle(p, &self.display_name(e), &FontId::proportional(13.0), name_w);
                p.text(pos2(row.left() + NAME_X, row.center().y), Align2::LEFT_CENTER, name, FontId::proportional(13.0), fg);
                let mut x = row.left() + wn;
                if wd > 0.0 {
                    let r = Rect::from_min_size(pos2(x + 8.0, row.top()), vec2(wd - 12.0, ROW_H));
                    p.with_clip_rect(r).text(pos2(r.left(), row.center().y), Align2::LEFT_CENTER, format_date(e.mtime), FontId::proportional(13.0), sub);
                    x += wd;
                }
                if ws > 0.0 {
                    p.text(pos2(x + ws - 12.0, row.center().y), Align2::RIGHT_CENTER, size_label(e), FontId::proportional(13.0), sub);
                    x += ws;
                }
                if wk > 0.0 {
                    let r = Rect::from_min_size(pos2(x + 8.0, row.top()), vec2(wk - 12.0, ROW_H));
                    let kind = elide_end(p, &icons::kind_label(e), &FontId::proportional(13.0), r.width());
                    p.text(pos2(r.left(), row.center().y), Align2::LEFT_CENTER, kind, FontId::proportional(13.0), sub);
                }
                self.collect_hits(ui, &resp, vi, e, pc, &mut hits);
            }
        });
        let (off, h) = (out.state.clamped_offset().y, out.inner_rect.height());
        self.last_scroll = (off, h);
        // Lignes alternées jusqu'en bas, comme le Finder.
        let content_bottom = body.top() + n as f32 * ROW_H - off;
        if content_bottom < body.bottom() {
            stripes(&painter, Rect::from_min_max(pos2(body.left(), content_bottom.max(body.top())), body.right_bottom()), n, 0.0, pal);
        }
        self.apply_hits(ui, hits, pc, actions);
        self.drop_on_background(ui, &bg, pc, actions);
    }

    fn grid_ui(&mut self, ui: &mut Ui, pc: &PaneCtx, icons: &mut Icons, actions: &mut Vec<PaneAction>) {
        let pal = pc.pal;
        let rect = ui.available_rect_before_wrap();
        let bg = self.background(ui, rect, pc, actions);
        let body = rect.shrink2(vec2(0.0, 6.0));
        let mut body_ui = ui.new_child(UiBuilder::new().max_rect(body));
        let ui = &mut body_ui;
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        if self.view.is_empty() {
            self.empty_state(ui, body, pc, actions);
            self.drop_on_background(ui, &bg, pc, actions);
            return;
        }

        let isz = pc.icon_size;
        let cell_w = (isz + 44.0).max(100.0);
        let cell_h = isz + 48.0;
        let cols = ((body.width() - 24.0) / cell_w).floor().max(1.0) as usize;
        self.grid_cols = cols;
        let n = self.view.len();
        let rows = n.div_ceil(cols);
        let mut scroll = egui::ScrollArea::vertical().id_salt(("grid", pc.idx, self.seq)).auto_shrink(false);
        if self.scroll_to_cursor {
            if let Some(c) = self.cursor {
                scroll = self.scroll_into_view(scroll, (c / cols) as f32 * cell_h, cell_h);
            }
            self.scroll_to_cursor = false;
        }
        let mut hits = Hits::default();
        let dragging = egui::DragAndDrop::has_payload_of_type::<DragItems>(ui.ctx());
        let ctx = ui.ctx().clone();
        let out = scroll.show_rows(ui, cell_h, rows, |ui, range| {
            for r in range {
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), cell_h), Sense::hover());
                let left = row.left() + (row.width() - cols as f32 * cell_w) / 2.0;
                for c in 0..cols {
                    let vi = r * cols + c;
                    if vi >= n {
                        break;
                    }
                    let e = &self.entries[self.view[vi]];
                    let cell = Rect::from_min_size(pos2(left + c as f32 * cell_w, row.top()), vec2(cell_w, cell_h));
                    let icon = Rect::from_center_size(pos2(cell.center().x, cell.top() + 6.0 + isz / 2.0), vec2(isz, isz));
                    // Zone cliquable : l'icône et le nom, pas les marges.
                    let hit = icon.expand(4.0).union(Rect::from_center_size(pos2(cell.center().x, icon.bottom() + 18.0), vec2(cell_w - 8.0, 32.0)));
                    let resp = ui.interact(hit, ui.scope_id().with(("cell", vi)), Sense::click_and_drag());
                    let selected = self.selected.contains(&e.name);
                    let p = ui.painter();
                    if selected {
                        let fill = if pal.dark { Color32::from_white_alpha(28) } else { Color32::from_black_alpha(22) };
                        p.rect_filled(icon.expand(5.0), CornerRadius::same(7), fill);
                    }
                    if dragging && e.is_dir() && resp.dnd_hover_payload::<DragItems>().is_some() {
                        p.rect_stroke(icon.expand(5.0), CornerRadius::same(7), Stroke::new(2.0, pal.accent), egui::StrokeKind::Inside);
                    }
                    paint_icon(p, &ctx, icons, &self.icon_key(e), icon, e, e.hidden);

                    // Nom sur deux lignes au plus, centré ; pastille d'accent si sélectionné.
                    let on_accent = selected && pc.active;
                    let color = if on_accent { Color32::WHITE } else if e.hidden { pal.text3 } else { pal.text };
                    let mut job = LayoutJob::single_section(self.display_name(e).into_owned(), TextFormat::simple(FontId::proportional(12.0), color));
                    job.wrap = TextWrapping { max_width: cell_w - 10.0, max_rows: 2, break_anywhere: false, overflow_character: Some('…') };
                    job.halign = Align::Center;
                    let galley = p.layout_job(job);
                    let pos = pos2(cell.center().x, icon.bottom() + 8.0);
                    if selected {
                        let pill = galley.rect.translate(pos.to_vec2()).expand2(vec2(4.0, 1.0));
                        p.rect_filled(pill, CornerRadius::same(4), if pc.active { pal.sel } else { pal.sel_inactive });
                    }
                    p.galley(pos, galley, color);
                    self.collect_hits(ui, &resp, vi, e, pc, &mut hits);
                }
            }
        });
        self.last_scroll = (out.state.clamped_offset().y, out.inner_rect.height());
        self.apply_hits(ui, hits, pc, actions);
        self.drop_on_background(ui, &bg, pc, actions);
    }

    fn scroll_into_view(&self, scroll: egui::ScrollArea, y: f32, h: f32) -> egui::ScrollArea {
        let (off, visible) = self.last_scroll;
        if y < off {
            scroll.vertical_scroll_offset(y)
        } else if visible > 0.0 && y + h > off + visible {
            scroll.vertical_scroll_offset(y + h - visible)
        } else {
            scroll
        }
    }

    /// Clics, glisser, dépôt et menu d'un élément (enregistrés pour après le dessin).
    fn collect_hits(&self, ui: &Ui, resp: &egui::Response, vi: usize, e: &Entry, pc: &PaneCtx, hits: &mut Hits) {
        if resp.double_clicked() {
            hits.double = Some(vi);
        } else if resp.clicked() {
            hits.clicked = Some((vi, ui.input(|i| i.modifiers)));
        }
        if resp.secondary_clicked() {
            hits.secondary = Some(vi);
        }
        if resp.drag_started() {
            hits.drag_start = Some(vi);
        }
        if e.is_dir() {
            if let Some(p) = resp.dnd_release_payload::<DragItems>() {
                hits.drop_on = Some((vi, p));
            }
        }
        let name = e.name.clone();
        let is_dir = e.is_dir();
        let local = self.loc.is_local();
        let menu = &mut hits.menu;
        resp.context_menu(|ui| {
            if ui.button("Ouvrir").clicked() {
                menu.push(PaneAction::Open(vec![]));
                ui.close();
            }
            if !is_dir && ui.button("Coup d'œil").clicked() {
                menu.push(PaneAction::QuickLook);
                ui.close();
            }
            ui.separator();
            let label = if local { "Placer dans la corbeille" } else { "Supprimer du serveur…" };
            if ui.button(label).clicked() {
                menu.push(PaneAction::Delete);
                ui.close();
            }
            ui.separator();
            if ui.button("Renommer").clicked() {
                menu.push(PaneAction::Rename(name.clone()));
                ui.close();
            }
            if ui.button("Copier").clicked() {
                menu.push(PaneAction::Copy);
                ui.close();
            }
            if pc.dual {
                if ui.button("Copier vers l'autre panneau").clicked() {
                    menu.push(PaneAction::TransferToOther { mv: false });
                    ui.close();
                }
                if ui.button("Déplacer vers l'autre panneau").clicked() {
                    menu.push(PaneAction::TransferToOther { mv: true });
                    ui.close();
                }
            }
            if local {
                ui.separator();
                if ui.button("Afficher dans le Finder").clicked() {
                    menu.push(PaneAction::Reveal(name.clone()));
                    ui.close();
                }
                if ui.button("Copier le chemin d'accès").clicked() {
                    menu.push(PaneAction::CopyPath);
                    ui.close();
                }
            }
        });
    }

    fn apply_hits(&mut self, ui: &Ui, hits: Hits, pc: &PaneCtx, actions: &mut Vec<PaneAction>) {
        if let Some((vi, mods)) = hits.clicked {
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
        if let Some(vi) = hits.secondary {
            actions.push(PaneAction::Focus);
            if !self.selected.contains(&self.entries[self.view[vi]].name) {
                self.select_only(vi);
            }
        }
        if let Some(vi) = hits.double {
            actions.push(PaneAction::Focus);
            self.select_only(vi);
            actions.push(PaneAction::Open(vec![self.entries[self.view[vi]].name.clone()]));
        }
        if let Some(vi) = hits.drag_start {
            if !self.selected.contains(&self.entries[self.view[vi]].name) {
                self.select_only(vi);
            }
            let items: Vec<Location> = self.selected_names().iter().map(|n| self.loc.child(n)).collect();
            egui::DragAndDrop::set_payload(ui.ctx(), DragItems { from: pc.idx, items });
        }
        for a in hits.menu {
            actions.push(match a {
                PaneAction::Open(_) => PaneAction::Open(self.selected_names()),
                other => other,
            });
        }
        if let Some((vi, payload)) = hits.drop_on {
            let target = self.loc.child(&self.entries[self.view[vi]].name);
            if !payload.items.contains(&target) {
                let mv = ui.input(|i| i.modifiers.command);
                actions.push(PaneAction::Drop { items: payload.items.clone(), target, mv });
            }
        }
    }

    fn drop_on_background(&self, ui: &Ui, bg: &egui::Response, pc: &PaneCtx, actions: &mut Vec<PaneAction>) {
        if let Some(p) = bg.dnd_release_payload::<DragItems>() {
            if self.loc.is_container() && p.from != pc.idx {
                let mv = ui.input(|i| i.modifiers.command);
                actions.push(PaneAction::Drop { items: p.items.clone(), target: self.loc.clone(), mv });
            }
        }
    }

    /// Barre du chemin du Finder : « Macintosh HD › Utilisateurs › maxime ».
    fn path_bar_ui(&mut self, ui: &mut Ui, pc: &PaneCtx, icons: &mut Icons, actions: &mut Vec<PaneAction>) {
        let pal = pc.pal;
        let rect = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(rect, CornerRadius::ZERO, pal.bg);
        p.line_segment([rect.left_top() + vec2(0.0, 0.5), rect.right_top() + vec2(0.0, 0.5)], Stroke::new(1.0, pal.sep));
        let names = pc.server_names;
        let crumbs = self.loc.breadcrumb(|i| names.get(i).cloned().unwrap_or_else(|| format!("serveur {i}")));
        let ctx = ui.ctx().clone();
        let font = FontId::proportional(11.5);
        let color = if pc.active || !pc.dual { pal.text2 } else { pal.text3 };
        // Les segments du début se replient si la place manque (le dernier reste entier).
        let widths: Vec<f32> = crumbs.iter().map(|(l, loc)| 22.0 + p.layout_no_wrap(crumb_label(l, loc), font.clone(), color).size().x + 14.0).collect();
        let avail = rect.width() - 16.0;
        let mut skip = 0;
        while skip + 1 < crumbs.len() && widths[skip..].iter().sum::<f32>() > avail {
            skip += 1;
        }
        let mut x = rect.left() + 10.0;
        let n = crumbs.len();
        for (i, (label, loc)) in crumbs.into_iter().enumerate().skip(skip) {
            let text = crumb_label(&label, &loc);
            let last = i + 1 == n;
            let galley = p.layout_no_wrap(text, font.clone(), color);
            let max_w = (rect.right() - 8.0 - x - 20.0).max(20.0);
            let seg = Rect::from_min_size(pos2(x, rect.top() + 2.0), vec2((20.0 + galley.size().x).min(max_w + 20.0), rect.height() - 4.0));
            let resp = ui.interact(seg, ui.scope_id().with(("crumb", pc.idx, i)), Sense::click());
            let droppable = loc.is_container() && !last;
            if resp.hovered() || (droppable && resp.dnd_hover_payload::<DragItems>().is_some()) {
                p.rect_filled(seg, CornerRadius::same(4), pal.hover);
            }
            let icon = Rect::from_center_size(pos2(seg.left() + 9.0, seg.center().y), vec2(14.0, 14.0));
            match &loc {
                Location::Local(path) => {
                    let key = macos::local_icon_key(path, true, false, None);
                    if let Some(t) = icons.get(&ctx, &key, 14.0) {
                        p.image(t, icon, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                }
                Location::ServerHome { .. } => icons::glyph(&p, icon, icons::Glyph::Server, color),
                Location::Remote { .. } => icons::folder(&p, icon, icons::FOLDER_BLUE),
                Location::Search { .. } => icons::glyph(&p, icon, icons::Glyph::Search, color),
            }
            p.with_clip_rect(seg).galley(pos2(seg.left() + 20.0, seg.center().y - galley.size().y / 2.0), galley, color);
            if resp.clicked() && !last {
                actions.push(PaneAction::Navigate(loc.clone()));
            }
            if resp.double_clicked() && last {
                actions.push(PaneAction::Up);
            }
            if droppable {
                if let Some(pl) = resp.dnd_release_payload::<DragItems>() {
                    let mv = ui.input(|i| i.modifiers.command);
                    actions.push(PaneAction::Drop { items: pl.items.clone(), target: loc.clone(), mv });
                }
            }
            x = seg.right() + 2.0;
            if !last {
                let c = pos2(x + 4.0, rect.center().y);
                p.add(egui::Shape::line(vec![c + vec2(-1.8, -3.5), c + vec2(1.8, 0.0), c + vec2(-1.8, 3.5)], Stroke::new(1.1, pal.text3)));
                x += 10.0;
            }
            if x > rect.right() - 20.0 {
                break;
            }
        }
    }

    /// Barre d'état du Finder : « 3 sur 34 sélectionnés, 151,3 Go disponibles ».
    fn status_ui(&self, ui: &mut Ui, pc: &PaneCtx) {
        let pal = pc.pal;
        let rect = ui.max_rect();
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::ZERO, pal.bg);
        p.line_segment([rect.left_top() + vec2(0.0, 0.5), rect.right_top() + vec2(0.0, 0.5)], Stroke::new(1.0, pal.sep));
        let total = self.view.len();
        let items = if total == 1 { "1 élément".to_string() } else { format!("{total} éléments") };
        let sel = self.selected.len();
        let mut text = match sel {
            0 => items,
            1 => format!("1 sur {total} sélectionné"),
            k => format!("{k} sur {total} sélectionnés"),
        };
        if sel > 0 {
            let bytes: u64 = self.selected_entries().iter().filter(|e| !e.is_dir()).map(|e| e.size).sum();
            if bytes > 0 {
                text.push_str(&format!(" ({})", format_bytes(bytes)));
            }
        }
        if let Some(free) = self.free_space {
            text.push_str(&format!(", {} disponibles", format_bytes(free)));
        }
        p.text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(11.5), pal.text2);
        // La vitesse de Ferrite, discrètement à droite.
        if let Some(t) = self.load_time {
            let ms = t.as_secs_f64() * 1000.0;
            let s = if ms < 10.0 { format!("{ms:.1} ms") } else { format!("{ms:.0} ms") };
            p.text(pos2(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, s, FontId::proportional(10.5), pal.text3);
        }
        if self.loading {
            let r = Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), vec2(11.0, 11.0));
            egui::Spinner::new().size(11.0).paint_at(ui, r);
        }
    }

    // --------------------------------------------------------------- clavier

    fn handle_keys(&mut self, ui: &mut Ui, pc: &PaneCtx, actions: &mut Vec<PaneAction>) {
        let events = ui.input(|i| i.events.clone());
        let grid = pc.view == ViewMode::Icons;
        let cols = self.grid_cols.max(1) as isize;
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
                        Key::ArrowLeft if cmd => actions.push(PaneAction::Back),
                        Key::ArrowRight if cmd => actions.push(PaneAction::Forward),
                        Key::ArrowDown => self.move_cursor(if grid { cols } else { 1 }, m.shift),
                        Key::ArrowUp => self.move_cursor(if grid { -cols } else { -1 }, m.shift),
                        Key::ArrowRight if grid => self.move_cursor(1, m.shift),
                        Key::ArrowLeft if grid => self.move_cursor(-1, m.shift),
                        Key::PageDown => self.move_cursor(if grid { cols * 3 } else { self.visible_rows() }, m.shift),
                        Key::PageUp => self.move_cursor(if grid { -cols * 3 } else { -self.visible_rows() }, m.shift),
                        Key::Home => self.move_cursor(-(self.view.len() as isize), m.shift),
                        Key::End => self.move_cursor(self.view.len() as isize, m.shift),
                        Key::Enter => actions.push(PaneAction::Open(self.selected_names())),
                        Key::Backspace | Key::Delete if cmd => actions.push(PaneAction::Delete),
                        Key::Backspace => actions.push(PaneAction::Up),
                        Key::OpenBracket if cmd => actions.push(PaneAction::Back),
                        Key::CloseBracket if cmd => actions.push(PaneAction::Forward),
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

// --------------------------------------------------------------- utilitaires

/// Libellé d'un segment de chemin : nom traduit des dossiers spéciaux.
fn crumb_label(label: &str, loc: &Location) -> String {
    match loc {
        Location::Local(p) => macos::display_name(p).unwrap_or_else(|| label.to_string()),
        _ => label.to_string(),
    }
}

fn paint_icon(p: &egui::Painter, ctx: &egui::Context, icons: &mut Icons, key: &IconKey, r: Rect, e: &Entry, dim: bool) {
    let tint = if dim { Color32::WHITE.gamma_multiply(0.5) } else { Color32::WHITE };
    match icons.get(ctx, key, r.width()) {
        Some(tex) => {
            p.image(tex, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
        }
        None => icons::entry(p, r, e),
    }
}

/// Lignes alternées dans une zone vide (sous la dernière ligne).
fn stripes(p: &egui::Painter, area: Rect, first_index: usize, _offset: f32, pal: Pal) {
    let mut y = area.top();
    let mut i = first_index;
    while y < area.bottom() {
        if i % 2 == 1 {
            p.rect_filled(Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), ROW_H)).intersect(area), CornerRadius::ZERO, pal.stripe);
        }
        y += ROW_H;
        i += 1;
    }
}

/// Tronque au milieu comme le Finder : « Anniversaire…ntage_1.pdf ».
fn elide_middle(p: &egui::Painter, text: &str, font: &FontId, max_w: f32) -> String {
    let width = |s: &str| p.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x;
    if max_w <= 0.0 || width(text) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    // Plus grand nombre de caractères gardés (moitié au début, moitié à la fin).
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let head = mid.div_ceil(2);
        let tail = mid / 2;
        let s: String = chars[..head].iter().chain(std::iter::once(&'…')).chain(chars[chars.len() - tail..].iter()).collect();
        if width(&s) <= max_w { lo = mid } else { hi = mid - 1 }
    }
    let head = lo.div_ceil(2);
    let tail = lo / 2;
    chars[..head].iter().chain(std::iter::once(&'…')).chain(chars[chars.len() - tail..].iter()).collect()
}

fn elide_end(p: &egui::Painter, text: &str, font: &FontId, max_w: f32) -> String {
    let width = |s: &str| p.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x;
    if max_w <= 0.0 || width(text) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let s: String = chars[..mid].iter().chain(std::iter::once(&'…')).collect();
        if width(&s) <= max_w { lo = mid } else { hi = mid - 1 }
    }
    chars[..lo].iter().chain(std::iter::once(&'…')).collect()
}

/// Colonne Taille : « 1,5 Mo » ; pour un dossier, son nombre d'éléments.
fn size_label(e: &Entry) -> String {
    match e.kind {
        EntryKind::Dir => match e.items {
            Some(0) => "Vide".into(),
            Some(1) => "1 élément".into(),
            Some(k) => format!("{k} éléments"),
            None => "--".into(),
        },
        _ => format_bytes(e.size),
    }
}

/// Tailles comme le Finder (unités décimales, virgule) : « 119 octets »,
/// « 11 ko », « 1,5 Mo », « 2,35 Go ».
pub fn format_bytes(b: u64) -> String {
    let trim = |s: String| if s.contains(',') { s.trim_end_matches('0').trim_end_matches(',').to_string() } else { s };
    match b {
        0 => "Zéro octet".into(),
        1 => "1 octet".into(),
        2..=999 => format!("{b} octets"),
        1_000..=999_999 => format!("{} ko", (b as f64 / 1e3).round() as u64),
        1_000_000..=999_999_999 => format!("{} Mo", trim(format!("{:.1}", b as f64 / 1e6).replace('.', ","))),
        1_000_000_000..=999_999_999_999 => format!("{} Go", trim(format!("{:.2}", b as f64 / 1e9).replace('.', ","))),
        _ => format!("{} To", trim(format!("{:.2}", b as f64 / 1e12).replace('.', ","))),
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

/// Dates comme le Finder : « Aujourd'hui à 12:43 », « Hier à 09:10 »,
/// « 22 déc. 2026 à 16:36 ».
pub fn format_date(mtime: Option<i64>) -> String {
    use chrono::{Datelike, Local, TimeZone};
    let Some(secs) = mtime else { return "--".into() };
    let Some(dt) = Local.timestamp_opt(secs, 0).single() else { return "--".into() };
    let today = Local::now().date_naive();
    let d = dt.date_naive();
    if d == today {
        format!("Aujourd'hui à {}", dt.format("%H:%M"))
    } else if today.pred_opt() == Some(d) {
        format!("Hier à {}", dt.format("%H:%M"))
    } else {
        const MOIS: [&str; 12] = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
        format!("{} {} {} à {}", d.day(), MOIS[d.month0() as usize], d.year(), dt.format("%H:%M"))
    }
}

/// Pour les titres : nom affiché par le Finder.
pub fn location_title(loc: &Location) -> String {
    match loc {
        Location::Local(p) => macos::display_name(p).unwrap_or_else(|| loc.name()),
        _ => loc.name(),
    }
}

#[allow(dead_code)]
fn _rich(_: RichText) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_sort() {
        let mut v = vec!["fichier10", "Fichier2", "fichier1", "a", "B"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["a", "B", "fichier1", "Fichier2", "fichier10"]);
    }

    #[test]
    fn finder_sizes() {
        assert_eq!(format_bytes(0), "Zéro octet");
        assert_eq!(format_bytes(119), "119 octets");
        assert_eq!(format_bytes(11_400), "11 ko");
        assert_eq!(format_bytes(1_500_000), "1,5 Mo");
        assert_eq!(format_bytes(30_000_000), "30 Mo");
        assert_eq!(format_bytes(2_350_000_000), "2,35 Go");
        assert_eq!(format_bytes(151_300_000_000), "151,3 Go");
    }
}
