//! Traitement des requêtes. Chaque requête arrive sur son propre flux QUIC.
//!
//! Sécurité, à chaque requête :
//! 1. la clé de la session est revérifiée (révocation instantanée), et de
//!    nouveau en cours de lecture et juste avant la publication d'un envoi ;
//! 2. le droit sur le partage est contrôlé (lecture / écriture) ;
//! 3. le chemin est assaini (`..`, NUL, longueur, noms réservés) ;
//! 4. tout accès disque passe par le bac à sable `cap-std` du partage : même un
//!    lien symbolique malveillant ne peut pas sortir du dossier partagé.
//!
//! Robustesse : chaque lecture ou écriture réseau doit progresser en moins de
//! [`wire::IDLE`], les opérations lourdes sont plafonnées pour tout le serveur
//! (réponse `Busy` au-delà) et les listes sont découpées en trames bornées.

use crate::fsutil;
use crate::media::{self, MediaCache, media_kind, read_meta};
use crate::server::{Session, Share, State};
use crate::users::{Access, UserView};
use crate::wire;
use cap_std::fs::{Dir, MetadataExt as _, OpenOptions};
use ferrite_core::entry::{system_time_to_unix, unix_to_system_time};
use ferrite_core::{Entry, EntryKind};
use ferrite_net::client::part_path;
use ferrite_net::paths::{self, PathError};
use crate::sigcache::Key;
use ferrite_net::delta;
use ferrite_net::pipe::{self, Basis, ReadItem};
use ferrite_net::proto::{self, ErrorCode, LIST_BATCH, MAX_FRAME, MediaItem, Msg, WriteMode, kind};
use quinn::{RecvStream, SendStream, VarInt};
use rayon::prelude::*;
use std::collections::HashSet;
use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::SemaphorePermit;
use tracing::info;

/// Opérations lourdes simultanées (lecture, écriture, parcours, médias,
/// suppressions) pour tout le serveur. Chacune occupe un thread du pool
/// bloquant de tokio (512 par défaut) : on en garde la moitié pour le reste.
pub const MAX_HEAVY_OPS: usize = 256;
/// Budget estimé d'une trame de liste (bien en dessous de `MAX_FRAME`).
pub const LIST_BUDGET: usize = 1024 * 1024;
/// Estimation du coût d'une entrée hors nom (type, taille, dates, options).
const ENTRY_OVERHEAD: usize = 40;
const MEDIA_OVERHEAD: usize = 64;
/// Pendant une lecture, la clé est revérifiée toutes les N trames (≈ 64 Mio).
const REVOKE_CHECK_FRAMES: u32 = 64;

/// Erreur renvoyée au client (sans jamais divulguer de chemin absolu du serveur).
#[derive(Debug)]
pub struct HErr {
    code: ErrorCode,
    message: String,
}

type HResult<T> = Result<T, HErr>;

fn herr(code: ErrorCode, message: impl Into<String>) -> HErr {
    HErr { code, message: message.into() }
}

impl From<io::Error> for HErr {
    fn from(e: io::Error) -> Self {
        let code = match e.kind() {
            io::ErrorKind::NotFound => ErrorCode::NotFound,
            io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
            io::ErrorKind::AlreadyExists => ErrorCode::AlreadyExists,
            io::ErrorKind::InvalidInput => ErrorCode::InvalidPath,
            _ => ErrorCode::Io,
        };
        let message = match code {
            ErrorCode::NotFound => "introuvable".to_string(),
            ErrorCode::PermissionDenied => "accès refusé".to_string(),
            ErrorCode::AlreadyExists => "existe déjà".to_string(),
            _ => e.to_string(),
        };
        HErr { code, message }
    }
}

impl From<PathError> for HErr {
    fn from(e: PathError) -> Self {
        herr(ErrorCode::InvalidPath, e.to_string())
    }
}

impl From<anyhow::Error> for HErr {
    fn from(e: anyhow::Error) -> Self {
        herr(ErrorCode::Io, format!("{e:#}"))
    }
}

impl From<tokio::task::JoinError> for HErr {
    fn from(_: tokio::task::JoinError) -> Self {
        herr(ErrorCode::Io, "erreur interne")
    }
}

pub async fn handle_stream(mut send: SendStream, mut recv: RecvStream, session: Arc<Session>, state: Arc<State>) {
    // Révocation instantanée : la clé doit toujours être autorisée.
    let Some(user) = state.users.lookup_key(&session.key) else {
        revoke(&session);
        return;
    };
    let req = match wire::read_msg(&mut recv, wire::MAX_REQUEST).await {
        Ok(m) => m,
        Err(_) => return,
    };
    if let Err(e) = dispatch(req, &mut send, &mut recv, &user, &session, &state).await {
        let _ = wire::write_msg(&mut send, &Msg::error(e.code, e.message)).await;
    }
    let _ = send.finish();
}

fn revoke(session: &Session) {
    info!(target: "audit", user = %session.user, ip = %session.ip, "accès révoqué : déconnexion");
    session.conn.close(VarInt::from_u32(2), b"acces revoque");
}

fn share<'a>(state: &'a State, user: &UserView, name: &str, write: bool) -> HResult<&'a Share> {
    // Même message pour « n'existe pas » et « pas le droit » : on ne révèle pas
    // l'existence des partages d'autrui.
    let Some(share) = state.shares.get(name) else {
        return Err(herr(ErrorCode::NotFound, "partage introuvable"));
    };
    let Some(access) = user.access(name) else {
        return Err(herr(ErrorCode::NotFound, "partage introuvable"));
    };
    if write && (access != Access::Rw || share.read_only) {
        return Err(herr(ErrorCode::PermissionDenied, "partage en lecture seule pour vous"));
    }
    Ok(share)
}

/// Revérifie, en cours d'opération, que la clé est toujours autorisée et
/// garde son droit sur le partage. Clé révoquée : la connexion est coupée.
fn still_allowed(state: &State, session: &Session, share_name: &str, write: bool) -> HResult<()> {
    let Some(user) = state.users.lookup_key(&session.key) else {
        revoke(session);
        return Err(herr(ErrorCode::PermissionDenied, "accès révoqué"));
    };
    share(state, &user, share_name, write).map(|_| ())
}

/// Place d'opération lourde, ou `Busy` si le serveur est saturé.
fn heavy(state: &State) -> HResult<SemaphorePermit<'_>> {
    state.heavy.try_acquire().map_err(|_| herr(ErrorCode::Busy, "serveur occupé, réessayez dans un instant"))
}

fn audit(session: &Session, op: &str, share: &str, path: &str) {
    info!(target: "audit", user = %session.user, ip = %session.ip, op, share, path, "requête");
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> HResult<T> + Send + 'static) -> HResult<T> {
    tokio::task::spawn_blocking(f).await?
}

