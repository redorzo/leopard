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
use std::os::unix::fs::FileExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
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

/// Compression adaptative des blocs envoyés : coupée dès que deux blocs se
/// compressent mal, retentée régulièrement (un fichier peut changer de nature
/// en cours de route).
pub(crate) struct Squeeze {
    enabled: bool,
    on: bool,
    bad: u32,
    since_probe: u32,
    cctx: zstd::bulk::Compressor<'static>,
}

impl Squeeze {
    pub(crate) fn new(enabled: bool) -> io::Result<Squeeze> {
        Ok(Squeeze { enabled, on: enabled, bad: 0, since_probe: 0, cctx: zstd::bulk::Compressor::new(1)? })
    }

    /// Bloc brut → bloc à envoyer (compressé s'il y gagne au moins 10 %).
    pub(crate) fn item(&mut self, buf: Vec<u8>) -> ReadItem {
        let n = buf.len();
        if self.on {
            if let Ok(c) = self.cctx.compress(&buf)
                && c.len() < n * 9 / 10
            {
                self.bad = 0;
                return ReadItem::Chunk { kind: kind::ZSTD, data: c, raw_len: n };
            }
            self.bad += 1;
            if self.bad >= 2 {
                self.on = false;
                self.since_probe = 0;
            }
        } else if self.enabled {
            self.since_probe += 1;
            if self.since_probe >= 32 {
                self.on = true;
                self.bad = 1;
            }
        }
        ReadItem::Chunk { kind: kind::RAW, data: buf, raw_len: n }
    }
}

/// Lit `file` à partir de `offset` (au plus `limit` octets) par blocs de [`CHUNK_SIZE`].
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
            let mut squeeze = Squeeze::new(compress)?;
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
                if tx.blocking_send(Ok(squeeze.item(buf))).is_err() {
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
    /// Dont recopiés depuis la version de base (transfert différentiel).
    pub copied: u64,
    pub file: std::fs::File,
}

/// Lecture groupée des morceaux consécutifs de la base, au plus.
const COPY_RUN: u64 = 8 << 20;

/// Version de base d'un transfert différentiel, côté destinataire : les blocs
/// `kind::COPY` désignent ses morceaux (position, longueur) par leur numéro.
pub struct Basis {
    pub file: std::fs::File,
    pub chunks: Vec<(u64, u32)>,
}

/// Octets écrits, comptés au fil de l'eau (pour les retirer de la
/// progression si le transfert est finalement abandonné).
pub type Tally = Arc<AtomicU64>;

/// Données reçues en attente d'écriture, tous fichiers confondus, en Kio :
/// la RAM sert de tampon entre le réseau et le disque. Quand le disque est
/// occupé (relecture d'une version de base, autre activité), le réseau
/// continue jusqu'à ce plafond au lieu de s'arrêter.
const BUFFER_KIB: usize = 512 * 1024;
/// Blocs en attente par fichier, au plus (≤ 256 Mio : un bloc fait au plus 1 Mio).
const WRITER_QUEUE: usize = 256;
static BUFFERED: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(BUFFER_KIB);

/// Abaisse le plafond du tampon d'écriture (machine avec peu de RAM). À
/// appeler au démarrage, avant tout transfert ; seul le premier appel compte.
pub fn limit_buffer(bytes: u64) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let want = (bytes / 1024).clamp(8 * 1024, BUFFER_KIB as u64) as usize;
    ONCE.call_once(|| {
        BUFFERED.forget_permits(BUFFER_KIB - want);
    });
}

/// L'écrivain disque s'est arrêté (erreur disque, données invalides) : son
/// résultat dit pourquoi.
#[derive(Debug)]
pub struct WriterStopped;

impl std::fmt::Display for WriterStopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("écriture interrompue")
    }
}

impl std::error::Error for WriterStopped {}

