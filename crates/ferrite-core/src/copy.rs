//! Moteur de copie locale.
//!
//! Stratégie par fichier :
//! - même volume APFS → `fs::copy` qui utilise `fclonefileat` : clone instantané,
//!   zéro octet copié, quelle que soit la taille ;
//! - petit fichier → `fs::copy` (`fcopyfile`, métadonnées et dates incluses) ;
//! - gros fichier inter-volumes → copie en flux à double tampon (lecture et
//!   écriture en parallèle), `F_NOCACHE` pour ne pas vider le cache disque,
//!   progression octet par octet, puis copie des métadonnées (xattr, tags
//!   Finder, ACL, droits, drapeaux) via `fcopyfile(COPYFILE_METADATA)`.
//!
//! Les fichiers sont copiés en parallèle (pool rayon) et écrits dans un fichier
//! temporaire au nom unique, renommé à la fin : jamais de fichier à moitié
//! copié à destination. Sauf en mode « Remplacer », le renommage final
//! (`renamex_np(RENAME_EXCL)`) n'écrase jamais un fichier apparu entre-temps.
//!
//! Déplacement : une source n'est supprimée que si elle a été copiée (ou si la
//! destination contient déjà un fichier identique), fichier par fichier, puis
//! les dossiers vidés, des plus profonds vers les parents.

use crate::PART_SUFFIX;
use crate::entry::{Entry, EntryKind, system_time_to_unix};
use crate::list::list_dir_detailed;
use crate::progress::{Phase, Progress};
use crate::util::{numbered_name, unique_path};
use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File, FileTimes, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};

/// Que faire quand la destination existe déjà.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ConflictPolicy {
    /// Ignore les fichiers identiques (même taille + même date), garde les deux sinon.
    #[default]
    SmartKeepBoth,
    /// Remplace (de façon atomique) le fichier existant.
    Replace,
    /// N'écrase jamais : ignore tout fichier déjà présent.
    Skip,
}

impl ConflictPolicy {
    pub const ALL: [ConflictPolicy; 3] = [Self::SmartKeepBoth, Self::Replace, Self::Skip];

    pub fn label(self) -> &'static str {
        match self {
            Self::SmartKeepBoth => "Ignorer les identiques, garder les deux sinon",
            Self::Replace => "Remplacer",
            Self::Skip => "Ignorer les existants",
        }
    }
}

/// Décision pour un fichier à écrire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// Écrire à ce chemin (`replace` = un fichier existe et sera remplacé).
    Write { path: PathBuf, replace: bool },
    Skip,
}

/// Deux fichiers sont « identiques » s'ils ont la même taille et la même date (à la seconde).
pub fn is_identical(size_a: u64, mtime_a: Option<i64>, size_b: u64, mtime_b: Option<i64>) -> bool {
    size_a == size_b && mtime_a.is_some() && mtime_a == mtime_b
}

/// Résout un conflit pour une destination locale.
pub fn resolve_local(dest: &Path, src_size: u64, src_mtime: Option<i64>, policy: ConflictPolicy) -> Resolution {
    let existing = fs::symlink_metadata(dest).ok();
    match decide(dest, existing.as_ref(), src_size, src_mtime, policy) {
        Decision::Write { path, replace } => Resolution::Write { path, replace },
        Decision::SkipIdentical | Decision::SkipExisting => Resolution::Skip,
    }
}

/// Décision interne, plus fine que [`Resolution`] : un déplacement peut
/// supprimer la source d'un fichier identique, pas celle d'un fichier différent
/// laissé en place.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Decision {
    Write { path: PathBuf, replace: bool },
    /// La destination contient déjà ce fichier.
    SkipIdentical,
    /// La destination contient un autre élément, laissé en place.
    SkipExisting,
}

fn decide(
    dest: &Path,
    existing: Option<&Metadata>,
    src_size: u64,
    src_mtime: Option<i64>,
    policy: ConflictPolicy,
) -> Decision {
    let Some(md) = existing else {
        return Decision::Write { path: dest.to_path_buf(), replace: false };
    };
    if md.is_dir() {
        return match policy {
            ConflictPolicy::Skip => Decision::SkipExisting,
            _ => Decision::Write { path: unique_path(dest), replace: false },
        };
    }
    let dst_mtime = md.modified().ok().map(system_time_to_unix);
    let identical = is_identical(src_size, src_mtime, md.len(), dst_mtime);
    match policy {
        ConflictPolicy::SmartKeepBoth | ConflictPolicy::Skip if identical => Decision::SkipIdentical,
        ConflictPolicy::SmartKeepBoth => Decision::Write { path: unique_path(dest), replace: false },
        ConflictPolicy::Replace => Decision::Write { path: dest.to_path_buf(), replace: true },
        ConflictPolicy::Skip => Decision::SkipExisting,
    }
}

/// Élément d'un plan de copie : chemin relatif (incluant le nom de l'élément de tête).
#[derive(Debug, Clone)]
pub struct PlanItem {
    pub rel: PathBuf,
    pub kind: EntryKind,
    pub size: u64,
    pub mtime: Option<i64>,
}

/// Parcours récursif parallèle (niveau par niveau), sans suivre les liens symboliques.
/// `rel_root` est le chemin relatif donné à `root` dans le plan.
///
/// Les dossiers et entrées illisibles sont renvoyés dans les erreurs (jamais
/// avalés). Les temporaires `*.ferrite-part` laissés par une copie interrompue
/// sont ignorés.
pub fn walk_tree(root: &Path, rel_root: &Path, progress: Option<&Progress>) -> (Vec<PlanItem>, Vec<String>) {
    let mut items = Vec::new();
    let mut errors = Vec::new();
    let mut level: Vec<(PathBuf, PathBuf)> = vec![(root.to_path_buf(), rel_root.to_path_buf())];
    while !level.is_empty() {
        if progress.is_some_and(|p| p.is_cancelled()) {
            break;
        }
        let results: Vec<_> = level.par_iter().map(|(abs, _)| list_dir_detailed(abs)).collect();
        let mut next = Vec::new();
        for ((abs, rel), res) in level.into_iter().zip(results) {
            match res {
                Err(e) => errors.push(format!("{} : {e}", abs.display())),
                Ok(listing) => {
                    for (name, e) in listing.errors {
                        errors.push(format!("{} : {e}", abs.join(name).display()));
                    }
                    for e in listing.entries {
                        if e.name.ends_with(PART_SUFFIX) {
                            continue;
                        }
                        let child_rel = rel.join(&e.name);
                        if e.kind == EntryKind::Dir {
                            next.push((abs.join(&e.name), child_rel.clone()));
                        }
                        items.push(PlanItem { rel: child_rel, kind: e.kind, size: e.size, mtime: e.mtime });
                    }
                }
            }
        }
        level = next;
    }
    (items, errors)
}

/// Un travail de copie (ou de déplacement) local.
#[derive(Debug, Clone)]
pub struct LocalCopyJob {
    pub sources: Vec<PathBuf>,
    pub dest_dir: PathBuf,
    pub move_items: bool,
    pub policy: ConflictPolicy,
    /// Nombre de fichiers copiés en parallèle.
    pub threads: usize,
}

struct FileTask {
    src: PathBuf,
    dst: PathBuf,
    /// Taille prévue (plan), pour la progression.
    size: u64,
    kind: EntryKind,
}

