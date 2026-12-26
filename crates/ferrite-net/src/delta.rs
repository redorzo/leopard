//! Transfert différentiel : quand une version d'un fichier existe déjà de
//! l'autre côté, seules ses parties modifiées voyagent.
//!
//! Les deux côtés découpent leur version selon le contenu (FastCDC) : une
//! insertion ou une suppression ne déplace que les morceaux voisins, le reste
//! se retrouve à l'identique. Le destinataire annonce l'empreinte de ses
//! morceaux (BLAKE3 tronqué à 16 octets) ; l'expéditeur répond, morceau par
//! morceau, « copie ton morceau n » ou envoie les octets. Le BLAKE3 du fichier
//! entier, vérifié à la fin comme pour tout transfert, garantit le résultat :
//! une version de base modifiée entre-temps fait échouer la vérification, et
//! le transfert repart en envoi complet.

use crate::pipe::{ReadItem, Squeeze};
use crate::proto::{CHUNK_SIZE, kind};
use std::collections::HashMap;
use std::io::{self, Read};
use std::os::unix::fs::FileExt;
use tokio::sync::mpsc;

/// En dessous, l'envoi complet est aussi rapide : pas de différentiel.
pub const DELTA_MIN: u64 = 4 << 20;
/// Au-delà, trop de morceaux : envoi complet.
pub const DELTA_MAX: u64 = 256 << 30;
/// Morceaux par fichier au plus : chaque liste tient dans une trame
/// (empreintes : 4 Mio, longueurs : 1 Mio).
pub const MAX_CHUNKS: usize = 262_144;
/// Plus long morceau accepté (marge au-dessus du maximum produit, 2 × 4 Mio).
pub const MAX_CHUNK_LEN: u32 = 16 << 20;
/// Références « copie » regroupées par trame.
const COPIES_PER_FRAME: usize = 16_384;

pub type Hash16 = [u8; 16];

/// Morceau d'une version de base : position, longueur, empreinte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub offset: u64,
    pub len: u32,
    pub hash: Hash16,
}

/// Le différentiel vaut-il la peine pour un fichier de cette taille ?
pub fn eligible(size: u64) -> bool {
    (DELTA_MIN..=DELTA_MAX).contains(&size)
}

/// Taille moyenne des morceaux pour un fichier de `size` octets : une
/// puissance de 2 entre 16 Kio et 4 Mio, visant 65 000 à 131 000 morceaux
/// (au moins 2 fois moins que [`MAX_CHUNKS`] : marge pour les écarts du
/// découpage). Plus les morceaux sont fins, moins une petite modification
/// coûte : 4 Gio → morceaux de 32 Kio.
pub fn average_for(size: u64) -> u32 {
    (size / 131_072).max(1).next_power_of_two().clamp(16 << 10, 4 << 20) as u32
}

/// Bornes de FastCDC (min, moyenne, max) ; refuse une moyenne hors norme
/// (elle peut venir de l'autre côté). Maximum à 2 fois la moyenne : dans les
/// zones sans motif (zéros d'une image disque), les morceaux font la taille
/// maximale, et une petite écriture y coûtait deux fois plus. Mesuré sur une
/// image de 4,3 Go modifiée par 2 000 écritures : 212 Mo à renvoyer au lieu
/// de 377 Mo avec un maximum à 4 fois la moyenne.
fn bounds(avg: u32) -> io::Result<(usize, usize, usize)> {
    if !avg.is_power_of_two() || !(16 << 10..=4 << 20).contains(&avg) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "taille de morceau invalide"));
    }
    let avg = avg as usize;
    Ok((avg / 4, avg, avg * 2))
}

fn hash16(data: &[u8]) -> Hash16 {
    let mut h = [0u8; 16];
    h.copy_from_slice(&blake3::hash(data).as_bytes()[..16]);
    h
}

