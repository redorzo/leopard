//! Relecture depuis le disque de ce qui vient d'être reçu.
//!
//! Le condensé BLAKE3 de bout en bout prouve que les octets reçus en RAM sont
//! ceux du client. Mais sans mémoire ECC, un bit qui bascule entre cette
//! vérification et l'écriture réelle sur disque (les données attendent dans
//! le cache du noyau, parfois des secondes) abîmerait le fichier sans que
//! personne ne le voie. Une fois le fichier sur disque, on chasse ses pages du
//! cache puis on le relit : le condensé doit redonner celui du client.
//!
//! En cas d'écart, la version abîmée est mise de côté sous
//! `<nom>.ferrite-corrompu` (et l'ancienne version remise en place si elle
//! existe encore) : le prochain envoi du client la remplace, rien n'est
//! silencieusement faux.
//!
//! Linux seulement : ailleurs, impossible de forcer la lecture depuis le disque.

use cap_std::fs::Dir;
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};

/// Fichiers relus à partir de cette taille : le risque croît avec le volume
/// qui transite en RAM, et relire des milliers de petits fichiers coûterait
/// surtout des déplacements de tête sur un disque dur.
pub const VERIFY_MIN: u64 = 256 * 1024;

/// Relectures en attente au plus (chacune garde un descripteur ouvert).
const QUEUE: usize = 4096;

/// Suffixe d'une version mise de côté parce qu'abîmée.
pub const CORRUPT_SUFFIX: &str = ".ferrite-corrompu";

/// Relit `file` depuis le disque et compare son condensé à `expected`.
/// `Ok(true)` aussi quand la relecture n'a pas de sens (pas Linux).
pub fn on_disk_matches(file: &File, expected: &[u8; 32]) -> io::Result<bool> {
    if !cfg!(target_os = "linux") {
        return Ok(true);
    }
    file.sync_data()?;
    drop_cache(file);
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut off = 0u64;
    loop {
        let n = file.read_at(&mut buf, off)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        off += n as u64;
    }
    // Pas la peine de garder en cache ce qu'on vient de relire pour vérifier.
    drop_cache(file);
    Ok(h.finalize().as_bytes() == expected)
}

#[cfg(target_os = "linux")]
fn drop_cache(f: &File) {
    use std::os::fd::AsRawFd;
    // SAFETY : simple conseil au noyau sur un descripteur valide.
    unsafe {
        libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED);
    }
}

#[cfg(not(target_os = "linux"))]
fn drop_cache(_: &File) {}

/// Nom de mise de côté d'une version abîmée.
pub fn corrupt_name(name: &Path) -> PathBuf {
    let mut s = name.as_os_str().to_os_string();
    s.push(CORRUPT_SUFFIX);
    PathBuf::from(s)
}