struct DirTask {
    src: PathBuf,
    dst: PathBuf,
    /// Créé par cette copie (sinon : dossier existant qui reçoit une fusion).
    created: bool,
    /// Le dossier de destination existe (créé ou fusionné).
    ready: bool,
    /// La destination est le dossier source lui-même (atteint par un autre chemin).
    same_as_src: bool,
}

impl DirTask {
    fn new(src: PathBuf, dst: PathBuf) -> Self {
        DirTask { src, dst, created: false, ready: false, same_as_src: false }
    }
}

/// Identité et version d'une source au moment de sa copie : avant de la
/// supprimer (déplacement), on vérifie qu'elle n'a pas changé entre-temps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: i64,
    mtime_nsec: i64,
}

impl Stamp {
    fn of(md: &Metadata) -> Self {
        Stamp { dev: md.dev(), ino: md.ino(), size: md.len(), mtime: md.mtime(), mtime_nsec: md.mtime_nsec() }
    }
}

/// Même objet sur le disque (même volume, même inode), quel que soit le chemin.
fn same_inode(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

pub fn run_local_copy(job: &LocalCopyJob, progress: &Progress) -> Result<()> {
    let res = run_local_copy_inner(job, progress);
    if let Err(e) = &res {
        progress.error(format!("{e:#}"));
    }
    progress.finish(res.is_ok());
    res
}

fn run_local_copy_inner(job: &LocalCopyJob, progress: &Progress) -> Result<()> {
    progress.set_phase(Phase::Scanning);
    let dest_md = fs::metadata(&job.dest_dir)
        .with_context(|| format!("destination introuvable : {}", job.dest_dir.display()))?;
    if !dest_md.is_dir() {
        bail!("la destination n'est pas un dossier");
    }
    let dest_canon = fs::canonicalize(&job.dest_dir)?;

    // 1. Validation de toutes les sources avant de toucher à quoi que ce soit.
    let mut sources: Vec<(&PathBuf, Metadata)> = Vec::new();
    for src in &job.sources {
        let md = fs::symlink_metadata(src).with_context(|| format!("introuvable : {}", src.display()))?;
        if md.is_dir() {
            let src_canon = fs::canonicalize(src)?;
            if dest_canon.starts_with(&src_canon) {
                bail!("impossible de copier « {} » dans lui-même", src.display());
            }
        }
        let name = src.file_name().context("source sans nom")?;
        // La même source donnée deux fois n'est traitée qu'une fois.
        if !sources.iter().any(|(s, m)| same_inode(m, &md) && s.file_name() == Some(name)) {
            sources.push((src, md));
        }
    }

    // 2. Éléments de tête : nom à destination, déplacements instantanés.
    // Noms de tête déjà pris par ce travail (en minuscules : volumes insensibles à la casse).
    let mut reserved: HashSet<String> = HashSet::new();
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    let mut roots: Vec<(PathBuf, Metadata, PathBuf)> = Vec::new();
    for (src, md) in sources {
        let mut dst = job.dest_dir.join(src.file_name().expect("vérifié plus haut"));
        let existing = fs::symlink_metadata(&dst).ok();
        // Déjà au bon endroit (même inode, quel que soit le chemin employé) :
        // rien à copier, et surtout rien à supprimer.
        if existing.as_ref().is_some_and(|e| same_inode(e, &md)) {
            progress.add_total(1, 0);
            progress.file_skipped(0);
            continue;
        }
        if reserved.contains(&key(&dst)) || (md.is_dir() && existing.as_ref().is_some_and(|e| !e.is_dir())) {
            // Nom déjà pris par une autre source de ce travail, ou par un
            // fichier là où l'on veut créer un dossier : nom libre.
            dst = free_name(&dst, |p| reserved.contains(&key(p)));
        }
        // Déplacement sur le même volume : un simple renommage, instantané.
        if job.move_items && md.dev() == dest_md.dev() && fs::symlink_metadata(&dst).is_err() {
            match rename_noreplace(src, &dst) {
                Ok(()) => {
                    progress.add_total(1, 0);
                    progress.file_done();
                    reserved.insert(key(&dst));
                    continue;
                }
                // Apparu entre-temps, ou autre volume malgré tout : copie puis suppression.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists || e.raw_os_error() == Some(libc::EXDEV) => {}
                Err(e) => {
                    progress.error(format!("déplacement de {} : {e}", src.display()));
                    continue;
                }
            }
        }
        reserved.insert(key(&dst));
        roots.push((src.clone(), md, dst));
    }

    // 3. Plan complet.
    let mut dirs: Vec<DirTask> = Vec::new();
    let mut tasks: Vec<FileTask> = Vec::new();
    for (src, md, top) in &roots {
        if md.is_dir() {
            // Dossier : fusion si un dossier du même nom existe, sinon création.
            dirs.push(DirTask::new(src.clone(), top.clone()));
            let (items, errors) = walk_tree(src, Path::new(""), Some(progress));
            for e in errors {
                progress.error(e);
            }
            for it in items {
                let (s, d) = (src.join(&it.rel), top.join(&it.rel));
                match it.kind {
                    EntryKind::Dir => dirs.push(DirTask::new(s, d)),
                    kind => tasks.push(FileTask { src: s, dst: d, size: it.size, kind }),
                }
            }
        } else {
            let ft = md.file_type();
            let kind = if ft.is_symlink() {
                EntryKind::Symlink
            } else if ft.is_file() {
                EntryKind::File
            } else {
                EntryKind::Other
            };
            tasks.push(FileTask { src: src.clone(), dst: top.clone(), size: md.len(), kind });
        }
    }
    progress.set_phase(Phase::Transferring);

    // 4. Dossiers, parents d'abord (ordre du parcours en largeur).
    let failed = create_dirs(&mut dirs, progress);
    let tasks: Vec<FileTask> =
        tasks.into_iter().filter(|t| !t.dst.parent().is_some_and(|p| failed.contains(p))).collect();
    let total: u64 = tasks.iter().filter(|t| t.kind == EntryKind::File).map(|t| t.size).sum();
    progress.add_total(tasks.len() as u64, total);

    // 5. Fichiers, en parallèle. Pour chacun : la source peut-elle être supprimée ?
    let outcomes: Vec<Option<Stamp>> = if progress.is_cancelled() {
        Vec::new()
    } else {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(job.threads.clamp(1, 64)).build()?;
        pool.install(|| {
            tasks
                .par_iter()
                .map(|t| {
                    if progress.is_cancelled() {
                        return None;
                    }
                    progress.set_current(t.src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                    match copy_one(t, job.policy, dest_md.dev(), progress) {
                        Ok(stamp) => stamp,
                        Err(e) => {
                            if !progress.is_cancelled() {
                                progress.error(format!("{} : {e}", t.src.display()));
                            }
                            None
                        }
                    }
                })
                .collect()
        })
    };

    // 6. Métadonnées des seuls dossiers créés (droits, drapeaux, tags, dates),
    // des plus profonds vers les parents : les dossiers fusionnés restent intacts.
    for d in dirs.iter().rev().filter(|d| d.created) {
        copy_dir_metadata(&d.src, &d.dst);
    }

    // 7. Déplacement : suppression de ce qui a effectivement été copié.
    if job.move_items && !progress.is_cancelled() {
        remove_moved_sources(&tasks, &outcomes, &dirs, progress);
    }
    Ok(())
}

/// Crée les dossiers du plan. Un dossier impossible à créer (un fichier porte
/// déjà ce nom, droits…) est signalé et tout son sous-arbre est ignoré.
/// Renvoie les destinations en échec.
fn create_dirs(dirs: &mut [DirTask], progress: &Progress) -> HashSet<PathBuf> {
    let mut failed: HashSet<PathBuf> = HashSet::new();
    for d in dirs.iter_mut() {
        if progress.is_cancelled() {
            break;
        }
        if d.dst.parent().is_some_and(|p| failed.contains(p)) {
            failed.insert(d.dst.clone()); // déjà signalé pour le parent
            continue;
        }
        // 0700 le temps de la copie ; les droits de la source sont appliqués à la fin.
        match fs::DirBuilder::new().mode(0o700).create(&d.dst) {
            Ok(()) => {
                d.created = true;
                d.ready = true;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => match fs::metadata(&d.dst) {
                Ok(m) if m.is_dir() => {
                    d.ready = true;
                    d.same_as_src = fs::symlink_metadata(&d.src).is_ok_and(|s| same_inode(&s, &m));
                }
                _ => {
                    progress.error(format!("{} : existe déjà et n'est pas un dossier, ignoré", d.dst.display()));
                    failed.insert(d.dst.clone());
                }
            },
            Err(e) => {
                progress.error(format!("création de {} : {e}", d.dst.display()));
                failed.insert(d.dst.clone());
            }
        }
    }
    failed
}

/// Supprime les sources copiées (ou identiques à destination) une par une,
/// puis les dossiers devenus vides. Un dossier qui contient encore quelque
/// chose (fichier ignoré, illisible, ajouté pendant la copie…) est conservé.
fn remove_moved_sources(tasks: &[FileTask], outcomes: &[Option<Stamp>], dirs: &[DirTask], progress: &Progress) {
    for (t, stamp) in tasks.iter().zip(outcomes) {
        let Some(stamp) = stamp else { continue };
        match fs::symlink_metadata(&t.src) {
            Ok(md) if Stamp::of(&md) == *stamp => {
                if let Err(e) = fs::remove_file(&t.src) {
                    progress.error(format!("suppression de la source {} : {e}", t.src.display()));
                }
            }
            Ok(_) => progress.error(format!("{} : modifié pendant le déplacement, source conservée", t.src.display())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => progress.error(format!("suppression de la source {} : {e}", t.src.display())),
        }
    }
    for d in dirs.iter().rev() {
        if !d.ready || d.same_as_src {
            continue;
        }
        match fs::remove_dir(&d.src) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) if matches!(e.raw_os_error(), Some(libc::ENOTEMPTY) | Some(libc::EEXIST)) => {}
            Err(e) => progress.error(format!("suppression du dossier source {} : {e}", d.src.display())),
        }
    }
}

/// Copie un élément. Renvoie l'empreinte de la source si elle peut être
/// supprimée lors d'un déplacement (copiée, ou déjà identique à destination).
fn copy_one(t: &FileTask, policy: ConflictPolicy, dest_dev: u64, progress: &Progress) -> io::Result<Option<Stamp>> {
    if t.kind == EntryKind::Other {
        // FIFO, socket, périphérique : jamais copiés, donc jamais supprimés.
        progress.file_skipped(0);
        return Ok(None);
    }
    let src_md = fs::symlink_metadata(&t.src)?;
    let kind_ok = match t.kind {
        EntryKind::File => src_md.is_file(),
        _ => src_md.file_type().is_symlink(),
    };
    if !kind_ok {
        return Err(io::Error::other("a changé de nature pendant la copie"));
    }
    let bytes = if t.kind == EntryKind::File { t.size } else { 0 };
    let existing = fs::symlink_metadata(&t.dst).ok();
    if existing.as_ref().is_some_and(|e| same_inode(e, &src_md)) {
        // La destination est la source elle-même : rien à faire, rien à supprimer.
        progress.file_skipped(bytes);
        return Ok(None);
    }
    let stamp = Stamp::of(&src_md);
    let link = if t.kind == EntryKind::Symlink { Some(fs::read_link(&t.src)?) } else { None };
    let same_link = match (&link, &existing) {
        (Some(target), Some(e)) if e.file_type().is_symlink() => fs::read_link(&t.dst).is_ok_and(|d| &d == target),
        _ => false,
    };
    let decision = if same_link {
        // Même cible : le lien est déjà là, quelle que soit sa date.
        Decision::SkipIdentical
    } else {
        let mtime = src_md.modified().ok().map(system_time_to_unix);
        decide(&t.dst, existing.as_ref(), src_md.len(), mtime, policy)
    };
    let (path, replace) = match decision {
        Decision::SkipIdentical => {
            progress.file_skipped(bytes);
            return Ok(Some(stamp));
        }
        Decision::SkipExisting => {
            progress.file_skipped(bytes);
            return Ok(None);
        }
        Decision::Write { path, replace } => (path, replace),
    };
    let mode = if replace {
        Commit::Replace
    } else {
        Commit::Exclusive { base: &t.dst, renumber: policy != ConflictPolicy::Skip }
    };
    let written = match &link {
        Some(target) => copy_symlink(target, &src_md, &path, mode)?,
        None => copy_file(&t.src, &src_md, &path, src_md.dev() == dest_dev, mode, t.size, progress)?,
    };
    if written {
        progress.file_done();
        Ok(Some(stamp))
    } else {
        // Destination apparue entre-temps et politique « Ignorer » : source conservée.
        progress.file_skipped(0);
        Ok(None)
    }
}

/// Copie un fichier vers un temporaire puis le renomme sur `dst` (qu'il
/// remplace s'il existe) : la destination n'est jamais dans un état
/// intermédiaire. Droits, dates (à la nanoseconde), drapeaux et attributs
/// étendus de la source sont conservés. `_mtime` n'est plus utilisé (la date
/// exacte de la source est reprise) ; il est gardé pour la compatibilité.
/// Refuse de copier un fichier sur lui-même.
pub fn copy_file_atomic(
    src: &Path,
    dst: &Path,
    size: u64,
    _mtime: Option<i64>,
    same_dev: bool,
    progress: &Progress,
) -> io::Result<()> {
    let src_md = fs::metadata(src)?;
    if fs::symlink_metadata(dst).is_ok_and(|d| same_inode(&d, &src_md)) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "la source et la destination sont le même fichier"));
    }
    copy_file(src, &src_md, dst, same_dev, Commit::Replace, size, progress).map(drop)
}

