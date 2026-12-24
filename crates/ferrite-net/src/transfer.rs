//! Transferts d'arborescences complètes entre local et distant, en parallèle.
//!
//! Exemple concret : 10 000 petits fichiers avec 30 ms de latence.
//! SMB : ~2-3 allers-retours par fichier en série → plusieurs minutes.
//! Ferrite : 32 fichiers en vol en permanence sur des flux QUIC indépendants →
//! la latence est payée ~300 fois au lieu de 25 000.

use crate::client::{Client, is_not_found};
use crate::paths;
use crate::proto::WriteMode;
use anyhow::{Context, Result, bail};
use ferrite_core::copy::{ConflictPolicy, Resolution, is_identical, resolve_local, walk_tree};
use ferrite_core::util::{is_incompressible_ext, numbered_name, unique_path};
use ferrite_core::{Entry, EntryKind, Phase, Progress};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Compression {
    Off,
    /// Compresse sauf les formats déjà compressés (et s'arrête seule si inutile).
    #[default]
    Auto,
    On,
}

impl Compression {
    pub const ALL: [Compression; 3] = [Self::Auto, Self::On, Self::Off];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Désactivée",
            Self::Auto => "Automatique",
            Self::On => "Toujours",
        }
    }

    fn for_name(self, name: &str) -> bool {
        match self {
            Self::Off => false,
            Self::On => true,
            Self::Auto => {
                let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
                !is_incompressible_ext(&ext)
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferOptions {
    /// Fichiers transférés simultanément.
    pub parallel: usize,
    pub compression: Compression,
    pub conflict: ConflictPolicy,
    /// Reprendre les fichiers partiels laissés par un transfert interrompu.
    pub resume: bool,
}

impl Default for TransferOptions {
    fn default() -> Self {
        Self { parallel: 32, compression: Compression::Auto, conflict: ConflictPolicy::SmartKeepBoth, resume: true }
    }
}

struct DownloadTask {
    remote: String,
    local: PathBuf,
    size: u64,
    mtime: Option<i64>,
}

/// Télécharge des éléments distants (fichiers ou dossiers) dans `dest`.
pub async fn download(
    client: Arc<Client>,
    share: String,
    items: Vec<String>,
    dest: PathBuf,
    opts: TransferOptions,
    move_items: bool,
    progress: Arc<Progress>,
) -> Result<()> {
    let res = download_inner(&client, &share, &items, &dest, &opts, &progress).await;
    let res = match res {
        Ok(()) if move_items && !progress.is_cancelled() && progress.error_count() == 0 => {
            for it in &items {
                if let Err(e) = client.remove(&share, it).await {
                    progress.error(format!("suppression de {it} : {e:#}"));
                }
            }
            Ok(())
        }
        other => other,
    };
    if let Err(e) = &res {
        progress.error(format!("{e:#}"));
    }
    progress.finish(res.is_ok());
    res
}

async fn download_inner(
    client: &Arc<Client>,
    share: &str,
    items: &[String],
    dest: &Path,
    opts: &TransferOptions,
    progress: &Arc<Progress>,
) -> Result<()> {
    progress.set_phase(Phase::Scanning);
    if !dest.is_dir() {
        bail!("la destination n'est pas un dossier : {}", dest.display());
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut tasks: Vec<DownloadTask> = Vec::new();
    for item in items {
        let st = client.stat(share, item).await.with_context(|| format!("« {item} »"))?;
        let name = paths::basename(item);
        if name.is_empty() {
            bail!("impossible de télécharger la racine d'un partage entière : ouvrez-la et sélectionnez son contenu");
        }
        if st.is_dir() {
            let mut top = dest.join(name);
            if top.exists() && !top.is_dir() {
                top = unique_path(&top);
            }
            dirs.push(top.clone());
            for e in client.walk(share, item).await? {
                let local = top.join(&e.name);
                match e.kind {
                    EntryKind::Dir => dirs.push(local),
                    EntryKind::File => tasks.push(DownloadTask {
                        remote: paths::join(item, &e.name),
                        local,
                        size: e.size,
                        mtime: e.mtime,
                    }),
                    _ => {} // liens et objets spéciaux : non transférés
                }
            }
        } else {
            tasks.push(DownloadTask { remote: item.clone(), local: dest.join(name), size: st.size, mtime: st.mtime });
        }
    }
    progress.add_total(tasks.len() as u64, tasks.iter().map(|t| t.size).sum());

    let dirs_clone = dirs.clone();
    tokio::task::spawn_blocking(move || -> Result<()> {
        for d in dirs_clone {
            std::fs::create_dir_all(&d).with_context(|| format!("création de {}", d.display()))?;
        }
        Ok(())
    })
    .await??;
    progress.set_phase(Phase::Transferring);

    let sem = Arc::new(Semaphore::new(opts.parallel.clamp(1, 256)));
    let mut set = JoinSet::new();
    for t in tasks {
        if progress.is_cancelled() {
            break;
        }
        let permit = sem.clone().acquire_owned().await?;
        let (client, progress, share, opts) = (client.clone(), progress.clone(), share.to_string(), opts.clone());
        set.spawn(async move {
            let _permit = permit;
            if progress.is_cancelled() {
                return;
            }
            let path = match resolve_local(&t.local, t.size, t.mtime, opts.conflict) {
                Resolution::Skip => {
                    progress.file_skipped(t.size);
                    return;
                }
                Resolution::Write { path, .. } => path,
            };
            progress.set_current(paths::basename(&t.remote).to_string());
            let compress = opts.compression.for_name(&t.remote);
            match client.download_file(&share, &t.remote, &path, compress, opts.resume, &progress).await {
                Ok(()) => progress.file_done(),
                Err(e) if progress.is_cancelled() => drop(e),
                Err(e) => progress.error(format!("{} : {e:#}", t.remote)),
            }
        });
        while let Some(r) = set.try_join_next() {
            r?;
        }
    }
    while let Some(r) = set.join_next().await {
        r?;
    }
    Ok(())
}

struct UploadTask {
    local: PathBuf,
    remote: String,
    size: u64,
    mode: WriteMode,
}

/// Envoie des éléments locaux (fichiers ou dossiers) dans le dossier distant `dest`.
pub async fn upload(
    client: Arc<Client>,
    items: Vec<PathBuf>,
    share: String,
    dest: String,
    opts: TransferOptions,
    move_items: bool,
    progress: Arc<Progress>,
) -> Result<()> {
    let res = upload_inner(&client, &items, &share, &dest, &opts, &progress).await;
    let res = match res {
        Ok(()) if move_items && !progress.is_cancelled() && progress.error_count() == 0 => {
            for it in &items {
                let r = if it.is_dir() { std::fs::remove_dir_all(it) } else { std::fs::remove_file(it) };
                if let Err(e) = r {
                    progress.error(format!("suppression de {} : {e}", it.display()));
                }
            }
            Ok(())
        }
        other => other,
    };
    if let Err(e) = &res {
        progress.error(format!("{e:#}"));
    }
    progress.finish(res.is_ok());
    res
}

/// Choisit un nom libre côté distant (`a.txt` → `a 2.txt`).
fn remote_unique(existing: &HashSet<String>, dir: &str, name: &str) -> String {
    for n in 2.. {
        let candidate = numbered_name(name, n);
        let full = paths::join(dir, &candidate);
        if !existing.contains(&full) {
            return full;
        }
    }
    unreachable!()
}

async fn upload_inner(
    client: &Arc<Client>,
    items: &[PathBuf],
    share: &str,
    dest: &str,
    opts: &TransferOptions,
    progress: &Arc<Progress>,
) -> Result<()> {
    progress.set_phase(Phase::Scanning);
    let dest = dest.trim_matches('/').to_string();
    // Ce qui existe déjà à destination (chemins relatifs au partage).
    let mut existing: HashMap<String, Entry> = HashMap::new();
    for e in client.list(share, &dest).await.context("lecture du dossier de destination")? {
        existing.insert(paths::join(&dest, &e.name), e);
    }

    let mut dirs: Vec<String> = Vec::new();
    let mut files: Vec<(PathBuf, String, u64, Option<i64>)> = Vec::new();
    for item in items {
        let md = std::fs::symlink_metadata(item).with_context(|| format!("introuvable : {}", item.display()))?;
        let name = item.file_name().context("élément sans nom")?.to_string_lossy().into_owned();
        let mut top = paths::join(&dest, &name);
        if md.is_dir() {
            match existing.get(&top) {
                // Fusion avec le dossier distant existant : on récupère son contenu.
                Some(e) if e.is_dir() => {
                    if opts.conflict != ConflictPolicy::Replace {
                        for sub in client.walk(share, &top).await? {
                            existing.insert(paths::join(&top, &sub.name), sub);
                        }
                    }
                }
                Some(_) => {
                    let names: HashSet<String> = existing.keys().cloned().collect();
                    top = remote_unique(&names, &dest, &name);
                }
                None => {}
            }
            dirs.push(top.clone());
            let root = item.clone();
            let (plan, errors) = tokio::task::spawn_blocking(move || walk_tree(&root, Path::new(""), None)).await?;
            for e in errors {
                progress.error(e);
            }
            for p in plan {
                let rel = p.rel.to_string_lossy().replace('\\', "/");
                let remote = paths::join(&top, &rel);
                match p.kind {
                    EntryKind::Dir => dirs.push(remote),
                    EntryKind::File => files.push((item.join(&p.rel), remote, p.size, p.mtime)),
                    _ => {}
                }
            }
        } else if md.is_file() {
            let mtime = md.modified().ok().map(ferrite_core::entry::system_time_to_unix);
            files.push((item.clone(), top, md.len(), mtime));
        }
    }

    // Résolution des conflits, sans aucun aller-retour supplémentaire.
    let names: HashSet<String> = existing.keys().cloned().collect();
    let mut tasks = Vec::new();
    let mut skipped_bytes = 0u64;
    let mut skipped = 0u64;
    for (local, remote, size, mtime) in files {
        match existing.get(&remote) {
            None => tasks.push(UploadTask { local, remote, size, mode: WriteMode::CreateNew }),
            Some(e) => {
                let identical = e.kind == EntryKind::File && is_identical(size, mtime, e.size, e.mtime);
                match opts.conflict {
                    ConflictPolicy::Skip => {
                        skipped += 1;
                        skipped_bytes += size;
                    }
                    ConflictPolicy::SmartKeepBoth if identical => {
                        skipped += 1;
                        skipped_bytes += size;
                    }
                    ConflictPolicy::SmartKeepBoth => {
                        let unique = remote_unique(&names, paths::parent(&remote), paths::basename(&remote));
                        tasks.push(UploadTask { local, remote: unique, size, mode: WriteMode::CreateNew });
                    }
                    ConflictPolicy::Replace if e.is_dir() => {
                        progress.error(format!("{remote} : un dossier porte déjà ce nom"));
                    }
                    ConflictPolicy::Replace => tasks.push(UploadTask { local, remote, size, mode: WriteMode::Replace }),
                }
            }
        }
    }
    progress.add_total(tasks.len() as u64 + skipped, tasks.iter().map(|t| t.size).sum::<u64>() + skipped_bytes);
    for _ in 0..skipped {
        progress.file_skipped(0);
    }
    progress.add_bytes(skipped_bytes);

    // Création des dossiers : seulement les feuilles (le serveur crée les parents),
    // en parallèle.
    let dir_set: HashSet<&str> = dirs.iter().map(String::as_str).collect();
    let mut has_child: HashSet<&str> = HashSet::new();
    for d in &dirs {
        let p = paths::parent(d);
        if dir_set.contains(p) {
            has_child.insert(p);
        }
    }
    let leaves: Vec<String> = dirs.iter().filter(|d| !has_child.contains(d.as_str())).cloned().collect();
    let sem = Arc::new(Semaphore::new(opts.parallel.clamp(1, 256)));
    let mut set = JoinSet::new();
    for d in leaves {
        let permit = sem.clone().acquire_owned().await?;
        let (client, share) = (client.clone(), share.to_string());
        set.spawn(async move {
            let _p = permit;
            client.mkdir(&share, &d).await.with_context(|| format!("création de {d}"))
        });
    }
    while let Some(r) = set.join_next().await {
        r??;
    }
    progress.set_phase(Phase::Transferring);

    let mut set = JoinSet::new();
    for t in tasks {
        if progress.is_cancelled() {
            break;
        }
        let permit = sem.clone().acquire_owned().await?;
        let (client, progress, share, opts) = (client.clone(), progress.clone(), share.to_string(), opts.clone());
        set.spawn(async move {
            let _permit = permit;
            if progress.is_cancelled() {
                return;
            }
            progress.set_current(paths::basename(&t.remote).to_string());
            let compress = opts.compression.for_name(&t.remote);
            match client.upload_file(&t.local, &share, &t.remote, t.mode, compress, opts.resume, &progress).await {
                Ok(()) => progress.file_done(),
                Err(e) if progress.is_cancelled() => drop(e),
                Err(e) => progress.error(format!("{} : {e:#}", t.local.display())),
            }
        });
        while let Some(r) = set.try_join_next() {
            r?;
        }
    }
    while let Some(r) = set.join_next().await {
        r?;
    }
    Ok(())
}

/// Vrai si l'erreur signifie « n'existe pas » côté serveur.
pub fn not_found(e: &anyhow::Error) -> bool {
    is_not_found(e)
}
