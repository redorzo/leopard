//! Première image clé d'une vidéo MP4, MOV, M4V ou 3GP, extraite sans
//! ffmpeg : seules la table `moov` et l'image elle-même sont lues, où
//! qu'elles soient dans le fichier. Codecs : HEVC (iPhone), H.264, AV1, VP9,
//! ProRes, MPEG-4, MPEG-2, H.263 et Motion JPEG.

use crate::codecs::{Codec, Coded};
use crate::heif::{Cur, annexb, av1c_bits, hvcc_bits, nal_stream, nclx};
use std::io::{Read, Seek, SeekFrom};

/// Table `moov` : au-delà, fichier jugé anormal (2 h de vidéo en font ~5 Mo).
const MAX_MOOV: u64 = 64 << 20;
/// Une image clé 4K pèse quelques centaines de Ko.
const MAX_SAMPLE: u64 = 32 << 20;
const MAX_TOP_BOXES: usize = 1024;

/// Image clé prête à décoder.
pub struct Keyframe {
    pub pic: Coded,
    /// Rotation d'affichage (matrice de la piste), codée comme l'orientation EXIF.
    pub orientation: u16,
    /// Couleur déclarée (`colr`) : matrice H.273 et plage pleine.
    pub colour: Option<(u16, bool)>,
}

/// Le fichier commence-t-il comme un MP4 ou un MOV ?
pub fn looks_like_mp4(head: &[u8]) -> bool {
    head.len() >= 8 && matches!(&head[4..8], b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip")
}

/// Première image clé de la première piste vidéo dont le codec est connu.
pub fn keyframe<R: Read + Seek>(r: &mut R) -> Option<Keyframe> {
    let moov = top_box(r, b"moov")?;
    Cur::new(&moov).boxes()?.into_iter().filter(|(t, _)| t == b"trak").find_map(|(_, trak)| video_track(r, trak))
}

/// Contenu d'une boîte de premier niveau ; les autres (dont `mdat`, les
/// données) sont sautées sans être lues.
fn top_box<R: Read + Seek>(r: &mut R, want: &[u8; 4]) -> Option<Vec<u8>> {
    let len = r.seek(SeekFrom::End(0)).ok()?;
    let mut pos = 0u64;
    for _ in 0..MAX_TOP_BOXES {
        if pos.checked_add(8)? > len {
            return None;
        }
        r.seek(SeekFrom::Start(pos)).ok()?;
        let mut h = [0u8; 16];
        r.read_exact(&mut h[..8]).ok()?;
        let typ: [u8; 4] = h[4..8].try_into().ok()?;
        let (size, header) = match u32::from_be_bytes(h[..4].try_into().ok()?) {
            1 => {
                r.read_exact(&mut h[8..16]).ok()?;
                (u64::from_be_bytes(h[8..16].try_into().ok()?), 16)
            }
            0 => (len - pos, 8),
            s => (u64::from(s), 8),
        };
        if size < header {
            return None;
        }
        if &typ == want {
            let body = size - header;
            if body > MAX_MOOV {
                return None;
            }
            let mut v = vec![0; usize::try_from(body).ok()?];
            r.read_exact(&mut v).ok()?;
            return Some(v);
        }
        pos = pos.checked_add(size)?;
    }
    None
}

fn child<'a>(data: &'a [u8], want: &[u8; 4]) -> Option<&'a [u8]> {
    Cur::new(data).boxes()?.into_iter().find(|(t, _)| t == want).map(|(_, d)| d)
}

