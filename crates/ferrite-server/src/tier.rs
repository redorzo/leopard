//! La RAM comme tampon : publication rapide des gros fichiers remplacés.
//!
//! Un fichier reçu est écrit dans le cache du système (la RAM), et le disque
//! le rattrape en tâche de fond. Mais quand il en remplace un autre par
//! renommage, ext4 force l'écriture de tout le fichier avant de rendre la
//! main (8 s pour 2 Go sur un disque dur) : le client attendrait le disque.
//!
//! Ici (Linux), le nouveau fichier prend la place de l'ancien par échange
//! atomique, sans attendre. L'ancien reste caché à côté
//! (`.ferrite-old-….ferrite-part`, invisible des clients) jusqu'à ce que le
//! nouveau soit réellement sur le disque. Un journal, dans le dossier du
//! serveur (en général sur SSD), note chaque publication en attente : après
//! une coupure de courant, chaque fichier remplacé est soit la nouvelle
//! version vérifiée, soit la précédente, jamais un mélange.

use crate::{fsutil, verify};
use crate::server::Share;
use cap_std::fs::Dir;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use tracing::warn;

/// En dessous, ext4 écrit le fichier en un instant : publication classique.
pub const FAST_MIN: u64 = 8 << 20;
/// Publications en attente du disque, au plus (au-delà : publication
/// classique, qui attend le disque).
const MAX_PENDING: usize = 256;

/// Une publication en attente, telle que notée dans le journal.
#[derive(Serialize, Deserialize)]
struct Note {
    generation: u64,
    share: String,
    path: String,
    size: u64,
    hash: String,
}

type PathKey = (String, PathBuf);

struct Job {
    generation: u64,
    key: PathKey,
    file: std::fs::File,
    pdir: Dir,
    backup: PathBuf,
    /// Verrou sur la copie gardée : le ménage des partiels n'y touche pas.
    _hold: Option<std::fs::File>,
    note: PathBuf,
    /// Relecture depuis le disque avant de jeter l'ancienne version (voir
    /// `verify`) : nom publié, condensé reçu et libellé pour le journal.
    verify: Option<([u8; 32], PathBuf, String)>,
}

pub struct Publisher {
    journal: PathBuf,
    next: AtomicU64,
    pending: Arc<AtomicUsize>,
    /// Dernière publication en attente par chemin.
    latest: Arc<Mutex<HashMap<PathKey, u64>>>,
    tx: mpsc::Sender<Job>,
    /// Relire les fichiers publiés ici avant de jeter l'ancienne version.
    pub verify: AtomicBool,
}

/// Nom caché de l'ancienne version de `name`, dans le même dossier.
pub fn backup_name(name: &Path) -> PathBuf {
    let digest = blake3::hash(name.as_os_str().as_encoded_bytes()).to_hex();
    PathBuf::from(format!(".ferrite-old-{}{}", &digest[..32], ferrite_core::PART_SUFFIX))
}

impl Publisher {
    pub fn open(journal: PathBuf) -> io::Result<Publisher> {
        std::fs::create_dir_all(&journal)?;
        let (tx, rx) = mpsc::channel::<Job>();
        let pending = Arc::new(AtomicUsize::new(0));
        let latest = Arc::new(Mutex::new(HashMap::new()));
        let (p, l) = (pending.clone(), latest.clone());
        std::thread::Builder::new().name("ferrite-publish".into()).spawn(move || {
            for job in rx {
                finish(job, &l);
                p.fetch_sub(1, Ordering::Relaxed);
            }
        })?;
        let start = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
        Ok(Publisher { journal, next: AtomicU64::new(start), pending, latest, tx, verify: AtomicBool::new(false) })
    }