/// Mise en place du temporaire.
#[derive(Clone, Copy)]
enum Commit<'a> {
    /// Remplace atomiquement l'élément existant (`rename`).
    Replace,
    /// N'écrase jamais (`RENAME_EXCL`). Si le nom a été pris entre-temps :
    /// nouveau nom libre dérivé de `base` (`renumber`), sinon abandon.
    Exclusive { base: &'a Path, renumber: bool },
}

/// Met le temporaire en place. Renvoie le chemin final, ou `None` si la
/// destination est apparue entre-temps et que l'on ne renumérote pas
/// (le temporaire reste alors à supprimer par l'appelant).
fn commit(tmp: &Path, path: &Path, mode: Commit) -> io::Result<Option<PathBuf>> {
    match mode {
        Commit::Replace => fs::rename(tmp, path).map(|()| Some(path.to_path_buf())),
        Commit::Exclusive { base, renumber } => {
            let mut target = path.to_path_buf();
            for _ in 0..1000 {
                match rename_noreplace(tmp, &target) {
                    Ok(()) => return Ok(Some(target)),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        if !renumber {
                            return Ok(None);
                        }
                        target = unique_path(base);
                    }
                    Err(e) => return Err(e),
                }
            }
            Err(io::Error::new(io::ErrorKind::AlreadyExists, "aucun nom libre"))
        }
    }
}