fn cdc_error(e: fastcdc::v2020::Error) -> io::Error {
    match e {
        fastcdc::v2020::Error::IoError(e) => e,
        other => io::Error::other(format!("{other:?}")),
    }
}

/// Une portion de fichier lue par position (plusieurs à la fois sur le même
/// descripteur).
struct Segment<'a> {
    file: &'a std::fs::File,
    pos: u64,
    end: u64,
}

impl Read for Segment<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = (self.end - self.pos).min(buf.len() as u64) as usize;
        if n == 0 {
            return Ok(0);
        }
        let got = self.file.read_at(&mut buf[..n], self.pos)?;
        self.pos += got as u64;
        Ok(got)
    }
}

/// Fichiers assez gros pour être découpés par plusieurs fils à la fois.
const PARALLEL_MIN: u64 = 256 << 20;

/// Découpe `file` en entier en morceaux. Un gros fichier est découpé par
/// portions, en parallèle : deux disques en miroir lisent alors 1,8 fois plus
/// vite, et un SSD n'est plus limité par un seul cœur. Chaque frontière de
/// portion coupe un morceau de plus ; le découpage par le contenu se
/// resynchronise juste après (deux morceaux perdus au plus par portion).
pub fn signature(file: &std::fs::File, avg: u32) -> io::Result<Vec<Chunk>> {
    let size = file.metadata()?.len();
    let parts = if size >= PARALLEL_MIN { std::thread::available_parallelism().map_or(1, |n| n.get()).min(4) } else { 1 };
    signature_in(file, avg, size, parts)
}

fn signature_in(file: &std::fs::File, avg: u32, size: u64, parts: usize) -> io::Result<Vec<Chunk>> {
    let (min, avg, max) = bounds(avg)?;
    let cut = |k: usize| size * k as u64 / parts as u64;
    let segment = |start: u64, end: u64| -> io::Result<Vec<Chunk>> {
        let mut out = Vec::new();
        for c in fastcdc::v2020::StreamCDC::new(Segment { file, pos: start, end }, min, avg, max) {
            let c = c.map_err(cdc_error)?;
            if out.len() >= MAX_CHUNKS {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "trop de morceaux pour un différentiel"));
            }
            out.push(Chunk { offset: start + c.offset, len: c.length as u32, hash: hash16(&c.data) });
        }
        Ok(out)
    };
    let lists: Vec<io::Result<Vec<Chunk>>> = if parts <= 1 {
        vec![segment(0, size)]
    } else {
        std::thread::scope(|s| {
            let jobs: Vec<_> = (0..parts).map(|k| s.spawn(move || segment(cut(k), cut(k + 1)))).collect();
            jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| Err(io::Error::other("découpage interrompu")))).collect()
        })
    };
    let mut out = Vec::new();
    for l in lists {
        out.extend(l?);
    }
    if out.len() > MAX_CHUNKS {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "trop de morceaux pour un différentiel"));
    }
    Ok(out)
}

/// Empreintes seules, 16 octets chacune (ce qu'annonce un destinataire).
pub fn encode_hashes(chunks: &[Chunk]) -> Vec<u8> {
    chunks.iter().flat_map(|c| c.hash).collect()
}

/// Empreintes reçues → index du premier morceau qui porte chacune.
pub fn decode_hashes(data: &[u8], count: usize) -> io::Result<HashMap<Hash16, u32>> {
    if count > MAX_CHUNKS || data.len() != count * 16 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "liste d'empreintes invalide"));
    }
    let mut map = HashMap::with_capacity(count);
    for (i, h) in data.as_chunks::<16>().0.iter().enumerate() {
        map.entry(*h).or_insert(i as u32);
    }
    Ok(map)
}

/// Signature reçue en deux listes : longueurs (u32 LE) puis empreintes.
pub fn decode_signature(lengths: &[u8], hashes: &[u8], count: usize) -> io::Result<Vec<Chunk>> {
    if hashes.len() != count * 16 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "signature invalide"));
    }
    let spans = decode_lengths(lengths, count)?;
    Ok(spans.into_iter().zip(hashes.as_chunks::<16>().0).map(|((offset, len), h)| Chunk { offset, len, hash: *h }).collect())
}

