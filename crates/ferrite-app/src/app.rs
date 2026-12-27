//! Application : barre latérale, panneaux, transferts, dialogues.

use crate::icons::{self, Glyph};
use crate::jobs::{After, Job, JobUiAction};
use crate::location::Location;
use crate::macos::{self, Icons};
use crate::pane::{DragItems, Pane, PaneAction, PaneCtx, location_title};
use crate::servers::{ConnState, ServerSlot, denied_help};
use crate::settings::{SavedServer, Settings, ViewMode};
use crate::theme::{self, Pal, Weight};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Id, Key, Modal, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2,
};
use ferrite_core::copy::{ConflictPolicy, LocalCopyJob, run_local_copy};
use ferrite_core::util::{numbered_name, unique_path};
use ferrite_core::{Entry, EntryKind, Progress};
use ferrite_net::store::{self, KnownServers};
use ferrite_net::transfer::{self, Compression};
use ferrite_net::{Client, ConnectError, Fingerprint, Identity, Link, paths};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Messages des tâches de fond vers l'interface.
pub enum Event {
    Listing { pane: usize, seq: u64, result: Result<Vec<Entry>, String>, free: Option<u64> },
    /// Issue de la tentative de connexion n° `attempt` (voir [`ServerSlot::begin_connect`]).
    Connected { server: usize, attempt: u64, result: Result<Arc<Client>, ConnectError> },
    OpDone { refresh: Vec<Location>, error: Option<String>, reselect: Option<(usize, String)>, rename_after: Option<(usize, String)> },
}

struct Toast {
    text: String,
    error: bool,
    at: Instant,
}

struct Clip {
    items: Vec<Location>,
    cut: bool,
}

struct ConnectDialog {
    input: String,
    name: String,
    error: Option<String>,
    focus: bool,
}

struct TrustPrompt {
    server: usize,
    fp: Fingerprint,
}

struct RenameDialog {
    pane: usize,
    parent: Location,
    old: String,
    new: String,
    focus: bool,
}

struct DeleteConfirm {
    pane: usize,
    items: Vec<Location>,
}

pub struct FerriteApp {
    rt: tokio::runtime::Runtime,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    ctx: egui::Context,
    panes: [Pane; 2],
    pane_gens: [Arc<AtomicU64>; 2],
    pane_rects: [egui::Rect; 2],
    active: usize,
    settings: Settings,
    servers: Vec<ServerSlot>,
    jobs: Vec<Job>,
    next_job: u64,
    clip: Option<Clip>,
    identity: Result<Arc<Identity>, String>,
    known: KnownServers,
    volumes: Vec<(String, PathBuf)>,
    volumes_at: Instant,
    toasts: Vec<Toast>,
    connect: Option<ConnectDialog>,
    trust: Option<TrustPrompt>,
    alert: Option<(String, String)>,
    denied: Option<(String, String)>,
    rename: Option<RenameDialog>,
    confirm_delete: Option<DeleteConfirm>,
    settings_open: bool,
    was_focused: bool,
    /// Tab reçu ce tour-ci (retiré des événements avant egui, voir `raw_input_hook`).
    tab_pressed: bool,
    title: String,
    icons: Icons,
}