/// En dessous, `fs::copy` (clone ou `fcopyfile`) ; au-dessus, entre deux
/// volumes, copie en flux avec progression continue.
const SMALL_FILE: u64 = 8 * 1024 * 1024;

fn copy_file(
    src: &Path,
    src_md: &Metadata,
    path: &Path,
    same_dev: bool,
    mode: Commit,
    plan_size: u64,
    progress: &Progress,
) -> io::Result<bool> {
    let mut tmp: Option<PathBuf> = None;
    let res = (|| -> io::Result<bool> {
        let replacing = matches!(mode, Commit::Replace);
        let lock_flags = if same_dev || src_md.len() <= SMALL_FILE {
            let t = tmp.insert(temp_path(path));
            // fclonefileat (clone APFS instantané), sinon fcopyfile : données,
            // droits, dates à la nanoseconde, drapeaux et xattr.
            fs::copy(src, &*t)?;
            progress.add_bytes(plan_size);
            let flags = unlock_path(t)?;
            if replacing {
                // Durable avant de remplacer l'ancien fichier (coupure de courant).
                if let Ok(f) = File::open(&*t) {
                    full_sync(&f)?;
                }
            }
            flags
        } else {
            let _slot = StreamSlot::acquire();
            let (t, mut out) = create_temp(path)?;
            tmp = Some(t);
            let input = stream_copy(src, &mut out, progress)?;
            copy_metadata(&input, &out)?;
            let flags = unlock_file(&out)?;
            // Date posée sur le descripteur déjà ouvert (le fichier peut être en 0444).
            out.set_times(FileTimes::new().set_accessed(src_md.accessed()?).set_modified(src_md.modified()?))?;
            if replacing {
                full_sync(&out)?;
            }
            flags
        };
        let t = tmp.as_deref().expect("temporaire créé");
        match commit(t, path, mode)? {
            Some(final_path) => {
                tmp = None;
                if let Some(flags) = lock_flags {
                    relock(&final_path, flags);
                }
                Ok(true)
            }
            None => Ok(false),
        }
    })();
    if let Some(t) = &tmp {
        discard_temp(t);
    }
    res
}

/// Recrée un lien symbolique (même cible, même date), sans jamais supprimer
/// la destination : elle n'est remplacée (atomiquement) qu'en mode `Replace`.
fn copy_symlink(target: &Path, src_md: &Metadata, path: &Path, mode: Commit) -> io::Result<bool> {
    let mut attempts = 0;
    let tmp = loop {
        let t = temp_path(path);
        match std::os::unix::fs::symlink(target, &t) {
            Ok(()) => break t,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempts < 100 => attempts += 1,
            Err(e) => return Err(e),
        }
    };
    set_symlink_times(&tmp, src_md);
    match commit(&tmp, path, mode) {
        Ok(Some(_)) => Ok(true),
        res => {
            let _ = fs::remove_file(&tmp);
            res.map(|_| false)
        }
    }
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Temporaire unique voisin de `path` : `.nom.<pid>-<n>.ferrite-part`.
/// Unique entre threads (compteur) et entre processus (pid).
fn temp_path(path: &Path) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tag = format!(".{}-{n}{PART_SUFFIX}", std::process::id());
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // Un nom de fichier fait au plus 255 octets : on raccourcit si besoin.
    let mut cut = name.len().min(255usize.saturating_sub(1 + tag.len()));
    while !name.is_char_boundary(cut) {
        cut -= 1;
    }
    path.with_file_name(format!(".{}{tag}", &name[..cut]))
}

/// Crée le temporaire en exclusivité (`O_EXCL`), en 0600 le temps de la copie.
fn create_temp(path: &Path) -> io::Result<(PathBuf, File)> {
    let mut attempts = 0;
    loop {
        let tmp = temp_path(path);
        match fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp) {
            Ok(f) => return Ok((tmp, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempts < 100 => attempts += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Supprime un temporaire, en le déverrouillant d'abord si besoin.
fn discard_temp(tmp: &Path) {
    let _ = unlock_path(tmp);
    let _ = fs::remove_file(tmp);
}

/// Renomme sans jamais écraser : `AlreadyExists` si `to` existe.
fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let (f, t) = (c_path(from)?, c_path(to)?);
        if unsafe { libc::renamex_np(f.as_ptr(), t.as_ptr(), libc::RENAME_EXCL) } == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::ENOTSUP) | Some(libc::EOPNOTSUPP) | Some(libc::EINVAL)) {
            return Err(e);
        }
        // Système de fichiers sans RENAME_EXCL (certains montages réseau) : au mieux.
    }
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    fs::rename(from, to)
}

/// Comme [`unique_path`], en évitant aussi les noms déjà pris par ce travail.
fn free_name(path: &Path, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let parent = path.parent().unwrap_or(Path::new(""));
    let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let mut n = 2;
    loop {
        let candidate = parent.join(numbered_name(&file, n));
        if !taken(&candidate) && fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
        n += 1;
    }
}

fn c_path(p: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(p.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "chemin contenant un octet nul"))
}

/// Écrit les données sur le disque, avec une barrière d'ordre (`F_BARRIERFSYNC`,
/// bien moins coûteux que `F_FULLFSYNC`) : le renommage qui suit ne peut pas
/// atteindre le disque avant elles.
fn full_sync(f: &File) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        if unsafe { libc::fcntl(f.as_raw_fd(), libc::F_BARRIERFSYNC) } == 0 {
            return Ok(());
        }
    }
    f.sync_all()
}

/// Drapeaux qui empêchent de renommer ou supprimer un fichier.
#[cfg(target_os = "macos")]
const LOCK_FLAGS: u32 = libc::UF_IMMUTABLE | libc::UF_APPEND;

/// Retire `uchg`/`uappnd` d'un temporaire (sinon le renommage et la
/// suppression échouent en EPERM). Renvoie les drapeaux d'origine, à reposer
/// sur la destination.
#[cfg(target_os = "macos")]
fn unlock_path(p: &Path) -> io::Result<Option<u32>> {
    use std::os::macos::fs::MetadataExt as _;
    let flags = fs::symlink_metadata(p)?.st_flags();
    if flags & LOCK_FLAGS == 0 {
        return Ok(None);
    }
    let c = c_path(p)?;
    if unsafe { libc::lchflags(c.as_ptr(), flags & !LOCK_FLAGS) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(flags))
}

