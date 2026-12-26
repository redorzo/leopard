//! Le SSD comme cache : découpage des gros fichiers pour le transfert
//! différentiel.
//!
//! Pour un envoi différentiel, le serveur doit connaître le découpage de sa
//! version du fichier ; pour une réception différentielle, celui du fichier
//! envoyé et son BLAKE3. Sans cache, il relit tout le fichier sur le disque
//! dur (30 s pour 4 Go). Ici, ce découpage est gardé dans le dossier du
//! serveur (en général sur SSD) : calculé juste après la réception d'un gros
//! fichier, pendant qu'il est encore en RAM, ou lors d'une première demande.
//! Avec lui, un envoi différentiel ne relit rien, et une réception ne lit
//! sur le disque dur que les parties modifiées.
//!
//! Chaque entrée est liée à l'identité exacte du fichier (périphérique,
//! inode, taille, dates de modification et de changement d'état à la
//! nanoseconde) : la moindre écriture la rend caduque. Et chaque morceau lu
//! est de toute façon revérifié contre son empreinte.

use ferrite_net::delta::{self, Chunk};
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::sync::Semaphore;

/// Change avec les réglages du découpage : les anciennes entrées sont ignorées.
const MAGIC: &[u8; 6] = b"FSIG2\n";
const KEY_LEN: usize = 52;
const HEADER: usize = MAGIC.len() + KEY_LEN + 4 + 1 + 32;

/// Identité exacte d'un fichier et taille moyenne de morceau.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Key([u8; KEY_LEN]);

impl Key {
    pub fn of(md: &std::fs::Metadata, avg: u32) -> Key {
        let mut k = [0u8; KEY_LEN];
        let parts: [&[u8]; 8] = [
            &md.dev().to_le_bytes(),
            &md.ino().to_le_bytes(),
            &md.size().to_le_bytes(),
            &md.mtime().to_le_bytes(),
            &(md.mtime_nsec() as u32).to_le_bytes(),
            &md.ctime().to_le_bytes(),
            &(md.ctime_nsec() as u32).to_le_bytes(),
            &avg.to_le_bytes(),
        ];
        let mut at = 0;
        for p in parts {
            k[at..at + p.len()].copy_from_slice(p);
            at += p.len();
        }
        Key(k)
    }

    fn file_name(&self) -> String {
        format!("{}.sig", &blake3::hash(&self.0).to_hex()[..32])
    }
}

/// Découpage gardé : morceaux, et BLAKE3 du fichier entier s'il est connu.
pub struct Cached {
    pub chunks: Vec<Chunk>,
    pub whole: Option<[u8; 32]>,
}

pub struct SigCache {
    dir: PathBuf,
    budget: u64,
    /// Taille à partir de laquelle un fichier reçu est découpé d'avance.
    precompute_min: u64,
    puts: AtomicU32,
    /// Découpages d'avance : un à la fois, en tâche de fond.
    background: Arc<Semaphore>,
}

impl SigCache {
    /// `budget` : octets au plus sur le disque (0 : cache désactivé).
    pub fn new(dir: PathBuf, budget: u64, precompute_min: u64) -> SigCache {
        if budget > 0 {
            let _ = std::fs::create_dir_all(&dir);
        }
        SigCache { dir, budget, precompute_min, puts: AtomicU32::new(0), background: Arc::new(Semaphore::new(1)) }
    }

    pub fn get(&self, key: &Key) -> Option<Cached> {
        if self.budget == 0 {
            return None;
        }
        let path = self.dir.join(key.file_name());
        let mut f = std::fs::File::open(&path).ok()?;
        let len = f.metadata().ok()?.len() as usize;
        if !(HEADER..=HEADER + delta::MAX_CHUNKS * 20).contains(&len) {
            return None;
        }
        let mut data = Vec::with_capacity(len);
        f.read_to_end(&mut data).ok()?;
        if &data[..MAGIC.len()] != MAGIC || data[MAGIC.len()..MAGIC.len() + KEY_LEN] != key.0 {
            return None;
        }
        let mut at = MAGIC.len() + KEY_LEN;
        let count = u32::from_le_bytes(data[at..at + 4].try_into().ok()?) as usize;
        at += 4;
        let has_whole = data[at] == 1;
        at += 1;
        let whole: [u8; 32] = data[at..at + 32].try_into().ok()?;
        at += 32;
        if count > delta::MAX_CHUNKS || data.len() != at + count * 20 {
            return None;
        }
        let chunks = delta::decode_signature(&data[at..at + count * 4], &data[at + count * 4..], count).ok()?;
        // Plus récemment utilisé : gardé plus longtemps.
        let _ = f.set_modified(std::time::SystemTime::now());
        Some(Cached { chunks, whole: has_whole.then_some(whole) })
    }