/// Regroupe des éléments en trames dont la taille estimée reste sous
/// [`LIST_BUDGET`] (et au plus [`LIST_BATCH`] éléments, pour un affichage
/// progressif côté client).
struct Batcher<T> {
    items: Vec<T>,
    bytes: usize,
    budget: usize,
    estimate: fn(&T) -> usize,
}

impl<T> Batcher<T> {
    fn new(budget: usize, estimate: fn(&T) -> usize) -> Self {
        Batcher { items: Vec::new(), bytes: 0, budget, estimate }
    }

    /// Ajoute un élément ; renvoie le lot précédent s'il est plein.
    fn push(&mut self, item: T) -> Option<Vec<T>> {
        let n = (self.estimate)(&item);
        let full = !self.items.is_empty() && (self.bytes + n > self.budget || self.items.len() >= LIST_BATCH);
        let out = full.then(|| {
            self.bytes = 0;
            std::mem::take(&mut self.items)
        });
        self.bytes += n;
        self.items.push(item);
        out
    }

    fn take(&mut self) -> Vec<T> {
        self.bytes = 0;
        std::mem::take(&mut self.items)
    }
}

fn entry_cost(e: &Entry) -> usize {
    e.name.len() + ENTRY_OVERHEAD
}

fn media_cost(m: &MediaItem) -> usize {
    m.path.len() + MEDIA_OVERHEAD
}

