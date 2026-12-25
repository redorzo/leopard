//! Lecture bornée des métadonnées d'images, quel que soit le format.
//!
//! Pour dater une photo, seul le bloc EXIF compte. La lecture générique
//! (kamadak-exif) parcourt tout le fichier quand ce bloc manque ou se trouve
//! loin : JPEG sans EXIF, PNG, TIFF et RAW, jusqu'à 16 Mo par photo. Avec des
//! dizaines de milliers de photos sur les disques durs d'un NAS, c'est le
//! premier goulot. Ici, on ne lit que les en-têtes des segments et le bloc
//! EXIF lui-même : quelques Ko par photo.
//!
//! Même principe pour l'aperçu JPEG intégré aux fichiers RAW : la miniature
//! en est tirée sans jamais décoder l'image brute.
//!
//! Les fichiers viennent d'utilisateurs : toutes les lectures sont bornées,
//! toute incohérence donne `None`.

use std::borrow::Cow;
use std::io::{Read, Seek, SeekFrom};

/// Début du fichier lu d'un seul bloc. Il couvre d'ordinaire les en-têtes
/// JPEG (EXIF compris, 64 Ko au plus), PNG, WebP et les premiers IFD d'un RAW.
pub const HEAD: usize = 64 * 1024;
/// Début d'un TIFF/RAW confié à l'analyseur EXIF, si le premier bloc ne suffit pas.
pub const TIFF_PREFIX: usize = 1 << 20;
/// Taille maximale d'un bloc lu hors du début (segment, IFD, bloc EXIF).
const MAX_BLOCK: usize = 1 << 20;
/// Segments, blocs ou IFD examinés avant d'abandonner.
const MAX_STEPS: usize = 4096;
/// Taille maximale d'un aperçu JPEG intégré.
const MAX_PREVIEW: u64 = 64 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    Webp,
    /// TIFF et RAW à structure TIFF (DNG, CR2, NEF, ARW, ORF, RW2…).
    Tiff,
    Heif,
    /// Fujifilm : aperçu JPEG à une position donnée par l'en-tête.
    Raf,
    Gif,
    Unknown,
}

/// Format d'après les premiers octets (jamais d'après l'extension).
pub fn sniff(head: &[u8]) -> Format {
    if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Format::Jpeg
    } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Format::Png
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Format::Webp
    } else if [&b"II*\0"[..], b"MM\0*", b"IIRO", b"MMOR", b"IIU\0"].iter().any(|m| head.starts_with(m)) {
        Format::Tiff
    } else if head.starts_with(b"FUJIFILMCCD-RAW") {
        Format::Raf
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Format::Gif
    } else if crate::heif::looks_like_heif(head) {
        Format::Heif
    } else {
        Format::Unknown
    }
}

/// Fichier dont le début est déjà en mémoire ; le reste est lu à la demande.
pub struct Src<'a, R> {
    r: &'a mut R,
    head: &'a [u8],
}

impl<'a, R: Read + Seek> Src<'a, R> {
    pub fn new(r: &'a mut R, head: &'a [u8]) -> Self {
        Src { r, head }
    }

    fn at(&mut self, pos: u64, len: usize) -> Option<Cow<'a, [u8]>> {
        let end = pos.checked_add(len as u64)?;
        if end <= self.head.len() as u64 {
            return Some(Cow::Borrowed(&self.head[pos as usize..end as usize]));
        }
        if len > MAX_BLOCK {
            return None;
        }
        self.r.seek(SeekFrom::Start(pos)).ok()?;
        let mut v = vec![0; len];
        self.r.read_exact(&mut v).ok()?;
        Some(Cow::Owned(v))
    }

    /// Les `n` premiers octets du fichier (moins s'il est plus court).
    pub fn prefix(&mut self, n: usize) -> Option<Vec<u8>> {
        if n <= self.head.len() {
            return Some(self.head[..n].to_vec());
        }
        self.r.seek(SeekFrom::Start(0)).ok()?;
        let mut v = Vec::with_capacity(n);
        self.r.by_ref().take(n as u64).read_to_end(&mut v).ok()?;
        Some(v)
    }
}