impl FerriteApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        macos::setup_window(cc);
        crate::theme::apply(&cc.egui_ctx);
        let settings = Settings::load();
        let (tx, rx) = channel();
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().thread_name("ferrite-io").build().expect("runtime tokio");
        let known = KnownServers::load();
        let servers = settings
            .servers
            .iter()
            .map(|s| ServerSlot::new(s.name.clone(), s.host.clone(), known.get(&s.host)))
            .collect();
        // Arguments : `Ferrite [CHEMIN|ferrite://…] [CHEMIN|ferrite://…]`, un par panneau.
        let args: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("-psn")).take(2).collect();
        let arg_dir = |i: usize| {
            let a = args.get(i).filter(|a| !a.to_ascii_lowercase().starts_with("ferrite://"))?;
            let p = std::fs::canonicalize(a).ok()?;
            Some(if p.is_dir() { p } else { p.parent()?.to_path_buf() })
        };
        let start = |i: usize| {
            arg_dir(i)
                .or_else(|| settings.last_paths.get(i).map(PathBuf::from).filter(|p| p.is_dir()))
                .map(Location::Local)
                .unwrap_or_else(Location::home)
        };
        let panes = [Pane::new(start(0)), Pane::new(start(1))];
        let mut app = FerriteApp {
            rt,
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
            panes,
            pane_gens: [Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0))],
            pane_rects: [egui::Rect::NOTHING; 2],
            active: 0,
            settings,
            servers,
            jobs: Vec::new(),
            next_job: 1,
            clip: None,
            identity: store::identity().map(Arc::new).map_err(|e| format!("{e:#}")),
            known,
            volumes: Vec::new(),
            volumes_at: Instant::now() - Duration::from_secs(60),
            toasts: Vec::new(),
            connect: None,
            trust: None,
            alert: None,
            denied: None,
            rename: None,
            confirm_delete: None,
            settings_open: false,
            was_focused: true,
            tab_pressed: false,
            title: String::new(),
            icons: Icons::default(),
        };
        app.request_listing(0);
        app.request_listing(1);
        for (i, a) in args.iter().enumerate() {
            if a.to_ascii_lowercase().starts_with("ferrite://") {
                app.active = i;
                if let Err(e) = app.open_link(a, "") {
                    app.toast(format!("Lien invalide : {e}"), true);
                }
            }
        }
        app.active = 0;
        app
    }

    fn toast(&mut self, text: impl Into<String>, error: bool) {
        self.toasts.push(Toast { text: text.into(), error, at: Instant::now() });
    }

    fn server_names(&self) -> Vec<String> {
        self.servers.iter().map(|s| s.name.clone()).collect()
    }

    // ---------------------------------------------------------------- listing

    fn request_listing(&mut self, idx: usize) {
        let show_hidden = self.settings.show_hidden;
        let pane = &mut self.panes[idx];
        pane.seq += 1;
        pane.loading = true;
        pane.error = None;
        pane.load_started = Instant::now();
        let seq = pane.seq;
        self.pane_gens[idx].store(seq, Ordering::Relaxed);
        let loc = pane.loc.clone();
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let send = move |result: Result<Vec<Entry>, String>, free: Option<u64>| {
            let _ = tx.send(Event::Listing { pane: idx, seq, result, free });
            ctx.request_repaint();
        };
        match &loc {
            Location::Local(path) => {
                let path = path.clone();
                self.rt.spawn_blocking(move || {
                    let r = ferrite_core::list::list_dir(&path).map_err(|e| io_message(&e));
                    send(r, free_space(&path));
                });
            }
            Location::Search { base, query } if base.is_local() => {
                let root = base.local_path().unwrap().to_path_buf();
                let (query, gens) = (query.clone(), self.pane_gens[idx].clone());
                self.rt.spawn_blocking(move || send(Ok(search_local(&root, &query, show_hidden, &gens, seq)), None));
            }
            _ => {
                let server = loc.server().unwrap();
                let Some(client) = self.servers.get(server).and_then(ServerSlot::client) else {
                    if self.servers.get(server).is_some_and(|s| !s.is_connecting()) {
                        self.connect_server(server);
                    }
                    return; // le listing sera relancé une fois connecté
                };
                self.rt.spawn(async move {
                    let r = match &loc {
                        Location::ServerHome { .. } => client.shares().await.map(|shares| {
                            shares
                                .into_iter()
                                .map(|s| Entry { name: s.name, kind: EntryKind::Dir, size: 0, mtime: None, hidden: false, items: None })
                                .collect()
                        }),
                        Location::Remote { share, path, .. } => client.list(share, path).await,
                        Location::Search { base, query } => match &**base {
                            Location::Remote { share, path, .. } => client.walk(share, path).await.map(|all| {
                                let q = query.to_lowercase();
                                all.into_iter().filter(|e| paths::basename(&e.name).to_lowercase().contains(&q)).collect()
                            }),
                            _ => Ok(Vec::new()),
                        },
                        Location::Local(_) => unreachable!(),
                    };
                    send(r.map_err(|e| format!("{e:#}")), None);
                });
            }
        }
    }

    fn refresh_locations(&mut self, locs: &[Location]) {
        for i in 0..2 {
            let loc = &self.panes[i].loc;
            let hit = locs.iter().any(|l| {
                l == loc || matches!(loc, Location::Search { base, .. } if **base == *l || l.parent().as_ref() == Some(&**base))
            });
            if hit {
                self.request_listing(i);
            }
        }
    }

    fn navigate(&mut self, idx: usize, loc: Location) {
        self.panes[idx].go(loc);
        self.after_navigation(idx);
    }

    fn after_navigation(&mut self, idx: usize) {
        self.request_listing(idx);
        let paths: Vec<String> = self
            .panes
            .iter()
            .map(|p| p.loc.local_path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
            .collect();
        if paths != self.settings.last_paths {
            self.settings.last_paths = paths;
            self.settings.save();
        }
    }

    // ------------------------------------------------------------- connexions

    fn connect_server(&mut self, idx: usize) {
        let Ok(identity) = self.identity.clone() else {
            self.toast("Clé d'appareil indisponible : voir Réglages", true);
            return;
        };
        let slot = &mut self.servers[idx];
        // L'invitation reste sur l'emplacement jusqu'à ce que le serveur
        // l'accepte ou la refuse : voir `ServerSlot::end_connect`.
        let (attempt, invite) = slot.begin_connect();
        let (host, fp) = (slot.host.clone(), slot.fingerprint);
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        self.rt.spawn(async move {
            let device = store::device_name();
            let result = Client::connect(&host, fp, &identity, invite.as_deref(), &device).await.map(Arc::new);
            let _ = tx.send(Event::Connected { server: idx, attempt, result });
            ctx.request_repaint();
        });
    }

    fn on_connected(&mut self, server: usize, attempt: u64, result: Result<Arc<Client>, ConnectError>) {
        if !self.servers[server].end_connect(attempt, result.as_ref().err()) {
            // Tentative dépassée (déconnexion, lien d'invitation collé
            // entre-temps) : son résultat ne doit rien écraser.
            if let Ok(client) = result {
                client.close();
            }
            return;
        }
        match result {
            Ok(client) => {
                let slot = &mut self.servers[server];
                if self.known.get(&slot.host) != Some(client.fingerprint) {
                    let _ = self.known.set(&slot.host, client.fingerprint);
                }
                slot.fingerprint = Some(client.fingerprint);
                let saved = SavedServer { name: slot.name.clone(), host: slot.host.clone() };
                if !self.settings.servers.iter().any(|s| s.host == saved.host) {
                    self.settings.servers.push(saved);
                    self.settings.save();
                }
                let msg = format!("Connecté à {} en tant que « {} »", slot.name, client.user);
                slot.state = ConnState::Connected(client);
                self.toast(msg, false);
                for i in 0..2 {
                    if self.panes[i].loc.server() == Some(server) {
                        self.request_listing(i);
                    }
                }
            }
            Err(ConnectError::UnknownServer(fp)) => {
                self.servers[server].state = ConnState::Disconnected;
                self.trust = Some(TrustPrompt { server, fp });
            }
            Err(ConnectError::FingerprintMismatch { expected, got }) => {
                let name = self.servers[server].name.clone();
                self.servers[server].state = ConnState::Failed("empreinte différente".into());
                self.alert = Some((
                    format!("Identité du serveur « {name} » modifiée"),
                    format!(
                        "Le serveur présente une empreinte différente de celle enregistrée.\n\n\
                         Attendue : {}\nReçue :    {}\n\n\
                         Il peut s'agir d'une attaque de l'homme du milieu, ou d'une réinstallation du serveur. \
                         La connexion est refusée. Si le changement est légitime, vérifiez la nouvelle empreinte \
                         sur le serveur (`ferrite-server fingerprint`), puis oubliez ce serveur dans les Réglages et reconnectez-vous.",
                        expected.short(),
                        got.short()
                    ),
                ));
                self.fail_panes(server, "Empreinte du serveur différente : connexion refusée");
            }
            Err(ConnectError::Denied(reason)) => {
                let name = self.servers[server].name.clone();
                self.servers[server].state = ConnState::Failed("accès refusé".into());
                self.denied = Some((name, reason));
                self.fail_panes(server, "Accès refusé par le serveur");
            }
            Err(ConnectError::Other(e)) => {
                let msg = format!("{e:#}");
                self.servers[server].state = ConnState::Failed(msg.clone());
                self.fail_panes(server, &msg);
            }
        }
    }

    fn fail_panes(&mut self, server: usize, msg: &str) {
        for p in &mut self.panes {
            if p.loc.server() == Some(server) {
                p.loading = false;
                p.error = Some(msg.to_string());
            }
        }
    }

    /// Ouvre (ou réutilise) un serveur depuis le dialogue de connexion.
    fn open_link(&mut self, input: &str, name: &str) -> Result<(), String> {
        let link = Link::parse(input).map_err(|e| format!("{e:#}"))?;
        let idx = match self.servers.iter().position(|s| s.host == link.host && !s.removed) {
            Some(i) => i,
            None => {
                let label = if name.trim().is_empty() { link.host.trim_end_matches(":7744").to_string() } else { name.trim().to_string() };
                self.servers.push(ServerSlot::new(label, link.host.clone(), self.known.get(&link.host)));
                self.servers.len() - 1
            }
        };
        let slot = &mut self.servers[idx];
        if let Some(fp) = link.fingerprint {
            slot.fingerprint = Some(fp);
        }
        if let Some(token) = link.invite.clone() {
            // Toujours une nouvelle connexion, avec le jeton : une tentative
            // déjà en cours (sans lui) est abandonnée, son résultat ignoré.
            slot.set_invite(token);
        }
        let target = match &link.share {
            Some(share) => Location::Remote { server: idx, share: share.clone(), path: link.path.clone() },
            None => Location::ServerHome { server: idx },
        };
        if slot.client().is_none() && !slot.is_connecting() {
            self.connect_server(idx);
        }
        self.navigate(self.active, target);
        Ok(())
    }

    fn forget_server(&mut self, idx: usize) {
        let host = self.servers[idx].host.clone();
        self.servers[idx].disconnect();
        self.servers[idx].removed = true;
        self.settings.servers.retain(|s| s.host != host);
        self.settings.save();
        let _ = self.known.remove(&host);
        for i in 0..2 {
            if self.panes[i].loc.server() == Some(idx) {
                self.navigate(i, Location::home());
            }
        }
    }

    // --------------------------------------------------------------- actions

    fn handle_pane_action(&mut self, idx: usize, action: PaneAction) {
        match action {
            PaneAction::Focus => self.active = idx,
            PaneAction::Open(names) => self.open_items(idx, names),
            PaneAction::Navigate(loc) => self.navigate(idx, loc),
            PaneAction::Back => {
                if self.panes[idx].go_back() {
                    self.after_navigation(idx);
                }
            }
            PaneAction::Forward => {
                if self.panes[idx].go_forward() {
                    self.after_navigation(idx);
                }
            }
            PaneAction::Up => {
                if let Some(p) = self.panes[idx].loc.parent() {
                    self.navigate(idx, p);
                }
            }
            PaneAction::Refresh => self.request_listing(idx),
            PaneAction::QuickLook => {
                let names = self.panes[idx].selected_names();
                let locs: Vec<Location> = names.iter().map(|n| self.panes[idx].loc.child(n)).collect();
                let local: Vec<PathBuf> = locs.iter().filter_map(|l| l.local_path().map(Path::to_path_buf)).collect();
                if !local.is_empty() {
                    quicklook(&local);
                } else if let Some(loc) = locs.into_iter().next() {
                    self.open_remote_file(loc, true);
                }
            }
            PaneAction::Copy | PaneAction::Cut => {
                let pane = &self.panes[idx];
                let items: Vec<Location> = pane.selected_names().iter().map(|n| pane.loc.child(n)).collect();
                if items.is_empty() {
                    return;
                }
                let text: Vec<String> = items
                    .iter()
                    .map(|l| l.local_path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| l.name()))
                    .collect();
                self.ctx.copy_text(text.join("\n"));
                let cut = matches!(action, PaneAction::Cut);
                let n = items.len();
                self.clip = Some(Clip { items, cut });
                self.toast(format!("{n} élément(s) {}", if cut { "coupé(s)" } else { "copié(s)" }), false);
            }
            PaneAction::Paste { mv } => {
                let Some(clip) = self.clip.take() else { return };
                let dest = self.panes[idx].loc.clone();
                let mv = mv || clip.cut;
                self.transfer(clip.items.clone(), dest, mv);
                if !clip.cut {
                    self.clip = Some(clip);
                }
            }
            PaneAction::Delete => self.delete_selection(idx),
            PaneAction::Rename(name) => {
                let pane = &self.panes[idx];
                if !pane.loc.is_container() {
                    self.toast("Renommage impossible ici", true);
                    return;
                }
                self.rename = Some(RenameDialog { pane: idx, parent: pane.loc.clone(), old: name.clone(), new: name, focus: true });
            }
            PaneAction::NewFolder => self.new_folder(idx),
            PaneAction::TransferToOther { mv } => {
                if !self.settings.dual_pane {
                    return;
                }
                let pane = &self.panes[idx];
                let items: Vec<Location> = pane.selected_names().iter().map(|n| pane.loc.child(n)).collect();
                let dest = self.panes[1 - idx].loc.clone();
                self.transfer(items, dest, mv);
            }
            PaneAction::Drop { items, target, mv } => {
                let alt = self.ctx.input(|i| i.modifiers.alt);
                // Comme le Finder : déplacement par défaut sur le même volume, copie sinon.
                let mv = !alt && (mv || same_volume(&items, &target));
                self.transfer(items, target, mv);
            }
            PaneAction::Search(query) if query.starts_with('/') || query.starts_with('~') => {
                // « Aller au dossier » : un chemin tapé dans le champ de filtre.
                let path = match query.strip_prefix('~') {
                    Some(rest) => dirs::home_dir().unwrap_or_default().join(rest.trim_start_matches('/')),
                    None => PathBuf::from(&query),
                };
                if path.is_dir() {
                    self.panes[idx].filter.clear();
                    self.navigate(idx, Location::Local(path));
                } else if path.is_file() {
                    let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
                    self.panes[idx].filter.clear();
                    self.navigate(idx, Location::Local(parent));
                    self.panes[idx].reselect = path.file_name().map(|n| n.to_string_lossy().into_owned());
                } else {
                    self.toast(format!("Dossier introuvable : {}", path.display()), true);
                }
            }
            PaneAction::Search(query) => {
                let base = match &self.panes[idx].loc {
                    Location::Search { base, .. } => (**base).clone(),
                    l => l.clone(),
                };
                if !base.is_container() {
                    self.toast("Ouvrez un dossier ou un partage pour y chercher", true);
                    return;
                }
                self.navigate(idx, Location::Search { base: Box::new(base), query });
            }
            PaneAction::Reveal(name) => {
                if let Some(p) = self.panes[idx].local_path_of(&name) {
                    spawn_detached("open", &["-R".as_ref(), p.as_os_str()]);
                }
            }
            PaneAction::CopyPath => {
                let pane = &self.panes[idx];
                let paths: Vec<String> =
                    pane.selected_names().iter().filter_map(|n| pane.local_path_of(n)).map(|p| p.to_string_lossy().into_owned()).collect();
                if !paths.is_empty() {
                    self.ctx.copy_text(paths.join("\n"));
                    self.toast("Chemin copié", false);
                }
            }
            PaneAction::Reconnect => {
                if let Some(s) = self.panes[idx].loc.server() {
                    self.servers[s].disconnect();
                    self.connect_server(s);
                    self.panes[idx].error = None;
                    self.panes[idx].loading = true;
                }
            }
            PaneAction::ToggleHidden => {
                self.settings.show_hidden = !self.settings.show_hidden;
                self.settings.save();
            }
        }
    }

    fn open_items(&mut self, idx: usize, names: Vec<String>) {
        let pane = &self.panes[idx];
        let mut files = Vec::new();
        let mut nav = None;
        for name in &names {
            let Some(e) = pane.entry(name) else { continue };
            let loc = pane.loc.child(name);
            let is_app = e.name.ends_with(".app") && loc.is_local();
            let is_dir = match e.kind {
                EntryKind::Dir => !is_app,
                EntryKind::Symlink => loc.local_path().is_some_and(|p| p.is_dir()),
                _ => false,
            };
            if is_dir {
                if names.len() == 1 {
                    nav = Some(loc);
                }
            } else {
                files.push(loc);
            }
        }
        if let Some(loc) = nav {
            self.navigate(idx, loc);
            return;
        }
        for loc in files {
            match &loc {
                Location::Local(p) => spawn_detached("open", &[p.as_os_str()]),
                _ => self.open_remote_file(loc, false),
            }
        }
    }

    /// Télécharge un fichier distant dans le cache puis l'ouvre (ou Coup d'œil).
    fn open_remote_file(&mut self, loc: Location, quick: bool) {
        let Location::Remote { server, share, path } = loc else { return };
        let Some(client) = self.servers[server].client() else {
            self.toast("Serveur déconnecté", true);
            return;
        };
        let host = self.servers[server].host.replace([':', '/', '[', ']'], "_");
        let cache = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("Ferrite").join(host).join(&share);
        let local = cache.join(&path);
        let Some(dir) = local.parent().map(Path::to_path_buf) else { return };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.toast(format!("Cache inaccessible : {e}"), true);
            return;
        }
        let mut opts = self.settings.transfer.clone();
        opts.conflict = ConflictPolicy::Replace;
        let p = Arc::new(Progress::new());
        let after = if quick { After::QuickLook(local) } else { After::Open(local) };
        let title = format!("Ouverture de « {} »", paths::basename(&path));
        let fut = transfer::download(client, share, vec![path], dir, opts, false, p.clone());
        self.start_job(title, p, Vec::new(), Some(after), fut);
    }

    fn start_job<F>(&mut self, title: String, progress: Arc<Progress>, refresh: Vec<Location>, after: Option<After>, fut: F)
    where
        F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let _ = fut.await;
            ctx.request_repaint();
        });
        self.jobs.push(Job::new(self.next_job, title, progress, refresh, after));
        self.next_job += 1;
        self.settings.show_transfers = true;
    }

    /// Copie ou déplace des éléments vers un dossier (local ou distant).
    fn transfer(&mut self, items: Vec<Location>, dest: Location, mv: bool) {
        if items.is_empty() {
            return;
        }
        if !dest.is_container() {
            self.toast("Impossible de déposer ici : ouvrez un dossier", true);
            return;
        }
        let src_parent = items[0].parent();
        if mv && src_parent.as_ref() == Some(&dest) {
            return; // déjà là
        }
        if items.iter().any(|i| *i == dest) {
            self.toast("Impossible de copier un dossier dans lui-même", true);
            return;
        }
        let opts = self.settings.transfer.clone();
        let what = match items.len() {
            1 => format!("« {} »", items[0].name()),
            n => format!("{n} éléments"),
        };
        let mut refresh = vec![dest.clone()];
        if mv {
            refresh.extend(src_parent.clone());
        }
        let p = Arc::new(Progress::new());

        match (&items[0], &dest) {
            (Location::Local(_), Location::Local(d)) => {
                let sources: Vec<PathBuf> = items.iter().filter_map(|l| l.local_path().map(Path::to_path_buf)).collect();
                if !mv && src_parent.as_ref() == Some(&dest) {
                    // Dupliquer dans le même dossier : clone APFS instantané (`cp -c`).
                    let p2 = p.clone();
                    let fut = async move {
                        tokio::task::spawn_blocking(move || duplicate(&sources, &p2)).await?;
                        Ok(())
                    };
                    self.start_job(format!("Duplication de {what}"), p, refresh, None, fut);
                    return;
                }
                let job = LocalCopyJob { sources, dest_dir: d.clone(), move_items: mv, policy: opts.conflict, threads: self.settings.local_threads };
                let title = format!("{} de {what} vers « {} »", if mv { "Déplacement" } else { "Copie" }, dest.name());
                let p2 = p.clone();
                let fut = async move { tokio::task::spawn_blocking(move || run_local_copy(&job, &p2)).await? };
                self.start_job(title, p, refresh, None, fut);
            }
            (Location::Remote { server, share, .. }, Location::Local(d)) => {
                let Some(client) = self.client_or_toast(*server) else { return };
                let Some(remote) = remote_paths(&items, *server, share) else {
                    self.toast("Les éléments doivent venir du même partage", true);
                    return;
                };
                let title = format!("Téléchargement de {what} vers « {} »", dest.name());
                let fut = transfer::download(client, share.clone(), remote, d.clone(), opts, mv, p.clone());
                self.start_job(title, p, refresh, None, fut);
            }
            (Location::Local(_), Location::Remote { server, share, path }) => {
                let Some(client) = self.client_or_toast(*server) else { return };
                let sources: Vec<PathBuf> = items.iter().filter_map(|l| l.local_path().map(Path::to_path_buf)).collect();
                let title = format!("Envoi de {what} vers « {} »", dest.name());
                let fut = transfer::upload(client, sources, share.clone(), path.clone(), opts, mv, p.clone());
                self.start_job(title, p, refresh, None, fut);
            }
            (Location::Remote { server: s1, share: sh1, .. }, Location::Remote { server: s2, share: sh2, path: dpath })
                if s1 == s2 && sh1 == sh2 && mv =>
            {
                // Déplacement dans un même partage : simple renommage côté serveur.
                let Some(client) = self.client_or_toast(*s1) else { return };
                let Some(remote) = remote_paths(&items, *s1, sh1) else { return };
                let (share, dpath, tx, ctx) = (sh1.clone(), dpath.clone(), self.tx.clone(), self.ctx.clone());
                self.rt.spawn(async move {
                    let mut error = None;
                    for r in remote {
                        let to = paths::join(&dpath, paths::basename(&r));
                        if let Err(e) = client.rename(&share, &r, &to).await {
                            error = Some(format!("{} : {e:#}", paths::basename(&r)));
                        }
                    }
                    let _ = tx.send(Event::OpDone { refresh, error, reselect: None, rename_after: None });
                    ctx.request_repaint();
                });
            }
            (Location::Remote { .. }, Location::Remote { .. }) => {
                self.toast("La copie directe serveur → serveur n'est pas encore gérée : passez par un dossier local.", true);
            }
            _ => self.toast("Opération non prise en charge ici", true),
        }
    }

    fn client_or_toast(&mut self, server: usize) -> Option<Arc<Client>> {
        let c = self.servers.get(server).and_then(ServerSlot::client);
        if c.is_none() {
            self.toast("Serveur déconnecté : reconnectez-vous depuis la barre latérale", true);
        }
        c
    }

    fn delete_selection(&mut self, idx: usize) {
        let pane = &self.panes[idx];
        let items: Vec<Location> = pane.selected_names().iter().map(|n| pane.loc.child(n)).collect();
        if items.is_empty() {
            return;
        }
        if items[0].is_local() {
            let paths: Vec<PathBuf> = items.iter().filter_map(|l| l.local_path().map(Path::to_path_buf)).collect();
            let refresh = vec![pane.loc.clone()];
            let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
            let n = paths.len();
            self.rt.spawn_blocking(move || {
                use trash::macos::{DeleteMethod, TrashContextExtMacos};
                let mut t = trash::TrashContext::default();
                t.set_delete_method(DeleteMethod::NsFileManager);
                let error = t.delete_all(&paths).err().map(|e| format!("Corbeille : {e}"));
                let _ = tx.send(Event::OpDone { refresh, error, reselect: None, rename_after: None });
                ctx.request_repaint();
            });
            self.toast(format!("{n} élément(s) placé(s) dans la corbeille"), false);
        } else if matches!(items[0], Location::Remote { .. }) {
            self.confirm_delete = Some(DeleteConfirm { pane: idx, items });
        }
    }

    fn delete_remote(&mut self, items: Vec<Location>, refresh: Location) {
        let Some(server) = items[0].server() else { return };
        let Some(client) = self.client_or_toast(server) else { return };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        self.rt.spawn(async move {
            let mut error = None;
            for it in items {
                if let Location::Remote { share, path, .. } = &it {
                    if let Err(e) = client.remove(share, path).await {
                        error = Some(format!("{} : {e:#}", it.name()));
                    }
                }
            }
            let _ = tx.send(Event::OpDone { refresh: vec![refresh], error, reselect: None, rename_after: None });
            ctx.request_repaint();
        });
    }

    fn new_folder(&mut self, idx: usize) {
        let pane = &self.panes[idx];
        let existing: std::collections::HashSet<&str> = pane.entries.iter().map(|e| e.name.as_str()).collect();
        let mut name = "nouveau dossier".to_string();
        let mut n = 2;
        while existing.contains(name.as_str()) {
            name = numbered_name("nouveau dossier", n);
            n += 1;
        }
        let loc = pane.loc.clone();
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        match &loc {
            Location::Local(dir) => {
                let target = unique_path(&dir.join(&name));
                let name = target.file_name().unwrap().to_string_lossy().into_owned();
                let error = std::fs::create_dir(&target).err().map(|e| io_message(&e));
                let ok = error.is_none();
                let _ = tx.send(Event::OpDone {
                    refresh: vec![loc.clone()],
                    error,
                    reselect: Some((idx, name.clone())),
                    rename_after: ok.then_some((idx, name)),
                });
            }
            Location::Remote { server, share, path } => {
                let Some(client) = self.client_or_toast(*server) else { return };
                let (share, full) = (share.clone(), paths::join(path, &name));
                self.rt.spawn(async move {
                    let error = client.mkdir(&share, &full).await.err().map(|e| format!("{e:#}"));
                    let ok = error.is_none();
                    let _ = tx.send(Event::OpDone {
                        refresh: vec![loc],
                        error,
                        reselect: Some((idx, name.clone())),
                        rename_after: ok.then_some((idx, name)),
                    });
                    ctx.request_repaint();
                });
            }
            _ => self.toast("Ouvrez un dossier pour y créer un dossier", true),
        }
    }

    fn do_rename(&mut self, d: RenameDialog) {
        let new = d.new.trim().to_string();
        if new.is_empty() || new == d.old {
            return;
        }
        if new.contains('/') || new == "." || new == ".." {
            self.toast("Nom invalide", true);
            return;
        }
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let reselect = Some((d.pane, new.clone()));
        match &d.parent {
            Location::Local(dir) => {
                let (from, to) = (dir.join(&d.old), dir.join(&new));
                let error = if to.symlink_metadata().is_ok() {
                    Some(format!("« {new} » existe déjà"))
                } else {
                    std::fs::rename(&from, &to).err().map(|e| io_message(&e))
                };
                let _ = tx.send(Event::OpDone { refresh: vec![d.parent.clone()], error, reselect, rename_after: None });
            }
            Location::Remote { server, share, path } => {
                let Some(client) = self.client_or_toast(*server) else { return };
                let (share, from, to, parent) = (share.clone(), paths::join(path, &d.old), paths::join(path, &new), d.parent.clone());
                self.rt.spawn(async move {
                    let error = client.rename(&share, &from, &to).await.err().map(|e| format!("{e:#}"));
                    let _ = tx.send(Event::OpDone { refresh: vec![parent], error, reselect, rename_after: None });
                    ctx.request_repaint();
                });
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ événements

    fn handle_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Event::Listing { pane, seq, result, free } => {
                    let show_hidden = self.settings.show_hidden;
                    let p = &mut self.panes[pane];
                    if p.seq != seq {
                        continue; // réponse périmée
                    }
                    match result {
                        Ok(entries) => {
                            p.set_entries(entries, show_hidden);
                            p.free_space = free;
                        }
                        Err(e) => {
                            p.loading = false;
                            p.error = Some(e);
                            p.entries.clear();
                            p.rebuild_view(show_hidden);
                            // Connexion perdue : le serveur reste « connecté »,
                            // la prochaine action se reconnecte toute seule.
                        }
                    }
                }
                Event::Connected { server, attempt, result } => self.on_connected(server, attempt, result),
                Event::OpDone { refresh, error, reselect, rename_after } => {
                    if let Some(e) = error {
                        self.toast(e, true);
                    }
                    if let Some((pane, name)) = reselect {
                        self.panes[pane].reselect = Some(name);
                    }
                    if let Some((pane, name)) = rename_after {
                        let parent = self.panes[pane].loc.clone();
                        self.rename = Some(RenameDialog { pane, parent, old: name.clone(), new: name, focus: true });
                    }
                    self.refresh_locations(&refresh);
                }
            }
        }
    }

    fn tick_jobs(&mut self) {
        let mut finished = Vec::new();
        for job in &mut self.jobs {
            if job.tick() {
                finished.push((job.refresh.clone(), job.after.clone(), job.progress.phase(), job.title.clone(), job.progress.error_count()));
            }
        }
        for (refresh, after, phase, title, errors) in finished {
            self.refresh_locations(&refresh);
            if phase == ferrite_core::Phase::Done {
                match after {
                    Some(After::Open(p)) => spawn_detached("open", &[p.as_os_str()]),
                    Some(After::QuickLook(p)) => quicklook(&[p]),
                    None => {}
                }
            } else if phase == ferrite_core::Phase::Failed {
                self.toast(format!("{title} : {errors} erreur(s)"), true);
            }
        }
        if self.jobs.iter().any(Job::running) {
            self.ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    // ------------------------------------------------------------------- UI

    /// Barre d'outils façon Finder : précédent/suivant, titre, présentations,
    /// double panneau, transferts, menu, recherche. Glisser dans le vide
    /// déplace la fenêtre, double-clic l'agrandit.
    fn toolbar_ui(&mut self, ui: &mut Ui, pal: Pal) {
        let ctx = ui.ctx().clone();
        let rect = ui.max_rect();
        let bg = ui.interact(rect, Id::unique("toolbar-drag"), Sense::click_and_drag());
        if bg.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if bg.double_clicked() {
            let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        let cy = rect.center().y;
        let idx = self.active;

        // Précédent / suivant.
        let back = !self.panes[idx].back.is_empty();
        let fwd = !self.panes[idx].fwd.is_empty();
        let (nav, resps) = capsule(
            ui,
            pal,
            pos2(rect.left() + 10.0, cy),
            &[Btn::new(Glyph::ChevronLeft, "Précédent (⌘[)").enabled(back), Btn::new(Glyph::ChevronRight, "Suivant (⌘])").enabled(fwd)],
            true,
        );
        match clicked(&resps) {
            Some(0) => self.handle_pane_action(idx, PaneAction::Back),
            Some(1) => self.handle_pane_action(idx, PaneAction::Forward),
            _ => {}
        }

        // À droite : recherche, menu, transferts, double panneau, présentations.
        let mut right = rect.right() - 12.0;
        let search_w = (rect.width() * 0.22).clamp(120.0, 210.0);
        let search = egui::Rect::from_min_max(pos2(right - search_w, cy - 16.0), pos2(right, cy + 16.0));
        self.search_field(ui, pal, search);
        right = search.left() - 10.0;

        let (more_rect, more) = capsule_at_right(ui, pal, right, cy, &[Btn::new(Glyph::Ellipsis, "Plus d'options")]);
        right = more_rect.left() - 10.0;
        egui::Popup::menu(&more[0])
            .id(Id::unique("more-menu"))
            .align(egui::RectAlign::BOTTOM_END)
            .gap(6.0)
            .width(240.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
            .show(|ui| self.more_menu(ui));

        let running: Vec<&Job> = self.jobs.iter().filter(|j| j.running()).collect();
        let frac = if running.is_empty() {
            None
        } else {
            let (d, t) = running.iter().fold((0u64, 0u64), |(d, t), j| {
                (d + j.progress.done_bytes.load(Ordering::Relaxed), t + j.progress.total_bytes.load(Ordering::Relaxed))
            });
            Some(if t == 0 { 0.0 } else { d as f32 / t as f32 })
        };
        let dual = self.settings.dual_pane;
        let view = self.settings.views[idx];
        let mut btns = vec![Btn::new(Glyph::Dual, "Double panneau : copier d'un côté à l'autre (Tab, F5, F6)").on(dual)];
        if !self.jobs.is_empty() {
            btns.push(Btn::new(Glyph::Transfers, "Transferts").on(self.settings.show_transfers).progress(frac));
        }
        let (tools_rect, resps) = capsule_at_right(ui, pal, right, cy, &btns);
        right = tools_rect.left() - 10.0;
        match clicked(&resps) {
            Some(0) => {
                self.settings.dual_pane = !dual;
                if dual {
                    self.active = 0;
                }
                self.settings.save();
            }
            Some(1) => {
                self.settings.show_transfers = !self.settings.show_transfers;
                self.settings.save();
            }
            _ => {}
        }
        let (views_rect, resps) = capsule_at_right(
            ui,
            pal,
            right,
            cy,
            &[
                Btn::new(Glyph::Grid, "Présentation par icônes (⌘1)").on(view == ViewMode::Icons),
                Btn::new(Glyph::List, "Présentation par liste (⌘2)").on(view == ViewMode::List),
            ],
        );
        match clicked(&resps) {
            Some(0) => self.set_view(idx, ViewMode::Icons),
            Some(1) => self.set_view(idx, ViewMode::List),
            _ => {}
        }

        // Titre : dossier du panneau actif.
        let title_left = nav.right() + 14.0;
        let title_rect = egui::Rect::from_min_max(pos2(title_left, rect.top()), pos2(views_rect.left() - 12.0, rect.bottom()));
        if title_rect.width() > 30.0 {
            let title = location_title(&self.panes[idx].loc);
            let galley = ui.painter().layout_no_wrap(title, theme::font(15.0, Weight::Bold), pal.text);
            ui.painter().with_clip_rect(title_rect).galley(pos2(title_left, cy - galley.size().y / 2.0), galley, pal.text);
        }
    }

    /// Champ « Rechercher » : filtre le dossier à la frappe, Entrée cherche
    /// dans les sous-dossiers, un chemin (`/…`, `~/…`) puis Entrée y va.
    fn search_field(&mut self, ui: &mut Ui, pal: Pal, r: egui::Rect) {
        let idx = self.active;
        let p = ui.painter().clone();
        let id = Id::unique(("search", idx));
        let focused = ui.memory(|m| m.has_focus(id));
        p.rect_filled(r, CornerRadius::same(16), pal.capsule);
        p.rect_stroke(r, CornerRadius::same(16), egui::Stroke::new(1.0, if focused { pal.accent } else { pal.capsule_stroke }), egui::StrokeKind::Inside);
        icons::glyph(&p, egui::Rect::from_center_size(pos2(r.left() + 17.0, r.center().y), vec2(14.0, 14.0)), Glyph::Search, pal.text2);
        let edit_rect = egui::Rect::from_min_max(pos2(r.left() + 30.0, r.top() + 7.0), pos2(r.right() - 26.0, r.bottom() - 6.0));
        let show_hidden = self.settings.show_hidden;
        let pane = &mut self.panes[idx];
        let resp = ui.put(
            edit_rect,
            egui::TextEdit::singleline(&mut pane.filter)
                .id(id)
                .frame(egui::Frame::NONE)
                .hint_text(RichText::new("Rechercher").color(pal.text3))
                .font(FontId::proportional(13.0))
                .desired_width(edit_rect.width()),
        );
        if pane.focus_filter {
            resp.request_focus();
            pane.focus_filter = false;
        }
        if resp.changed() {
            pane.rebuild_view(show_hidden);
        }
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            pane.filter.clear();
            pane.rebuild_view(show_hidden);
            resp.surrender_focus();
        }
        if !pane.filter.is_empty() {
            let x = egui::Rect::from_center_size(pos2(r.right() - 14.0, r.center().y), vec2(14.0, 14.0));
            let xr = ui.interact(x, Id::unique(("search-clear", idx)), Sense::click());
            p.circle_filled(x.center(), 7.0, if xr.hovered() { pal.text2 } else { pal.text3 });
            let c = x.center();
            let s = egui::Stroke::new(1.4, pal.capsule);
            p.line_segment([c + vec2(-2.6, -2.6), c + vec2(2.6, 2.6)], s);
            p.line_segment([c + vec2(2.6, -2.6), c + vec2(-2.6, 2.6)], s);
            if xr.clicked() {
                pane.filter.clear();
                pane.rebuild_view(show_hidden);
            }
        }
        if resp.has_focus() || resp.gained_focus() {
            self.panes[idx].selected.clear();
        }
        if enter {
            let q = self.panes[idx].filter.trim().to_string();
            if !q.is_empty() {
                self.handle_pane_action(idx, PaneAction::Search(q));
            }
        }
    }

    fn more_menu(&mut self, ui: &mut Ui) {
        let idx = self.active;
        if ui.add_enabled(self.panes[idx].loc.is_container(), egui::Button::new("Nouveau dossier").shortcut_text("⇧⌘N")).clicked() {
            self.handle_pane_action(idx, PaneAction::NewFolder);
        }
        if ui.button("Se connecter à un serveur…").clicked() {
            self.connect = Some(ConnectDialog { input: String::new(), name: String::new(), error: None, focus: true });
        }
        ui.separator();
        let label = if self.settings.show_hidden { "Masquer les fichiers invisibles" } else { "Afficher les fichiers invisibles" };
        if ui.add(egui::Button::new(label).shortcut_text("⇧⌘.")).clicked() {
            self.handle_pane_action(idx, PaneAction::ToggleHidden);
        }
        if ui.add(egui::Button::new("Actualiser").shortcut_text("⌘R")).clicked() {
            self.handle_pane_action(idx, PaneAction::Refresh);
        }
        if self.settings.views[idx] == ViewMode::Icons {
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Taille des icônes");
                let mut s = self.settings.icon_size;
                if ui.add(egui::Slider::new(&mut s, 32.0..=128.0).show_value(false)).changed() {
                    self.settings.icon_size = s.round();
                    self.settings.save();
                }
            });
        }
        ui.separator();
        if ui.add(egui::Button::new("Réglages…").shortcut_text("⌘,")).clicked() {
            self.settings_open = true;
        }
    }

    fn set_view(&mut self, idx: usize, view: ViewMode) {
        if self.settings.views[idx] != view {
            self.settings.views[idx] = view;
            self.settings.save();
        }
    }

    fn sidebar_item(&mut self, ui: &mut Ui, pal: Pal, label: &str, target: Option<Location>, glyph: Glyph, badge: Option<Color32>) -> egui::Response {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
        let item = rect.shrink2(vec2(10.0, 0.0));
        let active_loc = &self.panes[self.active].loc;
        let current = target.as_ref().is_some_and(|t| t == active_loc);
        let p = ui.painter();
        if current {
            p.rect_filled(item, CornerRadius::same(8), pal.sidebar_sel);
        } else if resp.hovered() {
            p.rect_filled(item, CornerRadius::same(8), pal.hover);
        }
        let dnd = target.as_ref().is_some_and(Location::is_container) && resp.dnd_hover_payload::<DragItems>().is_some();
        if dnd {
            p.rect_stroke(item, CornerRadius::same(8), Stroke::new(2.0, pal.accent), egui::StrokeKind::Inside);
        }
        let icon = egui::Rect::from_center_size(pos2(item.left() + 19.0, item.center().y), vec2(17.0, 17.0));
        icons::glyph(p, icon, glyph, pal.sidebar_icon);
        if let Some(c) = badge {
            p.circle_filled(icon.right_bottom() + vec2(0.0, -1.0), 4.2, pal.sidebar);
            icons::status_dot(p, icon.right_bottom() + vec2(0.0, -1.0), c);
        }
        let font = if current { theme::font(13.0, Weight::Semibold) } else { FontId::proportional(13.0) };
        p.with_clip_rect(item).text(pos2(item.left() + 36.0, item.center().y), Align2::LEFT_CENTER, label, font, pal.text);
        if let Some(t) = &target {
            if resp.clicked() {
                self.navigate(self.active, t.clone());
            }
            if t.is_container() {
                if let Some(payload) = resp.dnd_release_payload::<DragItems>() {
                    let mv = ui.input(|i| i.modifiers.command);
                    self.handle_pane_action(self.active, PaneAction::Drop { items: payload.items.clone(), target: t.clone(), mv });
                }
            }
        }
        resp
    }

    fn sidebar_ui(&mut self, ui: &mut Ui, pal: Pal) {
        if self.volumes_at.elapsed() > Duration::from_secs(3) {
            self.volumes = list_volumes();
            self.volumes_at = Instant::now();
        }
        // Bande du haut (boutons de fenêtre) : sert à déplacer la fenêtre.
        let top = egui::Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), macos::TOOLBAR_H));
        let drag = ui.interact(top, Id::unique("sidebar-drag"), Sense::click_and_drag());
        if drag.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        ui.add_space(macos::TOOLBAR_H + 2.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            section(ui, pal, "Favoris");
            let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
            let user = home.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Départ".into());
            let fav: [(&str, Option<PathBuf>, Glyph); 8] = [
                ("Applications", Some(PathBuf::from("/Applications")), Glyph::Applications),
                ("Bureau", dirs::desktop_dir(), Glyph::Desktop),
                ("Documents", dirs::document_dir(), Glyph::Documents),
                ("Téléchargements", dirs::download_dir(), Glyph::Downloads),
                (&user, Some(home.clone()), Glyph::Home),
                ("Images", dirs::picture_dir(), Glyph::Pictures),
                ("Vidéos", dirs::video_dir(), Glyph::Movies),
                ("Musique", dirs::audio_dir(), Glyph::Music),
            ];
            for (label, dir, glyph) in fav {
                if let Some(d) = dir.filter(|d| d.is_dir()) {
                    self.sidebar_item(ui, pal, label, Some(Location::Local(d)), glyph, None);
                }
            }

            ui.add_space(10.0);
            section(ui, pal, "Emplacements");
            let root_name = macos::display_name(Path::new("/")).unwrap_or_else(|| "Macintosh HD".into());
            self.sidebar_item(ui, pal, &root_name, Some(Location::Local(PathBuf::from("/"))), Glyph::Drive, None);
            for (name, path) in self.volumes.clone() {
                let resp = self.sidebar_item(ui, pal, &name, Some(Location::Local(path.clone())), Glyph::ExternalDrive, None);
                // Bouton d'éjection, comme dans le Finder.
                let ej = egui::Rect::from_center_size(pos2(resp.rect.right() - 26.0, resp.rect.center().y), vec2(18.0, 18.0));
                let ejr = ui.interact(ej, Id::unique(("eject", &name)), Sense::click()).on_hover_text("Éjecter");
                if resp.hovered() || ejr.hovered() {
                    icons::glyph(ui.painter(), ej.shrink(3.0), Glyph::Eject, if ejr.hovered() { pal.text } else { pal.text3 });
                }
                if ejr.clicked() {
                    spawn_detached("diskutil", &["eject".as_ref(), path.as_os_str()]);
                    self.toast(format!("Éjection de « {name} »…"), false);
                }
            }

            ui.add_space(10.0);
            section(ui, pal, "Serveurs Ferrite");
            for i in 0..self.servers.len() {
                if self.servers[i].removed {
                    continue;
                }
                let name = self.servers[i].name.clone();
                let color = self.servers[i].status_color();
                let resp = self.sidebar_item(ui, pal, &name, Some(Location::ServerHome { server: i }), Glyph::Server, Some(color));
                let status = self.servers[i].status_text();
                let resp = resp.on_hover_text(format!("{}\n{}", self.servers[i].host, status));
                resp.context_menu(|ui| {
                    if self.servers[i].client().is_some() {
                        if ui.button("Se déconnecter").clicked() {
                            self.servers[i].disconnect();
                            ui.close();
                        }
                    } else if ui.button("Se connecter").clicked() {
                        self.connect_server(i);
                        ui.close();
                    }
                    if ui.button("Oublier ce serveur").clicked() {
                        self.forget_server(i);
                        ui.close();
                    }
                });
            }
            let resp = self.sidebar_item(ui, pal, "Se connecter…", None, Glyph::Plus, None);
            if resp.clicked() {
                self.connect = Some(ConnectDialog { input: String::new(), name: String::new(), error: None, focus: true });
            }
            ui.add_space(8.0);
        });
    }

    fn panes_ui(&mut self, ui: &mut Ui, pal: Pal) {
        let rect = ui.available_rect_before_wrap();
        let names = self.server_names();
        let modal_open = self.connect.is_some()
            || self.trust.is_some()
            || self.alert.is_some()
            || self.denied.is_some()
            || self.rename.is_some()
            || self.confirm_delete.is_some();
        let keyboard_ok = !ui.ctx().text_edit_focused() && !modal_open;
        let dual = self.settings.dual_pane;
        if std::mem::take(&mut self.tab_pressed) && dual && keyboard_ok {
            self.active = 1 - self.active;
        }
        if keyboard_ok {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::Num1)) {
                self.set_view(self.active, ViewMode::Icons);
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::Num2)) {
                self.set_view(self.active, ViewMode::List);
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::Comma)) {
                self.settings_open = true;
            }
        }
        let count = if dual { 2 } else { 1 };
        let w = rect.width() / count as f32;
        for i in 0..count {
            let r = egui::Rect::from_min_size(pos2(rect.left() + w * i as f32, rect.top()), vec2(w, rect.height()));
            let r = if dual && i == 0 { r.with_max_x(r.right() - 0.5) } else { r };
            self.pane_rects[i] = r;
            let pc = PaneCtx {
                idx: i,
                active: self.active == i,
                keyboard: keyboard_ok && self.active == i,
                show_hidden: self.settings.show_hidden,
                server_names: &names,
                dual,
                view: self.settings.views[i],
                icon_size: self.settings.icon_size,
                pal,
            };
            let icons = &mut self.icons;
            let actions = ui.scope_builder(UiBuilder::new().max_rect(r).id_salt(("pane", i)), |ui| self.panes[i].ui(ui, &pc, icons)).inner;
            for a in actions {
                self.handle_pane_action(i, a);
            }
        }
        if dual {
            let x = rect.left() + w;
            ui.painter().line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(1.0, pal.sep));
            // Panneau actif : fin liseré d'accent en haut.
            let a = self.pane_rects[self.active];
            ui.painter().line_segment([a.left_top() + vec2(0.0, 0.5), a.right_top() + vec2(0.0, 0.5)], Stroke::new(2.0, pal.accent.gamma_multiply(0.85)));
        } else {
            self.pane_rects[1] = egui::Rect::NOTHING;
        }
    }

    fn transfers_ui(&mut self, ui: &mut Ui, pal: Pal) {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(RichText::new("Transferts").font(theme::font(13.0, Weight::Semibold)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Masquer").clicked() {
                    self.settings.show_transfers = false;
                }
                if self.jobs.iter().any(|j| !j.running()) && ui.small_button("Effacer les terminés").clicked() {
                    self.jobs.retain(Job::running);
                }
            });
        });
        ui.add_space(2.0);
        let mut remove = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for job in self.jobs.iter_mut().rev() {
                let r = ui.available_rect_before_wrap();
                ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, pal.sep));
                ui.add_space(6.0);
                egui::Frame::NONE.inner_margin(egui::Margin::symmetric(6, 0)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if let JobUiAction::Remove = job.ui(ui) {
                        remove = Some(job.id);
                    }
                });
                ui.add_space(6.0);
            }
        });
        if let Some(id) = remove {
            self.jobs.retain(|j| j.id != id);
        }
    }

    fn dialogs_ui(&mut self, ctx: &egui::Context) {
        // Connexion.
        if let Some(mut d) = self.connect.take() {
            let mut keep = true;
            let mut submit = false;
            let resp = sheet(ctx, "connect").show(ctx, |ui| {
                ui.set_width(460.0);
                ui.heading("Se connecter à un serveur Ferrite");
                ui.add_space(6.0);
                ui.label("Collez un lien d'invitation (ferrite://…) ou une adresse (nas.local, 192.168.1.10:7744).");
                ui.add_space(6.0);
                let r = ui.add(egui::TextEdit::singleline(&mut d.input).hint_text("ferrite://…").desired_width(f32::INFINITY));
                if d.focus {
                    r.request_focus();
                    d.focus = false;
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    submit = true;
                }
                ui.add(egui::TextEdit::singleline(&mut d.name).hint_text("Nom affiché (facultatif)").desired_width(f32::INFINITY));
                if let Some(e) = &d.error {
                    ui.colored_label(Color32::from_rgb(255, 69, 58), e);
                }
                ui.add_space(14.0);
                let (cancel, ok) = sheet_buttons(ui, "Se connecter", !d.input.trim().is_empty(), false);
                keep &= !cancel;
                submit |= ok;
            });
            if resp.should_close() {
                keep = false;
            }
            if submit {
                match self.open_link(&d.input.clone(), &d.name.clone()) {
                    Ok(()) => keep = false,
                    Err(e) => d.error = Some(e),
                }
            }
            if keep {
                self.connect = Some(d);
            }
        }

        // Première connexion : confiance dans l'empreinte (TOFU).
        if let Some(t) = self.trust.take() {
            let mut choice = None;
            let name = self.servers[t.server].name.clone();
            let host = self.servers[t.server].host.clone();
            sheet(ctx, "trust").show(ctx, |ui| {
                ui.set_width(480.0);
                ui.heading(format!("Première connexion à « {name} »"));
                ui.add_space(6.0);
                ui.label(format!("Ferrite ne connaît pas encore le serveur {host}. Son empreinte est :"));
                ui.add_space(4.0);
                ui.label(RichText::new(t.fp.short()).monospace().size(15.0).strong());
                ui.add_space(4.0);
                ui.label(RichText::new("Comparez-la avec la sortie de `ferrite-server fingerprint` sur le serveur. Une fois acceptée, toute empreinte différente sera refusée.").weak());
                ui.add_space(14.0);
                match sheet_buttons(ui, "Faire confiance et se connecter", true, false) {
                    (true, _) => choice = Some(false),
                    (_, true) => choice = Some(true),
                    _ => {}
                }
            });
            match choice {
                Some(true) => {
                    let slot = &mut self.servers[t.server];
                    slot.fingerprint = Some(t.fp);
                    let _ = self.known.set(&host, t.fp);
                    self.connect_server(t.server);
                }
                Some(false) => self.fail_panes(t.server, "Connexion annulée"),
                None => self.trust = Some(t),
            }
        }

        // Alerte de sécurité : aucun contournement possible ici.
        if let Some((title, msg)) = self.alert.take() {
            let mut close = false;
            sheet(ctx, "alert").show(ctx, |ui| {
                ui.set_width(520.0);
                ui.label(RichText::new(title.as_str()).color(Color32::from_rgb(255, 69, 58)).font(theme::font(16.0, Weight::Bold)));
                ui.add_space(6.0);
                ui.label(msg.as_str());
                ui.add_space(14.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.add(egui::Button::new(RichText::new("Fermer").color(Color32::WHITE)).fill(macos::accent()).min_size(vec2(90.0, 26.0))).clicked();
                });
            });
            if !close {
                self.alert = Some((title, msg));
            }
        }

        // Accès refusé : on montre la commande à exécuter sur le serveur, ou
        // la clé de l'appareil à transmettre.
        if let Some((name, reason)) = self.denied.take() {
            let mut close = false;
            let pk = self.identity.as_ref().map(|i| i.public_key_string()).unwrap_or_default();
            let help = denied_help(&reason, &pk);
            let resp = sheet(ctx, "denied").show(ctx, |ui| {
                ui.set_width(520.0);
                ui.heading(format!("Accès refusé par « {name} »"));
                ui.add_space(6.0);
                ui.label(help.text.as_str());
                ui.add_space(8.0);
                let copy = match &help.command {
                    Some(cmd) => cmd.as_str(),
                    None => {
                        ui.label("Clé publique de cet appareil :");
                        pk.as_str()
                    }
                };
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(RichText::new(copy).monospace().small()).wrap());
                    if ui.small_button("Copier").clicked() {
                        ui.ctx().copy_text(copy.to_string());
                    }
                });
                ui.add_space(14.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.add(egui::Button::new(RichText::new("Fermer").color(Color32::WHITE)).fill(macos::accent()).min_size(vec2(90.0, 26.0))).clicked();
                });
            });
            if !close && !resp.should_close() {
                self.denied = Some((name, reason));
            }
        }

        // Renommer.
        if let Some(mut d) = self.rename.take() {
            let mut done = None;
            let resp = sheet(ctx, "rename").show(ctx, |ui| {
                ui.set_width(380.0);
                ui.heading("Renommer");
                ui.add_space(6.0);
                let r = ui.add(egui::TextEdit::singleline(&mut d.new).desired_width(f32::INFINITY));
                if d.focus {
                    r.request_focus();
                    d.focus = false;
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    done = Some(true);
                }
                ui.add_space(14.0);
                match sheet_buttons(ui, "Renommer", !d.new.trim().is_empty(), false) {
                    (true, _) => done = Some(false),
                    (_, true) => done = Some(true),
                    _ => {}
                }
            });
            match done {
                Some(true) => self.do_rename(d),
                Some(false) => {}
                None if resp.should_close() => {}
                None => self.rename = Some(d),
            }
        }

        // Suppression distante : définitive, donc confirmée.
        if let Some(c) = self.confirm_delete.take() {
            let mut choice = None;
            let resp = sheet(ctx, "delete").show(ctx, |ui| {
                ui.set_width(420.0);
                ui.heading("Supprimer du serveur ?");
                ui.add_space(6.0);
                let what = match c.items.len() {
                    1 => format!("« {} »", c.items[0].name()),
                    n => format!("ces {n} éléments"),
                };
                ui.label(format!("{what} sera supprimé définitivement du serveur (pas de corbeille)."));
                ui.add_space(14.0);
                match sheet_buttons(ui, "Supprimer", true, true) {
                    (true, _) => choice = Some(false),
                    (_, true) => choice = Some(true),
                    _ => {}
                }
            });
            match choice {
                Some(true) => {
                    let refresh = self.panes[c.pane].loc.clone();
                    self.delete_remote(c.items, refresh);
                }
                Some(false) => {}
                None if resp.should_close() => {}
                None => self.confirm_delete = Some(c),
            }
        }

        if self.settings_open {
            self.settings_window(ctx);
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.settings_open;
        let mut changed = false;
        let mut forget = None;
        egui::Window::new("Réglages").open(&mut open).collapsible(false).resizable(false).default_width(460.0).show(ctx, |ui| {
            ui.heading("Transferts réseau");
            let t = &mut self.settings.transfer;
            changed |= ui.add(egui::Slider::new(&mut t.parallel, 1..=128).text("fichiers en parallèle")).changed();
            egui::ComboBox::from_label("Compression").selected_text(t.compression.label()).show_ui(ui, |ui| {
                for c in Compression::ALL {
                    changed |= ui.selectable_value(&mut t.compression, c, c.label()).changed();
                }
            });
            egui::ComboBox::from_label("Si le fichier existe").selected_text(t.conflict.label()).show_ui(ui, |ui| {
                for c in ConflictPolicy::ALL {
                    changed |= ui.selectable_value(&mut t.conflict, c, c.label()).changed();
                }
            });
            changed |= ui.checkbox(&mut t.resume, "Reprendre les transferts interrompus").changed();
            ui.add_space(8.0);
            ui.heading("Copie locale");
            changed |= ui.add(egui::Slider::new(&mut self.settings.local_threads, 1..=64).text("fichiers en parallèle")).changed();
            ui.add_space(8.0);
            ui.heading("Identité de cet appareil");
            match &self.identity {
                Ok(id) => {
                    let pk = id.public_key_string();
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(RichText::new(&pk).monospace().small()).wrap());
                        if ui.small_button("Copier").clicked() {
                            ui.ctx().copy_text(pk.clone());
                        }
                    });
                    ui.label(RichText::new(format!("Clé privée : {}", store::config_dir().join("identity.key").display())).small().weak());
                }
                Err(e) => {
                    ui.colored_label(Color32::from_rgb(255, 69, 58), e);
                }
            }
            ui.add_space(8.0);
            ui.heading("Serveurs mémorisés");
            let mut any = false;
            for (i, s) in self.servers.iter().enumerate() {
                if s.removed {
                    continue;
                }
                any = true;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&s.name).strong());
                    ui.label(RichText::new(&s.host).weak());
                    if let Some(fp) = s.fingerprint {
                        ui.label(RichText::new(fp.short()).monospace().small().weak());
                    }
                    if ui.small_button("Oublier").clicked() {
                        forget = Some(i);
                    }
                });
            }
            if !any {
                ui.label(RichText::new("Aucun serveur.").weak());
            }
        });
        if let Some(i) = forget {
            self.forget_server(i);
        }
        if changed {
            self.settings.save();
        }
        self.settings_open = open;
    }

    fn toasts_ui(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|t| t.at.elapsed() < Duration::from_secs(if t.error { 7 } else { 3 }));
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        egui::Area::new(Id::unique("toasts")).anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -16.0)).order(egui::Order::Foreground).show(ctx, |ui| {
            for t in &self.toasts {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(380.0);
                    let color = if t.error { Color32::from_rgb(255, 99, 88) } else { ui.visuals().text_color() };
                    ui.label(RichText::new(&t.text).color(color));
                });
                ui.add_space(6.0);
            }
        });
    }

    fn handle_external_drops(&mut self, ctx: &egui::Context) {
        let (hovering, dropped, pos) = ctx.input(|i| {
            (
                !i.raw.hovered_files.is_empty(),
                i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect::<Vec<_>>(),
                i.pointer.hover_pos(),
            )
        });
        let target_pane = pos.and_then(|p| (0..2).find(|&i| self.pane_rects[i].contains(p))).unwrap_or(self.active);
        if hovering {
            let r = self.pane_rects[target_pane];
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("drop-hl")));
            painter.rect_stroke(r.shrink(3.0), CornerRadius::same(6), Stroke::new(3.0, ctx.global_style().visuals.selection.bg_fill), egui::StrokeKind::Inside);
        }
        if !dropped.is_empty() {
            let items = dropped.into_iter().map(Location::Local).collect();
            let dest = self.panes[target_pane].loc.clone();
            self.active = target_pane;
            self.transfer(items, dest, false);
        }
        // Étiquette qui suit le curseur pendant un glisser interne.
        if let Some(payload) = egui::DragAndDrop::payload::<DragItems>(ctx) {
            if let Some(p) = ctx.pointer_hover_pos() {
                let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("dnd-label")));
                let text = match payload.items.len() {
                    1 => payload.items[0].name(),
                    n => format!("{n} éléments"),
                };
                let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
                let r = egui::Rect::from_min_size(p + vec2(14.0, 10.0), galley.size() + vec2(12.0, 6.0));
                painter.rect_filled(r, CornerRadius::same(5), ctx.global_style().visuals.selection.bg_fill);
                painter.galley(r.min + vec2(6.0, 3.0), galley, Color32::WHITE);
            }
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let title = format!("{} — Ferrite", location_title(&self.panes[self.active].loc));
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}