fn video_track<R: Read + Seek>(r: &mut R, trak: &[u8]) -> Option<Keyframe> {
    let mdia = child(trak, b"mdia")?;
    // hdlr : version et drapeaux (4), pre_defined (4), type de piste (4).
    if child(mdia, b"hdlr")?.get(8..12)? != b"vide" {
        return None;
    }
    let stbl = child(child(mdia, b"minf")?, b"stbl")?;
    let stsd = child(stbl, b"stsd")?;
    // stsd : version et drapeaux, nombre d'entrées, puis la première entrée.
    let mut c = Cur::new(stsd);
    c.take(8)?;
    let size = c.u32()? as usize;
    let fourcc: [u8; 4] = c.take(4)?.try_into().ok()?;
    let entry = stsd.get(16..8usize.checked_add(size)?)?;
    // VisualSampleEntry : 24 octets, largeur, hauteur, 50 octets, puis ses boîtes.
    let width = u32::from(u16::from_be_bytes(entry.get(24..26)?.try_into().ok()?));
    let height = u32::from(u16::from_be_bytes(entry.get(26..28)?.try_into().ok()?));
    let boxes = entry.get(78..).unwrap_or(&[]);
    let format = Format::of(&fourcc, boxes)?;
    let colour = child(boxes, b"colr").and_then(nclx);
    let (offset, len) = sample_location(stbl, first_sync_sample(child(stbl, b"stss"))?)?;
    if len == 0 || len > MAX_SAMPLE {
        return None;
    }
    r.seek(SeekFrom::Start(offset)).ok()?;
    let mut data = vec![0; usize::try_from(len).ok()?];
    r.read_exact(&mut data).ok()?;
    let orientation = child(trak, b"tkhd").and_then(rotation).unwrap_or(1);
    let (codec, bits) = (format.codec(), format.bits());
    Some(Keyframe { pic: Coded { codec, data: format.stream(data)?, width, height, bits }, orientation, colour })
}