/// Longueurs seules (u32 LE) : ce que renvoie l'expéditeur pour que le
/// destinataire retrouve ses morceaux sans relire sa version de base.
pub fn encode_lengths(chunks: &[Chunk]) -> Vec<u8> {
    chunks.iter().flat_map(|c| c.len.to_le_bytes()).collect()
}

/// Longueur de morceau reçue : jamais nulle ni plus longue que ce que
/// produit le découpage (elle dimensionne un tampon de lecture).
fn chunk_len(b: [u8; 4]) -> io::Result<u32> {
    let len = u32::from_le_bytes(b);
    if len == 0 || len > MAX_CHUNK_LEN {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "longueur de morceau invalide"));
    }
    Ok(len)
}

/// Longueurs → (position, longueur) de chaque morceau de base.
pub fn decode_lengths(data: &[u8], count: usize) -> io::Result<Vec<(u64, u32)>> {
    if count > MAX_CHUNKS || data.len() != count * 4 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "liste de morceaux invalide"));
    }
    let mut offset = 0u64;
    data.as_chunks::<4>()
        .0
        .iter()
        .map(|b| {
            let len = chunk_len(*b)?;
            let at = offset;
            offset += u64::from(len);
            Ok((at, len))
        })
        .collect()
}

/// Appelé en fin de lecture différentielle avec le découpage du fichier et
/// son BLAKE3 entier (pour les garder en cache).
pub type OnDone = Box<dyn FnOnce(&std::fs::File, Vec<Chunk>, [u8; 32]) + Send>;

/// Assemble le flux différentiel dans l'ordre du fichier : références
/// « copie » groupées, octets regroupés en blocs d'au plus [`CHUNK_SIZE`] et
/// compressés comme d'habitude. Chaque méthode renvoie `false` si le
/// destinataire est parti (on s'arrête alors sans bruit).
struct Emitter<'a> {
    tx: &'a mpsc::Sender<io::Result<ReadItem>>,
    squeeze: Squeeze,
    copies: Vec<u8>,
    copied: usize,
    literal: Vec<u8>,
}

impl Emitter<'_> {
    fn send(&self, item: ReadItem) -> bool {
        self.tx.blocking_send(Ok(item)).is_ok()
    }

    fn flush_copies(&mut self) -> bool {
        self.copies.is_empty() || {
            let item = ReadItem::Chunk { kind: kind::COPY, data: std::mem::take(&mut self.copies), raw_len: std::mem::take(&mut self.copied) };
            self.send(item)
        }
    }

    fn flush_literal(&mut self) -> bool {
        self.literal.is_empty() || {
            let item = self.squeeze.item(std::mem::take(&mut self.literal));
            self.send(item)
        }
    }

    fn copy(&mut self, index: u32, len: usize) -> bool {
        if !self.flush_literal() {
            return false;
        }
        self.copies.extend_from_slice(&index.to_le_bytes());
        self.copied += len;
        self.copies.len() < COPIES_PER_FRAME * 4 || self.flush_copies()
    }

    fn bytes(&mut self, mut data: &[u8]) -> bool {
        if !self.flush_copies() {
            return false;
        }
        while !data.is_empty() {
            let take = (CHUNK_SIZE - self.literal.len()).min(data.len());
            self.literal.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.literal.len() == CHUNK_SIZE && !self.flush_literal() {
                return false;
            }
        }
        true
    }

    fn end(mut self, hash: [u8; 32], bytes: u64) {
        if self.flush_copies() && self.flush_literal() {
            self.send(ReadItem::End { hash, bytes });
        }
    }
}

