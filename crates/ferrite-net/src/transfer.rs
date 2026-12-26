//! Transferts d'arborescences complètes entre local et distant, en parallèle.
//!
//! Exemple concret : 10 000 petits fichiers avec 30 ms de latence.
//! SMB : ~2-3 allers-retours par fichier en série → plusieurs minutes.
//! Ferrite : 32 fichiers en vol en permanence sur des flux QUIC indépendants →
//! la latence est payée ~300 fois au lieu de 25 000.

use crate::client::{Client, RECONNECT_WINDOW, is_not_found};
use crate::delta;
use crate::paths;
use crate::proto::{RemoteError, WriteMode};
use anyhow::{Context, Result, anyhow, bail};
use ferrite_core::copy::{ConflictPolicy, Resolution, is_identical, resolve_local, walk_tree};
use ferrite_core::entry::system_time_to_unix;
use ferrite_core::util::{is_incompressible_ext, numbered_name, unique_path};
use ferrite_core::{Entry, EntryKind, Phase, Progress};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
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
    /// Petits fichiers transférés simultanément (chacun coûte un aller-retour
    /// réseau : 128 en vol couvrent ~20 ms de latence). Les gros fichiers ont
    /// leur propre voie, limitée à 8.
    pub parallel: usize,
    pub compression: Compression,
    pub conflict: ConflictPolicy,
    /// Reprendre les fichiers partiels laissés par un transfert interrompu.
    pub resume: bool,
}