    /// Publie `part` à la place de `name`, fichier existant du dossier
    /// `pdir`, sans attendre le disque. `false` : cas non couvert (petit
    /// fichier, autre système, trop d'attentes…), rien n'a été modifié et
    /// l'appelant publie normalement.
    #[allow(clippy::too_many_arguments)]
    pub fn replace(&self, share: &str, rel: &Path, pdir: &Dir, part: &Path, name: &Path, hash: &[u8; 32], size: u64, file: &std::fs::File) -> io::Result<bool> {
        if !cfg!(target_os = "linux") || size < FAST_MIN || self.pending.load(Ordering::Relaxed) >= MAX_PENDING {
            return Ok(false);
        }
        if !pdir.symlink_metadata(name).is_ok_and(|m| m.is_file()) {
            return Ok(false);
        }
        let (Ok(job_file), Ok(job_dir)) = (file.try_clone(), pdir.try_clone()) else { return Ok(false) };
        let key: PathKey = (share.to_string(), rel.to_path_buf());
        let backup = backup_name(name);
        let generation = self.next.fetch_add(1, Ordering::Relaxed);
        let note = self.journal.join(format!("{generation:020}.toml"));
        let text = toml::to_string(&Note {
            generation,
            share: share.into(),
            path: rel.to_string_lossy().into_owned(),
            size,
            hash: blake3::Hash::from_bytes(*hash).to_hex().to_string(),
        })
        .map_err(io::Error::other)?;
        write_durable(&note, text.as_bytes())?;
        let forget = || {
            let _ = std::fs::remove_file(&note);
        };

        // 1. L'ancienne version garde un second nom. Une version plus
        //    ancienne, gardée par une publication encore en attente, reste :
        //    c'est la dernière dont on sait qu'elle est sur le disque.
        let linked = match pdir.hard_link(name, pdir, &backup) {
            Ok(()) => true,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if !self.latest.lock().unwrap().contains_key(&key) {
                    // Copie orpheline (rien en attente pour ce chemin) : remplacée.
                    let _ = pdir.remove_file(&backup);
                    if pdir.hard_link(name, pdir, &backup).is_err() {
                        forget();
                        return Ok(false);
                    }
                    true
                } else {
                    false
                }
            }
            Err(_) => {
                forget();
                return Ok(false);
            }
        };
        // 2. Échange atomique : le nouveau fichier est publié, sans attendre le disque.
        if fsutil::exchange(pdir, part, name).is_err() {
            if linked {
                let _ = pdir.remove_file(&backup);
            }
            forget();
            return Ok(false);
        }
        // 3. Le nom partiel désigne maintenant l'ancien contenu (déjà gardé)
        //    ou une version intermédiaire jamais écrite : retiré.
        let _ = pdir.remove_file(part);
        let hold = pdir.open(&backup).ok().map(|f| f.into_std()).filter(|f| fsutil::try_lock_exclusive(f).unwrap_or(false));
        self.latest.lock().unwrap().insert(key.clone(), generation);
        self.pending.fetch_add(1, Ordering::Relaxed);
        let verify = self.verify.load(Ordering::Relaxed).then(|| (*hash, name.to_path_buf(), format!("{share}/{}", rel.display())));
        let job = Job { generation, key, file: job_file, pdir: job_dir, backup, _hold: hold, note, verify };
        if self.tx.send(job).is_err() {
            self.pending.fetch_sub(1, Ordering::Relaxed);
        }
        Ok(true)
    }

    /// Au démarrage, avant toute connexion : termine les publications
    /// interrompues (coupure de courant, plantage). Renvoie le nombre de
    /// fichiers remis à leur version précédente.
    pub fn recover(&self, shares: &HashMap<String, Share>) -> usize {
        let Ok(rd) = std::fs::read_dir(&self.journal) else { return 0 };
        let mut newest: HashMap<PathKey, (Note, PathBuf)> = HashMap::new();
        for e in rd.flatten() {
            let path = e.path();
            let note = std::fs::read_to_string(&path).ok().and_then(|t| toml::from_str::<Note>(&t).ok());
            let Some(note) = note else {
                let _ = std::fs::remove_file(&path);
                continue;
            };
            let key = (note.share.clone(), PathBuf::from(&note.path));
            match newest.get(&key) {
                Some((n, _)) if n.generation > note.generation => {
                    let _ = std::fs::remove_file(&path);
                }
                _ => {
                    if let Some((_, older)) = newest.insert(key, (note, path)) {
                        let _ = std::fs::remove_file(older);
                    }
                }
            }
        }
        let mut restored = 0;
        for ((share, rel), (note, path)) in newest {
            if let Some(sh) = shares.get(&share)
                && restore(sh, &rel, &note)
            {
                warn!("publication interrompue : « {} » remis à sa version précédente", rel.display());
                restored += 1;
            }
            let _ = std::fs::remove_file(path);
        }
        restored
    }
}