async fn dispatch(
    req: Msg,
    send: &mut SendStream,
    recv: &mut RecvStream,
    user: &UserView,
    session: &Session,
    state: &Arc<State>,
) -> HResult<()> {
    match req {
        Msg::Shares => {
            wire::write_msg(send, &Msg::ShareList(state.visible_shares(user))).await?;
        }
        Msg::List { share: s, path } => {
            let sh = share(state, user, &s, false)?;
            let rel = paths::sanitize(&path)?;
            let dir = sh.dir.clone();
            let entries = blocking(move || Ok(list_rel(&dir, &rel)?)).await?;
            send_entries(send, entries).await?;
        }
        Msg::Walk { share: s, path } => {
            let sh = share(state, user, &s, false)?;
            audit(session, "walk", &s, &path);
            let rel = paths::sanitize(&path)?;
            let _permit = heavy(state)?;
            let dir = sh.dir.clone();
            let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<Entry>>(4);
            let walker = tokio::task::spawn_blocking(move || walk(&dir, &rel, &tx));
            let mut batch = Batcher::new(LIST_BUDGET, entry_cost);
            while let Some(chunk) = rx.recv().await {
                for e in chunk {
                    if let Some(out) = batch.push(e) {
                        wire::write_msg(send, &Msg::Entries { entries: out, done: false }).await?;
                    }
                }
            }
            walker.await??;
            wire::write_msg(send, &Msg::Entries { entries: batch.take(), done: true }).await?;
        }
        Msg::Stat { share: s, path } => {
            let sh = share(state, user, &s, false)?;
            let rel = paths::sanitize(&path)?;
            let dir = sh.dir.clone();
            let entry = blocking(move || {
                let md = dir.metadata(&rel)?;
                Ok(entry_from_cap(display_name(&rel), &md))
            })
            .await?;
            wire::write_msg(send, &Msg::StatResult(entry)).await?;
        }
        Msg::Read { share: s, path, offset, compress } => {
            let sh = share(state, user, &s, false)?;
            audit(session, "read", &s, &path);
            let rel = paths::sanitize(&path)?;
            let _permit = heavy(state)?;
            let dir = sh.dir.clone();
            let (file, size, mtime, exec) = blocking(move || {
                let f = dir.open(&rel)?.into_std();
                let md = f.metadata()?;
                if md.is_dir() {
                    return Err(herr(ErrorCode::BadRequest, "c'est un dossier"));
                }
                let mtime = md.modified().ok().map(system_time_to_unix);
                Ok((f, md.len(), mtime, pipe::is_exec(&md)))
            })
            .await?;
            let offset = if offset > size { 0 } else { offset };
            wire::write_msg(send, &Msg::ReadStart { size, mtime, offset, exec }).await?;
            let rx = pipe::spawn_reader(file, offset, Some(size - offset), compress);
            stream_file(rx, send, state, session, &s).await?;
        }
        Msg::ReadDelta { share: s, path, compress, avg, count } => {
            let sh = share(state, user, &s, false)?;
            audit(session, "read-delta", &s, &path);
            let rel = paths::sanitize(&path)?;
            let _permit = heavy(state)?;
            // Empreintes des morceaux que le client possède déjà.
            let list = read_list(recv, count as usize, 16).await?;
            let have = delta::decode_hashes(&list, count as usize).map_err(|e| herr(ErrorCode::BadRequest, e.to_string()))?;
            let (file, size, mtime, exec) = open_for_read(sh, rel).await?;
            if !delta::eligible(size) {
                return Err(herr(ErrorCode::Unsupported, "taille hors du transfert différentiel"));
            }
            // Découpage en cache (SSD) avec le BLAKE3 entier : seules les
            // parties à envoyer sont lues sur le disque.
            let cache = state.sigs.clone();
            let (file, key, cached) = blocking(move || {
                let key = Key::of(&file.metadata()?, avg);
                let cached = cache.get(&key).and_then(|c| Some((c.chunks, c.whole?)));
                Ok((file, key, cached))
            })
            .await?;
            wire::write_msg(send, &Msg::ReadStart { size, mtime, offset: 0, exec }).await?;
            let rx = match cached {
                Some((chunks, whole)) => delta::spawn_cached_reader(file, chunks, whole, have, compress),
                None => {
                    // Le découpage obtenu au passage est gardé pour la prochaine fois.
                    let cache = state.sigs.clone();
                    let keep: delta::OnDone = Box::new(move |f, chunks, whole| {
                        if f.metadata().is_ok_and(|m| Key::of(&m, avg) == key) {
                            cache.put(&key, &chunks, Some(whole));
                        }
                    });
                    let cacheable = size / u64::from(avg.max(1)) <= delta::MAX_CHUNKS as u64 / 2;
                    delta::spawn_delta_reader(file, avg, have, compress, cacheable.then_some(keep))
                }
            };
            stream_file(rx, send, state, session, &s).await?;
        }
        Msg::Signature { share: s, path } => {
            // Lecture seule suffit : on n'apprend rien de plus qu'en lisant le fichier.
            let sh = share(state, user, &s, false)?;
            audit(session, "signature", &s, &path);
            let rel = paths::sanitize(&path)?;
            let _permit = heavy(state)?;
            let (file, size, ..) = open_for_read(sh, rel).await?;
            if !delta::eligible(size) {
                return Err(herr(ErrorCode::Unsupported, "taille hors du transfert différentiel"));
            }
            let avg = delta::average_for(size);
            // Découpage en cache (SSD) : l'ancienne version n'est pas relue
            // sur le disque dur.
            let cache = state.sigs.clone();
            let chunks = blocking(move || {
                let key = Key::of(&file.metadata()?, avg);
                if let Some(c) = cache.get(&key) {
                    return Ok(c.chunks);
                }
                let chunks = delta::signature(&file, avg)?;
                if Key::of(&file.metadata()?, avg) == key {
                    cache.put(&key, &chunks, None);
                }
                Ok(chunks)
            })
            .await?;
            wire::write_msg(send, &Msg::SignatureResult { avg, count: chunks.len() as u32 }).await?;
            wire::write_frame(send, kind::RAW, &delta::encode_lengths(&chunks)).await?;
            wire::write_frame(send, kind::RAW, &delta::encode_hashes(&chunks)).await?;
        }
        Msg::WriteDelta { share: s, path, size, mtime, mode, exec, basis, count } => {
            let sh = share(state, user, &s, true)?;
            audit(session, "write-delta", &s, &path);
            let rel = paths::sanitize_target(&path)?;
            let base_rel = paths::sanitize(&basis)?;
            let _permit = heavy(state)?;
            let list = read_list(recv, count as usize, 4).await?;
            let chunks = delta::decode_lengths(&list, count as usize).map_err(|e| herr(ErrorCode::BadRequest, e.to_string()))?;
            let (file, base_size, ..) = open_for_read(sh, base_rel).await?;
            // Les morceaux annoncés doivent tenir dans la version de base actuelle.
            if chunks.last().is_some_and(|&(at, len)| at + u64::from(len) > base_size) {
                return Err(herr(ErrorCode::Integrity, "la version de base a changé"));
            }
            let req = WriteReq { rel, size, mtime, resume: false, mode, exec, basis: Some(Basis { file, chunks }) };
            handle_write(state, session, sh, &s, req, send, recv).await?;
        }
        Msg::Write { share: s, path, size, mtime, resume, mode, exec } => {
            let sh = share(state, user, &s, true)?;
            audit(session, "write", &s, &path);
            let rel = paths::sanitize_target(&path)?;
            let _permit = heavy(state)?;
            let req = WriteReq { rel, size, mtime, resume, mode, exec, basis: None };
            handle_write(state, session, sh, &s, req, send, recv).await?;
        }
        Msg::Mkdir { share: s, path } => {
            let sh = share(state, user, &s, true)?;
            audit(session, "mkdir", &s, &path);
            let rel = paths::sanitize_target(&path)?;
            let dir = sh.dir.clone();
            blocking(move || Ok(dir.create_dir_all(&rel)?)).await?;
            wire::write_msg(send, &Msg::Ok).await?;
        }
        Msg::Remove { share: s, path } => {
            let sh = share(state, user, &s, true)?;
            audit(session, "remove", &s, &path);
            let rel = paths::sanitize_target(&path)?;
            let _permit = heavy(state)?;
            let dir = sh.dir.clone();
            blocking(move || {
                let md = dir.symlink_metadata(&rel)?;
                if md.is_dir() { dir.remove_dir_all(&rel)? } else { dir.remove_file(&rel)? }
                Ok(())
            })
            .await?;
            wire::write_msg(send, &Msg::Ok).await?;
        }
        Msg::Rename { share: s, from, to } => {
            let sh = share(state, user, &s, true)?;
            audit(session, "rename", &s, &format!("{from} -> {to}"));
            let from = paths::sanitize_target(&from)?;
            let to = paths::sanitize_target(&to)?;
            let dir = sh.dir.clone();
            blocking(move || rename_entry(&dir, &from, &to)).await?;
            wire::write_msg(send, &Msg::Ok).await?;
        }
        Msg::Media { share: s, path } => {
            let sh = share(state, user, &s, false)?;
            audit(session, "media", &s, &path);
            let rel = paths::sanitize(&path)?;
            let _permit = heavy(state)?;
            let (dir, cache, name) = (sh.dir.clone(), state.media.clone(), s.clone());
            let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<MediaItem>>(4);
            let walker = tokio::task::spawn_blocking(move || media_walk(&dir, &rel, &name, &cache, &META_POOL, |items| tx.blocking_send(items).is_ok()));
            let mut batch = Batcher::new(LIST_BUDGET, media_cost);
            let mut listed: Vec<MediaItem> = Vec::new();
            while let Some(chunk) = rx.recv().await {
                for it in chunk {
                    listed.push(it.clone());
                    if let Some(out) = batch.push(it) {
                        wire::write_msg(send, &Msg::MediaEntries { items: out, done: false }).await?;
                    }
                }
            }
            walker.await??;
            wire::write_msg(send, &Msg::MediaEntries { items: batch.take(), done: true }).await?;
            let cache = state.media.clone();
            tokio::task::spawn_blocking(move || cache.save());
            // Le client va afficher ces photos : leurs miniatures se préparent
            // dès maintenant, en tâche de fond et sans jamais passer devant
            // une demande de l'app.
            warm_thumbnails(state.clone(), s, rel_dir(&path)?, listed);
        }
        Msg::Thumb { share: s, path, max } => {
            let sh = share(state, user, &s, false)?;
            let rel = paths::sanitize_target(&path)?;
            let kind = media_kind(&path).ok_or_else(|| herr(ErrorCode::Unsupported, "ni photo ni vidéo"))?;
            // Pas de place « lourde » ici : l'attente est asynchrone et les
            // générations sont déjà plafonnées par `thumbs.sem`.
            // Tailles normalisées : le cache ne peut pas grossir à coups de variantes.
            let bytes = thumbnail(sh, &s, rel, kind, media::round_thumb_size(max), state, false).await?;
            wire::write_msg(send, &Msg::ThumbData { mime: "image/jpeg".into(), len: bytes.len() as u64 }).await?;
            wire::write_frame(send, kind::RAW, &bytes).await?;
        }
        _ => return Err(herr(ErrorCode::BadRequest, "requête inattendue")),
    }
    Ok(())
}

/// Lit une miniature du cache ; rafraîchit sa date au plus une fois par jour
/// pour que la purge supprime d'abord les moins demandées.
async fn read_cached(path: &Path) -> Option<Vec<u8>> {
    let bytes = tokio::fs::read(path).await.ok()?;
    let p = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let old = std::fs::metadata(&p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > std::time::Duration::from_secs(86_400));
        if old && let Ok(f) = std::fs::OpenOptions::new().write(true).open(&p) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
    });
    Some(bytes)
}

