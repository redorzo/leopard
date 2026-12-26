//! Miniatures décodées en Rust, dans un processus assistant.
//!
//! Le serveur se relance lui-même (`ferrite-server __miniature TAILLE SORTIE`,
//! fichier source sur le descripteur 3). Mesuré sur un NAS : ~1 ms de
//! lancement, contre 15 ms pour ImageMagick et 75 ms pour ffmpeg, puis un
//! décodage bien plus rapide : JPEG réduit dès le décodage (1/2, 1/4, 1/8),
//! bandes TIFF et tuiles HEIC décodées en parallèle, HEVC (photos et vidéos
//! d'iPhone) décodé par libde265 si elle est installée.
//!
//! Le processus à part garde l'isolation des outils externes : un fichier
//! piégé ne peut ni faire planter le serveur ni épuiser sa mémoire (mémoire,
//! temps processeur et taille de sortie bornés). Les décodeurs sont en Rust,
//! sauf libde265. Cas non gérés (vidéos H.264 et autres, AVIF, JPEG CMJN…) :
//! le serveur se rabat sur ImageMagick, ffmpeg ou les outils d'Apple.

use crate::codecs::{self, Codec, Coded};
use crate::heif::{Heif, Transform};
use crate::imgmeta::{self, Format, Src};
use anyhow::{Context, Result, bail, ensure};
use fast_image_resize as fr;
use std::io::{Cursor, Read, Seek, SeekFrom};

/// Premier argument qui lance l'assistant au lieu du serveur.
pub const HELPER_ARG: &str = "__miniature";

/// Au-delà, ImageMagick prend le relais (avec ses propres bornes).
const MAX_PIXELS: u64 = 100_000_000;
/// Fichiers lus entièrement en mémoire (JPEG, PNG, GIF, WebP, TIFF).
const MAX_INPUT: u64 = 256 << 20;
const QUALITY: u8 = 82;

/// Image RGB 8 bits entrelacée.
pub(crate) struct Rgb {
    pub(crate) w: u32,
    pub(crate) h: u32,
    pub(crate) px: Vec<u8>,
}

/// Opérations d'affichage à appliquer dans l'ordre, codées comme l'orientation
/// EXIF (1 : rien, 2 : miroir, 3 : demi-tour, 6 : quart de tour horaire…).
type Ops = Vec<u16>;

/// Miniature JPEG de l'image lue dans `r` : côté le plus long ≤ `max` (jamais
/// agrandie), tournée pour l'affichage, sans métadonnées.
pub fn render<R: Read + Seek>(r: &mut R, max: u32) -> Result<Vec<u8>> {
    ensure!((16..=4096).contains(&max), "taille demandée invalide");
    let mut head = vec![0u8; imgmeta::HEAD];
    r.seek(SeekFrom::Start(0))?;
    let n = imgmeta::read_up_to(r, &mut head);
    head.truncate(n);
    let fmt = imgmeta::sniff(&head);
    let (img, ops) = match fmt {
        Format::Heif => heic(r, max)?,
        Format::Jpeg => {
            let data = read_all(r)?;
            (jpeg(&data, max)?, orientation(&data, fmt))
        }
        Format::Png => {
            let data = read_all(r)?;
            (png(&data)?, orientation(&data, fmt))
        }
        Format::Webp => {
            let data = read_all(r)?;
            (webp(&data)?, orientation(&data, fmt))
        }
        Format::Gif => (gif(&read_all(r)?)?, vec![]),
        Format::Tiff | Format::Raf => raw_or_tiff(r, &head, fmt, max)?,
        // Vidéos : la première image clé. Autres conteneurs (MKV, MTS…) : ffmpeg.
        Format::Unknown if crate::mp4::looks_like_mp4(&head) => {
            let k = crate::mp4::keyframe(r).context("aucune image clé lisible")?;
            (video(&k.pic, k.colour, max)?, vec![k.orientation])
        }
        Format::Unknown if crate::avi::looks_like_avi(&head) => {
            let pic = crate::avi::first_frame(r).context("aucune image lisible")?;
            (video(&pic, None, max)?, vec![])
        }
        Format::Unknown => bail!("format non pris en charge"),
    };
    encode(&orient(resize(img, max)?, &ops))
}

