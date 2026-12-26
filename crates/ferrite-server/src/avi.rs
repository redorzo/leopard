//! Première image d'une vidéo AVI, extraite sans ffmpeg : celles des appareils
//! photo compacts des années 2000 (Motion JPEG), DivX/Xvid (MPEG-4) et H.264.

use crate::codecs::{Codec, Coded};
use std::io::{Read, Seek, SeekFrom};

/// En-têtes (`hdrl`) : quelques Ko en pratique.
const MAX_HEADER: u32 = 1 << 20;
/// Une image Motion JPEG ou MPEG-4 pèse au plus quelques centaines de Ko.
const MAX_FRAME: u32 = 32 << 20;
/// Morceaux examinés avant d'abandonner (son entrelacé, index…).
const MAX_CHUNKS: usize = 4096;

pub fn looks_like_avi(head: &[u8]) -> bool {
    head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"AVI "
}

/// Codec, largeur et hauteur de la première piste vidéo, et son numéro.
struct Video {
    codec: Codec,
    width: u32,
    height: u32,
    stream: usize,
}

/// Première image de la première piste vidéo, si son codec est connu.
pub fn first_frame<R: Read + Seek>(r: &mut R) -> Option<Coded> {
    let len = r.seek(SeekFrom::End(0)).ok()?;
    let mut pos = 12u64;
    let mut video = None;
    for _ in 0..MAX_CHUNKS {
        let (id, size) = chunk_at(r, pos, len)?;
        if &id == b"LIST" {
            let mut kind = [0u8; 4];
            r.read_exact(&mut kind).ok()?;
            match &kind {
                b"hdrl" => {
                    if size > MAX_HEADER {
                        return None;
                    }
                    let mut h = vec![0u8; size.checked_sub(4)? as usize];
                    r.read_exact(&mut h).ok()?;
                    video = Some(parse_header(&h)?);
                }
                b"movi" => return movi(r, pos + 12, pos + 8 + u64::from(size), &video?),
                _ => {}
            }
        }
        pos = pos.checked_add(8 + u64::from(size) + u64::from(size & 1))?;
    }
    None
}

/// En-tête de morceau RIFF à `pos` : (identifiant, taille), tête de lecture
/// juste après.
fn chunk_at<R: Read + Seek>(r: &mut R, pos: u64, len: u64) -> Option<([u8; 4], u32)> {
    if pos.checked_add(8)? > len {
        return None;
    }
    r.seek(SeekFrom::Start(pos)).ok()?;
    let mut h = [0u8; 8];
    r.read_exact(&mut h).ok()?;
    Some((h[..4].try_into().ok()?, u32::from_le_bytes(h[4..].try_into().ok()?)))
}

/// Listes `strl` : en-tête de flux (`strh`, type `vids`) et format (`strf`,
/// BITMAPINFOHEADER) de la première piste vidéo.
fn parse_header(h: &[u8]) -> Option<Video> {
    let mut stream = 0usize;
    for (id, body) in chunks(h) {
        if id != *b"LIST" || body.get(..4) != Some(b"strl") {
            continue;
        }
        let inner: Vec<_> = chunks(&body[4..]).collect();
        let strh = inner.iter().find(|(i, _)| i == b"strh").map(|(_, b)| *b);
        let strf = inner.iter().find(|(i, _)| i == b"strf").map(|(_, b)| *b);
        if let (Some(strh), Some(strf)) = (strh, strf)
            && strh.get(..4) == Some(b"vids")
        {
            let le32 = |b: &[u8], o: usize| -> Option<u32> { Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?)) };
            let width = le32(strf, 4)?;
            let height = (le32(strf, 8)? as i32).unsigned_abs();
            let fourcc: [u8; 4] = strf.get(16..20)?.try_into().ok()?;
            let handler: [u8; 4] = strh.get(4..8)?.try_into().ok()?;
            let codec = codec_of(&fourcc).or_else(|| codec_of(&handler))?;
            return Some(Video { codec, width, height, stream });
        }
        stream += 1;
    }
    None
}

fn codec_of(fourcc: &[u8; 4]) -> Option<Codec> {
    let mut up = *fourcc;
    up.make_ascii_uppercase();
    Some(match &up {
        b"MJPG" | b"AVRN" | b"LJPG" | b"JPGL" | b"DMB1" => Codec::Jpeg,
        b"XVID" | b"DIVX" | b"DX50" | b"FMP4" | b"MP4V" | b"3IV2" | b"M4S2" => Codec::Mpeg4,
        b"H264" | b"X264" | b"AVC1" | b"DAVC" => Codec::H264,
        b"HEVC" | b"H265" | b"X265" | b"HVC1" => Codec::Hevc,
        _ => return None,
    })
}