/// Miniature servie depuis le cache, ou générée une fois pour toutes.
///
/// `background` : préparation d'avance. Elle ne lit pas l'image déjà en cache
/// (renvoie un vecteur vide) et ne prend une place de génération que si une
/// est libre : une demande de l'app ne l'attend jamais.
async fn thumbnail(
    sh: &Share,
    share_name: &str,
    rel: PathBuf,
    kind: proto::MediaKind,
    max: u32,
    state: &State,
    background: bool,
) -> HResult<Vec<u8>> {
    // Ouverture dans le bac à sable : c'est ce descripteur, et lui seul, que
    // verront les outils externes (jamais un chemin du partage).
    let dir = sh.dir.clone();
    let rel2 = rel.clone();
    let (file, dev, ino, size, mtime) = blocking(move || {
        let f = dir.open(&rel2)?.into_std();
        let md = f.metadata()?;
        if !md.is_file() {
            return Err(herr(ErrorCode::BadRequest, "pas un fichier"));
        }
        Ok((f, md.dev(), md.ino(), md.len(), md.mtime()))
    })
    .await?;
    let key = blake3::hash(format!("{share_name}\0{}\0{dev}\0{ino}\0{size}\0{mtime}\0{max}", rel.display()).as_bytes())
        .to_hex()
        .to_string();
    let cached = state.thumbs.cache_path(&key);
    let unsupported = || herr(ErrorCode::Unsupported, "miniature impossible pour ce fichier");
    if background {
        if cached.exists() {
            return Ok(Vec::new());
        }
    } else if let Some(b) = read_cached(&cached).await {
        return Ok(b);
    }
    if state.thumbs.failed.lock().unwrap().contains(&key) {
        return Err(unsupported());
    }
    // Une seule génération par miniature : une demande identique en cours
    // (l'app et la préparation d'avance, deux appareils…) est attendue.
    let (_one, _permit);
    if background {
        // Place libre seulement, et aucun verrou tenu pendant l'attente ; si
        // cette miniature est déjà en cours ailleurs, rien à faire.
        let permit = loop {
            match state.thumbs.sem.try_acquire() {
                Ok(p) => break p,
                Err(tokio::sync::TryAcquireError::Closed) => return Err(herr(ErrorCode::Busy, "occupé")),
                Err(tokio::sync::TryAcquireError::NoPermits) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            }
        };
        let Ok(guard) = state.thumbs.lock_for(&key).try_lock() else { return Ok(Vec::new()) };
        if cached.exists() || state.thumbs.failed.lock().unwrap().contains(&key) {
            return Ok(Vec::new());
        }
        (_one, _permit) = (guard, permit);
    } else {
        let guard = state.thumbs.lock_for(&key).lock().await;
        if state.thumbs.failed.lock().unwrap().contains(&key) {
            return Err(unsupported());
        }
        if let Some(b) = read_cached(&cached).await {
            return Ok(b); // produite pendant l'attente
        }
        let permit = state.thumbs.sem.acquire().await.map_err(|_| herr(ErrorCode::Busy, "occupé"))?;
        (_one, _permit) = (guard, permit);
    }

    let parent = cached.parent().map(Path::to_path_buf).unwrap_or_default();
    tokio::fs::create_dir_all(&parent).await?;
    let tmp = parent.join(format!("{key}.{}.part.jpg", ferrite_net::crypto::b64(&ferrite_net::crypto::random_bytes::<6>())));
    let ext = rel.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let res = media::generate(file, &ext, kind, max, &tmp, &state.thumbs.work_dir()).await;
    if let Err(e) = res {
        let _ = tokio::fs::remove_file(&tmp).await;
        let mut failed = state.thumbs.failed.lock().unwrap();
        if failed.len() < 100_000 {
            failed.insert(key);
        }
        return Err(herr(ErrorCode::Unsupported, format!("miniature impossible : {e:#}")));
    }
    let bytes = tokio::fs::read(&tmp).await?;
    if bytes.is_empty() || bytes.len() > 3 * 1024 * 1024 {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(herr(ErrorCode::Unsupported, "miniature invalide"));
    }
    tokio::fs::rename(&tmp, &cached).await?;
    Ok(bytes)
}

/// Dossier demandé, relatif au partage (vide pour la racine).
fn rel_dir(path: &str) -> HResult<PathBuf> {
    let p = paths::sanitize(path)?;
    Ok(if p.as_os_str() == "." { PathBuf::new() } else { p })
}

/// Tailles préparées d'avance : la grille pour toutes les photos, le fil pour
/// les plus récentes (celles qu'on voit en premier en ouvrant l'app).
const WARM_GRID: u32 = 256;
const WARM_FEED: u32 = 1080;
const WARM_FEED_COUNT: usize = 500;

/// Prépare en tâche de fond les miniatures des éléments listés, des plus
/// récents aux plus anciens. Une seule préparation à la fois par dossier ; les
/// générations d'avance n'occupent qu'une partie des places (voir `Thumbs`).
fn warm_thumbnails(state: Arc<State>, share_name: String, base: PathBuf, items: Vec<MediaItem>) {
    if items.is_empty() {
        return;
    }
    let key = format!("{share_name}\0{}", base.display());
    if !state.thumbs.warming.lock().unwrap().insert(key.clone()) {
        return;
    }
    tokio::spawn(async move {
        let mut items = items;
        items.sort_by_key(|it| std::cmp::Reverse(it.taken.or(it.mtime)));
        let jobs: Vec<(usize, u32)> = (0..items.len().min(WARM_FEED_COUNT))
            .flat_map(|i| [(i, WARM_GRID), (i, WARM_FEED)])
            .chain((WARM_FEED_COUNT..items.len()).map(|i| (i, WARM_GRID)))
            .collect();
        let items = Arc::new(items);
        let mut set = tokio::task::JoinSet::new();
        for (i, size) in jobs {
            crate::memguard::wait_for_memory().await;
            let Ok(permit) = state.thumbs.background.clone().acquire_owned().await else { break };
            let (state, items, share_name, base) = (state.clone(), items.clone(), share_name.clone(), base.clone());
            set.spawn(async move {
                let _permit = permit;
                // Partage retiré de la configuration entre-temps : rien à faire.
                let Some(sh) = state.shares.get(&share_name) else { return };
                let it = &items[i];
                let _ = thumbnail(sh, &share_name, base.join(&it.path), it.kind, size, &state, true).await;
            });
            while set.try_join_next().is_some() {}
        }
        while set.join_next().await.is_some() {}
        state.thumbs.warming.lock().unwrap().remove(&key);
    });
}

/// Index des médias d'un partage entier, construit en tâche de fond au
/// démarrage du serveur : à la première ouverture de l'app, la liste sort de
/// l'index (moins d'une seconde) au lieu de lire chaque photo (une à deux
/// minutes pour 25 000 photos sur disque dur). Puis les miniatures se
/// préparent, comme après une liste demandée par l'app.
pub fn prepare_share(state: &Arc<State>, name: &str) -> Option<usize> {
    let sh = state.shares.get(name)?;
    // Fils dédiés, à basse priorité (processeur et disque) : le serveur
    // répond normalement pendant ce temps.
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(16)
        .thread_name(|i| format!("index-{i}"))
        .start_handler(|_| crate::media::lower_thread_priority())
        .build()
        .ok()?;
    let mut items: Vec<MediaItem> = Vec::new();
    let res = media_walk(&sh.dir, Path::new("."), name, &state.media, &pool, |batch| {
        items.extend(batch);
        true
    });
    if res.is_err() {
        return None;
    }
    state.media.save();
    let n = items.len();
    let rt = tokio::runtime::Handle::current();
    let _guard = rt.enter();
    warm_thumbnails(state.clone(), name.to_string(), PathBuf::new(), items);
    Some(n)
}