/// RAW : le plus grand aperçu JPEG intégré. TIFF : l'image elle-même, sauf si
/// un aperçu assez grand existe déjà.
fn raw_or_tiff<R: Read + Seek>(r: &mut R, head: &[u8], fmt: Format, max: u32) -> Result<(Rgb, Ops)> {
    let p = imgmeta::raw_preview(&mut Src::new(r, head), fmt);
    let big = p.is_some_and(|p| p.width.max(p.height) as f64 >= max as f64 * 0.8);
    if fmt == Format::Tiff && !big {
        let data = read_all(r)?;
        match tiff(&data) {
            Ok(img) => return Ok((img, orientation(&data, fmt))),
            Err(e) if p.is_none() => return Err(e),
            Err(_) => {}
        }
    }
    let p = p.context("aucun aperçu intégré")?;
    let data = imgmeta::read_preview(r, &p).context("aperçu illisible")?;
    // Orientation du RAW, sinon celle portée par l'aperçu (RAF).
    let ops = match p.orientation {
        Some(o) => vec![o],
        None => orientation(&data, Format::Jpeg),
    };
    Ok((jpeg(&data, max)?, ops))
}

/// Image clé d'une vidéo → RGB. Motion JPEG : décodeur JPEG (réduit dès le
/// décodage) ; autres codecs : libavcodec ou libde265.
fn video(pic: &Coded, colour: Option<(u16, bool)>, max: u32) -> Result<Rgb> {
    if pic.codec == Codec::Jpeg
        && let Ok(img) = jpeg(&pic.data, max)
    {
        return Ok(img);
    }
    // Vidéo : plage réduite (16–235) par défaut, comme ffmpeg.
    codecs::picture(pic, colour.unwrap_or((2, false)))
}

/// HEIC (HEVC) et AVIF (AV1).
fn heic<R: Read + Seek>(r: &mut R, max: u32) -> Result<(Rgb, Ops)> {
    let h = Heif::parse(r).context("table HEIF illisible")?;
    // Transparence (surtout AVIF) : ImageMagick sait la poser sur fond blanc.
    ensure!(!h.has_alpha(), "image transparente");
    // Petite taille : la vignette intégrée (320 × 240 sur iPhone) suffit si
    // elle est assez grande, à 20 % près ; on ne lit alors que quelques Ko.
    if let Some(t) = h.thumbnail(r)
        && t.pic.width.max(t.pic.height) as f64 >= max as f64 * 0.8
    {
        // Photos : plage pleine par défaut, comme libheif.
        return Ok((codecs::picture(&t.pic, t.colour.unwrap_or((6, true)))?, heif_ops(&t.transforms)));
    }
    // Sinon l'image complète : tuiles décodées en parallèle.
    let p = h.primary(r).context("image principale illisible")?;
    Ok((codecs::grid(&p, p.colour.unwrap_or((6, true)))?, heif_ops(&p.transforms)))
}

fn heif_ops(transforms: &[Transform]) -> Ops {
    transforms
        .iter()
        .map(|tr| match tr {
            Transform::Rotate(1) => 8,
            Transform::Rotate(2) => 3,
            Transform::Rotate(3) => 6,
            Transform::Rotate(_) => 1,
            Transform::MirrorHorizontal => 2,
            Transform::MirrorVertical => 4,
        })
        .collect()
}

fn read_all<R: Read + Seek>(r: &mut R) -> Result<Vec<u8>> {
    let len = r.seek(SeekFrom::End(0))?;
    ensure!(len <= MAX_INPUT, "fichier trop gros pour l'assistant");
    r.seek(SeekFrom::Start(0))?;
    let mut v = Vec::with_capacity(len as usize);
    r.by_ref().take(MAX_INPUT).read_to_end(&mut v)?;
    Ok(v)
}

pub(crate) fn check_pixels(w: u32, h: u32) -> Result<()> {
    ensure!(w > 0 && h > 0, "image vide");
    ensure!(w as u64 * h as u64 <= MAX_PIXELS, "image trop grande ({w}×{h})");
    Ok(())
}

/// Orientation EXIF (1 à 8) portée par le fichier, s'il en a une.
fn orientation(data: &[u8], fmt: Format) -> Ops {
    let head = &data[..data.len().min(imgmeta::HEAD)];
    let mut cur = Cursor::new(data);
    let o = (|| {
        let tiff = imgmeta::exif_tiff(&mut Src::new(&mut cur, head), fmt)?;
        let ex = exif::Reader::new().continue_on_error(true).read_raw(tiff).or_else(|e| e.distill_partial_result(|_| {})).ok()?;
        let v = ex.get_field(exif::Tag::Orientation, exif::In::PRIMARY)?.value.get_uint(0)?;
        (1..=8).contains(&v).then_some(v as u16)
    })();
    o.into_iter().collect()
}