/// Bloc EXIF à partir de l'en-tête TIFF, ce qu'attend `exif::Reader::read_raw`.
/// Pour un TIFF/RAW, c'est le début du fichier lui-même (voir [`tiff_head`]).
pub fn exif_tiff<R: Read + Seek>(src: &mut Src<R>, fmt: Format) -> Option<Vec<u8>> {
    match fmt {
        Format::Jpeg => jpeg_app1(src, 0, u64::MAX),
        Format::Png => png_exif(src),
        Format::Webp => webp_exif(src),
        Format::Tiff => {
            let n = src.head.len().min(TIFF_PREFIX);
            tiff_head(src, n)
        }
        Format::Raf => {
            let (off, len) = raf_jpeg(src)?;
            jpeg_app1(src, off, len)
        }
        Format::Heif | Format::Gif | Format::Unknown => None,
    }
}

/// Début d'un TIFF/RAW, en-tête ORF/RW2 ramené au TIFF standard (le reste
/// de la structure est identique).
pub fn tiff_head<R: Read + Seek>(src: &mut Src<R>, n: usize) -> Option<Vec<u8>> {
    let mut v = src.prefix(n)?;
    if v.len() < 8 {
        return None;
    }
    if v.starts_with(b"II") {
        v[2..4].copy_from_slice(&42u16.to_le_bytes());
    } else {
        v[2..4].copy_from_slice(&42u16.to_be_bytes());
    }
    Some(v)
}

/// Segment APP1 « Exif » d'un JPEG commençant à `base`. Seuls les en-têtes de
/// segments sont lus ; on s'arrête au début des données d'image (SOS).
fn jpeg_app1<R: Read + Seek>(src: &mut Src<R>, base: u64, len: u64) -> Option<Vec<u8>> {
    let mut found = None;
    jpeg_segments(src, base, len, |code, seg_pos, seg_len, src| {
        if code == 0xE1
            && seg_len >= 8
            && let Some(seg) = src.at(seg_pos, seg_len as usize)
            && let Some(tiff) = seg.strip_prefix(b"Exif\0\0")
        {
            found = Some(tiff.to_vec());
            return false;
        }
        true
    });
    found
}

/// Parcourt les segments d'en-tête d'un JPEG : `f(code, position du contenu,
/// longueur du contenu, source)`, jusqu'à ce que `f` renvoie `false` ou que
/// les données d'image commencent.
fn jpeg_segments<R: Read + Seek>(src: &mut Src<R>, base: u64, len: u64, mut f: impl FnMut(u8, u64, u64, &mut Src<R>) -> bool) {
    let end = base.saturating_add(len);
    if src.at(base, 2).as_deref() != Some(&[0xFF, 0xD8][..]) {
        return;
    }
    let mut pos = base + 2;
    for _ in 0..MAX_STEPS {
        if pos + 4 > end {
            return;
        }
        let Some(h) = src.at(pos, 4) else { return };
        if h[0] != 0xFF {
            return;
        }
        match h[1] {
            0xFF => {
                pos += 1; // octet de bourrage
                continue;
            }
            0xD8..=0xDA => return, // SOI, EOI, SOS : plus de métadonnées
            0x01 | 0xD0..=0xD7 => {
                pos += 2;
                continue;
            }
            _ => {}
        }
        let seg = u16::from_be_bytes([h[2], h[3]]) as u64;
        if seg < 2 {
            return;
        }
        if !f(h[1], pos + 4, seg - 2, src) {
            return;
        }
        pos += 2 + seg;
    }
}

/// Dimensions d'un JPEG décodable partout (SOF0, SOF1, SOF2). Le JPEG sans
/// perte (SOF3) des données brutes d'un RAW, lui, est écarté.
fn jpeg_dims<R: Read + Seek>(src: &mut Src<R>, base: u64, len: u64) -> Option<(u32, u32)> {
    let mut dims = None;
    jpeg_segments(src, base, len, |code, pos, seg_len, src| match code {
        0xC0..=0xC2 => {
            if seg_len >= 5
                && let Some(b) = src.at(pos, 5)
            {
                let (h, w) = (u16::from_be_bytes([b[1], b[2]]), u16::from_be_bytes([b[3], b[4]]));
                if w > 0 && h > 0 {
                    dims = Some((w as u32, h as u32));
                }
            }
            false
        }
        0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => false,
        _ => true,
    });
    dims
}