/// `name` dans `pdir` désigne-t-il encore exactement `file` (même inode) ?
pub fn still_named(pdir: &Dir, name: &Path, file: &File) -> bool {
    use cap_std::fs::MetadataExt as _;
    use std::os::unix::fs::MetadataExt as _;
    match (pdir.symlink_metadata(name), file.metadata()) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// Met de côté la version abîmée `name` (si c'est toujours elle).
pub fn quarantine(pdir: &Dir, name: &Path, file: &File) -> bool {
    still_named(pdir, name, file) && pdir.rename(name, pdir, corrupt_name(name)).is_ok()
}

struct Job {
    file: File,
    expected: [u8; 32],
    pdir: Dir,
    name: PathBuf,
    label: String,
}

/// File de relecture, traitée par un fil à priorité disque basse.
pub struct Verifier {
    tx: Option<SyncSender<Job>>,
    pub stats: Arc<Stats>,
}

#[derive(Default)]
pub struct Stats {
    pub checked: AtomicU64,
    pub corrupt: AtomicU64,
    /// Non relus faute de place dans la file (envoi plus rapide que le disque).
    pub skipped: AtomicU64,
}

impl Verifier {
    pub fn new(enabled: bool) -> Verifier {
        let stats = Arc::new(Stats::default());
        if !enabled || !cfg!(target_os = "linux") {
            return Verifier { tx: None, stats };
        }
        let (tx, rx) = sync_channel::<Job>(QUEUE);
        let st = stats.clone();
        let spawned = std::thread::Builder::new().name("ferrite-verify".into()).spawn(move || {
            low_priority();
            for job in rx {
                check(job, &st);
            }
        });
        Verifier { tx: spawned.ok().map(|_| tx), stats }
    }

    /// Programme la relecture d'un fichier qui vient d'être publié sous `name`.
    pub fn submit(&self, file: File, expected: [u8; 32], pdir: Dir, name: PathBuf, label: String) {
        let Some(tx) = &self.tx else { return };
        match tx.try_send(Job { file, expected, pdir, name, label }) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                if self.stats.skipped.fetch_add(1, Ordering::Relaxed).is_multiple_of(1000) {
                    tracing::info!("relecture de vérification saturée : des fichiers ne seront pas relus");
                }
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
    }
}

fn check(job: Job, st: &Stats) {
    // Fichier déjà remplacé ou supprimé entre-temps : rien à vérifier.
    if !still_named(&job.pdir, &job.name, &job.file) {
        return;
    }
    match on_disk_matches(&job.file, &job.expected) {
        Ok(true) => {
            st.checked.fetch_add(1, Ordering::Relaxed);
        }
        Ok(false) => {
            st.corrupt.fetch_add(1, Ordering::Relaxed);
            let moved = quarantine(&job.pdir, &job.name, &job.file);
            tracing::error!(
                "{} : le fichier relu sur le disque ne correspond pas à ce qui a été reçu \
                 (erreur de mémoire vive ou de disque probable) ; {}",
                job.label,
                if moved { "version abîmée mise de côté, à renvoyer" } else { "impossible de la mettre de côté" }
            );
        }
        Err(e) => tracing::warn!("{} : relecture de vérification impossible : {e}", job.label),
    }
}

/// Le fil de relecture passe après tout le reste (disque et processeur).
fn low_priority() {
    #[cfg(target_os = "linux")]
    // SAFETY : appels système sans pointeur, sur le fil courant (0 = soi-même).
    unsafe {
        // ioprio_set(IOPRIO_WHO_PROCESS, fil courant, classe « best effort », niveau 7).
        libc::syscall(libc::SYS_ioprio_set, 1, 0, (2 << 13) | 7);
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cap_std::ambient_authority;

    #[test]
    fn corrupted_copies_are_set_aside() {
        let base = std::env::temp_dir().join(format!("ferrite-verify-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = Dir::open_ambient_dir(&base, ambient_authority()).unwrap();
        let data = vec![7u8; 600_000];
        std::fs::write(base.join("ok.bin"), &data).unwrap();
        let good = *blake3::hash(&data).as_bytes();
        let f = File::open(base.join("ok.bin")).unwrap();
        assert!(on_disk_matches(&f, &good).unwrap());
        // Ce que le client a envoyé n'est pas ce qui est sur le disque.
        let mut other = data.clone();
        other[123_456] ^= 1;
        let sent = *blake3::hash(&other).as_bytes();
        assert_eq!(on_disk_matches(&f, &sent).unwrap(), !cfg!(target_os = "linux"));
        let st = Stats::default();
        check(Job { file: f, expected: sent, pdir: dir.try_clone().unwrap(), name: "ok.bin".into(), label: "test".into() }, &st);
        if cfg!(target_os = "linux") {
            assert_eq!(st.corrupt.load(Ordering::Relaxed), 1);
            assert!(!base.join("ok.bin").exists());
            assert!(base.join("ok.bin.ferrite-corrompu").exists());
        }
        // Fichier remplacé entre-temps : on ne touche à rien.
        std::fs::write(base.join("b.bin"), &data).unwrap();
        let old = File::open(base.join("b.bin")).unwrap();
        std::fs::rename(base.join("ok.bin.ferrite-corrompu"), base.join("tmp")).ok();
        std::fs::write(base.join("new.bin"), b"x").unwrap();
        std::fs::rename(base.join("new.bin"), base.join("b.bin")).unwrap();
        assert!(!quarantine(&dir, Path::new("b.bin"), &old));
        assert!(base.join("b.bin").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