fn jpeg(data: &[u8], max: u32) -> Result<Rgb> {
    let mut d = jpeg_decoder::Decoder::new(Cursor::new(data));
    d.set_max_decoding_buffer_size((MAX_PIXELS * 3) as usize);
    d.read_info().context("JPEG illisible")?;
    let info = d.info().context("JPEG sans en-tête")?;
    check_pixels(info.width as u32, info.height as u32)?;
    // Décodage directement à la plus petite échelle (1/8, 1/4, 1/2) qui reste
    // au moins aussi grande que la miniature : la partie la plus coûteuse.
    let (tw, th) = fit(info.width as u32, info.height as u32, max);
    let (w, h) = d.scale(tw as u16, th as u16).context("JPEG : réduction impossible")?;
    let px = d.decode().context("JPEG illisible")?;
    let px = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => px,
        jpeg_decoder::PixelFormat::L8 => to_rgb(&px, 1),
        // CMJN (souvent inversé à la manière d'Adobe), 16 bits : rares, laissés
        // à ImageMagick qui les convertit correctement.
        f => bail!("JPEG {f:?} non géré"),
    };
    ensure!(px.len() == w as usize * h as usize * 3, "JPEG tronqué");
    Ok(Rgb { w: w as u32, h: h as u32, px })
}

fn png(data: &[u8]) -> Result<Rgb> {
    let limits = png::Limits { bytes: (MAX_PIXELS * 4) as usize };
    let mut dec = png::Decoder::new_with_limits(Cursor::new(data), limits);
    // Palette → RGB(A), 16 bits → 8 bits.
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut rd = dec.read_info().context("PNG illisible")?;
    let (w, h) = (rd.info().width, rd.info().height);
    check_pixels(w, h)?;
    let mut buf = vec![0; rd.output_buffer_size().context("PNG trop grand")?];
    let fi = rd.next_frame(&mut buf).context("PNG illisible")?;
    buf.truncate(fi.buffer_size());
    let ch = match fi.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => bail!("PNG à palette non développée"),
    };
    ensure!(buf.len() == w as usize * h as usize * ch, "PNG tronqué");
    let px = if ch == 3 { buf } else { to_rgb(&buf, ch) };
    Ok(Rgb { w, h, px })
}

/// Première image d'un GIF (animé ou non), transparence sur fond blanc.
fn gif(data: &[u8]) -> Result<Rgb> {
    let mut o = gif::DecodeOptions::new();
    o.set_color_output(gif::ColorOutput::RGBA);
    o.set_memory_limit(gif::MemoryLimit::Bytes(std::num::NonZeroU64::new(MAX_PIXELS * 4).unwrap()));
    let mut d = o.read_info(Cursor::new(data)).context("GIF illisible")?;
    let (w, h) = (d.width() as u32, d.height() as u32);
    check_pixels(w, h)?;
    let f = d.read_next_frame().context("GIF illisible")?.context("GIF vide")?;
    let mut px = vec![255u8; w as usize * h as usize * 3];
    let (fw, fh) = (f.width as usize, f.height as usize);
    ensure!(f.buffer.len() >= fw * fh * 4, "GIF tronqué");
    for y in 0..fh {
        let cy = y + f.top as usize;
        if cy >= h as usize {
            break;
        }
        for x in 0..fw {
            let cx = x + f.left as usize;
            if cx >= w as usize {
                break;
            }
            let s = &f.buffer[(y * fw + x) * 4..][..4];
            let o = (cy * w as usize + cx) * 3;
            for c in 0..3 {
                px[o + c] = over_white(s[c], s[3]);
            }
        }
    }
    Ok(Rgb { w, h, px })
}

fn webp(data: &[u8]) -> Result<Rgb> {
    let mut d = image_webp::WebPDecoder::new(Cursor::new(data)).context("WebP illisible")?;
    let (w, h) = d.dimensions();
    check_pixels(w, h)?;
    d.set_memory_limit((MAX_PIXELS * 4) as usize);
    let mut buf = vec![0; d.output_buffer_size().context("WebP trop grand")?];
    // Image animée : la première.
    d.read_image(&mut buf).context("WebP illisible")?;
    let px = if d.has_alpha() { to_rgb(&buf, 4) } else { buf };
    Ok(Rgb { w, h, px })
}