#[cfg(debug_assertions)]
impl FerriteApp {
    /// Auto-test des clics (voir `macos::post_test_clicks`) : journalise les
    /// appuis reçus par egui sur la sortie d'erreur.
    fn self_test(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        // « x,y » : clic ; « x,y>x2,y2 » : glisser-déposer. Séparés par « ; ».
        let Ok(spec) = std::env::var("FERRITE_TEST_CLICKS") else { return };
        let parse = |p: &str| p.split_once(',').and_then(|(x, y)| Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?)));
        let gestures: Vec<((f64, f64), Option<(f64, f64)>)> = spec
            .split(';')
            .filter_map(|g| match g.split_once('>') {
                Some((a, b)) => Some((parse(a)?, Some(parse(b)?))),
                None => Some((parse(g)?, None)),
            })
            .collect();
        // Un geste toutes les 40 images : déplacement, appui, (glisser), relâchement.
        let f = ctx.cumulative_frame_nr();
        if f >= 40 {
            let (i, step) = (((f - 40) / 40) as usize, (f - 40) % 40);
            if let Some(&((x, y), to)) = gestures.get(i) {
                let (tx, ty) = to.unwrap_or((x, y));
                match step {
                    0 => macos::post_test_event(frame, 0, x, y),
                    6 => macos::post_test_event(frame, 1, x, y),
                    8..=28 if to.is_some() => {
                        let t = (step - 8) as f64 / 20.0;
                        macos::post_test_event(frame, 3, x + (tx - x) * t, y + (ty - y) * t);
                    }
                    32 => macos::post_test_event(frame, 2, tx, ty),
                    _ => {}
                }
            }
        }
        ctx.input(|i| {
            for e in &i.events {
                if let egui::Event::PointerButton { pos, pressed, .. } = e {
                    eprintln!("test : appui {} à ({:.0}, {:.0})", if *pressed { "bas" } else { "haut" }, pos.x, pos.y);
                }
            }
        });
        ctx.request_repaint_after(Duration::from_millis(50));
    }
}