/// En tâche de fond : attend que le nouveau fichier soit sur le disque, puis
/// supprime l'ancienne version gardée.
fn finish(job: Job, latest: &Mutex<HashMap<PathKey, u64>>) {
    let durable = job.file.sync_data().is_ok() && fsutil::sync_dir_fd(&job.pdir).is_ok();
    // Relu depuis le disque avant de jeter l'ancienne version, hors verrou
    // (plusieurs secondes pour un gros fichier).
    let damaged = match &job.verify {
        Some((hash, name, _)) if durable && verify::still_named(&job.pdir, name, &job.file) => {
            !verify::on_disk_matches(&job.file, hash).unwrap_or(true)
        }
        _ => false,
    };
    let mut map = latest.lock().unwrap();
    let newest = map.get(&job.key) == Some(&job.generation);
    if newest && durable && damaged {
        // Version reçue abîmée sur le disque : mise de côté, l'ancienne revient.
        let (_, name, label) = job.verify.as_ref().expect("vérifiée");
        let restored = verify::quarantine(&job.pdir, name, &job.file) && job.pdir.rename(&job.backup, &job.pdir, name).is_ok();
        tracing::error!(
            "{label} : le fichier relu sur le disque ne correspond pas à ce qui a été reçu \
             (erreur de mémoire vive ou de disque probable) ; {}",
            if restored { "version abîmée mise de côté, ancienne version remise en place" } else { "remise en place impossible" }
        );
    } else if newest && durable {
        let _ = job.pdir.remove_file(&job.backup);
    }
    if newest {
        map.remove(&job.key);
    }
    drop(map);
    // Écriture échouée : la note reste, le prochain démarrage tranchera.
    if durable || !newest {
        let _ = std::fs::remove_file(&job.note);
    }
}

/// Reprise d'une publication interrompue ; `true` si l'ancienne version a
/// été remise en place.
fn restore(sh: &Share, rel: &Path, note: &Note) -> bool {
    let (Some(name), parent) = (rel.file_name(), rel.parent().unwrap_or(Path::new(""))) else { return false };
    let name = Path::new(name);
    let pdir = if parent.as_os_str().is_empty() { sh.dir.try_clone() } else { sh.dir.open_dir(parent) };
    let Ok(pdir) = pdir else { return false };
    let backup = backup_name(name);
    let Ok(bmd) = pdir.symlink_metadata(&backup) else { return false };
    let same = |a: &cap_std::fs::Metadata, b: &cap_std::fs::Metadata| {
        use cap_std::fs::MetadataExt;
        a.dev() == b.dev() && a.ino() == b.ino()
    };
    // Coupure entre l'échange et le retrait du nom partiel : il désigne
    // l'ancienne version, déjà gardée.
    let part = ferrite_net::client::part_path(name);
    if pdir.symlink_metadata(&part).is_ok_and(|p| same(&p, &bmd)) {
        let _ = pdir.remove_file(&part);
    }
    let expected = blake3::Hash::from_hex(&note.hash).ok();
    let complete = pdir.open(name).ok().map(|f| f.into_std()).is_some_and(|f| {
        f.metadata().is_ok_and(|m| m.len() == note.size) && {
            let mut h = blake3::Hasher::new();
            io::copy(&mut io::BufReader::with_capacity(1 << 20, f), &mut h).is_ok() && Some(h.finalize()) == expected
        }
    });
    match pdir.symlink_metadata(name) {
        // La nouvelle version est entière : l'ancienne n'a plus lieu d'être.
        Ok(_) if complete => {
            let _ = pdir.remove_file(&backup);
            false
        }
        Ok(nmd) => {
            if same(&nmd, &bmd) {
                // Coupure avant l'échange : le nom désigne déjà l'ancienne version.
                let _ = pdir.remove_file(&backup);
                false
            } else {
                fsutil::rename_at(&pdir, &backup, &pdir, name).is_ok()
            }
        }
        // Fichier supprimé depuis par l'utilisateur : rien à remettre.
        Err(_) => {
            let _ = pdir.remove_file(&backup);
            false
        }
    }
}