fn tiff(data: &[u8]) -> Result<Rgb> {
    use tiff::ColorType as C;
    use tiff::decoder::{ChunkType, Decoder, DecodingResult, Limits};
    let mut limits = Limits::default();
    limits.decoding_buffer_size = (MAX_PIXELS * 8) as usize;
    let open = || -> Result<Decoder<Cursor<&[u8]>>> { Ok(Decoder::new(Cursor::new(data)).context("TIFF illisible")?.with_limits(limits.clone())) };
    let mut d = open()?;
    let (w, h) = d.dimensions()?;
    check_pixels(w, h)?;
    let (ch, bits) = match d.colortype()? {
        C::Gray(b) => (1, b),
        C::GrayA(b) => (2, b),
        C::RGB(b) => (3, b),
        C::RGBA(b) => (4, b),
        c => bail!("TIFF {c:?} non géré"),
    };
    let samples = |r: DecodingResult| -> Result<Vec<u8>> {
        Ok(match r {
            DecodingResult::U8(v) if bits == 8 => v,
            DecodingResult::U16(v) if bits == 16 => v.iter().map(|x| (x >> 8) as u8).collect(),
            _ => bail!("TIFF {bits} bits non géré"),
        })
    };
    let row_bytes = w as usize * 3;
    let mut px = vec![0u8; row_bytes * h as usize];
    let planar = d.find_tag_unsigned::<u16>(tiff::tags::Tag::PlanarConfiguration)?.unwrap_or(1);
    let strips = if d.get_chunk_type() == ChunkType::Strip && planar == 1 { d.strip_count()? as usize } else { 0 };
    let rows_per_strip = d.chunk_dimensions().1 as usize;
    if strips < 2 || rows_per_strip == 0 || strips != (h as usize).div_ceil(rows_per_strip) {
        // Tuiles, plans séparés ou bande unique : d'un bloc.
        let buf = samples(d.read_image().context("TIFF illisible")?)?;
        let n = w as usize * h as usize * ch;
        ensure!(buf.len() >= n, "TIFF tronqué");
        to_rgb_into(&buf[..n], ch, &mut px);
        return Ok(Rgb { w, h, px });
    }
    // Bandes indépendantes (LZW, Deflate…) : décodées sur plusieurs fils,
    // chacun avec son décodeur, directement à leur place dans l'image.
    let threads = codecs::threads().min(strips);
    let mut parts: Vec<Vec<(u32, &mut [u8])>> = (0..threads).map(|_| Vec::new()).collect();
    for (i, out) in px.chunks_mut(rows_per_strip * row_bytes).enumerate() {
        parts[i % threads].push((i as u32, out));
    }
    std::thread::scope(|sc| -> Result<()> {
        let handles: Vec<_> = parts
            .into_iter()
            .map(|part| {
                sc.spawn(|| -> Result<()> {
                    let mut d = open()?;
                    for (i, out) in part {
                        let buf = samples(d.read_chunk(i).context("TIFF illisible")?)?;
                        let n = out.len() / 3 * ch;
                        ensure!(buf.len() >= n, "TIFF tronqué");
                        to_rgb_into(&buf[..n], ch, out);
                    }
                    Ok(())
                })
            })
            .collect();
        for t in handles {
            t.join().map_err(|_| anyhow::anyhow!("TIFF : décodage interrompu"))??;
        }
        Ok(())
    })?;
    Ok(Rgb { w, h, px })
}

/// Composante posée sur fond blanc selon son opacité.
fn over_white(c: u8, a: u8) -> u8 {
    ((c as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255) as u8
}

/// Gris, gris + alpha, RGBA → RGB (transparence sur fond blanc).
fn to_rgb(buf: &[u8], ch: usize) -> Vec<u8> {
    let mut out = vec![0u8; buf.len() / ch * 3];
    to_rgb_into(buf, ch, &mut out);
    out
}

/// Comme [`to_rgb`], dans `out` (exactement `buf.len() / ch * 3` octets).
fn to_rgb_into(buf: &[u8], ch: usize, out: &mut [u8]) {
    let dst = out.as_chunks_mut::<3>().0.iter_mut();
    match ch {
        1 => buf.iter().zip(dst).for_each(|(&g, o)| *o = [g, g, g]),
        2 => buf.as_chunks::<2>().0.iter().zip(dst).for_each(|(p, o)| *o = [over_white(p[0], p[1]); 3]),
        4 => buf.as_chunks::<4>().0.iter().zip(dst).for_each(|(p, o)| *o = [over_white(p[0], p[3]), over_white(p[1], p[3]), over_white(p[2], p[3])]),
        _ => out.copy_from_slice(&buf[..out.len()]),
    }
}

/// Dimensions une fois le côté le plus long ramené à `max` (jamais agrandi).
fn fit(w: u32, h: u32, max: u32) -> (u32, u32) {
    if w.max(h) <= max {
        return (w, h);
    }
    let scale = |a: u32, b: u32| ((a as u64 * max as u64 + b as u64 / 2) / b as u64).max(1) as u32;
    if w >= h { (max, scale(h, w)) } else { (scale(w, h), max) }
}

fn resize(img: Rgb, max: u32) -> Result<Rgb> {
    let (w, h) = fit(img.w, img.h, max);
    if (w, h) == (img.w, img.h) {
        return Ok(img);
    }
    let src = fr::images::ImageRef::new(img.w, img.h, &img.px, fr::PixelType::U8x3)?;
    let mut dst = fr::images::Image::new(w, h, fr::PixelType::U8x3);
    // Filtre bilinéaire étendu à l'échelle : chaque pixel source compte.
    let opts = fr::ResizeOptions::new().resize_alg(fr::ResizeAlg::Convolution(fr::FilterType::Bilinear));
    fr::Resizer::new().resize(&src, &mut dst, &opts)?;
    Ok(Rgb { w, h, px: dst.into_vec() })
}

/// Applique les opérations d'affichage (orientation EXIF) dans l'ordre.
fn orient(mut img: Rgb, ops: &[u16]) -> Rgb {
    for &o in ops {
        if !(2..=8).contains(&o) {
            continue;
        }
        let (w, h) = (img.w as usize, img.h as usize);
        let swap = o >= 5;
        let (dw, dh) = if swap { (h, w) } else { (w, h) };
        let mut px = vec![0u8; img.px.len()];
        for y in 0..dh {
            for x in 0..dw {
                // Pixel source affiché en (x, y).
                let (sx, sy) = match o {
                    2 => (w - 1 - x, y),
                    3 => (w - 1 - x, h - 1 - y),
                    4 => (x, h - 1 - y),
                    5 => (y, x),
                    6 => (y, h - 1 - x),
                    7 => (w - 1 - y, h - 1 - x),
                    _ => (w - 1 - y, x),
                };
                let (s, d) = ((sy * w + sx) * 3, (y * dw + x) * 3);
                px[d..d + 3].copy_from_slice(&img.px[s..s + 3]);
            }
        }
        img = Rgb { w: dw as u32, h: dh as u32, px };
    }
    img
}

fn encode(img: &Rgb) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(16 << 10);
    let mut e = jpeg_encoder::Encoder::new(&mut out, QUALITY);
    e.set_optimized_huffman_tables(true);
    e.encode(&img.px, img.w as u16, img.h as u16, jpeg_encoder::ColorType::Rgb)?;
    Ok(out)
}