/// Lit `file` en entier et l'envoie en différentiel : références aux
/// morceaux que le destinataire possède (`have`), octets pour les autres.
/// `End` porte le BLAKE3 du fichier entier et sa taille. `on_done` reçoit le
/// découpage obtenu au passage.
pub fn spawn_delta_reader(
    file: std::fs::File,
    avg: u32,
    have: HashMap<Hash16, u32>,
    compress: bool,
    on_done: Option<OnDone>,
) -> mpsc::Receiver<io::Result<ReadItem>> {
    let (tx, rx) = mpsc::channel(4);
    tokio::task::spawn_blocking(move || {
        let run = || -> io::Result<()> {
            let (min, avg, max) = bounds(avg)?;
            let mut hasher = blake3::Hasher::new();
            let mut total = 0u64;
            let mut out = Emitter { tx: &tx, squeeze: Squeeze::new(compress)?, copies: Vec::new(), copied: 0, literal: Vec::new() };
            let mut seen = Vec::new();
            let mut on_done = on_done;
            for c in fastcdc::v2020::StreamCDC::new(&file, min, avg, max) {
                let c = c.map_err(cdc_error)?;
                hasher.update(&c.data);
                let hash = hash16(&c.data);
                if on_done.is_some() {
                    if seen.len() < MAX_CHUNKS {
                        seen.push(Chunk { offset: total, len: c.length as u32, hash });
                    } else {
                        // Trop de morceaux pour être gardé : on n'y pense plus.
                        (on_done, seen) = (None, Vec::new());
                    }
                }
                total += c.length as u64;
                let sent = match have.get(&hash) {
                    Some(&i) => out.copy(i, c.length),
                    None => out.bytes(&c.data),
                };
                if !sent {
                    return Ok(());
                }
            }
            let whole = *hasher.finalize().as_bytes();
            out.end(whole, total);
            if let Some(f) = on_done {
                f(&file, seen, whole);
            }
            Ok(())
        };
        if let Err(e) = run() {
            let _ = tx.blocking_send(Err(e));
        }
    });
    rx
}

