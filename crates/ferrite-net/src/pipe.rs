//! Pipelines disque ↔ réseau.
//!
//! La lecture/écriture disque, le hachage BLAKE3 et la (dé)compression zstd se
//! font sur des threads bloquants dédiés, reliés au flux QUIC par des canaux
//! bornés : le disque, le CPU et le réseau travaillent en même temps, et la
//! mémoire utilisée par transfert reste plafonnée à quelques Mo.
//!
//! Le hachage couvre toujours le fichier **entier**, y compris la partie déjà
//! présente lors d'une reprise : l'intégrité est vérifiée de bout en bout même
//! après plusieurs interruptions.

use crate::proto::{CHUNK_SIZE, kind};
use ferrite_core::Progress;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

pub enum ReadItem {
    Chunk { kind: u8, data: Vec<u8>, raw_len: usize },
    /// `hash` = BLAKE3 du fichier entier (préfixe inclus), `bytes` = octets envoyés.
    End { hash: [u8; 32], bytes: u64 },
}

/// Hache les `len` premiers octets du fichier puis se positionne juste après.
fn hash_prefix(file: &mut std::fs::File, len: u64, hasher: &mut blake3::Hasher) -> io::Result<()> {
    file.seek(SeekFrom::Start(0))?;
    let mut remaining = len;
    let mut buf = vec![0u8; CHUNK_SIZE];
    while remaining > 0 {
        let want = remaining.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..want])?;
        hasher.update(&buf[..want]);
        remaining -= want as u64;
    }
    file.seek(SeekFrom::Start(len))?;
    Ok(())
}

/// Lit `file` à partir de `offset` (au plus `limit` octets) par blocs de [`CHUNK_SIZE`].
/// Compression adaptative : coupée dès que deux blocs se compressent mal,
/// retentée régulièrement (un fichier peut changer de nature en cours de route).
pub fn spawn_reader(
    mut file: std::fs::File,
    offset: u64,
    limit: Option<u64>,
    compress: bool,
) -> mpsc::Receiver<io::Result<ReadItem>> {
    let (tx, rx) = mpsc::channel(4);
    tokio::task::spawn_blocking(move || {
        let mut run = || -> io::Result<()> {
            let mut hasher = blake3::Hasher::new();
            if offset > 0 {
                hash_prefix(&mut file, offset, &mut hasher)?;
            }
            let mut total = 0u64;
            let mut compress_on = compress;
            let mut bad = 0u32;
            let mut since_probe = 0u32;
            let mut cctx = zstd::bulk::Compressor::new(1)?;
            loop {
                let want = match limit {
                    Some(l) => (l - total).min(CHUNK_SIZE as u64) as usize,
                    None => CHUNK_SIZE,
                };
                if want == 0 {
                    break;
                }
                let mut buf = vec![0u8; want];
                let n = read_full(&mut file, &mut buf)?;
                if n == 0 {
                    if limit.is_some() {
                        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "le fichier a rétréci pendant la lecture"));
                    }
                    break;
                }
                buf.truncate(n);
                hasher.update(&buf);
                total += n as u64;
                let item = if compress_on {
                    match cctx.compress(&buf) {
                        Ok(c) if c.len() < n * 9 / 10 => {
                            bad = 0;
                            ReadItem::Chunk { kind: kind::ZSTD, data: c, raw_len: n }
                        }
                        _ => {
                            bad += 1;
                            if bad >= 2 {
                                compress_on = false;
                                since_probe = 0;
                            }
                            ReadItem::Chunk { kind: kind::RAW, data: buf, raw_len: n }
                        }
                    }
                } else {
                    if compress {
                        since_probe += 1;
                        if since_probe >= 32 {
                            compress_on = true;
                            bad = 1;
                        }
                    }
                    ReadItem::Chunk { kind: kind::RAW, data: buf, raw_len: n }
                };
                if tx.blocking_send(Ok(item)).is_err() {
                    return Ok(()); // destinataire parti (annulation)
                }
            }
            let _ = tx.blocking_send(Ok(ReadItem::End { hash: *hasher.finalize().as_bytes(), bytes: total }));
            Ok(())
        };
        if let Err(e) = run() {
            let _ = tx.blocking_send(Err(e));
        }
    });
    rx
}

pub struct WriterResult {
    /// BLAKE3 du fichier entier (préfixe existant inclus).
    pub hash: [u8; 32],
    /// Octets écrits par ce transfert.
    pub bytes: u64,
    pub file: std::fs::File,
}

/// Écrit les blocs reçus dans `file` à partir de `offset` (le préfixe existant
/// est haché d'abord). Décompression bornée : une « bombe » zstd ne peut pas
/// dépasser [`CHUNK_SIZE`] par bloc. `max_bytes` plafonne le total accepté.
#[allow(clippy::type_complexity)]
pub fn spawn_writer(
    file: std::fs::File,
    offset: u64,
    max_bytes: Option<u64>,
    progress: Option<Arc<Progress>>,
) -> (mpsc::Sender<(u8, Vec<u8>)>, JoinHandle<io::Result<WriterResult>>) {
    let (tx, mut rx) = mpsc::channel::<(u8, Vec<u8>)>(8);
    let join = tokio::task::spawn_blocking(move || {
        let mut file = file;
        let mut hasher = blake3::Hasher::new();
        if offset > 0 {
            hash_prefix(&mut file, offset, &mut hasher)?;
        } else {
            file.seek(SeekFrom::Start(0))?;
        }
        let mut total = 0u64;
        let mut dctx = zstd::bulk::Decompressor::new()?;
        while let Some((k, data)) = rx.blocking_recv() {
            let raw = match k {
                kind::RAW => data,
                kind::ZSTD => dctx.decompress(&data, CHUNK_SIZE)?,
                _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "type de bloc inconnu")),
            };
            total += raw.len() as u64;
            if max_bytes.is_some_and(|m| total > m) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "plus de données qu'annoncé"));
            }
            hasher.update(&raw);
            ferrite_core::sparse::write(&mut file, &raw)?;
            if let Some(p) = &progress {
                p.add_bytes(raw.len() as u64);
            }
        }
        ferrite_core::sparse::finish(&mut file)?;
        Ok(WriterResult { hash: *hasher.finalize().as_bytes(), bytes: total, file })
    });
    (tx, join)
}

/// Le fichier a-t-il un droit d'exécution ?
pub fn is_exec(md: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    md.is_file() && md.permissions().mode() & 0o111 != 0
}

/// Ajoute le droit d'exécution là où la lecture est permise (`rw-r--r--` →
/// `rwxr-xr-x`). Jamais setuid, setgid ni sticky.
pub fn add_exec(file: &std::fs::File) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = file.metadata()?.permissions().mode() & 0o777;
    file.set_permissions(std::fs::Permissions::from_mode(mode | ((mode & 0o444) >> 2)))
}

fn read_full(f: &mut std::fs::File, buf: &mut [u8]) -> io::Result<usize> {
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