/// libde265 (le décodeur HEVC qu'utilise libheif), chargée à l'exécution :
/// aucune dépendance de compilation, et absente = repli sur ffmpeg.
/// Point d'entrée de l'assistant (`ferrite-server __miniature TAILLE SORTIE`) ;
/// renvoie le code de sortie du processus.
pub fn helper_main(args: &[std::ffi::OsString]) -> i32 {
    limit_resources();
    match helper(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("miniature : {e:#}");
            1
        }
    }
}

fn helper(args: &[std::ffi::OsString]) -> Result<()> {
    use std::os::fd::FromRawFd;
    let [max, out] = args else { bail!("usage : ferrite-server {HELPER_ARG} TAILLE SORTIE (source sur le descripteur 3)") };
    let max: u32 = max.to_str().context("taille")?.parse().context("taille")?;
    // SAFETY : `fcntl` vérifie que le descripteur 3 est ouvert ; le serveur
    // l'a transmis pour nous seuls (tous ses autres descripteurs sont fermés à
    // l'exec), on peut donc en prendre possession.
    ensure!(unsafe { libc::fcntl(3, libc::F_GETFD) } >= 0, "aucun fichier sur le descripteur 3");
    let mut f = unsafe { std::fs::File::from_raw_fd(3) };
    let jpeg = render(&mut f, max)?;
    if let Err(e) = std::fs::write(out, &jpeg) {
        let _ = std::fs::remove_file(out);
        return Err(e).context("écriture de la miniature");
    }
    Ok(())
}