fn norm(p: &Path) -> String {
    let s = p.to_string_lossy();
    if s == "." {
        return String::new();
    }
    s.strip_prefix("./").unwrap_or(&s).to_string()
}

/// Parcours récursif des médias, métadonnées lues en parallèle et mises en
/// cache. Un parcours mené à son terme retire de l'index les fichiers disparus.
/// Fils de lecture des métadonnées (lectures disque, peu de calcul) : sur
/// disque dur, plus de lectures en file d'attente, c'est moins de temps perdu
/// en déplacements de la tête.
static META_POOL: std::sync::LazyLock<rayon::ThreadPool> = std::sync::LazyLock::new(|| {
    rayon::ThreadPoolBuilder::new().num_threads(32).thread_name(|i| format!("meta-{i}")).build().expect("fils de lecture des métadonnées")
});

/// Parcours récursif des médias, métadonnées lues en parallèle et mises en
/// cache. Un parcours mené à son terme retire de l'index les fichiers disparus.
///
/// 1. Parcours des dossiers : les médias déjà indexés (taille et date
///    inchangées) sont envoyés aussitôt, sans lire le fichier.
/// 2. Les autres sont lus dans une seule file triée par inode, que tous les
///    fils consomment dans l'ordre : la tête du disque balaie le disque d'un
///    bout à l'autre au lieu de sauter d'une zone à l'autre. Mesuré sur un NAS
///    à disques durs, 24 000 photos : 154 s avant, moins d'une minute ainsi.
fn media_walk(dir: &Dir, root: &Path, share: &str, cache: &MediaCache, pool: &rayon::ThreadPool, mut emit: impl FnMut(Vec<MediaItem>) -> bool) -> HResult<()> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut todo = Vec::new();
    let mut stack: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    while let Some((abs, prefix)) = stack.pop() {
        let entries = match list_rel_ino(dir, &abs) {
            Ok(e) => e,
            Err(e) if prefix.is_empty() => return Err(e.into()),
            Err(_) => continue,
        };
        let mut ready = Vec::new();
        for (e, ino) in entries {
            // Fichiers cachés, ._ AppleDouble, @eaDir (Synology)… ignorés.
            if e.hidden || e.name.starts_with('@') || e.name.starts_with("._") {
                continue;
            }
            let rel_name = paths::join(&prefix, &e.name);
            match e.kind {
                EntryKind::Dir => stack.push((abs.join(&e.name), rel_name)),
                EntryKind::File => {
                    let Some(k) = media_kind(&e.name) else { continue };
                    let file = abs.join(&e.name);
                    let key = MediaCache::key(share, &norm(&file));
                    seen.insert(key.clone());
                    match cache.get(&key, e.size, e.mtime) {
                        Some(meta) => ready.push(meta.into_item(rel_name, k, e.size, e.mtime)),
                        None => todo.push((ino, key, file, rel_name, k, e.size, e.mtime)),
                    }
                }
                _ => {}
            }
        }
        if !ready.is_empty() && !emit(ready) {
            return Ok(()); // client parti : parcours incomplet, rien n'est retiré
        }
    }
    if !todo.is_empty() {
        let (t, n) = (std::time::Instant::now(), todo.len());
        todo.sort_unstable_by_key(|t| t.0);
        let stop = std::sync::atomic::AtomicBool::new(false);
        let (tx, rx) = std::sync::mpsc::channel::<MediaItem>();
        let mut alive = true;
        std::thread::scope(|s| {
            let stop = &stop;
            s.spawn(move || {
                pool.install(|| {
                    todo.into_iter().par_bridge().for_each_with(tx, |tx, (_, key, file, rel, k, size, mtime)| {
                        if stop.load(std::sync::atomic::Ordering::Relaxed) {
                            return;
                        }
                        let meta = dir.open(&file).map(|f| read_meta(f.into_std(), k)).unwrap_or_default();
                        cache.put(key, size, mtime, meta.clone());
                        let _ = tx.send(meta.into_item(rel, k, size, mtime));
                    });
                });
            });
            let mut batch = Vec::with_capacity(512);
            for it in rx {
                batch.push(it);
                if batch.len() == 512 && alive && !emit(std::mem::take(&mut batch)) {
                    alive = false;
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            if alive && !batch.is_empty() && !emit(batch) {
                alive = false;
            }
        });
        if n >= 1000 {
            info!("partage « {share} » : métadonnées de {n} médias lues en {:.1} s", t.elapsed().as_secs_f64());
        }
        if !alive {
            return Ok(());
        }
    }
    cache.prune(share, &norm(root), &seen);
    Ok(())
}

struct WriteReq {
    rel: PathBuf,
    size: u64,
    mtime: Option<i64>,
    resume: bool,
    mode: WriteMode,
    exec: bool,
    /// Version de base d'une écriture différentielle.
    basis: Option<Basis>,
}

/// Ouvre un fichier du partage en lecture : (fichier, taille, date, exécutable).
async fn open_for_read(sh: &Share, rel: PathBuf) -> HResult<(std::fs::File, u64, Option<i64>, bool)> {
    let dir = sh.dir.clone();
    blocking(move || {
        let f = dir.open(&rel)?.into_std();
        let md = f.metadata()?;
        if md.is_dir() {
            return Err(herr(ErrorCode::BadRequest, "c'est un dossier"));
        }
        let mtime = md.modified().ok().map(system_time_to_unix);
        Ok((f, md.len(), mtime, pipe::is_exec(&md)))
    })
    .await
}

/// Liste brute qui suit une requête différentielle : exactement `count`
/// éléments de `size` octets, jamais plus que le plafond du différentiel.
async fn read_list(recv: &mut RecvStream, count: usize, size: usize) -> HResult<Vec<u8>> {
    if count > delta::MAX_CHUNKS {
        return Err(herr(ErrorCode::BadRequest, "trop de morceaux"));
    }
    let mut buf = Vec::new();
    match wire::read_frame(recv, &mut buf, count * size).await {
        Ok(Some(kind::RAW)) if buf.len() == count * size => Ok(buf),
        _ => Err(herr(ErrorCode::BadRequest, "liste de morceaux attendue")),
    }
}

/// Envoie les blocs d'un fichier lus par `rx`, puis `ReadDone`. Si le client
/// cesse de lire, l'écriture expire : `rx` est abandonné et le thread de
/// lecture s'arrête de lui-même.
async fn stream_file(
    mut rx: tokio::sync::mpsc::Receiver<io::Result<ReadItem>>,
    send: &mut SendStream,
    state: &State,
    session: &Session,
    share_name: &str,
) -> HResult<()> {
    let mut frames = 0u32;
    while let Some(item) = rx.recv().await {
        match item? {
            ReadItem::Chunk { kind, data, .. } => {
                wire::write_frame(send, kind, &data).await?;
                frames += 1;
                if frames.is_multiple_of(REVOKE_CHECK_FRAMES) {
                    still_allowed(state, session, share_name, false)?;
                }
            }
            ReadItem::End { hash, bytes } => {
                wire::write_msg(send, &Msg::ReadDone { hash, bytes }).await?;
                break;
            }
        }
    }
    Ok(())
}

/// Sépare un chemin assaini en (dossier parent, nom d'un seul composant).
fn split(rel: &Path) -> HResult<(PathBuf, PathBuf)> {
    let name = rel.file_name().ok_or_else(|| herr(ErrorCode::InvalidPath, "chemin invalide"))?;
    let parent = rel.parent().filter(|p| !p.as_os_str().is_empty()).map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    Ok((parent, PathBuf::from(name)))
}

/// Ouvre (ou crée) le fichier partiel et le verrouille. Deux envois vers le
/// même chemin ne peuvent jamais écrire dans le même fichier : le second
/// reçoit `Busy`. Renvoie le fichier et la position de reprise.
fn open_part(pdir: &Dir, part: &Path, resume: bool, size: u64) -> HResult<(std::fs::File, u64)> {
    let busy = || herr(ErrorCode::Busy, "envoi déjà en cours vers ce fichier");
    for _ in 0..8 {
        // Un partiel qui n'est pas un fichier ordinaire à lien unique (lien
        // symbolique, lien physique laissé par une publication interrompue…)
        // n'est jamais réutilisé : écrire dedans modifierait un autre fichier.
        match pdir.symlink_metadata(part) {
            Ok(md) if md.is_dir() => return Err(herr(ErrorCode::AlreadyExists, "un dossier porte le nom du fichier partiel")),
            Ok(md) if !md.is_file() || md.nlink() != 1 => match pdir.remove_file(part) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            },
            _ => {}
        }
        let f = match pdir.open_with(part, OpenOptions::new().read(true).write(true).create(true)) {
            Ok(f) => f.into_std(),
            // Sous macOS, `O_CREAT` peut répondre ENOENT si un autre envoi
            // publie (renomme) ce partiel au même instant : on recommence.
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        if !fsutil::try_lock_exclusive(&f)? {
            return Err(busy());
        }
        // Le nom doit toujours désigner le fichier verrouillé : sinon il a été
        // publié (ou remplacé) entre l'ouverture et le verrou, on recommence.
        let md = f.metadata()?;
        let same = pdir.symlink_metadata(part).is_ok_and(|cur| cur.is_file() && cur.dev() == md.dev() && cur.ino() == md.ino());
        if same && md.nlink() == 1 {
            let existing = md.len();
            let offset = if resume && existing <= size { existing } else { 0 };
            // Jamais de troncature inutile : ext4 (`auto_da_alloc`) force
            // l'écriture sur disque à la fermeture d'un fichier tronqué à 0
            // puis réécrit, ~15 ms par petit fichier reçu.
            if existing != offset {
                f.set_len(offset)?;
            }
            return Ok((f, offset));
        }
    }
    Err(busy())
}

/// Publie le partiel sous son nom définitif (verrou toujours détenu).
fn publish(pdir: &Dir, part: &Path, name: &Path, mode: WriteMode) -> HResult<()> {
    let exists = |pdir: &Dir| {
        let _ = pdir.remove_file(part);
        herr(ErrorCode::AlreadyExists, "le fichier existe déjà")
    };
    if mode == WriteMode::Replace {
        pdir.rename(part, pdir, name)?;
        return Ok(());
    }
    // CreateNew : jamais d'écrasement, de façon atomique.
    match fsutil::rename_noreplace(pdir, part, pdir, name) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(exists(pdir)),
        Err(e) if e.kind() == io::ErrorKind::Unsupported => match pdir.hard_link(part, pdir, name) {
            // Lien physique : échoue lui aussi atomiquement si la cible existe.
            Ok(()) => {
                let _ = pdir.remove_file(part);
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(exists(pdir)),
            Err(_) => {
                // Ni renommage exclusif ni lien physique (FAT, certains partages
                // réseau) : vérification puis renommage, au mieux.
                if pdir.symlink_metadata(name).is_ok() {
                    return Err(exists(pdir));
                }
                pdir.rename(part, pdir, name)?;
                Ok(())
            }
        },
        Err(e) => Err(e.into()),
    }
}

async fn handle_write(
    state: &Arc<State>,
    session: &Session,
    sh: &Share,
    share_name: &str,
    req: WriteReq,
    send: &mut SendStream,
    recv: &mut RecvStream,
) -> HResult<()> {
    let WriteReq { rel, size, mtime, resume, mode, exec, basis } = req;
    let full_rel = rel.clone();
    let (parent, name) = split(&rel)?;
    // Même règle de nommage que le client (nom court par condensé si trop long).
    let part = part_path(&name);
    let dir = sh.dir.clone();
    let (name2, part2) = (name.clone(), part.clone());
    // Toutes les opérations passent par le dossier parent ouvert une seule fois,
    // avec des noms d'un seul composant.
    let (pdir, file, offset) = blocking(move || {
        let pdir = dir.open_dir(&parent)?;
        match pdir.symlink_metadata(&name2) {
            Ok(md) if md.is_dir() => return Err(herr(ErrorCode::AlreadyExists, "un dossier porte ce nom")),
            Ok(_) if mode == WriteMode::CreateNew => return Err(herr(ErrorCode::AlreadyExists, "le fichier existe déjà")),
            _ => {}
        }
        let (f, offset) = open_part(&pdir, &part2, resume, size)?;
        Ok((pdir, f, offset))
    })
    .await?;
    wire::write_msg(send, &Msg::WriteReady { offset }).await?;

    let (tx, writer) = pipe::spawn_writer(file, offset, Some(size - offset), None, basis);
    // Lecture par lots de paquets (voir `FrameReader`), avec le même délai
    // d'inactivité que le reste du serveur.
    let mut frames = proto::FrameReader::new(Some(wire::IDLE));
    let mut buf = Vec::new();
    let done = loop {
        match frames.read_frame(recv, &mut buf, MAX_FRAME).await {
            Ok(Some(kind::MSG)) => match proto::decode(&buf) {
                Ok(Msg::WriteDone { hash, bytes }) => break Ok((hash, bytes)),
                _ => break Err(herr(ErrorCode::BadRequest, "WriteDone attendu")),
            },
            Ok(Some(k)) => {
                if tx.send((k, std::mem::take(&mut buf))).await.is_err() {
                    break Err(herr(ErrorCode::Io, "écriture interrompue"));
                }
            }
            Ok(None) => break Err(herr(ErrorCode::BadRequest, "transfert interrompu")),
            Err(e) => break Err(herr(ErrorCode::BadRequest, format!("transfert interrompu : {e}"))),
        }
    };
    drop(tx);
    let written = writer.await?;
    // En cas d'échec, le fichier partiel reste en place : le client pourra reprendre.
    let (expected, w) = match (done, written) {
        (Err(_), Err(we)) => return Err(we.into()), // l'erreur disque est la plus parlante
        (Err(e), Ok(_)) => return Err(e),
        (Ok(_), Err(we)) => return Err(we.into()),
        (Ok(v), Ok(w)) => (v, w),
    };
    // Révocation tardive : un envoi commencé avant `user remove` n'est pas publié.
    if let Err(e) = still_allowed(state, session, share_name, true) {
        let _ = blocking(move || {
            let _ = pdir.remove_file(&part);
            drop(w.file);
            Ok(())
        })
        .await;
        return Err(e);
    }
    let fsync = state.cfg.fsync;
    let hash = w.hash;
    let (st, sname) = (state.clone(), share_name.to_string());
    let published = blocking(move || {
        if w.hash != expected.0 || w.bytes != expected.1 || offset + w.bytes != size {
            let _ = pdir.remove_file(&part);
            return Err(herr(ErrorCode::Integrity, "somme de contrôle BLAKE3 invalide : fichier rejeté"));
        }
        if exec {
            pipe::add_exec(&w.file)?;
        }
        if fsync {
            w.file.sync_all()?;
        }
        if let Some(m) = mtime {
            let _ = w.file.set_modified(unix_to_system_time(m));
        }
        // Le verrou (porté par `w.file`) reste détenu pendant la publication.
        // Gros fichier qui en remplace un autre : publié sans attendre le
        // disque, la RAM servant de tampon (voir `tier`).
        let fast = !fsync && mode == WriteMode::Replace && st.publisher.replace(&sname, &full_rel, &pdir, &part, &name, &w.hash, size, &w.file)?;
        if !fast {
            publish(&pdir, &part, &name, mode)?;
            // Relecture depuis le disque, en tâche de fond (voir `verify`).
            // Nouvelle ouverture : un double de `w.file` garderait le verrou
            // d'envoi tant que la relecture attend son tour.
            if size >= crate::verify::VERIFY_MIN
                && let (Ok(f), Ok(d)) = (pdir.open(&name), pdir.try_clone())
            {
                st.verifier.submit(f.into_std(), w.hash, d, name.clone(), format!("{sname}/{}", full_rel.display()));
            }
        }
        let keep = w.file.try_clone().ok();
        drop(w.file);
        if fsync {
            // Rend le renommage lui-même durable. Le fichier est déjà publié :
            // un échec ici est journalisé, pas renvoyé (le client réessaierait).
            if let Err(e) = fsutil::sync_dir_fd(&pdir) {
                tracing::warn!("fsync du dossier impossible après publication : {e}");
            }
        }
        Ok(keep)
    })
    .await?;
    wire::write_msg(send, &Msg::Ok).await?;
    // Gros fichier : découpé d'avance, tant qu'il est en RAM (voir `sigcache`).
    if let Some(f) = published {
        state.sigs.precompute(f, hash);
    }
    Ok(())
}

/// Même entrée de répertoire sous deux noms (changement de casse sur un
/// volume insensible à la casse) : même inode, et pas deux liens physiques
/// distincts (pour lesquels `rename` ne ferait rien, sans erreur).
fn same_entry(a: &cap_std::fs::Metadata, b: &cap_std::fs::Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino() && (a.is_dir() || a.nlink() == 1)
}

/// Renomme sans jamais écraser une destination existante, de façon atomique
/// (`renameatx_np(RENAME_EXCL)` / `renameat2(RENAME_NOREPLACE)`) sur les
/// dossiers parents ouverts dans le bac à sable.
fn rename_entry(dir: &Dir, from: &Path, to: &Path) -> HResult<()> {
    let (fp, fname) = split(from)?;
    let (tp, tname) = split(to)?;
    let fdir = dir.open_dir(&fp)?;
    let tdir = dir.open_dir(&tp)?;
    let src = fdir.symlink_metadata(&fname)?;
    let taken = || herr(ErrorCode::AlreadyExists, "la destination existe déjà");
    match fsutil::rename_noreplace(&fdir, &fname, &tdir, &tname) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            if tdir.symlink_metadata(&tname).is_ok_and(|dst| same_entry(&src, &dst)) {
                fsutil::rename_at(&fdir, &fname, &tdir, &tname)?;
                return Ok(());
            }
            Err(taken())
        }
        Err(e) if e.kind() == io::ErrorKind::Unsupported => {
            // Système de fichiers sans renommage exclusif : vérification puis
            // renommage (non atomique, mais le seul possible ici).
            if tdir.symlink_metadata(&tname).is_ok_and(|dst| !same_entry(&src, &dst)) {
                return Err(taken());
            }
            fsutil::rename_at(&fdir, &fname, &tdir, &tname)?;
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

async fn send_entries(send: &mut SendStream, entries: Vec<Entry>) -> HResult<()> {
    let mut batch = Batcher::new(LIST_BUDGET, entry_cost);
    for e in entries {
        if let Some(out) = batch.push(e) {
            wire::write_msg(send, &Msg::Entries { entries: out, done: false }).await?;
        }
    }
    wire::write_msg(send, &Msg::Entries { entries: batch.take(), done: true }).await?;
    Ok(())
}

fn display_name(rel: &Path) -> String {
    rel.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn entry_from_cap(name: String, md: &cap_std::fs::Metadata) -> Entry {
    let ft = md.file_type();
    let kind = if ft.is_symlink() {
        EntryKind::Symlink
    } else if ft.is_dir() {
        EntryKind::Dir
    } else if ft.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    };
    Entry {
        hidden: name.starts_with('.'),
        name,
        kind,
        size: if kind == EntryKind::Dir { 0 } else { md.len() },
        mtime: md.modified().ok().map(|t| system_time_to_unix(t.into_std())),
        items: None,
    }
}

/// Liste un dossier du partage (dans le bac à sable), sans les fichiers partiels.
fn list_rel(dir: &Dir, rel: &Path) -> io::Result<Vec<Entry>> {
    Ok(list_rel_ino(dir, rel)?.into_iter().map(|(e, _)| e).collect())
}

/// Idem, avec le numéro d'inode de chaque entrée (0 s'il n'est pas connu).
fn list_rel_ino(dir: &Dir, rel: &Path) -> io::Result<Vec<(Entry, u64)>> {
    // Toujours un descripteur neuf : un `dup` partagerait la position de lecture
    // du dossier racine, et le listing suivant reviendrait vide.
    let sub = dir.open_dir(rel)?;
    #[cfg(target_os = "macos")]
    let mut entries = {
        use std::os::fd::AsRawFd;
        // getattrlistbulk sur le descripteur ouvert par cap-std : rapide ET confiné.
        match ferrite_core::list::list_fd(sub.as_raw_fd()) {
            Ok(v) => v.into_iter().map(|e| (e, 0)).collect(),
            Err(_) => list_cap(&sub)?,
        }
    };
    #[cfg(not(target_os = "macos"))]
    let mut entries = list_cap(&sub)?;
    entries.retain(|(e, _)| !paths::is_part_name(&e.name));
    Ok(entries)
}

fn list_cap(dir: &Dir) -> io::Result<Vec<(Entry, u64)>> {
    // Entrées lues dans l'ordre des inodes, et non dans l'ordre de hachage
    // des noms (aléatoire sur ext4) : sur disque dur, les lectures suivantes
    // (attributs, puis métadonnées des photos) deviennent voisines. Mesuré sur
    // un NAS : −10 % sur la lecture des métadonnées de 24 000 photos.
    let mut entries = dir.entries()?.collect::<io::Result<Vec<_>>>()?;
    {
        use rustix::fs::DirEntryExt;
        entries.sort_unstable_by_key(|de| de.ino());
    }
    let mut out = Vec::with_capacity(entries.len());
    for de in entries {
        let name = de.file_name().to_string_lossy().into_owned();
        if let Ok(md) = de.metadata() {
            out.push((entry_from_cap(name, &md), md.ino()));
        }
    }
    Ok(out)
}

/// Parcours récursif (sans suivre les liens), envoyé par dossier.
fn walk(dir: &Dir, rel: &Path, tx: &tokio::sync::mpsc::Sender<Vec<Entry>>) -> HResult<()> {
    let mut stack: Vec<(PathBuf, String)> = vec![(rel.to_path_buf(), String::new())];
    while let Some((abs, prefix)) = stack.pop() {
        let entries = match list_rel(dir, &abs) {
            Ok(e) => e,
            Err(e) if prefix.is_empty() => return Err(e.into()),
            Err(_) => continue, // sous-dossier illisible : ignoré
        };
        let mut batch = Vec::with_capacity(entries.len());
        for mut e in entries {
            let rel_name = paths::join(&prefix, &e.name);
            if e.kind == EntryKind::Dir {
                stack.push((abs.join(&e.name), rel_name.clone()));
            }
            e.name = rel_name;
            batch.push(e);
        }
        if tx.blocking_send(batch).is_err() {
            return Ok(()); // client parti
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("ferrite-h-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    #[test]
    fn batches_respect_the_byte_budget() {
        let mk = |n: usize| Entry { name: "x".repeat(n), kind: EntryKind::File, size: 0, mtime: None, hidden: false, items: None };
        let mut b = Batcher::new(1000, entry_cost);
        let mut out = Vec::new();
        for i in 0..500 {
            if let Some(full) = b.push(mk(i % 200)) {
                out.push(full);
            }
        }
        out.push(b.take());
        assert_eq!(out.iter().map(Vec::len).sum::<usize>(), 500, "aucune entrée perdue");
        for batch in &out {
            let cost: usize = batch.iter().map(entry_cost).sum();
            assert!(cost <= 1000, "lot de {cost} octets estimés");
            assert!(!batch.is_empty());
        }
        // Le nombre d'entrées par lot reste aussi plafonné.
        let mut b = Batcher::new(usize::MAX, entry_cost);
        let n = (0..LIST_BATCH * 2 + 1).filter_map(|_| b.push(mk(1))).count();
        assert_eq!(n, 2);
        assert_eq!(b.take().len(), 1);
    }

    #[test]
    fn rename_never_overwrites_but_allows_case_change() {
        let base = tmpdir("rename");
        std::fs::create_dir_all(base.join("sous")).unwrap();
        std::fs::write(base.join("photo.jpg"), b"1").unwrap();
        std::fs::write(base.join("autre.jpg"), b"2").unwrap();
        let dir = Dir::open_ambient_dir(&base, cap_std::ambient_authority()).unwrap();
        let e = rename_entry(&dir, Path::new("photo.jpg"), Path::new("autre.jpg")).unwrap_err();
        assert_eq!(e.code, ErrorCode::AlreadyExists);
        assert_eq!(std::fs::read(base.join("autre.jpg")).unwrap(), b"2");
        rename_entry(&dir, Path::new("photo.jpg"), Path::new("sous/photo.jpg")).unwrap();
        assert!(base.join("sous/photo.jpg").exists());
        // Changement de casse seul : accepté (volume sensible ou non à la casse).
        rename_entry(&dir, Path::new("sous/photo.jpg"), Path::new("sous/Photo.JPG")).unwrap();
        let names: Vec<_> = std::fs::read_dir(base.join("sous")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, vec![std::ffi::OsString::from("Photo.JPG")]);
        // Deux liens physiques distincts : refus (rename ne ferait rien).
        std::fs::hard_link(base.join("autre.jpg"), base.join("lien.jpg")).unwrap();
        let e = rename_entry(&dir, Path::new("autre.jpg"), Path::new("lien.jpg")).unwrap_err();
        assert_eq!(e.code, ErrorCode::AlreadyExists);
        let e = rename_entry(&dir, Path::new("absent"), Path::new("x")).unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn partial_is_locked_and_never_shared() {
        let base = tmpdir("part");
        let dir = Dir::open_ambient_dir(&base, cap_std::ambient_authority()).unwrap();
        let part = part_path(Path::new("f.bin"));
        let (f1, off) = open_part(&dir, &part, true, 10).unwrap();
        assert_eq!(off, 0);
        let e = open_part(&dir, &part, true, 10).unwrap_err();
        assert_eq!(e.code, ErrorCode::Busy, "second envoi simultané refusé");
        drop(f1);
        assert!(open_part(&dir, &part, true, 10).is_ok(), "verrou libéré avec le descripteur");
        // Partiel lié physiquement à un fichier publié (publication interrompue) :
        // jamais réutilisé, sinon la reprise écrirait dans le fichier publié.
        std::fs::write(base.join("pub.bin"), b"publie").unwrap();
        let p2 = part_path(Path::new("pub.bin"));
        std::fs::hard_link(base.join("pub.bin"), base.join(&p2)).unwrap();
        let (f2, off) = open_part(&dir, &p2, true, 100).unwrap();
        assert_eq!(off, 0);
        drop(f2);
        assert_eq!(std::fs::read(base.join("pub.bin")).unwrap(), b"publie");
        // CreateNew : la publication n'écrase jamais une cible apparue entre-temps.
        std::fs::write(base.join(&part), b"nouveau").unwrap();
        std::fs::write(base.join("f.bin"), b"existant").unwrap();
        let e = publish(&dir, &part, Path::new("f.bin"), WriteMode::CreateNew).unwrap_err();
        assert_eq!(e.code, ErrorCode::AlreadyExists);
        assert_eq!(std::fs::read(base.join("f.bin")).unwrap(), b"existant");
        assert!(!base.join(&part).exists(), "partiel retiré");
        let _ = std::fs::remove_dir_all(&base);
    }
}