impl eframe::App for FerriteApp {
    /// Le clavier appartient aux panneaux, comme dans le Finder. Sans ce filtre,
    /// egui donne le focus aux boutons avec Tab et les flèches, puis Entrée ou
    /// Espace « clique » le bouton focalisé : Tab puis Entrée ouvrait un
    /// emplacement de la barre latérale au lieu de la sélection. Les champs de
    /// texte gardent leur comportement (Tab passe au champ suivant).
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if ctx.text_edit_focused() {
            return;
        }
        let nav = |k: &Key| matches!(k, Key::Tab | Key::Enter | Key::Space | Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight);
        let keys = raw_input.events.iter().any(|e| matches!(e, egui::Event::Key { key, pressed: true, .. } if nav(key)));
        if keys && let Some(id) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
        raw_input.events.retain(|e| match e {
            egui::Event::Key { key: Key::Tab, pressed, modifiers, .. } if !modifiers.command && !modifiers.alt && !modifiers.ctrl => {
                self.tab_pressed |= *pressed;
                false
            }
            _ => true,
        });
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(debug_assertions)]
        self.self_test(&ctx, _frame);
        self.handle_events();
        self.tick_jobs();

        // Retour au premier plan : on rafraîchit les dossiers locaux.
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if focused && !self.was_focused {
            for i in 0..2 {
                if self.panes[i].loc.is_local() && !matches!(self.panes[i].loc, Location::Search { .. }) {
                    self.request_listing(i);
                }
            }
        }
        self.was_focused = focused;

        let pal = theme::pal(&ctx);
        self.icons.begin_frame();
        // Barre latérale sur toute la hauteur (boutons de fenêtre compris),
        // puis barre d'outils, transferts et panneaux à droite, comme le Finder.
        egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(220.0)
            .size_range(170.0..=340.0)
            .frame(egui::Frame::NONE.fill(pal.sidebar))
            .show(ui, |ui| self.sidebar_ui(ui, pal));
        egui::Panel::top("toolbar")
            .exact_size(macos::TOOLBAR_H)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(pal.toolbar))
            .show(ui, |ui| self.toolbar_ui(ui, pal));
        if self.settings.show_transfers && !self.jobs.is_empty() {
            egui::Panel::bottom("transfers")
                .resizable(true)
                .default_size(170.0)
                .size_range(70.0..=420.0)
                .frame(egui::Frame::NONE.fill(pal.toolbar).inner_margin(egui::Margin { left: 8, right: 8, top: 6, bottom: 2 }))
                .show(ui, |ui| self.transfers_ui(ui, pal));
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(pal.bg)).show(ui, |ui| self.panes_ui(ui, pal));

        self.dialogs_ui(&ctx);
        self.toasts_ui(&ctx);
        self.handle_external_drops(&ctx);
        self.update_title(&ctx);
    }
}