/// Bornes de l'assistant : mémoire, temps processeur, taille de sortie, pas de
/// fichier core ; sous Linux, aucun gain de privilège et arrêt avec le serveur.
fn limit_resources() {
    let lim = |v: u64| libc::rlimit { rlim_cur: v as libc::rlim_t, rlim_max: v as libc::rlim_t };
    // SAFETY : simples appels système ; un échec (macOS n'applique pas
    // RLIMIT_AS) laisse seulement la borne correspondante inactive.
    unsafe {
        libc::setrlimit(libc::RLIMIT_AS, &lim(2 << 30));
        libc::setrlimit(libc::RLIMIT_CPU, &lim(30));
        libc::setrlimit(libc::RLIMIT_FSIZE, &lim(32 << 20));
        libc::setrlimit(libc::RLIMIT_CORE, &lim(0));
        #[cfg(target_os = "linux")]
        {
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hevc_decoder() -> bool {
        let ok = codecs::available(Codec::Hevc);
        if !ok {
            eprintln!("ni libavcodec ni libde265 : test ignoré");
        }
        ok
    }

    /// w×h, quart haut-gauche rouge, le reste bleu.
    fn pattern(w: u32, h: u32) -> Vec<u8> {
        let mut px = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                px.extend_from_slice(if x < w / 2 && y < h / 2 { &[255, 0, 0] } else { &[0, 0, 255] });
            }
        }
        px
    }

    fn jpeg_of(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, 95).encode(&pattern(w, h), w as u16, h as u16, jpeg_encoder::ColorType::Rgb).unwrap();
        out
    }

    /// Ajoute un segment EXIF portant l'orientation `o` juste après SOI.
    fn with_orientation(jpeg: &[u8], o: u16) -> Vec<u8> {
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        tiff.extend(1u16.to_le_bytes());
        tiff.extend(0x0112u16.to_le_bytes());
        tiff.extend(3u16.to_le_bytes());
        tiff.extend(1u32.to_le_bytes());
        tiff.extend((o as u32).to_le_bytes());
        tiff.extend(0u32.to_le_bytes());
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(tiff);
        let mut out = jpeg[..2].to_vec();
        out.extend([0xFF, 0xE1]);
        out.extend(((app1.len() + 2) as u16).to_be_bytes());
        out.extend(app1);
        out.extend(&jpeg[2..]);
        out
    }

    /// Dimensions de la miniature et couleur près des coins haut-gauche et haut-droit.
    fn look(thumb: &[u8]) -> ((u32, u32), [u8; 3], [u8; 3]) {
        let mut d = jpeg_decoder::Decoder::new(Cursor::new(thumb));
        let px = d.decode().unwrap();
        let i = d.info().unwrap();
        let (w, h) = (i.width as usize, i.height as usize);
        let at = |x: usize, y: usize| {
            let o = (y * w + x) * 3;
            [px[o], px[o + 1], px[o + 2]]
        };
        ((w as u32, h as u32), at(5, 5), at(w - 6, 5))
    }

    fn red(c: [u8; 3]) -> bool {
        c[0] > 180 && c[1] < 90 && c[2] < 90
    }

    fn blue(c: [u8; 3]) -> bool {
        c[2] > 180 && c[0] < 90 && c[1] < 90
    }

    fn thumb(data: &[u8], max: u32) -> Result<Vec<u8>> {
        render(&mut Cursor::new(data), max)
    }

    #[test]
    fn jpeg_is_reduced_and_turned_upright() {
        let t = thumb(&jpeg_of(1600, 1200), 256).unwrap();
        let (dims, tl, tr) = look(&t);
        assert_eq!(dims, (256, 192));
        assert!(red(tl) && blue(tr), "{tl:?} {tr:?}");
        // Orientation 6 (prise de côté) : portrait, rouge en haut à droite.
        let t = thumb(&with_orientation(&jpeg_of(1600, 1200), 6), 256).unwrap();
        let (dims, tl, tr) = look(&t);
        assert_eq!(dims, (192, 256));
        assert!(blue(tl) && red(tr), "{tl:?} {tr:?}");
        // Plus petite que demandé : jamais agrandie.
        assert_eq!(look(&thumb(&jpeg_of(100, 60), 256).unwrap()).0, (100, 60));
    }

    #[test]
    fn every_orientation_matches_exif() {
        // Quart rouge en haut à gauche dans le fichier → coin où il s'affiche
        // (haut-gauche, haut-droit, bas-gauche, bas-droit).
        let landscape = (256, 128);
        let portrait = (128, 256);
        for (o, dims, corner) in [(1, landscape, 0), (2, landscape, 1), (3, landscape, 3), (4, landscape, 2), (5, portrait, 0), (6, portrait, 1), (7, portrait, 3), (8, portrait, 2)] {
            let t = thumb(&with_orientation(&jpeg_of(512, 256), o), 256).unwrap();
            let mut d = jpeg_decoder::Decoder::new(Cursor::new(&t));
            let px = d.decode().unwrap();
            let i = d.info().unwrap();
            let (w, h) = (i.width as usize, i.height as usize);
            assert_eq!((w as u32, h as u32), dims, "orientation {o}");
            let at = |x: usize, y: usize| {
                let p = (y * w + x) * 3;
                [px[p], px[p + 1], px[p + 2]]
            };
            let corners = [at(5, 5), at(w - 6, 5), at(5, h - 6), at(w - 6, h - 6)];
            for (k, c) in corners.iter().enumerate() {
                assert_eq!(red(*c), k == corner, "orientation {o}, coin {k} : {c:?}");
            }
        }
    }

    #[test]
    fn png_gif_webp_tiff() {
        let (w, h) = (600u32, 300u32);
        let rgb = pattern(w, h);
        let check = |name: &str, data: &[u8]| {
            let (dims, tl, tr) = look(&thumb(data, 256).unwrap());
            assert_eq!(dims, (256, 128), "{name}");
            assert!(red(tl) && blue(tr), "{name} : {tl:?} {tr:?}");
        };
        // PNG RGBA : transparence posée sur du blanc.
        let mut png_data = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png_data, w, h);
            e.set_color(png::ColorType::Rgba);
            let mut wr = e.write_header().unwrap();
            let mut rgba: Vec<u8> = rgb.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
            rgba[3] = 0;
            wr.write_image_data(&rgba).unwrap();
        }
        check("png", &png_data);
        let mut gif_data = Vec::new();
        {
            let mut e = gif::Encoder::new(&mut gif_data, w as u16, h as u16, &[]).unwrap();
            let f = gif::Frame::from_rgb(w as u16, h as u16, &rgb);
            e.write_frame(&f).unwrap();
        }
        check("gif", &gif_data);
        let mut webp_data = Vec::new();
        image_webp::WebPEncoder::new(&mut webp_data).encode(&rgb, w, h, image_webp::ColorType::Rgb8).unwrap();
        check("webp", &webp_data);
        let mut tiff_data = Cursor::new(Vec::new());
        tiff::encoder::TiffEncoder::new(&mut tiff_data).unwrap().write_image::<tiff::encoder::colortype::RGB8>(w, h, &rgb).unwrap();
        check("tiff", tiff_data.get_ref());
    }

    #[test]
    fn raw_uses_embedded_preview_with_raw_orientation() {
        let raw = imgmeta::tests::fake_raw(&jpeg_of(1024, 768), 6);
        let (dims, tl, tr) = look(&thumb(&raw, 256).unwrap());
        assert_eq!(dims, (192, 256));
        assert!(blue(tl) && red(tr), "{tl:?} {tr:?}");
    }

    #[test]
    fn heic_embedded_thumbnail_and_grid() {
        if !hevc_decoder() {
            return;
        }
        let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/iphone-like.heic")).unwrap();
        let (dims, _, tr) = look(&thumb(&data, 256).unwrap());
        assert_eq!(dims, (192, 256), "portrait");
        assert!(red(tr), "repère rouge en haut à droite : {tr:?}");
        // Trop grande pour la vignette : l'image complète (grille de tuiles),
        // même résultat qu'ImageMagick.
        let (dims, _, tr) = look(&thumb(&data, 1080).unwrap());
        assert_eq!(dims, (810, 1080), "portrait");
        assert!(red(tr), "repère rouge en haut à droite : {tr:?}");
    }

    #[test]
    fn iphone_video_keyframe_with_rotation() {
        if !hevc_decoder() {
            return;
        }
        // Vraie image HEVC (la vignette du HEIC de test) dans un MOV.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/iphone-like.heic");
        let mut f = std::fs::File::open(path).unwrap();
        let (hvcc, data, w, h) = Heif::parse(&mut f).unwrap().thumbnail_parts(&mut f).unwrap();
        assert_eq!((w, h), (320, 240));
        let upright = crate::mp4::tests::fake_mov(&hvcc, &data, w as u16, h as u16, [0x10000, 0, 0, 0x10000]);
        assert_eq!(look(&thumb(&upright, 256).unwrap()).0, (256, 192));
        // Filmée en portrait : quart de tour horaire.
        let portrait = crate::mp4::tests::fake_mov(&hvcc, &data, w as u16, h as u16, [0, 0x10000, -0x10000, 0]);
        let (ru, rp) = (thumb(&upright, 256).unwrap(), thumb(&portrait, 256).unwrap());
        let (dims, _, _) = look(&rp);
        assert_eq!(dims, (192, 256));
        // Le coin haut-gauche de la vidéo se retrouve en haut à droite.
        let (_, tl_upright, _) = look(&ru);
        let (_, _, tr_portrait) = look(&rp);
        assert!(tl_upright.iter().zip(tr_portrait).all(|(a, b)| a.abs_diff(b) < 40), "{tl_upright:?} {tr_portrait:?}");
    }

    /// Une petite vidéo par codec (et une photo AVIF) : 96 × 64, coin
    /// haut-gauche rouge, le reste bleu. Faites par tests/data/video/README.
    #[test]
    fn every_video_codec_and_avif() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/video/");
        let cases = [
            ("h264.mp4", Codec::H264, (96, 64)),
            // Encodées par macOS (avconvert), comme un iPhone : HEVC 10 bits.
            ("apple-hevc10.mov", Codec::Hevc, (96, 64)),
            ("apple-h264.mov", Codec::H264, (96, 64)),
            ("hevc10.mov", Codec::Hevc, (96, 64)),
            ("prores.mov", Codec::ProRes, (96, 64)),
            ("av1.mp4", Codec::Av1, (96, 64)),
            ("vp9.mp4", Codec::Vp9, (96, 64)),
            ("mpeg4.3gp", Codec::Mpeg4, (96, 64)),
            ("h263.3gp", Codec::H263, (128, 96)),
            ("xvid.avi", Codec::Mpeg4, (96, 64)),
            ("mjpeg.avi", Codec::Jpeg, (96, 64)),
            ("mjpeg.mov", Codec::Jpeg, (96, 64)),
            ("image.avif", Codec::Av1, (96, 64)),
        ];
        for (name, codec, dims) in cases {
            // Motion JPEG : décodeur JPEG intégré, sans bibliothèque.
            if codec != Codec::Jpeg && !codecs::available(codec) {
                eprintln!("{name} : pas de décodeur {codec:?}, ignoré");
                continue;
            }
            let data = std::fs::read(format!("{dir}{name}")).unwrap();
            let t = thumb(&data, 256).unwrap_or_else(|e| panic!("{name} : {e:#}"));
            let (d, tl, tr) = look(&t);
            assert_eq!(d, dims, "{name}");
            assert!(red(tl) && blue(tr), "{name} : {tl:?} {tr:?}");
        }
        // Couleurs déclarées BT.709 (`colr`), plage réduite : moitié gauche
        // magenta pur, moitié droite vert pur.
        if codecs::available(Codec::H264) {
            let t = thumb(&std::fs::read(format!("{dir}h264-bt709.mov")).unwrap(), 256).unwrap();
            let (_, left, right) = look(&t);
            assert!(left[0] > 245 && left[1] < 10 && left[2] > 245, "magenta : {left:?}");
            assert!(right[0] < 10 && right[1] > 245 && right[2] < 10, "vert : {right:?}");
        }
        // Matrice de rotation de la piste (quart de tour antihoraire, comme
        // l'affiche ffmpeg) : portrait, coin rouge en bas à gauche.
        if codecs::available(Codec::H264) {
            let t = thumb(&std::fs::read(format!("{dir}h264-portrait.mp4")).unwrap(), 256).unwrap();
            let (d, tl, _) = look(&t);
            assert_eq!(d, (64, 96));
            let mut dec = jpeg_decoder::Decoder::new(Cursor::new(&t));
            let px = dec.decode().unwrap();
            let o = (90 * 64 + 5) * 3;
            assert!(blue(tl) && red([px[o], px[o + 1], px[o + 2]]), "{tl:?} {:?}", &px[o..o + 3]);
        }
    }

    #[test]
    fn tiff_strips_are_decoded_in_parallel() {
        use tiff::encoder::{Compression, TiffEncoder, colortype};
        // 7 lignes par bande (la dernière plus courte), LZW, RGBA.
        let (w, h) = (300u32, 200u32);
        let rgba: Vec<u8> = pattern(w, h).as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
        let mut out = Cursor::new(Vec::new());
        let mut enc = TiffEncoder::new(&mut out).unwrap().with_compression(Compression::Lzw);
        let mut img = enc.new_image::<colortype::RGBA8>(w, h).unwrap();
        img.rows_per_strip(7).unwrap();
        img.write_data(&rgba).unwrap();
        let data = out.into_inner();
        let rgb = tiff(&data).unwrap();
        assert_eq!((rgb.w, rgb.h), (w, h));
        assert_eq!(rgb.px, pattern(w, h), "pixel pour pixel");
        let (dims, tl, tr) = look(&thumb(&data, 256).unwrap());
        assert_eq!(dims, (256, 171));
        assert!(red(tl) && blue(tr), "{tl:?} {tr:?}");
    }

    #[test]
    fn hostile_input_is_refused_without_panic() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let png_data = {
            let mut v = Vec::new();
            let mut e = png::Encoder::new(&mut v, 64, 64);
            e.set_color(png::ColorType::Rgb);
            e.write_header().unwrap().write_image_data(&pattern(64, 64)).unwrap();
            v
        };
        for base in [jpeg_of(64, 64), png_data] {
            for _ in 0..300 {
                let mut v = base.clone();
                let cut = (rnd() as usize % v.len()).max(1);
                v.truncate(cut);
                for _ in 0..4 {
                    let i = rnd() as usize % v.len();
                    v[i] = rnd() as u8;
                }
                let _ = thumb(&v, 256);
            }
        }
        // En-tête JPEG annonçant 60 000 × 60 000 : refusé avant toute allocation.
        let mut huge = jpeg_of(16, 16);
        let sof = huge.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        huge[sof + 5..sof + 9].copy_from_slice(&[0xEA, 0x60, 0xEA, 0x60]);
        assert!(format!("{:#}", thumb(&huge, 256).unwrap_err()).contains("trop grande"));
        assert!(thumb(b"pas une image", 256).is_err());
        assert!(thumb(&jpeg_of(64, 64), 0).is_err());
    }
}