/// Bloc `eXIf` d'un PNG. On s'arrête aux données d'image (IDAT) : un PNG de
/// 50 Mo en compte des milliers, les parcourir reviendrait à lire le fichier.
fn png_exif<R: Read + Seek>(src: &mut Src<R>) -> Option<Vec<u8>> {
    let mut pos = 8u64;
    for _ in 0..MAX_STEPS {
        let h = src.at(pos, 8)?;
        let len = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
        match &h[4..8] {
            b"eXIf" => {
                let d = src.at(pos + 8, usize::try_from(len).ok()?)?;
                let d = d.strip_prefix(b"Exif\0\0").unwrap_or(&d[..]);
                return (d.starts_with(b"II") || d.starts_with(b"MM")).then(|| d.to_vec());
            }
            b"IDAT" | b"IEND" => return None,
            _ => {}
        }
        pos = pos.checked_add(12 + len)?;
    }
    None
}

/// Bloc `EXIF` d'un WebP (placé après l'image : on saute les blocs sans les lire).
fn webp_exif<R: Read + Seek>(src: &mut Src<R>) -> Option<Vec<u8>> {
    let h = src.at(0, 12)?;
    let total = 8 + u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as u64;
    let mut pos = 12u64;
    for _ in 0..MAX_STEPS {
        if pos + 8 > total {
            return None;
        }
        let c = src.at(pos, 8)?;
        let len = u32::from_le_bytes([c[4], c[5], c[6], c[7]]) as u64;
        match &c[..4] {
            // Format étendu : un drapeau dit s'il y a un bloc EXIF.
            b"VP8X" => {
                if src.at(pos + 8, 1)?[0] & 0x08 == 0 {
                    return None;
                }
            }
            // Format simple : image seule, pas de métadonnées.
            b"VP8 " | b"VP8L" if pos == 12 => return None,
            b"EXIF" => {
                let d = src.at(pos + 8, usize::try_from(len).ok()?)?;
                let d = d.strip_prefix(b"Exif\0\0").unwrap_or(&d[..]);
                return (d.starts_with(b"II") || d.starts_with(b"MM")).then(|| d.to_vec());
            }
            _ => {}
        }
        pos = pos.checked_add(8 + len + (len & 1))?;
    }
    None
}

/// Position et longueur du JPEG intégré à un RAF (en-tête Fujifilm).
fn raf_jpeg<R: Read + Seek>(src: &mut Src<R>) -> Option<(u64, u64)> {
    let h = src.at(84, 8)?;
    let off = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
    let len = u32::from_be_bytes([h[4], h[5], h[6], h[7]]) as u64;
    (off > 0 && len > 0 && len <= MAX_PREVIEW).then_some((off, len))
}

/// Largeur et hauteur lues dans l'en-tête, pour les images sans EXIF.
pub fn dims<R: Read + Seek>(src: &mut Src<R>, fmt: Format) -> Option<(u32, u32)> {
    let d = match fmt {
        Format::Jpeg => return jpeg_dims(src, 0, u64::MAX),
        Format::Png => {
            let h = src.at(8, 16)?;
            (&h[4..8] == b"IHDR").then(|| (u32::from_be_bytes([h[8], h[9], h[10], h[11]]), u32::from_be_bytes([h[12], h[13], h[14], h[15]])))?
        }
        Format::Gif => {
            let h = src.at(6, 4)?;
            (u16::from_le_bytes([h[0], h[1]]) as u32, u16::from_le_bytes([h[2], h[3]]) as u32)
        }
        Format::Webp => {
            let c = src.at(12, 30)?;
            match &c[..4] {
                b"VP8X" => (u24(&c[12..15]) + 1, u24(&c[15..18]) + 1),
                b"VP8 " if c[11..14] == [0x9D, 0x01, 0x2A] => {
                    ((u16::from_le_bytes([c[14], c[15]]) & 0x3FFF) as u32, (u16::from_le_bytes([c[16], c[17]]) & 0x3FFF) as u32)
                }
                b"VP8L" if c[8] == 0x2F => {
                    let b = u32::from_le_bytes([c[9], c[10], c[11], c[12]]);
                    ((b & 0x3FFF) + 1, ((b >> 14) & 0x3FFF) + 1)
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    (d.0 > 0 && d.1 > 0).then_some(d)
}

fn u24(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], 0])
}

/// Aperçu JPEG intégré à un fichier RAW.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preview {
    pub offset: u64,
    pub len: u64,
    pub width: u32,
    pub height: u32,
    /// Orientation TIFF (1 à 8) du RAW ; `None` : celle du JPEG lui-même.
    pub orientation: Option<u16>,
}