/// Comme [`spawn_delta_reader`], à partir d'un découpage déjà connu du
/// fichier (cache) : seuls les morceaux à envoyer sont lus sur le disque, et
/// chacun est vérifié contre son empreinte (un fichier modifié entre-temps
/// fait échouer la lecture, jamais un envoi faux). `whole` : BLAKE3 du
/// fichier entier, que le destinataire vérifie sur ce qu'il a reconstruit.
pub fn spawn_cached_reader(
    file: std::fs::File,
    chunks: Vec<Chunk>,
    whole: [u8; 32],
    have: HashMap<Hash16, u32>,
    compress: bool,
) -> mpsc::Receiver<io::Result<ReadItem>> {
    let (tx, rx) = mpsc::channel(4);
    tokio::task::spawn_blocking(move || {
        let run = || -> io::Result<()> {
            let changed = || io::Error::new(io::ErrorKind::InvalidData, "le fichier a changé depuis son découpage");
            let total: u64 = chunks.iter().map(|c| u64::from(c.len)).sum();
            if total != file.metadata()?.len() {
                return Err(changed());
            }
            let mut out = Emitter { tx: &tx, squeeze: Squeeze::new(compress)?, copies: Vec::new(), copied: 0, literal: Vec::new() };
            let mut buf = Vec::new();
            for c in &chunks {
                let sent = match have.get(&c.hash) {
                    Some(&i) => out.copy(i, c.len as usize),
                    None => {
                        buf.resize(c.len as usize, 0);
                        file.read_exact_at(&mut buf, c.offset)?;
                        if hash16(&buf) != c.hash {
                            return Err(changed());
                        }
                        out.bytes(&buf)
                    }
                };
                if !sent {
                    return Ok(());
                }
            }
            out.end(whole, total);
            Ok(())
        };
        if let Err(e) = run() {
            let _ = tx.blocking_send(Err(e));
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipe::{Basis, spawn_writer};
    use std::io::{Read, Seek, Write};

    fn pseudo_random(n: usize, mut seed: u64) -> Vec<u8> {
        (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed as u8
            })
            .collect()
    }

    fn file_with(data: &[u8]) -> std::fs::File {
        let mut f = tempfile_in_target();
        f.write_all(data).unwrap();
        f.rewind().unwrap();
        f
    }

    fn tempfile_in_target() -> std::fs::File {
        let dir = std::env::temp_dir().join(format!("ferrite-delta-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{}", rand_name()));
        let f = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        f
    }

    fn rand_name() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        N.fetch_add(1, Ordering::Relaxed)
    }

    /// Envoie `new` en différentiel contre `old` ; renvoie (résultat, octets
    /// copiés, octets envoyés en clair).
    async fn round_trip(old: &[u8], new: &[u8]) -> (Vec<u8>, u64, u64) {
        round_trip_with(old, new, false).await
    }

    /// `cached` : l'expéditeur part d'un découpage connu de `new` (cache).
    async fn round_trip_with(old: &[u8], new: &[u8], cached: bool) -> (Vec<u8>, u64, u64) {
        let avg = average_for(old.len() as u64);
        let basis = file_with(old);
        let sig = signature(&basis, avg).unwrap();
        let have = decode_hashes(&encode_hashes(&sig), sig.len()).unwrap();
        let mut rx = if cached {
            let f = file_with(new);
            let known = signature_in(&f, avg, new.len() as u64, 2).unwrap();
            spawn_cached_reader(f, known, *blake3::hash(new).as_bytes(), have, true)
        } else {
            spawn_delta_reader(file_with(new), avg, have, true, None)
        };
        let chunks = decode_lengths(&encode_lengths(&sig), sig.len()).unwrap();
        let out = tempfile_in_target();
        let (tx, writer) = spawn_writer(out, 0, Some(new.len() as u64), None, Some(Basis { file: basis, chunks }));
        let (mut copied, mut literal, mut end) = (0u64, 0u64, None);
        while let Some(item) = rx.recv().await {
            match item.unwrap() {
                ReadItem::Chunk { kind: k, data, raw_len } => {
                    if k == kind::COPY { copied += raw_len as u64 } else { literal += raw_len as u64 }
                    tx.send((k, data)).await.unwrap();
                }
                ReadItem::End { hash, bytes } => end = Some((hash, bytes)),
            }
        }
        drop(tx);
        let w = writer.await.unwrap().unwrap();
        let (hash, bytes) = end.unwrap();
        assert_eq!((w.hash, w.bytes), (hash, bytes));
        let mut f = w.file;
        f.rewind().unwrap();
        let mut got = Vec::new();
        f.read_to_end(&mut got).unwrap();
        (got, copied, literal)
    }

    #[tokio::test]
    async fn only_changed_parts_travel() {
        let old = pseudo_random(12 << 20, 1);
        // Identique : rien ne part en clair.
        let (got, copied, literal) = round_trip(&old, &old).await;
        assert!(got == old && copied == old.len() as u64 && literal == 0);

        // 64 Kio modifiés au milieu.
        let mut new = old.clone();
        new[6 << 20..(6 << 20) + 65_536].copy_from_slice(&pseudo_random(65_536, 2));
        let (got, _, literal) = round_trip(&old, &new).await;
        assert!(got == new);
        assert!(literal < 512 << 10, "{literal} octets en clair pour 64 Kio modifiés");

        // Insertion au début : tout le reste se décale, mais se retrouve.
        let new = [pseudo_random(1000, 3), old.clone()].concat();
        let (got, _, literal) = round_trip(&old, &new).await;
        assert!(got == new);
        assert!(literal < 512 << 10, "{literal} octets en clair après une insertion");

        // Fichier tronqué puis allongé, et fichier sans rapport.
        let new = [&old[..5 << 20], &pseudo_random(3 << 20, 4)[..]].concat();
        let (got, _, literal) = round_trip(&old, &new).await;
        assert!(got == new && literal < 4 << 20);
        let new = pseudo_random(9 << 20, 5);
        let (got, copied, _) = round_trip(&old, &new).await;
        assert!(got == new && copied == 0);

        // Modifications éparpillées (comme une machine virtuelle) : copies et
        // octets en clair alternent, l'ordre doit être respecté.
        let mut new = old.clone();
        for k in 0..40 {
            let at = (k * 307_211) % (old.len() - 4096);
            new[at..at + 4096].copy_from_slice(&pseudo_random(4096, 100 + k as u64));
        }
        let (got, copied, literal) = round_trip(&old, &new).await;
        assert!(got == new && copied > 0 && literal > 0);

        // Base découpée en portions parallèles : les morceaux se suivent sans
        // trou, et une petite modification reste petite.
        let basis = file_with(&old);
        let avg = average_for(old.len() as u64);
        let sig = signature_in(&basis, avg, old.len() as u64, 3).unwrap();
        let mut at = 0;
        for c in &sig {
            assert_eq!(c.offset, at);
            at += u64::from(c.len);
        }
        assert_eq!(at, old.len() as u64);
        let whole = signature_in(&basis, avg, old.len() as u64, 1).unwrap();
        let common = sig.iter().filter(|c| whole.contains(c)).count();
        assert!(common + 6 >= whole.len(), "{common} morceaux communs sur {}", whole.len());
    }

    /// Lecture depuis un découpage en cache : même résultat, et un fichier
    /// modifié depuis le découpage est refusé.
    #[tokio::test]
    async fn cached_signature_sends_the_same() {
        let old = pseudo_random(12 << 20, 21);
        let mut new = old.clone();
        new[3 << 20..(3 << 20) + 50_000].copy_from_slice(&pseudo_random(50_000, 22));
        let (got, copied, literal) = round_trip_with(&old, &new, true).await;
        assert!(got == new && copied > 11 << 20 && literal < 1 << 20);

        // Découpage d'une autre version : l'empreinte d'un morceau lu ne
        // correspond plus.
        let f = file_with(&new);
        let stale = signature_in(&file_with(&old), average_for(old.len() as u64), old.len() as u64, 1).unwrap();
        let mut rx = spawn_cached_reader(f, stale, [0; 32], HashMap::new(), false);
        let mut failed = false;
        while let Some(item) = rx.recv().await {
            failed |= item.is_err();
        }
        assert!(failed, "un découpage périmé doit être refusé");
    }

    #[test]
    fn hostile_lists_are_refused() {
        assert!(decode_hashes(&[0; 15], 1).is_err());
        assert!(decode_hashes(&vec![0; (MAX_CHUNKS + 1) * 16], MAX_CHUNKS + 1).is_err());
        assert!(decode_lengths(&[0; 7], 2).is_err());
        assert!(decode_signature(&1u32.to_le_bytes(), &[0; 15], 1).is_err());
        // Morceau vide ou démesuré (il dimensionnerait un tampon de 4 Gio).
        assert!(decode_lengths(&u32::MAX.to_le_bytes(), 1).is_err());
        assert!(decode_lengths(&0u32.to_le_bytes(), 1).is_err());
        assert!(decode_signature(&[0xFF; 4], &[0; 16], 1).is_err());
        let sig = [Chunk { offset: 0, len: 5, hash: [1; 16] }, Chunk { offset: 5, len: 7, hash: [2; 16] }];
        assert_eq!(decode_signature(&encode_lengths(&sig), &encode_hashes(&sig), 2).unwrap(), sig);
        assert!(bounds(12345).is_err() && bounds(1 << 30).is_err() && bounds(1 << 10).is_err());
        assert_eq!(average_for(0), 16 << 10);
        assert_eq!(average_for(4 << 30), 32 << 10);
        assert_eq!(average_for(2 << 30), 16 << 10);
        assert_eq!(average_for(1 << 40), 4 << 20);
    }
}