// ------------------------------------------------------------------ utilitaires

/// Feuille modale façon macOS : marges généreuses, coins arrondis.
fn sheet(ctx: &egui::Context, id: &str) -> Modal {
    Modal::new(Id::unique(id)).frame(egui::Frame::popup(&ctx.global_style()).inner_margin(22).corner_radius(14))
}

/// Boutons d'une feuille : à droite, l'action principale en couleur.
/// Renvoie (annuler, valider).
fn sheet_buttons(ui: &mut Ui, primary: &str, enabled: bool, destructive: bool) -> (bool, bool) {
    let mut out = (false, false);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let fill = if destructive { Color32::from_rgb(255, 69, 58) } else { macos::accent() };
        let b = egui::Button::new(RichText::new(primary).color(Color32::WHITE)).fill(fill).min_size(vec2(96.0, 26.0));
        out.1 = ui.add_enabled(enabled, b).clicked();
        out.0 = ui.add(egui::Button::new("Annuler").min_size(vec2(84.0, 26.0))).clicked();
    });
    out
}

/// Titre de section de la barre latérale (« Favoris », « Emplacements »).
fn section(ui: &mut Ui, pal: Pal, title: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    ui.painter().text(pos2(r.left() + 18.0, r.center().y + 2.0), Align2::LEFT_CENTER, title, theme::font(11.0, Weight::Semibold), pal.text3);
}