impl Default for TransferOptions {
    fn default() -> Self {
        Self { parallel: 128, compression: Compression::Auto, conflict: ConflictPolicy::SmartKeepBoth, resume: true }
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
        Ok(kept) if move_items && !progress.is_cancelled() => {
            if move_is_safe(&progress, kept) {
                for it in &items {
                    if let Err(e) = client.remove(&share, it).await {
                        progress.error(format!("suppression de {it} : {e:#}"));
                    }
                }
            }
            Ok(())
        }
        other => other.map(|_| ()),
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
) -> Result<u64> {
    progress.set_phase(Phase::Scanning);
    if !dest.is_dir() {
        bail!("la destination n'est pas un dossier : {}", dest.display());
    }
    // Éléments distants qui ne seront pas copiés (liens, objets spéciaux,
    // fichiers différents ignorés) : un déplacement ne doit alors rien supprimer.
    let kept = Arc::new(AtomicU64::new(0));
    let mut planned: HashSet<String> = HashSet::new();
    let mut dirs: Vec<PathBuf> = Vec::new();
    // Dates des dossiers, remises à la fin (écrire un fichier les modifie).
    let mut dir_times: Vec<(PathBuf, i64)> = Vec::new();
    let mut tasks: Vec<DownloadTask> = Vec::new();
    for item in items {
        if progress.is_cancelled() {
            bail!("annulé");
        }
        let st = client.stat(share, item).await.with_context(|| format!("« {item} »"))?;
        let name = paths::basename(item);
        if name.is_empty() {
            bail!("impossible de télécharger la racine d'un partage entière : ouvrez-la et sélectionnez son contenu");
        }
        let name = safe_rel(name)?;
        if st.is_dir() {
            let mut top = dest.join(&name);
            if top.exists() && !top.is_dir() {
                top = unique_path(&top);
            }
            if let (false, Some(m)) = (top.exists(), st.mtime) {
                dir_times.push((top.clone(), m));
            }
            dirs.push(top.clone());
            for e in client.walk(share, item).await? {
                // Le nom vient du serveur : jamais de chemin absolu ni de « .. ».
                let local = match safe_rel(&e.name) {
                    Ok(rel) => top.join(rel),
                    Err(err) => {
                        progress.error(format!("{err:#}"));
                        continue;
                    }
                };
                match e.kind {
                    EntryKind::Dir => {
                        // Un dossier local existant qui reçoit une fusion garde sa date.
                        if let (false, Some(m)) = (local.exists(), e.mtime) {
                            dir_times.push((local.clone(), m));
                        }
                        dirs.push(local);
                    }
                    EntryKind::File => tasks.push(DownloadTask {
                        remote: paths::join(item, &e.name),
                        local: reserve_local(&mut planned, local),
                        size: e.size,
                        mtime: e.mtime,
                    }),
                    // Liens et objets spéciaux : non transférés.
                    _ => {
                        kept.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        } else {
            tasks.push(DownloadTask {
                remote: item.clone(),
                local: reserve_local(&mut planned, dest.join(&name)),
                size: st.size,
                mtime: st.mtime,
            });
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

    let run = {
        let (client, progress, share, opts, kept) = (client.clone(), progress.clone(), share.to_string(), opts.clone(), kept.clone());
        move |t: DownloadTask| {
            let (client, progress, share, opts, kept) = (client.clone(), progress.clone(), share.clone(), opts.clone(), kept.clone());
            async move {
                if progress.is_cancelled() {
                    return;
                }
                let path = match resolve_local(&t.local, t.size, t.mtime, opts.conflict) {
                    Resolution::Skip => {
                        if !local_identical(&t.local, t.size, t.mtime) {
                            kept.fetch_add(1, Ordering::Relaxed);
                        }
                        progress.file_skipped(t.size);
                        return;
                    }
                    Resolution::Write { path, .. } => path,
                };
                progress.set_current(paths::basename(&t.remote).to_string());
                let compress = opts.compression.for_name(&t.remote);
                // Version locale existante (remplacée ou gardée à côté) : base
                // d'un transfert différentiel.
                let basis = (delta::eligible(t.size) && std::fs::metadata(&t.local).is_ok_and(|m| m.is_file() && delta::eligible(m.len()))).then(|| t.local.clone());
                let basis = basis.as_deref().map(|b| (b, t.size));
                let res = retry(&client, &progress, || fetch(&client, &share, &t.remote, &path, compress, opts.resume, &progress, basis)).await;
                match res {
                    Ok(()) => progress.file_done(),
                    Err(e) if progress.is_cancelled() => drop(e),
                    Err(e) => progress.error(format!("{} : {e:#}", t.remote)),
                }
            }
        }
    };
    run_lanes(tasks, |t| t.size, opts.parallel, progress, run).await?;
    // Des plus profonds aux parents, pour qu'un parent garde bien sa date.
    dir_times.sort_by_key(|(p, _)| std::cmp::Reverse(p.components().count()));
    for (dir, m) in dir_times {
        if let Ok(f) = std::fs::File::open(&dir) {
            let _ = f.set_modified(ferrite_core::entry::unix_to_system_time(m));
        }
    }
    Ok(kept.load(Ordering::Relaxed))
}

/// Le serveur répond « occupé » quand il est saturé ou qu'un autre envoi vise
/// déjà le même fichier : on réessaie quelques fois, avec un délai croissant
/// (0,5 s, 1 s, 2 s, 4 s, 8 s), au lieu de compter tout de suite un échec.
/// Fichiers à partir de cette taille : voie des gros fichiers.
const BIG_FILE: u64 = 8 * 1024 * 1024;
/// Gros fichiers transférés en même temps. Ils partagent la même connexion,
/// donc la même fenêtre de congestion : au-delà, on n'ajouterait que de la
/// mémoire (quelques Mo de tampons chacun) et des déplacements de tête sur un
/// disque dur.
const MAX_BIG_FILES: usize = 8;

/// Exécute `run` pour chaque tâche, sur deux voies simultanées :
/// - les petits fichiers, limités par la latence (un aller-retour réseau
///   chacun) : beaucoup en parallèle (`parallel`), pour couvrir le délai ;
/// - les gros fichiers, limités par le débit : peu de places.
///
/// Un gros fichier en attente de place ne bloque jamais les petits.
async fn run_lanes<T, F, Fut>(
    tasks: Vec<T>,
    size: impl Fn(&T) -> u64,
    parallel: usize,
    progress: &Arc<Progress>,
    run: F,
) -> Result<()>
where
    T: Send + 'static,
    F: Fn(T) -> Fut + Clone,
    Fut: Future<Output = ()> + Send + 'static,
{
    let (big, small): (Vec<T>, Vec<T>) = tasks.into_iter().partition(|t| size(t) >= BIG_FILE);
    let lane = |list: Vec<T>, slots: usize| {
        let run = run.clone();
        async move {
            let sem = Arc::new(Semaphore::new(slots));
            let mut set = JoinSet::new();
            for t in list {
                if progress.is_cancelled() {
                    break;
                }
                let permit = sem.clone().acquire_owned().await?;
                let job = run(t);
                set.spawn(async move {
                    let _permit = permit;
                    job.await
                });
                while let Some(r) = set.try_join_next() {
                    r?;
                }
            }
            while let Some(r) = set.join_next().await {
                r?;
            }
            anyhow::Ok(())
        }
    };
    let parallel = parallel.clamp(1, 256);
    let (a, b) = tokio::join!(lane(small, parallel), lane(big, parallel.min(MAX_BIG_FILES)));
    a.and(b)
}

/// Relance un transfert de fichier :
/// - si la connexion a été perdue (serveur redémarré ou planté, réseau coupé,
///   Mac en veille) : attend le retour du serveur jusqu'à
///   [`RECONNECT_WINDOW`], se reconnecte, puis reprend le fichier là où il
///   s'était arrêté (les partiels sont gardés des deux côtés) ;
/// - si le serveur est saturé (`Busy`), ou qu'un ancien envoi du même fichier
///   n'est pas encore libéré après une coupure : attente croissante
///   (0,5 s → 15 s, une minute au total) ;
/// - une fois si la vérification d'intégrité échoue. C'est le cas d'une reprise
///   sur un fichier modifié depuis l'interruption, ou d'un partiel abîmé par un
///   plantage du serveur : il vient d'être supprimé, la tentative suivante
///   repart de zéro au lieu d'échouer.
async fn retry<F, Fut>(client: &Client, progress: &Progress, mut op: F) -> Result<()>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<()>>,
{
    use crate::proto::ErrorCode;
    let mut delay = std::time::Duration::from_millis(500);
    let (mut busy, mut integrity, mut lost) = (0, false, 0);
    loop {
        let id = client.conn_id();
        match op().await {
            Err(e) if progress.is_cancelled() => return Err(e),
            Err(e) if lost < MAX_RECONNECTS && client.connection_lost(id) => {
                lost += 1;
                progress.set_current("Serveur injoignable : reconnexion…");
                if !client.reconnect_after(id, RECONNECT_WINDOW, &|| progress.is_cancelled()).await {
                    return Err(e.context("serveur injoignable"));
                }
                (busy, integrity, delay) = (0, false, std::time::Duration::from_millis(500));
            }
            Err(e) if has_code(&e, ErrorCode::Busy) && busy < 8 => {
                busy += 1;
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(std::time::Duration::from_secs(15));
            }
            Err(e) if has_code(&e, ErrorCode::Integrity) && !integrity => {
                integrity = true;
                client.note_restart();
            }
            other => return other,
        }
    }
}

/// Coupures successives tolérées pour un même fichier.
const MAX_RECONNECTS: u32 = 10;

fn has_code(e: &anyhow::Error, code: crate::proto::ErrorCode) -> bool {
    e.downcast_ref::<crate::proto::RemoteError>().is_some_and(|r| r.code == code)
}

/// Chemin relatif local sûr pour un nom fourni par le serveur : un serveur
/// malveillant ou compromis ne doit pas pouvoir écrire hors de la destination
/// (`/Users/x/Library/LaunchAgents/…`, `../../…`, `x/..`).
fn safe_rel(name: &str) -> Result<PathBuf> {
    paths::sanitize_target(name).map_err(|e| anyhow!("nom refusé « {name} » : {e}"))
}

/// Le fichier local a-t-il la même taille et la même date que l'élément ?
fn local_identical(path: &Path, size: u64, mtime: Option<i64>) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_file() && is_identical(size, mtime, m.len(), m.modified().ok().map(system_time_to_unix)))
}

/// Réserve un chemin local unique dans le lot, sans tenir compte de la casse :
/// APFS confond `Photo.JPG` et `photo.jpg`, que le serveur peut avoir tous deux.
fn reserve_local(planned: &mut HashSet<String>, path: PathBuf) -> PathBuf {
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    if planned.insert(key(&path)) {
        return path;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    for n in 2.. {
        let candidate = path.with_file_name(numbered_name(&name, n));
        if planned.insert(key(&candidate)) {
            return candidate;
        }
    }
    unreachable!()
}

/// Un déplacement ne supprime les originaux que si tout a été copié (ou était
/// déjà identique à destination). Sinon on le dit, et on garde tout.
fn move_is_safe(progress: &Progress, kept: u64) -> bool {
    let why = if kept > 0 {
        format!("{kept} élément(s) non copié(s) (liens, objets spéciaux ou fichiers différents ignorés)")
    } else if progress.error_count() > 0 {
        "des erreurs se sont produites".to_string()
    } else {
        return true;
    };
    progress.error(format!("déplacement : {why}, les originaux sont conservés"));
    false
}

struct UploadTask {
    local: PathBuf,
    remote: String,
    size: u64,
    mode: WriteMode,
    /// Fichier distant existant, base d'un envoi différentiel.
    basis: Option<String>,
}

/// Le différentiel a-t-il échoué parce que le serveur ne le connaît pas
/// (version antérieure : flux fermé sans réponse) ? Une erreur annoncée par
/// le serveur (base modifiée entre-temps, occupé…) ne le désactive pas.
fn delta_unsupported(e: &anyhow::Error) -> bool {
    e.downcast_ref::<RemoteError>().is_none()
}

/// Téléchargement, en différentiel s'il y a une version locale ; repli sur
/// l'envoi complet si le différentiel échoue.
#[allow(clippy::too_many_arguments)]
async fn fetch(client: &Client, share: &str, remote: &str, path: &Path, compress: bool, resume: bool, progress: &Arc<Progress>, basis: Option<(&Path, u64)>) -> Result<()> {
    if let Some(b) = basis
        && client.delta_enabled()
    {
        match client.download_file(share, remote, path, compress, false, progress, Some(b)).await {
            Ok(()) => return Ok(()),
            Err(e) if progress.is_cancelled() => return Err(e),
            Err(e) if delta_unsupported(&e) => client.disable_delta(),
            Err(_) => {}
        }
    }
    client.download_file(share, remote, path, compress, resume, progress, None).await
}

/// Envoi, en différentiel s'il existe une version distante ; repli sur
/// l'envoi complet si le différentiel échoue.
#[allow(clippy::too_many_arguments)]
async fn send(client: &Client, t: &UploadTask, share: &str, compress: bool, resume: bool, progress: &Arc<Progress>) -> Result<()> {
    if let Some(b) = &t.basis
        && client.delta_enabled()
    {
        match client.upload_file(&t.local, share, &t.remote, t.mode, compress, false, progress, Some(b)).await {
            Ok(()) => return Ok(()),
            Err(e) if progress.is_cancelled() => return Err(e),
            Err(e) if delta_unsupported(&e) => client.disable_delta(),
            Err(_) => {}
        }
    }
    client.upload_file(&t.local, share, &t.remote, t.mode, compress, resume, progress, None).await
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
        Ok(kept) if move_items && !progress.is_cancelled() => {
            if move_is_safe(&progress, kept) {
                for it in &items {
                    let r = if it.is_dir() { std::fs::remove_dir_all(it) } else { std::fs::remove_file(it) };
                    if let Err(e) = r {
                        progress.error(format!("suppression de {} : {e}", it.display()));
                    }
                }
            }
            Ok(())
        }
        other => other.map(|_| ()),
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
) -> Result<u64> {
    progress.set_phase(Phase::Scanning);
    let mut kept = 0u64;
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
                // Fusion avec le dossier distant existant : on récupère son contenu
                // (y compris en mode Remplacer, sinon chaque fichier déjà présent
                // échouerait en « existe déjà »).
                Some(e) if e.is_dir() => {
                    for sub in client.walk(share, &top).await? {
                        existing.insert(paths::join(&top, &sub.name), sub);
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
                    _ => kept += 1, // liens et objets spéciaux : non envoyés
                }
            }
        } else if md.is_file() {
            let mtime = md.modified().ok().map(system_time_to_unix);
            files.push((item.clone(), top, md.len(), mtime));
        } else {
            kept += 1;
        }
    }

    // Résolution des conflits, sans aucun aller-retour supplémentaire. Chaque
    // nom choisi est réservé, pour que deux fichiers du lot ne visent pas le même.
    let mut names: HashSet<String> = existing.keys().cloned().collect();
    names.extend(files.iter().map(|f| f.1.clone()));
    let mut tasks = Vec::new();
    let mut skipped_bytes = 0u64;
    let mut skipped = 0u64;
    for (local, remote, size, mtime) in files {
        match existing.get(&remote) {
            None => tasks.push(UploadTask { local, remote, size, mode: WriteMode::CreateNew, basis: None }),
            Some(e) => {
                let identical = e.kind == EntryKind::File && is_identical(size, mtime, e.size, e.mtime);
                // Version distante existante : base d'un envoi différentiel.
                let basis = (e.kind == EntryKind::File && delta::eligible(e.size) && delta::eligible(size)).then(|| remote.clone());
                match opts.conflict {
                    ConflictPolicy::Skip => {
                        if !identical {
                            kept += 1;
                        }
                        skipped += 1;
                        skipped_bytes += size;
                    }
                    ConflictPolicy::SmartKeepBoth if identical => {
                        skipped += 1;
                        skipped_bytes += size;
                    }
                    ConflictPolicy::SmartKeepBoth => {
                        let unique = remote_unique(&names, paths::parent(&remote), paths::basename(&remote));
                        names.insert(unique.clone());
                        tasks.push(UploadTask { local, remote: unique, size, mode: WriteMode::CreateNew, basis });
                    }
                    ConflictPolicy::Replace if e.is_dir() => {
                        progress.error(format!("{remote} : un dossier porte déjà ce nom"));
                    }
                    ConflictPolicy::Replace => tasks.push(UploadTask { local, remote, size, mode: WriteMode::Replace, basis }),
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

    let run = {
        let (client, progress, share, opts) = (client.clone(), progress.clone(), share.to_string(), opts.clone());
        move |t: UploadTask| {
            let (client, progress, share, opts) = (client.clone(), progress.clone(), share.clone(), opts.clone());
            async move {
                if progress.is_cancelled() {
                    return;
                }
                progress.set_current(paths::basename(&t.remote).to_string());
                let compress = opts.compression.for_name(&t.remote);
                // Reprise pour les gros fichiers seulement : les petits partent
                // en envoi direct, sans attendre le serveur (voir `upload_file`).
                let resume = opts.resume && t.size >= BIG_FILE;
                let res = retry(&client, &progress, || send(&client, &t, &share, compress, resume, &progress)).await;
                match res {
                    Ok(()) => progress.file_done(),
                    Err(e) if progress.is_cancelled() => drop(e),
                    Err(e) => progress.error(format!("{} : {e:#}", t.local.display())),
                }
            }
        }
    };
    run_lanes(tasks, |t| t.size, opts.parallel, progress, run).await?;
    Ok(kept)
}

/// Vrai si l'erreur signifie « n'existe pas » côté serveur.
pub fn not_found(e: &anyhow::Error) -> bool {
    is_not_found(e)
}