/// Morceaux RIFF d'un tampon : (identifiant, contenu).
fn chunks(mut d: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let id: [u8; 4] = d.get(..4)?.try_into().ok()?;
        let size = u32::from_le_bytes(d.get(4..8)?.try_into().ok()?) as usize;
        let body = d.get(8..8usize.checked_add(size)?)?;
        d = d.get((8 + size + (size & 1)).min(d.len())..)?;
        Some((id, body))
    })
}

/// Premier morceau d'image de la piste (`00dc`, `00db`…) dans `movi`, y
/// compris dans les sous-listes `rec `.
fn movi<R: Read + Seek>(r: &mut R, mut pos: u64, end: u64, v: &Video) -> Option<Coded> {
    let n = v.stream.to_string();
    let n = if n.len() == 1 { format!("0{n}") } else { n };
    for _ in 0..MAX_CHUNKS {
        if pos >= end {
            return None;
        }
        let (id, size) = chunk_at(r, pos, end)?;
        if &id == b"LIST" {
            pos += 12; // entre dans la liste `rec `
            continue;
        }
        if id[..2] == *n.as_bytes() && matches!(&id[2..], b"dc" | b"db") && size > 0 {
            if size > MAX_FRAME {
                return None;
            }
            let mut data = vec![0u8; size as usize];
            r.read_exact(&mut data).ok()?;
            return Some(Coded { codec: v.codec, data, width: v.width, height: v.height, bits: 8 });
        }
        pos = pos.checked_add(8 + u64::from(size) + u64::from(size & 1))?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn ck(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend_from_slice(&(body.len() as u32).to_le_bytes());
        v.extend_from_slice(body);
        if body.len() % 2 == 1 {
            v.push(0);
        }
        v
    }

    fn list(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        ck(b"LIST", &[&kind[..], body].concat())
    }

    /// AVI minimal : une piste son puis une piste MJPEG ; son entrelacé avant l'image.
    fn fake_avi(frame: &[u8]) -> Vec<u8> {
        let mut auds = b"auds".to_vec();
        auds.extend_from_slice(&[0u8; 52]);
        let mut vids = b"vidsMJPG".to_vec();
        vids.extend_from_slice(&[0u8; 48]);
        let mut bih = vec![0u8; 40];
        bih[4..8].copy_from_slice(&320u32.to_le_bytes());
        bih[8..12].copy_from_slice(&(-240i32).to_le_bytes());
        bih[16..20].copy_from_slice(b"MJPG");
        let hdrl = list(b"hdrl", &[ck(b"avih", &[0u8; 56]), list(b"strl", &[ck(b"strh", &auds), ck(b"strf", &[0u8; 18])].concat()), list(b"strl", &[ck(b"strh", &vids), ck(b"strf", &bih)].concat())].concat());
        let movi = list(b"movi", &[ck(b"00wb", &[1, 2, 3]), list(b"rec ", &[ck(b"01dc", &[]), ck(b"01dc", frame)].concat())].concat());
        let body = [&b"AVI "[..], &hdrl, &ck(b"JUNK", &[0u8; 7]), &movi].concat();
        ck(b"RIFF", &body)
    }

    #[test]
    fn finds_the_first_video_frame() {
        let avi = fake_avi(b"\xFF\xD8\xFFimage");
        assert!(looks_like_avi(&avi));
        let f = first_frame(&mut Cursor::new(&avi)).unwrap();
        assert_eq!((f.codec, f.width, f.height), (Codec::Jpeg, 320, 240));
        assert_eq!(f.data, b"\xFF\xD8\xFFimage");
    }

    #[test]
    fn hostile_input_never_panics() {
        let avi = fake_avi(&[0xFF; 64]);
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..3000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let mut v = avi.clone();
            for k in 0..3 {
                let i = (seed >> (k * 16)) as usize % v.len();
                v[i] = (seed >> (k * 8)) as u8;
            }
            v.truncate(((seed >> 40) as usize % v.len()).max(12));
            let _ = first_frame(&mut Cursor::new(&v));
        }
    }
}