/// Bouton d'une capsule de la barre d'outils.
struct Btn {
    glyph: Glyph,
    tip: &'static str,
    enabled: bool,
    on: bool,
    /// Bouton à deux états (présentation, double panneau…).
    toggle: bool,
    progress: Option<f32>,
}

impl Btn {
    fn new(glyph: Glyph, tip: &'static str) -> Self {
        Btn { glyph, tip, enabled: true, on: false, toggle: false, progress: None }
    }
    fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    fn on(mut self, on: bool) -> Self {
        self.on = on;
        self.toggle = true;
        self
    }
    fn progress(mut self, progress: Option<f32>) -> Self {
        self.progress = progress;
        self
    }
}

const CAP_H: f32 = 32.0;
const SEG_W: f32 = 38.0;

/// Groupe de boutons en capsule, comme dans la barre d'outils du Finder.
fn capsule(ui: &mut Ui, pal: Pal, left_center: egui::Pos2, btns: &[Btn], dividers: bool) -> (egui::Rect, Vec<egui::Response>) {
    let w = SEG_W * btns.len() as f32 + 4.0;
    let r = egui::Rect::from_min_size(pos2(left_center.x, left_center.y - CAP_H / 2.0), vec2(w, CAP_H));
    let p = ui.painter().clone();
    p.rect_filled(r, CornerRadius::same(16), pal.capsule);
    p.rect_stroke(r, CornerRadius::same(16), Stroke::new(1.0, pal.capsule_stroke), egui::StrokeKind::Inside);
    let mut out = Vec::with_capacity(btns.len());
    for (i, b) in btns.iter().enumerate() {
        let seg = egui::Rect::from_min_size(pos2(r.left() + 2.0 + SEG_W * i as f32, r.top() + 2.0), vec2(SEG_W, CAP_H - 4.0));
        let sense = if b.enabled { Sense::click() } else { Sense::hover() };
        let resp = ui.interact(seg, Id::unique(("capsule", b.tip)), sense).on_hover_text(b.tip);
        resp.widget_info(|| {
            if b.toggle { egui::WidgetInfo::selected(egui::Role::Button, b.enabled, b.on, b.tip) } else { egui::WidgetInfo::labeled(egui::Role::Button, b.enabled, b.tip) }
        });
        if b.on {
            p.rect_filled(seg, CornerRadius::same(14), pal.capsule_on);
        } else if resp.hovered() && b.enabled {
            p.rect_filled(seg, CornerRadius::same(14), pal.capsule_hover);
        }
        if dividers && i > 0 {
            p.line_segment([seg.left_top() + vec2(0.0, 7.0), seg.left_bottom() + vec2(0.0, -7.0)], Stroke::new(1.0, pal.capsule_stroke));
        }
        let color = if b.enabled { pal.text } else { pal.text3.gamma_multiply(0.7) };
        icons::glyph(&p, egui::Rect::from_center_size(seg.center(), vec2(16.0, 16.0)), b.glyph, color);
        if let Some(f) = b.progress {
            icons::progress_ring(&p, seg.center(), 10.5, f, Color32::TRANSPARENT, pal.accent);
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        out.push(resp);
    }
    (r, out)
}

fn capsule_at_right(ui: &mut Ui, pal: Pal, right: f32, cy: f32, btns: &[Btn]) -> (egui::Rect, Vec<egui::Response>) {
    let w = SEG_W * btns.len() as f32 + 4.0;
    capsule(ui, pal, pos2(right - w, cy), btns, false)
}

fn clicked(resps: &[egui::Response]) -> Option<usize> {
    resps.iter().position(egui::Response::clicked)
}

fn list_volumes() -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir("/Volumes") else { return Vec::new() };
    let root_dev = std::fs::metadata("/").map(|m| std::os::unix::fs::MetadataExt::dev(&m)).ok();
    let mut v: Vec<(String, PathBuf)> = rd
        .filter_map(Result::ok)
        .filter(|e| {
            // On masque l'alias du disque système (« Macintosh HD » → /).
            let dev = std::fs::metadata(e.path()).map(|m| std::os::unix::fs::MetadataExt::dev(&m)).ok();
            dev.is_some() && dev != root_dev && browsable(&e.path())
        })
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .filter(|(n, _)| !n.starts_with('.'))
        .collect();
    v.sort();
    v
}