/// Entrée de l'écrivain disque : chaque bloc réserve sa place dans le tampon
/// commun jusqu'à ce qu'il soit écrit.
pub struct WriterTx {
    tx: mpsc::Sender<(u8, Vec<u8>, tokio::sync::SemaphorePermit<'static>)>,
}

impl WriterTx {
    pub async fn send(&self, (k, data): (u8, Vec<u8>)) -> Result<(), WriterStopped> {
        let kib = (data.len() / 1024 + 1).min(BUFFER_KIB) as u32;
        let permit = BUFFERED.acquire_many(kib).await.map_err(|_| WriterStopped)?;
        self.tx.send((k, data, permit)).await.map_err(|_| WriterStopped)
    }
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
    basis: Option<Basis>,
) -> (WriterTx, JoinHandle<io::Result<WriterResult>>) {
    spawn_writer_counted(file, offset, max_bytes, progress, basis, None)
}

/// [`spawn_writer`], en comptant aussi les octets écrits dans `tally`.
#[allow(clippy::type_complexity)]
pub fn spawn_writer_counted(
    file: std::fs::File,
    offset: u64,
    max_bytes: Option<u64>,
    progress: Option<Arc<Progress>>,
    basis: Option<Basis>,
    tally: Option<Tally>,
) -> (WriterTx, JoinHandle<io::Result<WriterResult>>) {
    let (tx, mut rx) = mpsc::channel::<(u8, Vec<u8>, tokio::sync::SemaphorePermit<'static>)>(WRITER_QUEUE);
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
        let invalid = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
        let mut put = |raw: &[u8], total: &mut u64| -> io::Result<()> {
            *total += raw.len() as u64;
            if max_bytes.is_some_and(|m| *total > m) {
                return Err(invalid("plus de données qu'annoncé"));
            }
            hasher.update(raw);
            // Écrit dans la RAM (cache du système) : le disque rattrape en
            // tâche de fond, sans jamais ralentir la réception.
            ferrite_core::sparse::write(&mut file, raw)?;
            if let Some(p) = &progress {
                p.add_bytes(raw.len() as u64);
            }
            if let Some(t) = &tally {
                t.fetch_add(raw.len() as u64, Ordering::Relaxed);
            }
            Ok(())
        };
        let mut copy_buf = Vec::new();
        let mut copied = 0u64;
        // `_room` : la place réservée dans le tampon est rendue une fois le bloc écrit.
        while let Some((k, data, _room)) = rx.blocking_recv() {
            match k {
                kind::RAW => put(&data, &mut total)?,
                kind::ZSTD => put(&dctx.decompress(&data, CHUNK_SIZE)?, &mut total)?,
                // Morceaux de la version de base, désignés par leur numéro.
                kind::COPY => {
                    let b = basis.as_ref().ok_or_else(|| invalid("copie sans version de base"))?;
                    let (idx, rest) = data.as_chunks::<4>();
                    if !rest.is_empty() {
                        return Err(invalid("liste de copies invalide"));
                    }
                    // Morceaux qui se suivent dans la base : lus d'un bloc (jusqu'à
                    // 8 Mio), bien moins d'appels système et de déplacements de tête.
                    let mut run: Option<(u64, u64)> = None;
                    let mut flush = |run: (u64, u64), total: &mut u64| -> io::Result<()> {
                        copy_buf.resize(run.1 as usize, 0);
                        b.file.read_exact_at(&mut copy_buf, run.0)?;
                        put(&copy_buf, total)?;
                        copied += run.1;
                        Ok(())
                    };
                    for i in idx {
                        let &(at, len) = b.chunks.get(u32::from_le_bytes(*i) as usize).ok_or_else(|| invalid("morceau inconnu"))?;
                        run = match run {
                            Some((start, n)) if start + n == at && n + u64::from(len) <= COPY_RUN => Some((start, n + u64::from(len))),
                            Some(r) => {
                                flush(r, &mut total)?;
                                Some((at, u64::from(len)))
                            }
                            None => Some((at, u64::from(len))),
                        };
                    }
                    if let Some(r) = run {
                        flush(r, &mut total)?;
                    }
                }
                _ => return Err(invalid("type de bloc inconnu")),
            }
        }
        drop(put);
        ferrite_core::sparse::finish(&mut file)?;
        Ok(WriterResult { hash: *hasher.finalize().as_bytes(), bytes: total, copied, file })
    });
    (WriterTx { tx }, join)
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
