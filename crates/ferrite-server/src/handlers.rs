//! Traitement des requêtes. Chaque requête arrive sur son propre flux QUIC.
//!
//! Sécurité, à chaque requête :
//! 1. la clé de la session est revérifiée (révocation instantanée) ;
//! 2. le droit sur le partage est contrôlé (lecture / écriture) ;
//! 3. le chemin est assaini (`..`, NUL, longueur) ;
//! 4. tout accès disque passe par le bac à sable `cap-std` du partage : même un
//!    lien symbolique malveillant ne peut pas sortir du dossier partagé.

use crate::media::{self, MediaCache, media_kind, read_meta};
use crate::server::{Session, Share, State};
use crate::users::{Access, UserView};
use cap_std::fs::{Dir, OpenOptions};
use ferrite_core::entry::{system_time_to_unix, unix_to_system_time};
use ferrite_core::{Entry, EntryKind, PART_SUFFIX};
use ferrite_net::paths::{self, PathError};
use ferrite_net::pipe::{self, ReadItem};
use ferrite_net::proto::{self, ErrorCode, LIST_BATCH, MediaItem, Msg, WriteMode, kind};
use rayon::prelude::*;
use std::os::unix::fs::MetadataExt;
use quinn::{RecvStream, SendStream, VarInt};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing::info;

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
        info!(target: "audit", user = %session.user, ip = %session.ip, "accès révoqué : déconnexion");
        session.conn.close(VarInt::from_u32(2), b"acces revoque");
        return;
    };
    let req = match proto::read_msg(&mut recv).await {
        Ok(m) => m,
        Err(_) => return,
    };
    if let Err(e) = dispatch(req, &mut send, &mut recv, &user, &session, &state).await {
        let _ = proto::write_msg(&mut send, &Msg::error(e.code, e.message)).await;
    }
    let _ = send.finish();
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

fn audit(session: &Session, op: &str, share: &str, path: &str) {
    info!(target: "audit", user = %session.user, ip = %session.ip, op, share, path, "requête");
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> HResult<T> + Send + 'static) -> HResult<T> {
    tokio::task::spawn_blocking(f).await?
}