/// Le plus grand aperçu JPEG décodable d'un RAW (TIFF/DNG/CR2/NEF/ARW/RW2, RAF).
pub fn raw_preview<R: Read + Seek>(src: &mut Src<R>, fmt: Format) -> Option<Preview> {
    match fmt {
        Format::Raf => {
            let (offset, len) = raf_jpeg(src)?;
            let (width, height) = jpeg_dims(src, offset, len)?;
            // L'orientation est dans l'EXIF du JPEG intégré.
            Some(Preview { offset, len, width, height, orientation: None })
        }
        Format::Tiff => tiff_preview(src),
        _ => None,
    }
}

/// Parcourt IFD0, les IFD suivants et les sous-IFD (un niveau) à la recherche
/// d'aperçus JPEG : `JPEGInterchangeFormat`, bande unique compressée en JPEG
/// (CR2, DNG), `JpgFromRaw` (RW2).
fn tiff_preview<R: Read + Seek>(src: &mut Src<R>) -> Option<Preview> {
    let h = src.at(0, 8)?;
    let le = h[0] == b'I';
    let rd16 = |b: &[u8]| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) };
    let rd32 = |b: &[u8]| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) };
    let ifd0 = rd32(&h[4..8]) as u64;
    let mut queue = vec![(ifd0, 0u8)];
    let mut seen: Vec<u64> = Vec::new();
    let mut orientation = None;
    let mut best: Option<Preview> = None;
    while let Some((off, depth)) = queue.pop() {
        if off < 8 || seen.contains(&off) || seen.len() >= 32 {
            continue;
        }
        seen.push(off);
        let Some(n) = src.at(off, 2).map(|b| rd16(&b) as usize) else { continue };
        if n == 0 || n > 1000 {
            continue;
        }
        let Some(entries) = src.at(off + 2, n * 12) else { continue };
        let (mut jif, mut jif_len, mut strip, mut strip_len, mut compression) = (None, None, None, None, None);
        let mut candidates: Vec<(u64, u64)> = Vec::new();
        for e in entries.as_chunks::<12>().0 {
            let (tag, typ, count) = (rd16(&e[0..2]), rd16(&e[2..4]), rd32(&e[4..8]));
            // Première valeur, si elle tient dans l'entrée (SHORT ou LONG).
            let val = match typ {
                3 => rd16(&e[8..10]) as u64,
                4 | 13 => rd32(&e[8..12]) as u64,
                _ => rd32(&e[8..12]) as u64,
            };
            match tag {
                0x0112 if off == ifd0 && (1..=8).contains(&val) => orientation = Some(val as u16),
                0x0103 => compression = Some(val),
                0x0201 => jif = Some(val),
                0x0202 => jif_len = Some(val),
                0x0111 if count == 1 => strip = Some(val),
                0x0117 if count == 1 => strip_len = Some(val),
                0x002E if typ == 7 && count > 0 => candidates.push((val, count as u64)),
                0x014A if depth == 0 && count > 0 && count <= 16 => {
                    if count == 1 {
                        queue.push((val, 1));
                    } else if let Some(list) = src.at(val, count as usize * 4) {
                        queue.extend(list.as_chunks::<4>().0.iter().map(|b| (rd32(b) as u64, 1)));
                    }
                }
                _ => {}
            }
        }
        if let (Some(o), Some(l)) = (jif, jif_len) {
            candidates.push((o, l));
        }
        if let (Some(o), Some(l), Some(6 | 7)) = (strip, strip_len, compression) {
            candidates.push((o, l));
        }
        for (o, l) in candidates {
            if !(64..=MAX_PREVIEW).contains(&l) {
                continue;
            }
            if let Some((w, h)) = jpeg_dims(src, o, l)
                && best.is_none_or(|b| (w as u64 * h as u64) > (b.width as u64 * b.height as u64))
            {
                best = Some(Preview { offset: o, len: l, width: w, height: h, orientation: None });
            }
        }
        // IFD suivant de la chaîne principale (IFD1, IFD2… : vignette, données brutes).
        if depth == 0
            && let Some(next) = src.at(off + 2 + n as u64 * 12, 4).map(|b| rd32(&b) as u64)
            && next != 0
        {
            queue.push((next, 0));
        }
    }
    best.map(|b| Preview { orientation: orientation.or(Some(1)), ..b })
}