#[cfg(target_os = "macos")]
fn unlock_file(f: &File) -> io::Result<Option<u32>> {
    use std::os::fd::AsRawFd;
    use std::os::macos::fs::MetadataExt as _;
    let flags = f.metadata()?.st_flags();
    if flags & LOCK_FLAGS == 0 {
        return Ok(None);
    }
    if unsafe { libc::fchflags(f.as_raw_fd(), flags & !LOCK_FLAGS) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(flags))
}

/// Remet les drapeaux d'origine (verrou compris) une fois le fichier en place.
#[cfg(target_os = "macos")]
fn relock(p: &Path, flags: u32) {
    if let Ok(c) = c_path(p) {
        unsafe {
            libc::lchflags(c.as_ptr(), flags);
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn unlock_path(_p: &Path) -> io::Result<Option<u32>> {
    Ok(None)
}

#[cfg(not(target_os = "macos"))]
fn unlock_file(_f: &File) -> io::Result<Option<u32>> {
    Ok(None)
}

#[cfg(not(target_os = "macos"))]
fn relock(_p: &Path, _flags: u32) {}

/// Date du lien lui-même (sans le suivre) : sans elle, un lien recopié
/// n'est jamais reconnu identique.
fn set_symlink_times(p: &Path, md: &Metadata) {
    let Ok(c) = c_path(p) else { return };
    let times = [
        libc::timespec { tv_sec: md.atime() as libc::time_t, tv_nsec: md.atime_nsec() as libc::c_long },
        libc::timespec { tv_sec: md.mtime() as libc::time_t, tv_nsec: md.mtime_nsec() as libc::c_long },
    ];
    unsafe {
        libc::utimensat(libc::AT_FDCWD, c.as_ptr(), times.as_ptr(), libc::AT_SYMLINK_NOFOLLOW);
    }
}

/// Droits, drapeaux (`UF_HIDDEN`…), tags, ACL et dates d'un dossier créé.
#[cfg(target_os = "macos")]
fn copy_dir_metadata(src: &Path, dst: &Path) {
    if let (Ok(s), Ok(d)) = (c_path(src), c_path(dst)) {
        let flags = libc::COPYFILE_METADATA | libc::COPYFILE_NOFOLLOW;
        if unsafe { libc::copyfile(s.as_ptr(), d.as_ptr(), std::ptr::null_mut(), flags) } == 0 {
            return;
        }
    }
    let _ = dir_metadata_fallback(src, dst);
}

#[cfg(not(target_os = "macos"))]
fn copy_dir_metadata(src: &Path, dst: &Path) {
    let _ = dir_metadata_fallback(src, dst);
}

/// Au minimum : date et droits.
fn dir_metadata_fallback(src: &Path, dst: &Path) -> io::Result<()> {
    let md = fs::symlink_metadata(src)?;
    File::open(dst)?.set_times(FileTimes::new().set_accessed(md.accessed()?).set_modified(md.modified()?))?;
    fs::set_permissions(dst, md.permissions())
}

/// Copies en flux simultanées au plus (chacune garde `STREAM_BUFFERS` tampons
/// de `STREAM_BUF` octets) : 4 × 3 × 4 Mio = 48 Mio au maximum, quel que soit
/// le nombre de threads. Plus de flux parallèles n'accélère pas un disque.
const MAX_STREAMS: usize = 4;
const STREAM_BUF: usize = 4 * 1024 * 1024;
const STREAM_BUFFERS: usize = 3;

static STREAMS: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// Place réservée parmi les `MAX_STREAMS` copies en flux, libérée à la destruction.
struct StreamSlot;

impl StreamSlot {
    fn acquire() -> Self {
        let (lock, cv) = &STREAMS;
        let mut busy = lock.lock().unwrap_or_else(|e| e.into_inner());
        while *busy >= MAX_STREAMS {
            busy = cv.wait(busy).unwrap_or_else(|e| e.into_inner());
        }
        *busy += 1;
        StreamSlot
    }
}

impl Drop for StreamSlot {
    fn drop(&mut self) {
        let (lock, cv) = &STREAMS;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        cv.notify_one();
    }
}

/// Copie en flux avec double tampon : un thread lit pendant que l'autre écrit.
/// Renvoie le fichier source ouvert (pour en copier les métadonnées).
fn stream_copy(src: &Path, output: &mut File, progress: &Progress) -> io::Result<File> {
    let mut input = File::open(src)?;
    no_cache(&input);
    no_cache(output);

    type Chunk = io::Result<(Vec<u8>, usize)>;
    let (full_tx, full_rx) = std::sync::mpsc::sync_channel::<Chunk>(STREAM_BUFFERS);
    let (empty_tx, empty_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(STREAM_BUFFERS);
    for _ in 0..STREAM_BUFFERS {
        empty_tx.send(vec![0u8; STREAM_BUF]).expect("canal ouvert");
    }

    std::thread::scope(|s| -> io::Result<()> {
        // Possédés par la fermeture : en cas de retour anticipé ils sont libérés
        // avant l'attente du thread lecteur, qui se termine alors proprement.
        let (full_rx, empty_tx) = (full_rx, empty_tx);
        let reader = &mut input;
        s.spawn(move || {
            while let Ok(mut buf) = empty_rx.recv() {
                match read_full(reader, &mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if full_tx.send(Ok((buf, n))).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = full_tx.send(Err(e));
                        break;
                    }
                }
            }
        });
        for msg in full_rx.iter() {
            let (buf, n) = msg?;
            if progress.is_cancelled() {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "annulé"));
            }
            // Blocs nuls sautés : une image disque creuse le reste à l'arrivée.
            crate::sparse::write(output, &buf[..n])?;
            progress.add_bytes(n as u64);
            let _ = empty_tx.send(buf);
        }
        drop(empty_tx);
        crate::sparse::finish(output)
    })?;
    Ok(input)
}

fn read_full(f: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

#[cfg(target_os = "macos")]
fn no_cache(f: &File) {
    use std::os::fd::AsRawFd;
    unsafe {
        libc::fcntl(f.as_raw_fd(), libc::F_NOCACHE, 1);
    }
}

#[cfg(not(target_os = "macos"))]
fn no_cache(_f: &File) {}

/// Droits, drapeaux, dates, ACL et attributs étendus (tags Finder, fork de ressources).
#[cfg(target_os = "macos")]
fn copy_metadata(input: &File, out: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let r = unsafe { libc::fcopyfile(input.as_raw_fd(), out.as_raw_fd(), std::ptr::null_mut(), libc::COPYFILE_METADATA) };
    if r != 0 {
        // Métadonnées non critiques : on garde au moins les permissions.
        out.set_permissions(input.metadata()?.permissions())?;
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn copy_metadata(input: &File, out: &File) -> io::Result<()> {
    out.set_permissions(input.metadata()?.permissions())
}

/// Entrées d'un dossier converties en plan (utilisé par les transferts réseau).
pub fn entry_to_plan(e: &Entry, rel: PathBuf) -> PlanItem {
    PlanItem { rel, kind: e.kind, size: e.size, mtime: e.mtime }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::unix_to_system_time;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ferrite-copy-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn copy_tree_and_conflicts() {
        let base = tmpdir("tree");
        let src = base.join("src");
        fs::create_dir_all(src.join("a/b")).unwrap();
        fs::write(src.join("a/b/f.txt"), b"hello").unwrap();
        let big = vec![7u8; 9 * 1024 * 1024];
        fs::write(src.join("gros.bin"), &big).unwrap();
        let dst = base.join("dst");
        fs::create_dir_all(&dst).unwrap();

        let job = LocalCopyJob {
            sources: vec![src.clone()],
            dest_dir: dst.clone(),
            move_items: false,
            policy: ConflictPolicy::SmartKeepBoth,
            threads: 4,
        };
        let p = Progress::new();
        run_local_copy(&job, &p).unwrap();
        assert_eq!(fs::read(dst.join("src/a/b/f.txt")).unwrap(), b"hello");
        assert_eq!(fs::read(dst.join("src/gros.bin")).unwrap().len(), big.len());
        assert_eq!(p.phase(), Phase::Done);

        // Seconde copie : tout est identique → tout est ignoré.
        let p2 = Progress::new();
        run_local_copy(&job, &p2).unwrap();
        assert_eq!(p2.skipped_files.load(std::sync::atomic::Ordering::Relaxed), 2);
        assert!(!dst.join("src/a/b/f 2.txt").exists());

        // Fichier modifié → on garde les deux.
        fs::write(src.join("a/b/f.txt"), b"hello world").unwrap();
        run_local_copy(&job, &Progress::new()).unwrap();
        assert_eq!(fs::read(dst.join("src/a/b/f 2.txt")).unwrap(), b"hello world");

        // Copier un dossier dans lui-même est refusé.
        let bad = LocalCopyJob { dest_dir: src.join("a"), ..job.clone() };
        assert!(run_local_copy(&bad, &Progress::new()).is_err());
        fs::remove_dir_all(&base).unwrap();
    }

    // ---- Tests de non-régression (relecture) ----

    fn job(sources: Vec<PathBuf>, dest: &Path, move_items: bool, policy: ConflictPolicy) -> LocalCopyJob {
        LocalCopyJob { sources, dest_dir: dest.to_path_buf(), move_items, policy, threads: 8 }
    }

    /// Supprime un dossier de test même s'il contient des fichiers verrouillés ou illisibles.
    fn force_remove(dir: &Path) {
        let _ = std::process::Command::new("chflags").args(["-R", "0"]).arg(dir).status();
        let _ = std::process::Command::new("chmod").args(["-R", "u+rwx"]).arg(dir).status();
        let _ = fs::remove_dir_all(dir);
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> =
            fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    fn mkfifo(p: &Path) {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0);
    }

    fn is_root() -> bool {
        unsafe { libc::geteuid() == 0 }
    }

    static CWD_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct RestoreCwd(PathBuf);
    impl Drop for RestoreCwd {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.0);
        }
    }

    /// Cas 1 : `--move rapport.pdf .` depuis le dossier courant ne doit rien supprimer.
    #[test]
    fn move_onto_itself_with_bare_relative_name() {
        let base = tmpdir("inplace-rel");
        fs::write(base.join("rapport.pdf"), b"contenu").unwrap();
        fs::create_dir_all(base.join("dossier/x")).unwrap();
        fs::write(base.join("dossier/x/f"), b"f").unwrap();
        let _lock = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for policy in ConflictPolicy::ALL {
            for move_items in [true, false] {
                let res = {
                    let _restore = RestoreCwd(std::env::current_dir().unwrap());
                    std::env::set_current_dir(&base).unwrap();
                    let j = LocalCopyJob {
                        sources: vec![PathBuf::from("rapport.pdf"), PathBuf::from("dossier")],
                        dest_dir: PathBuf::from("."),
                        move_items,
                        policy,
                        threads: 4,
                    };
                    run_local_copy(&j, &Progress::new())
                };
                res.unwrap();
                assert_eq!(fs::read(base.join("rapport.pdf")).unwrap(), b"contenu", "{policy:?} move={move_items}");
                assert_eq!(fs::read(base.join("dossier/x/f")).unwrap(), b"f", "{policy:?} move={move_items}");
                assert_eq!(names(&base), ["dossier", "rapport.pdf"], "{policy:?} move={move_items}");
            }
        }
        force_remove(&base);
    }

    /// Cas 1 : même dossier atteint par un autre chemin (`sub/..`).
    #[test]
    fn copy_onto_itself_via_other_path() {
        let base = tmpdir("inplace-abs");
        fs::create_dir_all(base.join("sub")).unwrap();
        fs::write(base.join("rapport.pdf"), b"contenu").unwrap();
        fs::create_dir_all(base.join("dossier")).unwrap();
        fs::write(base.join("dossier/f"), b"f").unwrap();
        let same = base.join("sub").join("..");
        for policy in ConflictPolicy::ALL {
            for move_items in [true, false] {
                let j = job(vec![base.join("rapport.pdf"), base.join("dossier")], &same, move_items, policy);
                run_local_copy(&j, &Progress::new()).unwrap();
                assert_eq!(fs::read(base.join("rapport.pdf")).unwrap(), b"contenu");
                assert_eq!(fs::read(base.join("dossier/f")).unwrap(), b"f");
                assert_eq!(names(&base), ["dossier", "rapport.pdf", "sub"]);
            }
        }
        // Copie directe d'un fichier sur lui-même : refusée, le fichier est intact.
        let f = base.join("rapport.pdf");
        assert!(copy_file_atomic(&f, &same.join("rapport.pdf"), 7, None, true, &Progress::new()).is_err());
        assert_eq!(fs::read(&f).unwrap(), b"contenu");
        force_remove(&base);
    }

    /// Cas 2 : un déplacement ne supprime que ce qui a été copié (ou est identique).
    #[test]
    fn move_keeps_skipped_and_special_entries() {
        let base = tmpdir("move-keep");
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(src.join("a")).unwrap();
        fs::create_dir_all(src.join("vide/sous")).unwrap();
        fs::create_dir_all(dst.join("src/a")).unwrap();
        fs::write(src.join("a/garde.txt"), b"source").unwrap();
        fs::write(dst.join("src/a/garde.txt"), b"autre contenu").unwrap();
        fs::write(src.join("a/deplace.txt"), b"ok").unwrap();
        mkfifo(&src.join("tube"));

        let p = Progress::new();
        run_local_copy(&job(vec![src.clone()], &dst, true, ConflictPolicy::Skip), &p).unwrap();
        assert!(p.errors().is_empty(), "{:?}", p.errors());
        // Le fichier différent ignoré et la FIFO restent à la source.
        assert_eq!(fs::read(src.join("a/garde.txt")).unwrap(), b"source");
        assert_eq!(fs::read(dst.join("src/a/garde.txt")).unwrap(), b"autre contenu");
        assert!(fs::symlink_metadata(src.join("tube")).unwrap().file_type().is_fifo());
        // Le reste est déplacé, les dossiers vidés sont supprimés.
        assert!(!src.join("a/deplace.txt").exists());
        assert_eq!(fs::read(dst.join("src/a/deplace.txt")).unwrap(), b"ok");
        assert!(!src.join("vide").exists());
        assert!(dst.join("src/vide/sous").is_dir());
        assert_eq!(names(&src), ["a", "tube"]);
        assert_eq!(names(&src.join("a")), ["garde.txt"]);
        force_remove(&base);
    }

    /// Cas 2 : un sous-dossier illisible est signalé et conservé ; le reste est déplacé.
    #[test]
    fn move_keeps_unreadable_subtree() {
        if is_root() {
            return;
        }
        let base = tmpdir("move-unreadable");
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(src.join("secret")).unwrap();
        // Dossier déjà présent à destination : fusion (copie puis suppression),
        // et non simple renommage de tout l'arbre.
        fs::create_dir_all(dst.join("src")).unwrap();
        fs::write(src.join("secret/s.txt"), b"s").unwrap();
        fs::write(src.join("libre.txt"), b"l").unwrap();
        fs::set_permissions(src.join("secret"), fs::Permissions::from_mode(0o000)).unwrap();

        let (_, errors) = walk_tree(&src, Path::new(""), None);
        assert!(errors.iter().any(|e| e.contains("secret")), "{errors:?}");

        let p = Progress::new();
        run_local_copy(&job(vec![src.clone()], &dst, true, ConflictPolicy::SmartKeepBoth), &p).unwrap();
        fs::set_permissions(src.join("secret"), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(p.errors().iter().any(|e| e.contains("secret")), "{:?}", p.errors());
        assert_eq!(fs::read(src.join("secret/s.txt")).unwrap(), b"s");
        assert!(!src.join("libre.txt").exists());
        assert_eq!(fs::read(dst.join("src/libre.txt")).unwrap(), b"l");
        force_remove(&base);
    }

    /// Cas 3 : fichiers en lecture seule (0444) et verrouillés (`uchg`), par clone et en flux.
    /// Les drapeaux BSD (`uchg`) n'existent que sous macOS.
    #[cfg(target_os = "macos")]
    #[test]
    fn copy_readonly_and_locked_files() {
        let base = tmpdir("readonly");
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("objet"), b"git object").unwrap();
        fs::set_permissions(src.join("objet"), fs::Permissions::from_mode(0o444)).unwrap();
        fs::write(src.join("verrou"), b"locked").unwrap();
        set_flags(&src.join("verrou"), libc::UF_IMMUTABLE);
        let big = vec![3u8; 9 * 1024 * 1024];
        fs::write(src.join("gros-ro"), &big).unwrap();
        fs::set_permissions(src.join("gros-ro"), fs::Permissions::from_mode(0o444)).unwrap();
        fs::write(src.join("gros-verrou"), &big).unwrap();
        set_flags(&src.join("gros-verrou"), libc::UF_IMMUTABLE);

        let p = Progress::new();
        run_local_copy(&job(vec![src.join("objet"), src.join("verrou")], &dst, false, ConflictPolicy::SmartKeepBoth), &p)
            .unwrap();
        assert!(p.errors().is_empty(), "{:?}", p.errors());
        // Chemin en flux (forcé avec same_dev = false et un fichier de plus de 8 Mio).
        for name in ["gros-ro", "gros-verrou"] {
            copy_file_atomic(&src.join(name), &dst.join(name), big.len() as u64, None, false, &Progress::new())
                .unwrap();
        }
        assert_eq!(names(&dst), ["gros-ro", "gros-verrou", "objet", "verrou"], "temporaire oublié ?");
        assert_eq!(fs::read(dst.join("objet")).unwrap(), b"git object");
        assert_eq!(mode(&dst.join("objet")), 0o444);
        assert_eq!(mode(&dst.join("gros-ro")), 0o444);
        assert_eq!(fs::read(dst.join("gros-ro")).unwrap(), big);
        for name in ["verrou", "gros-verrou"] {
            assert_ne!(flags(&dst.join(name)) & libc::UF_IMMUTABLE, 0, "{name} doit rester verrouillé");
        }
        for name in ["objet", "verrou", "gros-ro", "gros-verrou"] {
            let a = fs::metadata(src.join(name)).unwrap();
            let b = fs::metadata(dst.join(name)).unwrap();
            assert_eq!((a.mtime(), a.mtime_nsec()), (b.mtime(), b.mtime_nsec()), "{name}");
        }
        // Recopie : tout est identique, rien n'est dupliqué.
        let p = Progress::new();
        run_local_copy(&job(vec![src.join("objet"), src.join("verrou")], &dst, false, ConflictPolicy::SmartKeepBoth), &p)
            .unwrap();
        assert_eq!(p.skipped_files.load(std::sync::atomic::Ordering::Relaxed), 2);
        force_remove(&base);
    }

    #[cfg(target_os = "macos")]
    fn set_flags(p: &Path, f: u32) {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::lchflags(c.as_ptr(), f) }, 0);
    }

    #[cfg(target_os = "macos")]
    fn flags(p: &Path) -> u32 {
        use std::os::macos::fs::MetadataExt as _;
        fs::symlink_metadata(p).unwrap().st_flags()
    }

    /// Cas 4 : deux sources de même nom ne s'écrasent jamais.
    #[test]
    fn same_name_sources_are_kept_both() {
        let base = tmpdir("same-name");
        for (dir, content) in [("A", "premier"), ("B", "second, plus long")] {
            fs::create_dir_all(base.join(dir).join("photos")).unwrap();
            fs::write(base.join(dir).join("rapport.pdf"), content).unwrap();
            fs::write(base.join(dir).join("photos/p.jpg"), content).unwrap();
        }
        for move_items in [false, true] {
            let dst = base.join(if move_items { "dst-move" } else { "dst-copy" });
            fs::create_dir_all(&dst).unwrap();
            let sources = vec![
                base.join("A/rapport.pdf"),
                base.join("B/rapport.pdf"),
                base.join("A/photos"),
                base.join("B/photos"),
            ];
            let p = Progress::new();
            run_local_copy(&job(sources, &dst, move_items, ConflictPolicy::SmartKeepBoth), &p).unwrap();
            assert!(p.errors().is_empty(), "{:?}", p.errors());
            assert_eq!(names(&dst), ["photos", "photos 2", "rapport 2.pdf", "rapport.pdf"]);
            let mut got = vec![
                fs::read_to_string(dst.join("rapport.pdf")).unwrap(),
                fs::read_to_string(dst.join("rapport 2.pdf")).unwrap(),
            ];
            got.sort();
            assert_eq!(got, ["premier", "second, plus long"]);
            let mut got = vec![
                fs::read_to_string(dst.join("photos/p.jpg")).unwrap(),
                fs::read_to_string(dst.join("photos 2/p.jpg")).unwrap(),
            ];
            got.sort();
            assert_eq!(got, ["premier", "second, plus long"]);
        }
        // Après le déplacement, les sources ont disparu.
        assert!(names(&base.join("A")).is_empty());
        assert!(names(&base.join("B")).is_empty());
        force_remove(&base);
    }

    /// Cas 6 : un lien symbolique recopié est reconnu identique (pas de « lien 2 »).
    #[test]
    fn symlink_recopy_is_identical() {
        let base = tmpdir("symlink");
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        std::os::unix::fs::symlink("cible/inexistante", src.join("lien")).unwrap();
        // Date ancienne sur le lien lui-même (sans le suivre).
        let st = std::process::Command::new("touch")
            .args(["-h", "-t", "200101010000"])
            .arg(src.join("lien"))
            .status()
            .unwrap();
        assert!(st.success());
        for _ in 0..3 {
            let p = Progress::new();
            run_local_copy(&job(vec![src.clone()], &dst, false, ConflictPolicy::SmartKeepBoth), &p).unwrap();
            assert!(p.errors().is_empty(), "{:?}", p.errors());
        }
        assert_eq!(names(&dst.join("src")), ["lien"]);
        assert_eq!(fs::read_link(dst.join("src/lien")).unwrap(), Path::new("cible/inexistante"));
        let a = fs::symlink_metadata(src.join("lien")).unwrap();
        let b = fs::symlink_metadata(dst.join("src/lien")).unwrap();
        assert_eq!(a.mtime(), b.mtime());
        force_remove(&base);
    }

    /// Cas 7 : mode, date et drapeaux des dossiers créés ; un dossier fusionné n'est pas modifié.
    #[test]
    fn created_dirs_keep_metadata() {
        let base = tmpdir("dirmeta");
        let src = base.join("ssh");
        let dst = base.join("dst");
        fs::create_dir_all(src.join("sous")).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("sous/cle"), b"secret").unwrap();
        fs::set_permissions(src.join("sous"), fs::Permissions::from_mode(0o750)).unwrap();
        fs::set_permissions(&src, fs::Permissions::from_mode(0o700)).unwrap();
        #[cfg(target_os = "macos")]
        set_flags(&src.join("sous"), 0x8000); // UF_HIDDEN
        let old = unix_to_system_time(1_000_000_000);
        File::open(src.join("sous")).unwrap().set_modified(old).unwrap();
        File::open(&src).unwrap().set_modified(old).unwrap();

        run_local_copy(&job(vec![src.clone()], &dst, false, ConflictPolicy::SmartKeepBoth), &Progress::new()).unwrap();
        assert_eq!(mode(&dst.join("ssh")), 0o700);
        assert_eq!(mode(&dst.join("ssh/sous")), 0o750);
        #[cfg(target_os = "macos")]
        assert_ne!(flags(&dst.join("ssh/sous")) & 0x8000, 0);
        for d in ["ssh", "ssh/sous"] {
            assert_eq!(fs::metadata(dst.join(d)).unwrap().modified().unwrap(), old, "{d}");
        }

        // Fusion dans un dossier existant : ni son mode ni sa date ne changent.
        let dst2 = base.join("dst2");
        fs::create_dir_all(dst2.join("ssh")).unwrap();
        fs::set_permissions(dst2.join("ssh"), fs::Permissions::from_mode(0o755)).unwrap();
        let before = fs::metadata(dst2.join("ssh")).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        run_local_copy(&job(vec![src.clone()], &dst2, false, ConflictPolicy::SmartKeepBoth), &Progress::new()).unwrap();
        assert_eq!(mode(&dst2.join("ssh")), 0o755);
        assert_ne!(fs::metadata(dst2.join("ssh")).unwrap().modified().unwrap(), old);
        assert!(fs::metadata(dst2.join("ssh")).unwrap().modified().unwrap() >= before);
        assert_eq!(fs::read(dst2.join("ssh/sous/cle")).unwrap(), b"secret");
        force_remove(&base);
    }

    /// Cas 8 et 9 : temporaires ignorés ; sous-dossier bloqué par un fichier.
    #[test]
    fn part_files_ignored_and_blocked_subdir() {
        let base = tmpdir("part");
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(src.join("bloque")).unwrap();
        fs::create_dir_all(dst.join("src")).unwrap();
        fs::write(src.join(format!(".x{PART_SUFFIX}")), b"reste").unwrap();
        fs::write(src.join("bloque/f"), b"f").unwrap();
        fs::write(src.join("ok.txt"), b"ok").unwrap();
        fs::write(dst.join("src/bloque"), b"je suis un fichier").unwrap();

        let (plan, errors) = walk_tree(&src, Path::new(""), None);
        assert!(errors.is_empty());
        assert!(plan.iter().all(|it| !it.rel.to_string_lossy().ends_with(PART_SUFFIX)));

        let p = Progress::new();
        run_local_copy(&job(vec![src.clone()], &dst, false, ConflictPolicy::SmartKeepBoth), &p).unwrap();
        assert_eq!(p.errors().len(), 1, "{:?}", p.errors());
        assert_eq!(fs::read(dst.join("src/ok.txt")).unwrap(), b"ok");
        assert_eq!(fs::read(dst.join("src/bloque")).unwrap(), b"je suis un fichier");
        assert_eq!(names(&dst.join("src")), ["bloque", "ok.txt"]);
        force_remove(&base);
    }

    /// Cas 4 : le renommage final n'écrase jamais, sauf en mode Remplacer.
    #[test]
    fn exclusive_commit_never_overwrites() {
        let base = tmpdir("commit");
        let dst = base.join("rapport.pdf");
        fs::write(&dst, b"existant").unwrap();
        let tmp = temp_path(&dst);
        fs::write(&tmp, b"nouveau").unwrap();
        // « Ignorer » : abandon, rien n'est écrasé (le temporaire reste à l'appelant).
        assert_eq!(commit(&tmp, &dst, Commit::Exclusive { base: &dst, renumber: false }).unwrap(), None);
        assert_eq!(fs::read(&dst).unwrap(), b"existant");
        // « Garder les deux » : nouveau nom libre.
        let got = commit(&tmp, &dst, Commit::Exclusive { base: &dst, renumber: true }).unwrap();
        assert_eq!(got, Some(base.join("rapport 2.pdf")));
        assert_eq!(fs::read(&dst).unwrap(), b"existant");
        assert_eq!(fs::read(base.join("rapport 2.pdf")).unwrap(), b"nouveau");
        // « Remplacer » : remplacement atomique.
        let tmp = temp_path(&dst);
        fs::write(&tmp, b"remplacant").unwrap();
        assert_eq!(commit(&tmp, &dst, Commit::Replace).unwrap(), Some(dst.clone()));
        assert_eq!(fs::read(&dst).unwrap(), b"remplacant");
        assert_eq!(names(&base), ["rapport 2.pdf", "rapport.pdf"]);

        // Temporaires : uniques, cachés, suffixés, et jamais plus longs que 255 octets.
        assert_ne!(temp_path(&dst), temp_path(&dst));
        let long = base.join("é".repeat(127));
        let t = temp_path(&long);
        let name = t.file_name().unwrap().to_str().unwrap();
        assert!(name.len() <= 255 && name.starts_with('.') && name.ends_with(PART_SUFFIX), "{name}");
        force_remove(&base);
    }

    /// Déplacement en mode Remplacer, et source donnée deux fois.
    #[test]
    fn move_with_replace_and_duplicate_source() {
        let base = tmpdir("move-replace");
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(dst.join("src")).unwrap();
        fs::write(src.join("f.txt"), b"nouveau").unwrap();
        fs::write(dst.join("src/f.txt"), b"ancien contenu").unwrap();
        let p = Progress::new();
        run_local_copy(&job(vec![src.clone(), src.clone()], &dst, true, ConflictPolicy::Replace), &p).unwrap();
        assert!(p.errors().is_empty(), "{:?}", p.errors());
        assert_eq!(fs::read(dst.join("src/f.txt")).unwrap(), b"nouveau");
        assert_eq!(names(&dst), ["src"]);
        assert!(!src.exists());
        force_remove(&base);
    }
}