async fn dispatch(
    req: Msg,
    send: &mut SendStream,
    recv: &mut RecvStream,
    user: &UserView,
    session: &Session,
    state: &State,
) -> HResult<()> {
    match req {
        Msg::Shares => {
            proto::write_msg(send, &Msg::ShareList(state.visible_shares(user))).await?;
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
            let dir = sh.dir.clone();
            let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<Entry>>(4);
            let walker = tokio::task::spawn_blocking(move || walk(&dir, &rel, &tx));
            let mut batch = Vec::new();
            while let Some(chunk) = rx.recv().await {
                batch.extend(chunk);
                if batch.len() >= LIST_BATCH {
                    let out: Vec<Entry> = batch.drain(..).collect();
                    proto::write_msg(send, &Msg::Entries { entries: out, done: false }).await?;
                }
            }
            walker.await??;
            proto::write_msg(send, &Msg::Entries { entries: batch, done: true }).await?;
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
            proto::write_msg(send, &Msg::StatResult(entry)).await?;
        }
        Msg::Read { share: s, path, offset, compress } => {
            let sh = share(state, user, &s, false)?;
            audit(session, "read", &s, &path);
            let rel = paths::sanitize(&path)?;
            let dir = sh.dir.clone();
            let (file, size, mtime) = blocking(move || {
                let f = dir.open(&rel)?;
                let md = f.metadata()?;
                if md.is_dir() {
                    return Err(herr(ErrorCode::BadRequest, "c'est un dossier"));
                }
                let mtime = md.modified().ok().map(|t| system_time_to_unix(t.into_std()));
                Ok((f.into_std(), md.len(), mtime))
            })
            .await?;
            let offset = if offset > size { 0 } else { offset };
            proto::write_msg(send, &Msg::ReadStart { size, mtime, offset }).await?;
            let mut rx = pipe::spawn_reader(file, offset, Some(size - offset), compress);
            while let Some(item) = rx.recv().await {
                match item? {
                    ReadItem::Chunk { kind, data, .. } => proto::write_frame(send, kind, &data).await?,
                    ReadItem::End { hash, bytes } => {
                        proto::write_msg(send, &Msg::ReadDone { hash, bytes }).await?;
                        break;
                    }
                }
            }
        }
        Msg::Write { share: s, path, size, mtime, resume, mode } => {
            let sh = share(state, user, &s, true)?;
            audit(session, "write", &s, &path);
            let rel = paths::sanitize_target(&path)?;
            handle_write(sh, rel, size, mtime, resume, mode, state.cfg.fsync, send, recv).await?;
        }
        Msg::Mkdir { share: s, path } => {
            let sh = share(state, user, &s, true)?;
            audit(session, "mkdir", &s, &path);
            let rel = paths::sanitize_target(&path)?;
            let dir = sh.dir.clone();
            blocking(move || Ok(dir.create_dir_all(&rel)?)).await?;
            proto::write_msg(send, &Msg::Ok).await?;
        }
        Msg::Remove { share: s, path } => {
            let sh = share(state, user, &s, true)?;
            audit(session, "remove", &s, &path);
            let rel = paths::sanitize_target(&path)?;
            let dir = sh.dir.clone();
            blocking(move || {
                let md = dir.symlink_metadata(&rel)?;
                if md.is_dir() { dir.remove_dir_all(&rel)? } else { dir.remove_file(&rel)? }
                Ok(())
            })
            .await?;
            proto::write_msg(send, &Msg::Ok).await?;
        }
        Msg::Rename { share: s, from, to } => {
            let sh = share(state, user, &s, true)?;
            audit(session, "rename", &s, &format!("{from} -> {to}"));
            let from = paths::sanitize_target(&from)?;
            let to = paths::sanitize_target(&to)?;
            let dir = sh.dir.clone();
            blocking(move || {
                if dir.symlink_metadata(&to).is_ok() {
                    return Err(herr(ErrorCode::AlreadyExists, "la destination existe déjà"));
                }
                dir.rename(&from, &dir, &to)?;
                Ok(())
            })
            .await?;
            proto::write_msg(send, &Msg::Ok).await?;
        }
        Msg::Media { share: s, path } => {
            let sh = share(state, user, &s, false)?;
            audit(session, "media", &s, &path);
            let rel = paths::sanitize(&path)?;
            let (dir, cache, name) = (sh.dir.clone(), state.media.clone(), s.clone());
            let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<MediaItem>>(4);
            let walker = tokio::task::spawn_blocking(move || media_walk(&dir, &rel, &name, &cache, &tx));
            let mut batch = Vec::new();
            while let Some(chunk) = rx.recv().await {
                batch.extend(chunk);
                if batch.len() >= LIST_BATCH {
                    let out: Vec<MediaItem> = batch.drain(..).collect();
                    proto::write_msg(send, &Msg::MediaEntries { items: out, done: false }).await?;
                }
            }
            walker.await??;
            proto::write_msg(send, &Msg::MediaEntries { items: batch, done: true }).await?;
            let cache = state.media.clone();
            tokio::task::spawn_blocking(move || cache.save());
        }
        Msg::Thumb { share: s, path, max } => {
            let sh = share(state, user, &s, false)?;
            let rel = paths::sanitize_target(&path)?;
            let kind = media_kind(&path).ok_or_else(|| herr(ErrorCode::Unsupported, "ni photo ni vidéo"))?;
            let bytes = thumbnail(sh, &s, rel, kind, max.clamp(64, 2048), state).await?;
            proto::write_msg(send, &Msg::ThumbData { mime: "image/jpeg".into(), len: bytes.len() as u64 }).await?;
            proto::write_frame(send, kind::RAW, &bytes).await?;
        }
        _ => return Err(herr(ErrorCode::BadRequest, "requête inattendue")),
    }
    Ok(())
}