/// Contenu d'un aperçu (lecture bornée).
pub fn read_preview<R: Read + Seek>(r: &mut R, p: &Preview) -> Option<Vec<u8>> {
    if p.len > MAX_PREVIEW {
        return None;
    }
    r.seek(SeekFrom::Start(p.offset)).ok()?;
    let mut v = vec![0; usize::try_from(p.len).ok()?];
    r.read_exact(&mut v).ok()?;
    Some(v)
}

/// Lit jusqu'à `buf.len()` octets (moins en fin de fichier).
pub fn read_up_to<R: Read>(r: &mut R, buf: &mut [u8]) -> usize {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    n
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Cursor;

    /// Lecteur qui compte les octets réellement lus.
    pub struct Counting<R> {
        pub inner: R,
        pub read: usize,
    }
    impl<R: Read> Read for Counting<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.read += n;
            Ok(n)
        }
    }
    impl<R: Seek> Seek for Counting<R> {
        fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(p)
        }
    }

    /// TIFF minimal (petit-boutiste) : DateTimeOriginal dans un IFD EXIF.
    pub fn tiff_with_date(date: &str) -> Vec<u8> {
        let mut t = b"II*\0".to_vec();
        t.extend_from_slice(&8u32.to_le_bytes());
        // IFD0 : 1 entrée (pointeur EXIF) ; IFD EXIF à 26 : 1 entrée (date à 44).
        t.extend_from_slice(&1u16.to_le_bytes());
        t.extend_from_slice(&[0x69, 0x87, 4, 0, 1, 0, 0, 0]);
        t.extend_from_slice(&26u32.to_le_bytes());
        t.extend_from_slice(&0u32.to_le_bytes());
        t.extend_from_slice(&1u16.to_le_bytes());
        t.extend_from_slice(&[0x03, 0x90, 2, 0, 20, 0, 0, 0]);
        t.extend_from_slice(&44u32.to_le_bytes());
        t.extend_from_slice(&0u32.to_le_bytes());
        t.extend_from_slice(date.as_bytes());
        t.push(0);
        t
    }

    /// En-têtes d'un JPEG 8×8 classique (SOF0), sans EXIF.
    pub fn tiny_jpeg() -> Vec<u8> {
        image_bytes()
    }

    fn image_bytes() -> Vec<u8> {
        // SOI, DQT, SOF0 8×8 une composante, DHT minimaux, SOS, données, EOI :
        // la structure suffit ici (seuls les en-têtes sont lus).
        let mut v = vec![0xFF, 0xD8];
        v.extend_from_slice(&[0xFF, 0xDB, 0, 67, 0]);
        v.extend(std::iter::repeat_n(1u8, 64));
        v.extend_from_slice(&[0xFF, 0xC0, 0, 11, 8, 0, 8, 0, 8, 1, 1, 0x11, 0]);
        v.extend_from_slice(&[0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 63, 0]);
        v.extend(std::iter::repeat_n(0u8, 200));
        v.extend_from_slice(&[0xFF, 0xD9]);
        v
    }

    fn meta_date(buf: &[u8]) -> Option<String> {
        let mut c = Cursor::new(buf);
        let mut head = vec![0u8; HEAD];
        let n = read_up_to(&mut c, &mut head);
        let fmt = sniff(&head[..n]);
        let mut src = Src::new(&mut c, &head[..n]);
        let tiff = exif_tiff(&mut src, fmt)?;
        let ex = exif::Reader::new().read_raw(tiff).ok()?;
        Some(ex.get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY)?.display_value().to_string())
    }

    #[test]
    fn exif_from_every_container() {
        let tiff = tiff_with_date("2023:05:06 07:08:09");
        // JPEG : APP0, puis APP1 Exif.
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
        jpeg.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        jpeg.extend_from_slice(&[0xFF, 0xE1]);
        jpeg.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
        jpeg.extend_from_slice(b"Exif\0\0");
        jpeg.extend_from_slice(&tiff);
        jpeg.extend_from_slice(&tiny_jpeg()[2..]);
        assert!(meta_date(&jpeg).unwrap().contains("2023-05-06 07:08:09"));

        // PNG : IHDR, eXIf, IDAT, IEND.
        let chunk = |t: &[u8], d: &[u8]| {
            let mut c = (d.len() as u32).to_be_bytes().to_vec();
            c.extend_from_slice(t);
            c.extend_from_slice(d);
            c.extend_from_slice(&[0; 4]);
            c
        };
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(chunk(b"IHDR", &[0, 0, 4, 0, 0, 0, 3, 0, 8, 2, 0, 0, 0]));
        png.extend(chunk(b"eXIf", &tiff));
        png.extend(chunk(b"IDAT", &[0; 100]));
        png.extend(chunk(b"IEND", &[]));
        assert!(meta_date(&png).unwrap().contains("2023-05-06"));

        // WebP étendu : VP8X (drapeau EXIF), image, puis EXIF à la fin.
        let riff = |t: &[u8], d: &[u8]| {
            let mut c = t.to_vec();
            c.extend_from_slice(&(d.len() as u32).to_le_bytes());
            c.extend_from_slice(d);
            if d.len() % 2 == 1 {
                c.push(0);
            }
            c
        };
        let mut body = b"WEBP".to_vec();
        body.extend(riff(b"VP8X", &[0x08, 0, 0, 0, 99, 0, 0, 49, 0, 0]));
        body.extend(riff(b"VP8 ", &[0; 301]));
        body.extend(riff(b"EXIF", &tiff));
        let mut webp = b"RIFF".to_vec();
        webp.extend_from_slice(&(body.len() as u32).to_le_bytes());
        webp.extend(body);
        assert!(meta_date(&webp).unwrap().contains("2023-05-06"));

        // TIFF : le fichier est lui-même le bloc EXIF.
        assert!(meta_date(&tiff).unwrap().contains("2023-05-06"));
    }

    /// Le défaut corrigé : un gros fichier sans EXIF n'est plus lu en entier.
    #[test]
    fn big_files_without_exif_are_not_read() {
        // JPEG de 20 Mo sans EXIF (données d'image après SOS).
        let mut jpeg = tiny_jpeg();
        jpeg.truncate(jpeg.len() - 2);
        jpeg.extend(std::iter::repeat_n(0x55u8, 20 << 20));
        jpeg.extend_from_slice(&[0xFF, 0xD9]);
        // PNG de 20 Mo : des milliers de blocs IDAT, aucun eXIf.
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&[0, 0, 15, 192, 0, 0, 11, 208, 8, 2, 0, 0, 0, 0, 0, 0, 0]);
        for _ in 0..2560 {
            png.extend_from_slice(&8192u32.to_be_bytes());
            png.extend_from_slice(b"IDAT");
            png.extend(std::iter::repeat_n(0u8, 8192 + 4));
        }
        for buf in [jpeg, png] {
            let mut c = Counting { inner: Cursor::new(&buf[..]), read: 0 };
            let mut head = vec![0u8; HEAD];
            let n = read_up_to(&mut c, &mut head);
            let fmt = sniff(&head[..n]);
            let mut src = Src::new(&mut c, &head[..n]);
            assert!(exif_tiff(&mut src, fmt).is_none());
            let _ = dims(&mut src, fmt);
            assert!(c.read <= HEAD, "{fmt:?} : {} octets lus", c.read);
        }
    }

    #[test]
    fn dims_from_headers() {
        let jpeg = tiny_jpeg();
        let mut c = Cursor::new(&jpeg[..]);
        let mut src = Src::new(&mut c, &jpeg[..]);
        assert_eq!(dims(&mut src, Format::Jpeg), Some((8, 8)));
        let gif = b"GIF89a\x40\x01\xf0\x00rest";
        let mut c = Cursor::new(&gif[..]);
        let mut src = Src::new(&mut c, &gif[..]);
        assert_eq!(dims(&mut src, sniff(gif)), Some((320, 240)));
    }

    /// RAW de type DNG : IFD0 (orientation, vignette non compressée, sous-IFD)
    /// → aperçu JPEG classique (SOF0) et données brutes en JPEG sans perte
    /// (SOF3), plus grandes : c'est l'aperçu qui doit être choisi.
    pub fn fake_raw(preview: &[u8], orientation: u16) -> Vec<u8> {
        let mut lossless = image_bytes();
        lossless[2 + 4 + 1 + 64 + 1] = 0xC3; // SOF0 → SOF3
        lossless.splice(lossless.len() - 2..lossless.len() - 2, std::iter::repeat_n(0u8, preview.len() * 2));
        let entry = |t: u16, typ: u16, n: u32, v: u32| {
            let mut e = t.to_le_bytes().to_vec();
            e.extend_from_slice(&typ.to_le_bytes());
            e.extend_from_slice(&n.to_le_bytes());
            e.extend_from_slice(&v.to_le_bytes());
            e
        };
        // Positions : en-tête 8, IFD0 à 8 (4 entrées), sous-IFD A (aperçu), B (brut), données.
        let ifd_len = |n: usize| 2 + n * 12 + 4;
        let ifd0 = 8u32;
        let sub_list = ifd0 + ifd_len(4) as u32;
        let sub_a = sub_list + 8;
        let sub_b = sub_a + ifd_len(3) as u32;
        let data = sub_b + ifd_len(3) as u32;
        let (prev_at, raw_at) = (data, data + preview.len() as u32);
        let mut t = b"II*\0".to_vec();
        t.extend_from_slice(&ifd0.to_le_bytes());
        t.extend_from_slice(&4u16.to_le_bytes());
        t.extend(entry(0x00FE, 4, 1, 1));
        t.extend(entry(0x0103, 3, 1, 1));
        t.extend(entry(0x0112, 3, 1, orientation as u32));
        t.extend(entry(0x014A, 4, 2, sub_list));
        t.extend_from_slice(&0u32.to_le_bytes());
        t.extend_from_slice(&sub_a.to_le_bytes());
        t.extend_from_slice(&sub_b.to_le_bytes());
        for (at, len) in [(prev_at, preview.len()), (raw_at, lossless.len())] {
            t.extend_from_slice(&3u16.to_le_bytes());
            t.extend(entry(0x0103, 3, 1, 7));
            t.extend(entry(0x0111, 4, 1, at));
            t.extend(entry(0x0117, 4, 1, len as u32));
            t.extend_from_slice(&0u32.to_le_bytes());
        }
        assert_eq!(t.len() as u32, data);
        t.extend_from_slice(preview);
        t.extend_from_slice(&lossless);
        t
    }

    #[test]
    fn raw_preview_skips_lossless_raw_data() {
        let preview = tiny_jpeg();
        let raw = fake_raw(&preview, 6);
        let mut c = Cursor::new(&raw[..]);
        let mut src = Src::new(&mut c, &raw[..64]);
        let p = raw_preview(&mut src, sniff(&raw)).expect("aperçu");
        assert_eq!((p.width, p.height, p.orientation), (8, 8, Some(6)));
        assert_eq!(read_preview(&mut c, &p).unwrap(), preview);
    }

    #[test]
    fn hostile_input_never_panics() {
        let preview = tiny_jpeg();
        let raw = fake_raw(&preview, 6);
        let tiff = tiff_with_date("2023:05:06 07:08:09");
        for base in [raw, tiff, tiny_jpeg()] {
            for cut in 0..base.len() {
                for corrupt in [None, Some(0x00u8), Some(0xFF)] {
                    let mut b = base[..cut].to_vec();
                    if let (Some(v), Some(last)) = (corrupt, b.last_mut()) {
                        *last = v;
                    }
                    let mut c = Cursor::new(&b[..]);
                    let fmt = sniff(&b);
                    let mut src = Src::new(&mut c, &b[..b.len().min(16)]);
                    let _ = exif_tiff(&mut src, fmt);
                    let _ = dims(&mut src, fmt);
                    let _ = raw_preview(&mut src, Format::Tiff);
                    let _ = raw_preview(&mut src, Format::Raf);
                }
            }
        }
    }
}