    pub fn put(&self, key: &Key, chunks: &[Chunk], whole: Option<[u8; 32]>) {
        if self.budget == 0 || chunks.len() > delta::MAX_CHUNKS {
            return;
        }
        let mut data = Vec::with_capacity(HEADER + chunks.len() * 20);
        data.extend_from_slice(MAGIC);
        data.extend_from_slice(&key.0);
        data.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
        data.push(u8::from(whole.is_some()));
        data.extend_from_slice(&whole.unwrap_or([0; 32]));
        data.extend_from_slice(&delta::encode_lengths(chunks));
        data.extend_from_slice(&delta::encode_hashes(chunks));
        let path = self.dir.join(key.file_name());
        let n = self.puts.fetch_add(1, Ordering::Relaxed);
        let tmp = self.dir.join(format!(".{}-{n}.tmp", std::process::id()));
        let written = std::fs::File::create(&tmp).and_then(|mut f| f.write_all(&data)).and_then(|_| std::fs::rename(&tmp, &path));
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        self.purge();
    }

    /// Au-delà du budget : les entrées les moins récemment utilisées partent.
    fn purge(&self) {
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = rd
            .flatten()
            .filter_map(|e| {
                let md = e.metadata().ok()?;
                md.is_file().then(|| (md.modified().unwrap_or(std::time::UNIX_EPOCH), md.len(), e.path()))
            })
            .collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        if total <= self.budget {
            return;
        }
        files.sort();
        for (_, len, path) in files {
            if total <= self.budget / 10 * 9 {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                total -= len;
            }
        }
    }

    /// Découpage du fichier qui vient d'être reçu, en tâche de fond, tant
    /// qu'il est encore en RAM. `whole` : son BLAKE3, vérifié à la réception.
    pub fn precompute(self: &Arc<Self>, file: std::fs::File, whole: [u8; 32]) {
        let Ok(md) = file.metadata() else { return };
        if self.budget == 0 || md.len() < self.precompute_min || !delta::eligible(md.len()) || crate::memguard::under_pressure() {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            let Ok(_permit) = this.background.clone().acquire_owned().await else { return };
            let _ = tokio::task::spawn_blocking(move || -> io::Result<()> {
                let avg = delta::average_for(md.len());
                let key = Key::of(&md, avg);
                let chunks = delta::signature(&file, avg)?;
                // Fichier modifié pendant le découpage : rien n'est gardé.
                if Key::of(&file.metadata()?, avg) == key {
                    this.put(&key, &chunks, Some(whole));
                }
                Ok(())
            })
            .await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_follow_the_exact_file_identity() {
        let root = std::env::temp_dir().join(format!("ferrite-sigcache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let cache = SigCache::new(root.join("sig"), 1 << 20, 0);
        let f = root.join("f.bin");
        std::fs::write(&f, vec![3u8; 100_000]).unwrap();
        let file = std::fs::File::open(&f).unwrap();
        let key = Key::of(&file.metadata().unwrap(), 16 << 10);
        let chunks = delta::signature(&file, 16 << 10).unwrap();
        assert!(cache.get(&key).is_none());
        cache.put(&key, &chunks, Some([9; 32]));
        let c = cache.get(&key).unwrap();
        assert_eq!((c.chunks, c.whole), (chunks.clone(), Some([9; 32])));
        // Autre taille de morceau, ou fichier réécrit : autre clé.
        assert!(cache.get(&Key::of(&file.metadata().unwrap(), 32 << 10)).is_none());
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&f, vec![3u8; 100_000]).unwrap();
        assert!(cache.get(&Key::of(&std::fs::metadata(&f).unwrap(), 16 << 10)).is_none());
        // Entrée abîmée : ignorée.
        std::fs::write(root.join("sig").join(key.file_name()), b"FSIG2\nn'importe quoi").unwrap();
        assert!(cache.get(&key).is_none());
        // Budget : les plus anciennes partent.
        let small = SigCache::new(root.join("small"), 3000, 0);
        for i in 0..20u32 {
            small.put(&Key::of(&file.metadata().unwrap(), i), &chunks, None);
        }
        let size: u64 = std::fs::read_dir(root.join("small")).unwrap().flatten().map(|e| e.metadata().unwrap().len()).sum();
        assert!(size <= 3000, "{size} octets pour un budget de 3000");
        let _ = std::fs::remove_dir_all(&root);
    }
}