/// Codec d'une piste et ce qu'il faut pour rendre une image autonome.
enum Format<'a> {
    /// HEVC : configuration `hvcC` (VPS/SPS/PPS, taille des longueurs).
    Hevc(&'a [u8]),
    /// H.264 : configuration `avcC` (SPS/PPS, taille des longueurs).
    H264(&'a [u8]),
    /// AV1 : configuration `av1C` (en-tête de séquence à placer devant).
    Av1(&'a [u8]),
    /// Données à placer devant l'image (en-têtes MPEG-4 de `esds`).
    Prefixed(Codec, &'a [u8]),
    Raw(Codec),
}

impl<'a> Format<'a> {
    fn of(fourcc: &[u8; 4], boxes: &'a [u8]) -> Option<Format<'a>> {
        Some(match fourcc {
            b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" => Format::Hevc(child(boxes, b"hvcC")?),
            b"avc1" | b"avc3" | b"dva1" | b"dvav" => Format::H264(child(boxes, b"avcC")?),
            b"av01" => Format::Av1(child(boxes, b"av1C")?),
            b"vp09" => Format::Raw(Codec::Vp9),
            b"apcn" | b"apch" | b"apcs" | b"apco" | b"ap4h" | b"ap4x" => Format::Raw(Codec::ProRes),
            b"s263" | b"h263" => Format::Raw(Codec::H263),
            b"jpeg" | b"mjpa" => Format::Raw(Codec::Jpeg),
            b"mp4v" => {
                let (oti, dsi) = esds(child(boxes, b"esds")?)?;
                match oti {
                    0x20 => Format::Prefixed(Codec::Mpeg4, dsi),
                    0x60..=0x65 => Format::Prefixed(Codec::Mpeg2, dsi),
                    0x6C => Format::Raw(Codec::Jpeg),
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    fn codec(&self) -> Codec {
        match self {
            Format::Hevc(_) => Codec::Hevc,
            Format::H264(_) => Codec::H264,
            Format::Av1(_) => Codec::Av1,
            Format::Prefixed(c, _) | Format::Raw(c) => *c,
        }
    }

    fn bits(&self) -> u8 {
        match self {
            Format::Hevc(c) => hvcc_bits(c),
            Format::Av1(c) => av1c_bits(c),
            _ => 8,
        }
    }

    /// Image telle que la stocke le conteneur → données autonomes.
    fn stream(&self, sample: Vec<u8>) -> Option<Vec<u8>> {
        match self {
            Format::Hevc(c) => annexb(c, &sample),
            Format::H264(c) => {
                let (params, length_size) = avc_parameter_sets(c)?;
                nal_stream(params, length_size, &sample)
            }
            Format::Av1(c) => Some([c.get(4..)?, &sample].concat()),
            Format::Prefixed(_, p) => Some([p, &sample[..]].concat()),
            Format::Raw(_) => Some(sample),
        }
    }
}

/// SPS et PPS de `avcC` en Annex B, et la taille des longueurs d'unités NAL.
fn avc_parameter_sets(avcc: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut c = Cur::new(avcc);
    c.take(4)?; // version, profil, compatibilité, niveau
    let length_size = usize::from(c.u8()? & 3) + 1;
    let mut out = Vec::new();
    // Nombre de SPS (5 bits), puis nombre de PPS (8 bits).
    for mask in [0x1F, 0xFF] {
        for _ in 0..(c.u8()? & mask) {
            let n = c.u16()?;
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(c.take(usize::from(n))?);
        }
    }
    Some((out, length_size))
}

/// Descripteur MPEG-4 : étiquette, longueur sur 1 à 4 octets de 7 bits.
fn descriptor(c: &mut Cur) -> Option<(u8, usize)> {
    let tag = c.u8()?;
    let mut len = 0usize;
    for _ in 0..4 {
        let b = c.u8()?;
        len = (len << 7) | usize::from(b & 0x7F);
        if b & 0x80 == 0 {
            return Some((tag, len));
        }
    }
    None
}

/// Boîte `esds` (MPEG-4 Systems) → (type d'objet, en-têtes du décodeur).
fn esds(d: &[u8]) -> Option<(u8, &[u8])> {
    let mut c = Cur::new(d);
    c.take(4)?; // version et drapeaux
    if descriptor(&mut c)?.0 != 3 {
        return None;
    }
    c.take(2)?; // ES_ID
    let flags = c.u8()?;
    if flags & 0x80 != 0 {
        c.take(2)?;
    }
    if flags & 0x40 != 0 {
        let n = c.u8()?;
        c.take(usize::from(n))?;
    }
    if flags & 0x20 != 0 {
        c.take(2)?;
    }
    if descriptor(&mut c)?.0 != 4 {
        return None;
    }
    let oti = c.u8()?;
    c.take(12)?; // type de flux, tampon, débits
    let dsi = match descriptor(&mut c) {
        Some((5, len)) => c.take(len)?,
        _ => &[],
    };
    Some((oti, dsi))
}

/// Première image clé (`stss`) ; sans cette table, toutes les images le sont.
fn first_sync_sample(stss: Option<&[u8]>) -> Option<u32> {
    let Some(d) = stss else { return Some(1) };
    let mut c = Cur::new(d);
    c.take(4)?;
    if c.u32()? == 0 {
        return None;
    }
    c.u32()
}

/// Position et taille de l'échantillon `sample` (numéroté à partir de 1).
fn sample_location(stbl: &[u8], sample: u32) -> Option<(u64, u64)> {
    let stsz = child(stbl, b"stsz")?;
    let mut c = Cur::new(stsz);
    c.take(4)?;
    let fixed = c.u32()?;
    let count = c.u32()?;
    if sample == 0 || sample > count {
        return None;
    }
    let sizes = stsz.get(12..)?;
    let size_of = |i: u32| -> Option<u64> {
        if fixed != 0 {
            return Some(u64::from(fixed));
        }
        let o = (i as usize).checked_sub(1)?.checked_mul(4)?;
        Some(u64::from(u32::from_be_bytes(sizes.get(o..o.checked_add(4)?)?.try_into().ok()?)))
    };
    // Positions des morceaux (chunks), sur 32 ou 64 bits.
    let (offsets, wide) = match (child(stbl, b"stco"), child(stbl, b"co64")) {
        (Some(d), _) => (d, false),
        (None, Some(d)) => (d, true),
        _ => return None,
    };
    let mut c = Cur::new(offsets);
    c.take(4)?;
    let chunks = c.u32()?;
    let chunk_offset = |k: u32| -> Option<u64> {
        let w = if wide { 8 } else { 4 };
        let o = 8usize.checked_add((k as usize).checked_sub(1)?.checked_mul(w)?)?;
        let b = offsets.get(o..o.checked_add(w)?)?;
        Some(if wide { u64::from_be_bytes(b.try_into().ok()?) } else { u64::from(u32::from_be_bytes(b.try_into().ok()?)) })
    };
    // stsc : plages (premier morceau, échantillons par morceau, description).
    let stsc = child(stbl, b"stsc")?;
    let mut c = Cur::new(stsc);
    c.take(4)?;
    let n = c.u32()? as usize;
    let mut runs = Vec::with_capacity(n.min(4096));
    for _ in 0..n {
        let (first_chunk, per_chunk) = (c.u32()?, c.u32()?);
        c.u32()?;
        runs.push((first_chunk, per_chunk));
    }
    let mut first = 1u64; // premier échantillon de la plage courante
    for (j, &(fc, spc)) in runs.iter().enumerate() {
        let next = runs.get(j + 1).map_or(u64::from(chunks) + 1, |r| u64::from(r.0));
        if fc == 0 || spc == 0 || next < u64::from(fc) {
            return None;
        }
        let span = (next - u64::from(fc)) * u64::from(spc);
        if u64::from(sample) < first + span {
            let k = u64::from(fc) + (u64::from(sample) - first) / u64::from(spc);
            let first_in_chunk = first + (k - u64::from(fc)) * u64::from(spc);
            let mut off = chunk_offset(u32::try_from(k).ok()?)?;
            for i in first_in_chunk..u64::from(sample) {
                off = off.checked_add(size_of(i as u32)?)?;
            }
            return Some((off, size_of(sample)?));
        }
        first += span;
    }
    None
}

/// Rotation d'affichage de la matrice de `tkhd`, en orientation EXIF
/// (vidéo filmée en portrait : quart de tour horaire, 6).
fn rotation(tkhd: &[u8]) -> Option<u16> {
    let m = if *tkhd.first()? == 1 { 52 } else { 40 };
    let rd = |i: usize| -> Option<i32> { Some(i32::from_be_bytes(tkhd.get(m + i * 4..m + i * 4 + 4)?.try_into().ok()?)) };
    // 1,0 en virgule fixe 16.16.
    const ONE: i32 = 0x0001_0000;
    const MINUS: i32 = -0x0001_0000;
    Some(match (rd(0)?, rd(1)?, rd(3)?, rd(4)?) {
        (0, ONE, MINUS, 0) => 6,
        (MINUS, 0, 0, MINUS) => 3,
        (0, MINUS, ONE, 0) => 8,
        _ => 1,
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Cursor;

    fn bx(typ: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(typ);
        v.extend_from_slice(body);
        v
    }

    fn full(typ: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; 4];
        b.extend_from_slice(body);
        bx(typ, &b)
    }

    fn be(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_be_bytes()).collect()
    }

    /// MOV minimal : `frames` images (la 2e est la seule image clé), deux
    /// morceaux, matrice de rotation `matrix` (a, b, c, d en 16.16).
    pub fn fake_mov(hvcc: &[u8], key: &[u8], w: u16, h: u16, matrix: [i32; 4]) -> Vec<u8> {
        let junk = vec![0xAAu8; 37];
        let samples: [&[u8]; 3] = [&junk, key, &junk];
        let ftyp = bx(b"ftyp", b"qt  \0\0\0\0qt  ");
        let mut mdat_body = Vec::new();
        for s in samples {
            mdat_body.extend_from_slice(s);
        }
        let mdat = bx(b"mdat", &mdat_body);
        let data_start = (ftyp.len() + 8) as u32;
        // tkhd version 0 : la matrice commence à l'octet 40.
        let mut tkhd = vec![0u8; 40];
        let [a, b, c, d] = matrix;
        for v in [a, b, 0, c, d, 0, 0, 0, 0x4000_0000] {
            tkhd.extend_from_slice(&v.to_be_bytes());
        }
        tkhd.extend(be(&[(w as u32) << 16, (h as u32) << 16]));
        let mut entry = vec![0u8; 24];
        entry.extend_from_slice(&w.to_be_bytes());
        entry.extend_from_slice(&h.to_be_bytes());
        entry.extend_from_slice(&[0u8; 50]);
        entry.extend(bx(b"hvcC", hvcc));
        // Fin de liste QuickTime (4 octets nuls), comme dans les MOV d'Apple.
        entry.extend_from_slice(&[0; 4]);
        let mut stsd = be(&[1]);
        stsd.extend(bx(b"hvc1", &entry));
        // Morceau 1 : images 1 et 2 ; morceau 2 : image 3.
        let stbl = [
            full(b"stsd", &stsd),
            full(b"stss", &be(&[1, 2])),
            full(b"stsz", &be(&[0, 3, samples[0].len() as u32, samples[1].len() as u32, samples[2].len() as u32])),
            full(b"stsc", &be(&[2, 1, 2, 1, 2, 1, 1])),
            full(b"stco", &be(&[2, data_start, data_start + (samples[0].len() + samples[1].len()) as u32])),
        ]
        .concat();
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(b"vide");
        hdlr.extend_from_slice(&[0u8; 12]);
        let mdia = [full(b"hdlr", &hdlr), bx(b"minf", &bx(b"stbl", &stbl))].concat();
        // Une piste son avant la vidéo : ignorée.
        let mut shdlr = vec![0u8; 4];
        shdlr.extend_from_slice(b"soun");
        shdlr.extend_from_slice(&[0u8; 12]);
        let sound = bx(b"trak", &bx(b"mdia", &full(b"hdlr", &shdlr)));
        let video = bx(b"trak", &[full(b"tkhd", &tkhd[4..]), bx(b"mdia", &mdia)].concat());
        let moov = bx(b"moov", &[sound, video].concat());
        // `moov` en fin de fichier, comme beaucoup d'appareils.
        [ftyp, mdat, moov].concat()
    }

    /// hvcC minimal : en-tête de 22 octets (longueurs sur 4 octets), un VPS factice.
    fn fake_hvcc() -> Vec<u8> {
        let mut v = vec![0u8; 22];
        v[21] = 3;
        v.extend_from_slice(&[1, 32, 0, 1, 0, 2, 0x40, 0x01]);
        v
    }

    #[test]
    fn finds_the_keyframe_and_the_rotation() {
        let hvcc = fake_hvcc();
        let key = be(&[3]).into_iter().chain([0x26, 0x01, 0xAF]).collect::<Vec<u8>>();
        let mov = fake_mov(&hvcc, &key, 640, 360, [0, 0x10000, -0x10000, 0]);
        let k = keyframe(&mut Cursor::new(&mov)).unwrap();
        assert_eq!((k.pic.codec, k.pic.width, k.pic.height, k.orientation), (Codec::Hevc, 640, 360, 6));
        assert_eq!(k.pic.data, [0, 0, 0, 1, 0x40, 0x01, 0, 0, 0, 1, 0x26, 0x01, 0xAF]);
        let k = keyframe(&mut Cursor::new(fake_mov(&hvcc, &key, 640, 360, [0x10000, 0, 0, 0x10000]))).unwrap();
        assert_eq!(k.orientation, 1);
        assert!(looks_like_mp4(&mov));
    }

    #[test]
    fn hostile_input_never_panics() {
        let hvcc = fake_hvcc();
        let mov = fake_mov(&hvcc, &[0, 0, 0, 1, 0x26], 64, 64, [0x10000, 0, 0, 0x10000]);
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        for _ in 0..2000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let mut v = mov.clone();
            for k in 0..3 {
                let i = (seed >> (k * 16)) as usize % v.len();
                v[i] = (seed >> (k * 8)) as u8;
            }
            v.truncate(((seed >> 40) as usize % v.len()).max(8));
            let _ = keyframe(&mut Cursor::new(&v));
        }
    }
}