/// Miniature servie depuis le cache, ou générée une fois pour toutes.
async fn thumbnail(sh: &Share, share_name: &str, rel: PathBuf, kind: proto::MediaKind, max: u32, state: &State) -> HResult<Vec<u8>> {
    // Ouverture dans le bac à sable : identité (dev, inode) du vrai fichier.
    let dir = sh.dir.clone();
    let rel2 = rel.clone();
    let (dev, ino, size, mtime) = blocking(move || {
        let f = dir.open(&rel2)?.into_std();
        let md = f.metadata()?;
        if md.is_dir() {
            return Err(herr(ErrorCode::BadRequest, "c'est un dossier"));
        }
        Ok((md.dev(), md.ino(), md.len(), md.mtime()))
    })
    .await?;
    let key = blake3::hash(format!("{share_name}\0{}\0{size}\0{mtime}\0{max}", rel.display()).as_bytes()).to_hex().to_string();
    let cached = state.thumbs.cache_path(&key);
    if let Ok(b) = tokio::fs::read(&cached).await {
        return Ok(b);
    }
    let _permit = state.thumbs.sem.acquire().await.map_err(|_| herr(ErrorCode::Busy, "occupé"))?;
    if let Ok(b) = tokio::fs::read(&cached).await {
        return Ok(b); // générée entre-temps par une autre requête
    }
    // L'outil externe a besoin d'un chemin : on le résout puis on vérifie qu'il
    // est bien dans le partage ET qu'il désigne exactement le fichier ouvert
    // dans le bac à sable (même périphérique, même inode).
    let root = sh.path.clone();
    let real = blocking(move || {
        let root = std::fs::canonicalize(&root)?;
        let real = std::fs::canonicalize(root.join(&rel))?;
        let md = std::fs::metadata(&real)?;
        if !real.starts_with(&root) || md.dev() != dev || md.ino() != ino {
            return Err(herr(ErrorCode::PermissionDenied, "accès refusé"));
        }
        Ok(real)
    })
    .await?;
    let parent = cached.parent().map(Path::to_path_buf).unwrap_or_default();
    tokio::fs::create_dir_all(&parent).await?;
    let tmp = parent.join(format!("{key}.{}.part.jpg", ferrite_net::crypto::b64(&ferrite_net::crypto::random_bytes::<6>())));
    let res = media::generate(&real, kind, max, &tmp).await;
    if let Err(e) = res {
        let _ = tokio::fs::remove_file(&tmp).await;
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

fn norm(p: &Path) -> String {
    let s = p.to_string_lossy();
    s.strip_prefix("./").unwrap_or(&s).to_string()
}

/// Parcours récursif des médias, métadonnées lues en parallèle et mises en cache.
fn media_walk(
    dir: &Dir,
    root: &Path,
    share: &str,
    cache: &MediaCache,
    tx: &tokio::sync::mpsc::Sender<Vec<MediaItem>>,
) -> HResult<()> {
    let mut stack: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    while let Some((abs, prefix)) = stack.pop() {
        let entries = match list_rel(dir, &abs) {
            Ok(e) => e,
            Err(e) if prefix.is_empty() => return Err(e.into()),
            Err(_) => continue,
        };
        let mut todo = Vec::new();
        for e in entries {
            // Fichiers cachés, ._ AppleDouble, @eaDir (Synology)… ignorés.
            if e.hidden || e.name.starts_with('@') || e.name.starts_with("._") {
                continue;
            }
            let rel_name = paths::join(&prefix, &e.name);
            match e.kind {
                EntryKind::Dir => stack.push((abs.join(&e.name), rel_name)),
                EntryKind::File => {
                    if let Some(k) = media_kind(&e.name) {
                        todo.push((abs.join(&e.name), rel_name, k, e.size, e.mtime));
                    }
                }
                _ => {}
            }
        }
        let items: Vec<MediaItem> = todo
            .par_iter()
            .map(|(file, rel_name, k, size, mtime)| {
                let key = MediaCache::key(share, &norm(file));
                let meta = cache.get(&key, *size, *mtime).unwrap_or_else(|| {
                    let m = dir.open(file).map(|f| read_meta(f.into_std(), *k)).unwrap_or_default();
                    cache.put(key, *size, *mtime, m.clone());
                    m
                });
                meta.into_item(rel_name.clone(), *k, *size, *mtime)
            })
            .collect();
        if !items.is_empty() && tx.blocking_send(items).is_err() {
            return Ok(());
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn handle_write(
    sh: &Share,
    rel: PathBuf,
    size: u64,
    mtime: Option<i64>,
    resume: bool,
    mode: WriteMode,
    fsync: bool,
    send: &mut SendStream,
    recv: &mut RecvStream,
) -> HResult<()> {
    let name = rel.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let part = rel.with_file_name(format!(".{name}{PART_SUFFIX}"));
    let dir = sh.dir.clone();
    let (rel2, part2) = (rel.clone(), part.clone());
    let (file, offset) = blocking(move || {
        match dir.symlink_metadata(&rel2) {
            Ok(md) if md.is_dir() => return Err(herr(ErrorCode::AlreadyExists, "un dossier porte ce nom")),
            Ok(_) if mode == WriteMode::CreateNew => return Err(herr(ErrorCode::AlreadyExists, "le fichier existe déjà")),
            _ => {}
        }
        let f = dir.open_with(&part2, OpenOptions::new().read(true).write(true).create(true))?;
        let existing = f.metadata()?.len();
        let offset = if resume && existing <= size { existing } else { 0 };
        f.set_len(offset)?;
        Ok((f.into_std(), offset))
    })
    .await?;
    proto::write_msg(send, &Msg::WriteReady { offset }).await?;

    let (tx, writer) = pipe::spawn_writer(file, offset, Some(size - offset), None);
    let mut buf = Vec::new();
    let done = loop {
        match proto::read_frame(recv, &mut buf).await {
            Ok(Some((kind::MSG, len))) => match proto::decode(&buf[..len]) {
                Ok(Msg::WriteDone { hash, bytes }) => break Ok((hash, bytes)),
                _ => break Err(herr(ErrorCode::BadRequest, "WriteDone attendu")),
            },
            Ok(Some((k, len))) => {
                let mut data = std::mem::take(&mut buf);
                data.truncate(len);
                if tx.send((k, data)).await.is_err() {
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
    let dir = sh.dir.clone();
    blocking(move || {
        if w.hash != expected.0 || w.bytes != expected.1 || offset + w.bytes != size {
            let _ = dir.remove_file(&part);
            return Err(herr(ErrorCode::Integrity, "somme de contrôle BLAKE3 invalide : fichier rejeté"));
        }
        if fsync {
            w.file.sync_all()?;
        }
        if let Some(m) = mtime {
            let _ = w.file.set_modified(unix_to_system_time(m));
        }
        drop(w.file);
        if mode == WriteMode::CreateNew && dir.symlink_metadata(&rel).is_ok() {
            let _ = dir.remove_file(&part);
            return Err(herr(ErrorCode::AlreadyExists, "le fichier existe déjà"));
        }
        dir.rename(&part, &dir, &rel)?;
        Ok(())
    })
    .await?;
    proto::write_msg(send, &Msg::Ok).await?;
    Ok(())
}

async fn send_entries(send: &mut SendStream, entries: Vec<Entry>) -> HResult<()> {
    if entries.is_empty() {
        proto::write_msg(send, &Msg::Entries { entries, done: true }).await?;
        return Ok(());
    }
    let n = entries.len();
    let mut it = entries.into_iter().peekable();
    let mut sent = 0;
    while it.peek().is_some() {
        let chunk: Vec<Entry> = it.by_ref().take(LIST_BATCH).collect();
        sent += chunk.len();
        proto::write_msg(send, &Msg::Entries { entries: chunk, done: sent == n }).await?;
    }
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
    // Toujours un descripteur neuf : un `dup` partagerait la position de lecture
    // du dossier racine, et le listing suivant reviendrait vide.
    let sub = dir.open_dir(rel)?;
    #[cfg(target_os = "macos")]
    let mut entries = {
        use std::os::fd::AsRawFd;
        // getattrlistbulk sur le descripteur ouvert par cap-std : rapide ET confiné.
        match ferrite_core::list::list_fd(sub.as_raw_fd()) {
            Ok(v) => v,
            Err(_) => list_cap(&sub)?,
        }
    };
    #[cfg(not(target_os = "macos"))]
    let mut entries = list_cap(&sub)?;
    entries.retain(|e| !e.name.ends_with(PART_SUFFIX));
    Ok(entries)
}

fn list_cap(dir: &Dir) -> io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for de in dir.entries()? {
        let de = de?;
        let name = de.file_name().to_string_lossy().into_owned();
        if let Ok(md) = de.metadata() {
            out.push(entry_from_cap(name, &md));
        }
    }
    Ok(out)
}

/// Parcours récursif (sans suivre les liens), envoyé par lots.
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