/// Écrit un petit fichier de façon durable (journal) : fichier temporaire,
/// `fsync`, renommage, `fsync` du dossier. Sur SSD : une à deux millisecondes.
fn write_durable(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    if let Some(dir) = path.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cap_std::ambient_authority;

    fn share(tag: &str) -> (PathBuf, Share) {
        let root = std::env::temp_dir().join(format!("ferrite-tier-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("share/d")).unwrap();
        let dir = Dir::open_ambient_dir(root.join("share"), ambient_authority()).unwrap();
        (root.clone(), Share { name: "s".into(), path: root.join("share"), dir: Arc::new(dir), read_only: false })
    }

    fn note(path: &str, data: &[u8]) -> Note {
        Note { generation: 1, share: "s".into(), path: path.into(), size: data.len() as u64, hash: blake3::hash(data).to_hex().to_string() }
    }

    /// Chaque état possible après une coupure de courant aboutit à la
    /// nouvelle version entière ou à l'ancienne, jamais à un fichier abîmé.
    #[test]
    fn recovery_never_leaves_a_broken_file() {
        let (root, sh) = share("recover");
        let d = root.join("share/d");
        let backup = d.join(backup_name(Path::new("f.bin")));
        let rel = Path::new("d/f.bin");

        // Nouvelle version incomplète, ancienne gardée : l'ancienne revient.
        std::fs::write(d.join("f.bin"), b"nouv").unwrap();
        std::fs::write(&backup, b"ancienne").unwrap();
        assert!(restore(&sh, rel, &note("d/f.bin", b"nouvelle")));
        assert_eq!(std::fs::read(d.join("f.bin")).unwrap(), b"ancienne");
        assert!(!backup.exists());

        // Nouvelle version entière : l'ancienne copie disparaît.
        std::fs::write(d.join("f.bin"), b"nouvelle").unwrap();
        std::fs::write(&backup, b"ancienne").unwrap();
        assert!(!restore(&sh, rel, &note("d/f.bin", b"nouvelle")));
        assert_eq!(std::fs::read(d.join("f.bin")).unwrap(), b"nouvelle");
        assert!(!backup.exists());

        // Coupure avant l'échange : même fichier sous les deux noms.
        std::fs::write(d.join("f.bin"), b"ancienne").unwrap();
        std::fs::hard_link(d.join("f.bin"), &backup).unwrap();
        assert!(!restore(&sh, rel, &note("d/f.bin", b"nouvelle")));
        assert_eq!(std::fs::read(d.join("f.bin")).unwrap(), b"ancienne");
        assert!(!backup.exists());

        // Coupure juste après l'échange : le nom partiel désigne l'ancienne version.
        let part = d.join(ferrite_net::client::part_path(Path::new("f.bin")));
        std::fs::write(&backup, b"ancienne").unwrap();
        std::fs::hard_link(&backup, &part).unwrap();
        std::fs::write(d.join("f.bin"), b"nou").unwrap();
        assert!(restore(&sh, rel, &note("d/f.bin", b"nouvelle")));
        assert_eq!(std::fs::read(d.join("f.bin")).unwrap(), b"ancienne");
        assert!(!part.exists() && !backup.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Publication rapide de bout en bout, puis reprise d'un journal laissé
    /// par une coupure.
    #[test]
    fn fast_replace_then_journal_recovery() {
        let (root, sh) = share("fast");
        let pdir = sh.dir.open_dir("d").unwrap();
        let journal = root.join("journal");
        let p = Publisher::open(journal.clone()).unwrap();
        let new = vec![7u8; (FAST_MIN + 1) as usize];
        std::fs::write(root.join("share/d/f.bin"), b"ancienne").unwrap();
        let part = ferrite_net::client::part_path(Path::new("f.bin"));
        std::fs::write(root.join("share/d").join(&part), &new).unwrap();
        let file = std::fs::File::open(root.join("share/d").join(&part)).unwrap();
        let hash = *blake3::hash(&new).as_bytes();
        let done = p.replace("s", Path::new("d/f.bin"), &pdir, &part, Path::new("f.bin"), &hash, new.len() as u64, &file).unwrap();
        assert_eq!(done, cfg!(target_os = "linux"));
        if done {
            assert!(std::fs::read(root.join("share/d/f.bin")).unwrap() == new);
            assert!(!root.join("share/d").join(&part).exists());
            // Le fil de fond finit par écrire le fichier, retirer l'ancienne version et la note
            // (jusqu'à 60 s : un `fsync` peut être long sur une machine chargée).
            let backup = root.join("share/d").join(backup_name(Path::new("f.bin")));
            for _ in 0..1200 {
                if !backup.exists() && std::fs::read_dir(&journal).unwrap().count() == 0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            assert!(!backup.exists(), "ancienne version retirée une fois la nouvelle écrite");
            assert_eq!(std::fs::read_dir(&journal).unwrap().count(), 0);
        }

        // Journal d'une coupure : nouvelle version abîmée, ancienne gardée.
        std::fs::write(root.join("share/d/g.bin"), b"abim").unwrap();
        std::fs::write(root.join("share/d").join(backup_name(Path::new("g.bin"))), b"ancienne").unwrap();
        let mut n = note("d/g.bin", b"nouvelle");
        n.generation = 5;
        write_durable(&journal.join("00000000000000000005.toml"), toml::to_string(&n).unwrap().as_bytes()).unwrap();
        std::fs::write(journal.join("abime.toml"), b"pas du toml [").unwrap();
        let shares = HashMap::from([("s".to_string(), sh)]);
        assert_eq!(p.recover(&shares), 1);
        assert_eq!(std::fs::read(root.join("share/d/g.bin")).unwrap(), b"ancienne");
        assert_eq!(std::fs::read_dir(&journal).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }
}