/// Comme le Finder : les volumes montés « nobrowse » (Recovery, VM…) sont masqués.
fn browsable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY : chemin C valide, structure de sortie initialisée.
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return false;
    }
    st.f_flags & libc::MNT_DONTBROWSE as u32 == 0
}

fn io_message(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => {
            "Accès refusé. Pour certains dossiers, autorisez Ferrite dans Réglages Système → Confidentialité → Accès complet au disque.".into()
        }
        std::io::ErrorKind::NotFound => "Introuvable".into(),
        _ => e.to_string(),
    }
}

fn free_space(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some(st.f_bavail as u64 * st.f_bsize as u64)
}

fn spawn_detached(cmd: &str, args: &[&std::ffi::OsStr]) {
    match std::process::Command::new(cmd).args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => eprintln!("{cmd} : {e}"),
    }
}

fn quicklook(paths: &[PathBuf]) {
    let mut args: Vec<&std::ffi::OsStr> = vec!["-p".as_ref()];
    args.extend(paths.iter().map(|p| p.as_os_str()));
    spawn_detached("qlmanage", &args);
}

/// Chemins distants d'éléments d'un même serveur et d'un même partage.
fn remote_paths(items: &[Location], server: usize, share: &str) -> Option<Vec<String>> {
    items
        .iter()
        .map(|l| match l {
            Location::Remote { server: s, share: sh, path } if *s == server && sh == share => Some(path.clone()),
            _ => None,
        })
        .collect()
}

