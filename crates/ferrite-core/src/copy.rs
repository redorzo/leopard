//! Moteur de copie locale.
//!
//! Stratégie par fichier :
//! - même volume APFS → `fs::copy` qui utilise `fclonefileat` : clone instantané,
//!   zéro octet copié, quelle que soit la taille ;
//! - petit fichier → `fs::copy` (`fcopyfile`, métadonnées incluses) ;
//! - gros fichier inter-volumes → copie en flux à double tampon (lecture et
//!   écriture en parallèle), `F_NOCACHE` pour ne pas vider le cache disque,
//!   progression octet par octet, puis copie des métadonnées (xattr, tags
//!   Finder, ACL) via `fcopyfile(COPYFILE_METADATA)`.
//!
//! Les fichiers sont copiés en parallèle (pool rayon) et écrits dans un fichier
//! temporaire renommé à la fin : jamais de fichier à moitié copié à destination.

use crate::entry::{Entry, EntryKind, system_time_to_unix, unix_to_system_time};
use crate::list::list_dir;
use crate::progress::{Phase, Progress};
use crate::util::{numbered_name, unique_path};
use crate::PART_SUFFIX;
use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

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
    let md = match fs::symlink_metadata(dest) {
        Err(_) => return Resolution::Write { path: dest.to_path_buf(), replace: false },
        Ok(md) => md,
    };
    if md.is_dir() {
        return match policy {
            ConflictPolicy::Skip => Resolution::Skip,
            _ => Resolution::Write { path: unique_path(dest), replace: false },
        };
    }
    let dst_mtime = md.modified().ok().map(system_time_to_unix);
    let identical = is_identical(src_size, src_mtime, md.len(), dst_mtime);
    match policy {
        ConflictPolicy::SmartKeepBoth if identical => Resolution::Skip,
        ConflictPolicy::SmartKeepBoth => Resolution::Write { path: unique_path(dest), replace: false },
        ConflictPolicy::Replace => Resolution::Write { path: dest.to_path_buf(), replace: true },
        ConflictPolicy::Skip => Resolution::Skip,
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
pub fn walk_tree(root: &Path, rel_root: &Path, progress: Option<&Progress>) -> (Vec<PlanItem>, Vec<String>) {
    let mut items = Vec::new();
    let mut errors = Vec::new();
    let mut level: Vec<(PathBuf, PathBuf)> = vec![(root.to_path_buf(), rel_root.to_path_buf())];
    while !level.is_empty() {
        if progress.is_some_and(|p| p.is_cancelled()) {
            break;
        }
        let results: Vec<_> = level
            .par_iter()
            .map(|(abs, rel)| (abs.clone(), rel.clone(), list_dir(abs)))
            .collect();
        let mut next = Vec::new();
        for (abs, rel, res) in results {
            match res {
                Err(e) => errors.push(format!("{} : {e}", abs.display())),
                Ok(entries) => {
                    for e in entries {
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
    size: u64,
    mtime: Option<i64>,
    kind: EntryKind,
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

    let mut remaining = Vec::new();
    for src in &job.sources {
        let md = fs::symlink_metadata(src).with_context(|| format!("introuvable : {}", src.display()))?;
        if md.is_dir() {
            let src_canon = fs::canonicalize(src)?;
            if dest_canon.starts_with(&src_canon) {
                bail!("impossible de copier « {} » dans lui-même", src.display());
            }
        }
        let name = src.file_name().context("source sans nom")?;
        // Déplacement sur le même volume : un simple renommage, instantané.
        if job.move_items && md.dev() == dest_md.dev() {
            let dst = job.dest_dir.join(name);
            if src.parent().map(|p| fs::canonicalize(p).ok()) == Some(Some(dest_canon.clone())) {
                continue; // déjà au bon endroit
            }
            if fs::symlink_metadata(&dst).is_err() {
                progress.add_total(1, 0);
                fs::rename(src, &dst).with_context(|| format!("déplacement de {}", src.display()))?;
                progress.file_done();
                continue;
            }
        }
        remaining.push((src.clone(), md));
    }

    // Plan complet.
    let mut dirs: Vec<(PathBuf, Option<i64>)> = Vec::new();
    let mut tasks: Vec<FileTask> = Vec::new();
    for (src, md) in &remaining {
        let name = src.file_name().unwrap();
        let mtime = md.modified().ok().map(system_time_to_unix);
        if md.is_dir() {
            // Dossier : fusion si un dossier du même nom existe, sinon nom unique.
            let mut top = job.dest_dir.join(name);
            if let Ok(existing) = fs::symlink_metadata(&top) {
                if !existing.is_dir() {
                    top = unique_path(&top);
                }
            }
            dirs.push((top.clone(), mtime));
            let (items, errors) = walk_tree(src, Path::new(""), Some(progress));
            for e in errors {
                progress.error(e);
            }
            for it in items {
                let s = src.join(&it.rel);
                let d = top.join(&it.rel);
                match it.kind {
                    EntryKind::Dir => dirs.push((d, it.mtime)),
                    _ => tasks.push(FileTask { src: s, dst: d, size: it.size, mtime: it.mtime, kind: it.kind }),
                }
            }
        } else {
            let kind = if md.file_type().is_symlink() { EntryKind::Symlink } else { EntryKind::File };
            tasks.push(FileTask { src: src.clone(), dst: job.dest_dir.join(name), size: md.len(), mtime, kind });
        }
    }
    let total: u64 = tasks.iter().filter(|t| t.kind == EntryKind::File).map(|t| t.size).sum();
    progress.add_total(tasks.len() as u64, total);
    progress.set_phase(Phase::Transferring);

    for (d, _) in &dirs {
        if progress.is_cancelled() {
            return Ok(());
        }
        fs::create_dir_all(d).with_context(|| format!("création de {}", d.display()))?;
    }

    let pool = rayon::ThreadPoolBuilder::new().num_threads(job.threads.clamp(1, 64)).build()?;
    pool.install(|| {
        tasks.par_iter().for_each(|t| {
            if progress.is_cancelled() {
                return;
            }
            progress.set_current(t.src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            match copy_one(t, job.policy, dest_md.dev(), progress) {
                Ok(()) => {}
                Err(e) => progress.error(format!("{} : {e}", t.src.display())),
            }
        })
    });

    // Restaure les dates des dossiers (la création de fichiers les a modifiées).
    for (d, mtime) in dirs.iter().rev() {
        if let Some(m) = mtime {
            if let Ok(f) = File::open(d) {
                let _ = f.set_modified(unix_to_system_time(*m));
            }
        }
    }

    if job.move_items && !progress.is_cancelled() && progress.error_count() == 0 {
        for (src, md) in &remaining {
            let r = if md.is_dir() { fs::remove_dir_all(src) } else { fs::remove_file(src) };
            if let Err(e) = r {
                progress.error(format!("suppression de la source {} : {e}", src.display()));
            }
        }
    }
    Ok(())
}

fn copy_one(t: &FileTask, policy: ConflictPolicy, dest_dev: u64, progress: &Progress) -> io::Result<()> {
    let (dst, _replace) = match resolve_local(&t.dst, t.size, t.mtime, policy) {
        Resolution::Skip => {
            progress.file_skipped(if t.kind == EntryKind::File { t.size } else { 0 });
            return Ok(());
        }
        Resolution::Write { path, replace } => (path, replace),
    };
    if t.kind == EntryKind::Symlink {
        let target = fs::read_link(&t.src)?;
        let _ = fs::remove_file(&dst);
        std::os::unix::fs::symlink(target, &dst)?;
        progress.file_done();
        return Ok(());
    }
    if t.kind != EntryKind::File {
        progress.file_skipped(0);
        return Ok(());
    }
    let same_dev = fs::symlink_metadata(&t.src).map(|m| m.dev() == dest_dev).unwrap_or(false);
    copy_file_atomic(&t.src, &dst, t.size, t.mtime, same_dev, progress)?;
    progress.file_done();
    Ok(())
}

/// Copie un fichier vers un temporaire puis renomme : la destination n'est
/// jamais dans un état intermédiaire.
pub fn copy_file_atomic(
    src: &Path,
    dst: &Path,
    size: u64,
    mtime: Option<i64>,
    same_dev: bool,
    progress: &Progress,
) -> io::Result<()> {
    let tmp = temp_sibling(dst);
    let res = (|| {
        if same_dev || size <= 8 * 1024 * 1024 {
            // fclonefileat (clone APFS instantané) puis fcopyfile en repli.
            fs::copy(src, &tmp)?;
            progress.add_bytes(size);
        } else {
            stream_copy(src, &tmp, progress)?;
        }
        if let Some(m) = mtime {
            let f = fs::OpenOptions::new().write(true).open(&tmp)?;
            f.set_modified(unix_to_system_time(m))?;
        }
        fs::rename(&tmp, dst)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

fn temp_sibling(dst: &Path) -> PathBuf {
    let name = dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut tmp = dst.with_file_name(format!(".{name}{PART_SUFFIX}"));
    let mut n = 2;
    while fs::symlink_metadata(&tmp).is_ok() {
        tmp = dst.with_file_name(format!(".{}{PART_SUFFIX}", numbered_name(&name, n)));
        n += 1;
    }
    tmp
}

const STREAM_BUF: usize = 8 * 1024 * 1024;

/// Copie en flux avec double tampon : un thread lit pendant que l'autre écrit.
fn stream_copy(src: &Path, dst: &Path, progress: &Progress) -> io::Result<()> {
    let mut input = File::open(src)?;
    let mut output = File::create(dst)?;
    no_cache(&input);
    no_cache(&output);

    let (full_tx, full_rx) = std::sync::mpsc::sync_channel::<io::Result<(Vec<u8>, usize)>>(2);
    let (empty_tx, empty_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(3);
    for _ in 0..3 {
        empty_tx.send(vec![0u8; STREAM_BUF]).unwrap();
    }

    std::thread::scope(|s| -> io::Result<()> {
        // Possédés par la fermeture : en cas de retour anticipé ils sont libérés
        // avant l'attente du thread lecteur, qui se termine alors proprement.
        let (full_rx, empty_tx) = (full_rx, empty_tx);
        s.spawn(move || {
            while let Ok(mut buf) = empty_rx.recv() {
                match read_full(&mut input, &mut buf) {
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
            output.write_all(&buf[..n])?;
            progress.add_bytes(n as u64);
            let _ = empty_tx.send(buf);
        }
        drop(empty_tx);
        Ok(())
    })?;

    copy_metadata(src, &output)?;
    Ok(())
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

#[cfg(target_os = "macos")]
fn copy_metadata(src: &Path, out: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn fcopyfile(from: libc::c_int, to: libc::c_int, state: *mut libc::c_void, flags: u32) -> libc::c_int;
    }
    const COPYFILE_ACL: u32 = 1 << 0;
    const COPYFILE_STAT: u32 = 1 << 1;
    const COPYFILE_XATTR: u32 = 1 << 2;
    let input = File::open(src)?;
    let r = unsafe {
        fcopyfile(input.as_raw_fd(), out.as_raw_fd(), std::ptr::null_mut(), COPYFILE_ACL | COPYFILE_STAT | COPYFILE_XATTR)
    };
    if r != 0 {
        // Métadonnées non critiques : on garde au moins les permissions.
        out.set_permissions(fs::metadata(src)?.permissions())?;
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn copy_metadata(src: &Path, out: &File) -> io::Result<()> {
    out.set_permissions(fs::metadata(src)?.permissions())
}

/// Entrées d'un dossier converties en plan (utilisé par les transferts réseau).
pub fn entry_to_plan(e: &Entry, rel: PathBuf) -> PlanItem {
    PlanItem { rel, kind: e.kind, size: e.size, mtime: e.mtime }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