fn same_volume(items: &[Location], target: &Location) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Some(src), Some(dst)) = (items.first().and_then(Location::local_path), target.local_path()) else {
        return false;
    };
    match (std::fs::symlink_metadata(src), std::fs::metadata(dst)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev(),
        _ => false,
    }
}

/// Duplique dans le même dossier avec `cp -c` (clonage APFS : instantané, sans espace disque).
fn duplicate(sources: &[PathBuf], p: &Progress) {
    p.add_total(sources.len() as u64, 0);
    p.set_phase(ferrite_core::Phase::Transferring);
    for src in sources {
        let Some(name) = src.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        let mut n = 2;
        let target = loop {
            let stem_copy = match name.rsplit_once('.') {
                Some((stem, ext)) if !stem.is_empty() && !src.is_dir() => format!("{stem} copie.{ext}"),
                _ => format!("{name} copie"),
            };
            let candidate = if n == 2 { src.with_file_name(&stem_copy) } else { src.with_file_name(numbered_name(&stem_copy, n - 1)) };
            if candidate.symlink_metadata().is_err() {
                break candidate;
            }
            n += 1;
        };
        let ok = std::process::Command::new("cp").arg("-cRp").arg(src).arg(&target).status().map(|s| s.success()).unwrap_or(false);
        if ok {
            p.file_done();
        } else {
            p.error(format!("duplication de {name} impossible"));
        }
    }
    p.finish(true);
}

/// Recherche récursive parallèle (niveau par niveau), interrompue dès que le
/// panneau change d'emplacement. Ne garde que les correspondances.
fn search_local(root: &Path, query: &str, show_hidden: bool, gens: &AtomicU64, seq: u64) -> Vec<Entry> {
    const MAX: usize = 20_000;
    let q = query.to_lowercase();
    let mut level: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    let mut out = Vec::new();
    while !level.is_empty() && out.len() < MAX && gens.load(Ordering::Relaxed) == seq {
        let results: Vec<_> = level.par_iter().map(|(abs, rel)| (abs, rel, ferrite_core::list::list_dir(abs))).collect();
        let mut next = Vec::new();
        for (abs, rel, res) in results {
            let Ok(entries) = res else { continue };
            for mut e in entries {
                if e.hidden && !show_hidden {
                    continue;
                }
                let child = paths::join(rel, &e.name);
                if e.kind == EntryKind::Dir && !e.name.ends_with(".app") {
                    next.push((abs.join(&e.name), child.clone()));
                }
                if e.name.to_lowercase().contains(&q) {
                    e.name = child;
                    out.push(e);
                }
            }
        }
        level = next;
    }
    out.truncate(MAX);
    out
}
