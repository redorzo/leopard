//! Décodeurs vidéo chargés à l'exécution, pour une seule image : tuile HEIC
//! ou AVIF, image clé d'une vidéo.
//!
//! - libavcodec (la bibliothèque de décodage de ffmpeg) : tous les codecs
//!   (HEVC, H.264, AV1, VP9, ProRes, MPEG-4…). Mesuré sur un NAS : elle
//!   décode l'image clé d'une vidéo 4K HEVC 10 bits d'iPhone en ~80 ms,
//!   contre ~555 ms pour libde265, mais se charge en ~22 ms.
//! - libde265 : se charge en ~1 ms. Gardée pour les petites images HEVC
//!   8 bits (vignettes intégrées aux HEIC), où ce temps de chargement compte.
//!
//! Les deux tournent dans le processus assistant des miniatures (voir
//! `thumb`) : un fichier piégé ne peut pas atteindre le serveur.

use crate::heif::Primary;
use crate::thumb::{Rgb, check_pixels};
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::OnceLock;

/// Au-delà, une image HEVC 8 bits passe par libavcodec plutôt que libde265.
const SMALL_PIXELS: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Hevc,
    H264,
    Av1,
    Vp9,
    ProRes,
    Mpeg4,
    Mpeg2,
    H263,
    Jpeg,
}

impl Codec {
    /// Décodeurs libavcodec, par ordre de préférence.
    fn av_names(self) -> &'static [&'static CStr] {
        match self {
            Codec::Hevc => &[c"hevc"],
            Codec::H264 => &[c"h264"],
            // Le décodeur AV1 interne de ffmpeg exige un décodeur matériel.
            Codec::Av1 => &[c"libdav1d", c"av1"],
            Codec::Vp9 => &[c"vp9", c"libvpx-vp9"],
            Codec::ProRes => &[c"prores"],
            Codec::Mpeg4 => &[c"mpeg4"],
            Codec::Mpeg2 => &[c"mpeg2video"],
            Codec::H263 => &[c"h263"],
            Codec::Jpeg => &[c"mjpeg"],
        }
    }
}

/// Image compressée, autonome : paramètres du flux (VPS/SPS/PPS, en-tête de
/// séquence…) suivis de l'image.
pub struct Coded {
    pub codec: Codec,
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Profondeur annoncée par le conteneur (8, 10, 12).
    pub bits: u8,
}

/// Fils de décodage pour une même image : assez pour qu'une photo ou une
/// vidéo ouverte s'affiche vite, sans accaparer une petite machine.
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8)
}

/// Une image → RGB 8 bits. `colour` : (matrice H.273, plage pleine) déclarés
/// par le conteneur, ou la valeur par défaut du type de fichier.
pub(crate) fn picture(p: &Coded, colour: (u16, bool)) -> Result<Rgb> {
    check_pixels(p.width, p.height)?;
    let big = u64::from(p.width) * u64::from(p.height) > SMALL_PIXELS;
    match backend(p.codec, big, p.bits)? {
        Backend::De265(d) => d.decode(&p.data, p.width, p.height, colour, if big { threads() } else { 1 }),
        Backend::Av(a) => a.open(p.codec, threads())?.picture(&p.data, p.width, p.height, colour),
    }
}

/// Image en tuiles (photos d'iPhone : 512 × 512) : tuiles décodées en
/// parallèle, posées sur la toile, recadrée à la taille finale.
pub(crate) fn grid(g: &Primary, colour: (u16, bool)) -> Result<Rgb> {
    ensure!(!g.tiles.is_empty() && g.columns > 0, "grille vide");
    check_pixels(g.width, g.height)?;
    let (tw, th) = (g.tile_width, g.tile_height);
    let big = u64::from(g.width) * u64::from(g.height) > SMALL_PIXELS;
    match backend(g.codec, big, g.bits)? {
        Backend::De265(d) => assemble(g, &|| Ok(Box::new(move |t: &[u8]| d.decode(t, tw, th, colour, 1)))),
        Backend::Av(a) => assemble(g, &|| {
            let mut dec = a.open(g.codec, 1)?;
            Ok(Box::new(move |t: &[u8]| dec.picture(t, tw, th, colour)))
        }),
    }
}

/// Un décodeur est-il disponible pour ce codec ? (tests : ignorés sinon)
#[cfg(test)]
pub(crate) fn available(codec: Codec) -> bool {
    match codec {
        Codec::Hevc => de265().is_some() || libav().is_some(),
        _ => libav().is_some_and(|a| a.open(codec, 1).is_ok()),
    }
}

enum Backend {
    De265(&'static De265),
    Av(&'static LibAv),
}

fn de265() -> Option<&'static De265> {
    static LIB: OnceLock<Option<De265>> = OnceLock::new();
    LIB.get_or_init(De265::load).as_ref()
}

fn libav() -> Option<&'static LibAv> {
    static LIB: OnceLock<Option<LibAv>> = OnceLock::new();
    LIB.get_or_init(LibAv::load).as_ref()
}

/// HEVC : libde265 pour les petites images 8 bits, libavcodec sinon (chacune
/// en secours de l'autre). `FERRITE_HEVC_DECODER` (`libde265` ou
/// `libavcodec`) force l'ordre, pour comparer. Autres codecs : libavcodec.
fn backend(codec: Codec, big: bool, bits: u8) -> Result<Backend> {
    if codec == Codec::Hevc {
        let de_first = match std::env::var("FERRITE_HEVC_DECODER").as_deref() {
            Ok("libde265") => true,
            Ok("libavcodec") => false,
            _ => !big && bits <= 8,
        };
        let (de, av) = (|| de265().map(Backend::De265), || libav().map(Backend::Av));
        let found = if de_first { de().or_else(av) } else { av().or_else(de) };
        return found.context("ni libavcodec ni libde265");
    }
    libav().map(Backend::Av).context("libavcodec absente")
}

type TileDecoder<'a> = Box<dyn FnMut(&[u8]) -> Result<Rgb> + 'a>;

/// Décode les tuiles sur plusieurs fils (un décodeur chacun, créé par
/// `make`) et les pose sur la toile.
fn assemble<'a>(g: &'a Primary, make: &(dyn Fn() -> Result<TileDecoder<'a>> + Sync)) -> Result<Rgb> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (w, h, cols) = (g.width as usize, g.height as usize, g.columns as usize);
    let (tw, th) = (g.tile_width as usize, g.tile_height as usize);
    let mut px = vec![0u8; w * h * 3];
    let mut place = |i: usize, t: &Rgb| {
        let (x0, y0) = ((i % cols) * tw, (i / cols) * th);
        if x0 >= w || y0 >= h {
            return;
        }
        let (cw, chh) = ((t.w as usize).min(w - x0), (t.h as usize).min(h - y0));
        for y in 0..chh {
            let s = y * t.w as usize * 3;
            let d = ((y0 + y) * w + x0) * 3;
            px[d..d + cw * 3].copy_from_slice(&t.px[s..s + cw * 3]);
        }
    };
    // Première tuile sur ce fil : initialise la bibliothèque avant les autres.
    place(0, &make()?(&g.tiles[0])?);
    let next = AtomicUsize::new(1);
    let (tx, rx) = std::sync::mpsc::channel::<(usize, Result<Rgb>)>();
    std::thread::scope(|sc| -> Result<()> {
        for _ in 0..threads().min(g.tiles.len() - 1) {
            let (tx, next) = (tx.clone(), &next);
            sc.spawn(move || {
                let mut dec = match make() {
                    Ok(d) => d,
                    Err(e) => return drop(tx.send((usize::MAX, Err(e)))),
                };
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= g.tiles.len() || tx.send((i, dec(&g.tiles[i]))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for (i, tile) in rx {
            place(i, &tile?);
        }
        Ok(())
    })?;
    Ok(Rgb { w: g.width, h: g.height, px })
}

/// Conversion YCbCr → RGB en virgule fixe 16 bits, pour une matrice et une
/// plage données.
pub(crate) struct Yuv {
    y0: i32,
    ky: i32,
    rv: i32,
    gu: i32,
    gv: i32,
    bu: i32,
}

impl Yuv {
    /// `matrix` : code H.273 (1 : BT.709, 9 ou 10 : BT.2020, sinon BT.601) ;
    /// `full` : plage pleine (0–255) ou réduite (16–235, vidéo).
    pub(crate) fn new((matrix, full): (u16, bool)) -> Yuv {
        let (kr, kb) = match matrix {
            1 => (0.2126, 0.0722),
            9 | 10 => (0.2627, 0.0593),
            _ => (0.299, 0.114),
        };
        let kg = 1.0 - kr - kb;
        let (ys, cs, y0) = if full { (1.0, 1.0, 0) } else { (255.0 / 219.0, 255.0 / 224.0, 16) };
        let fx = |v: f64| (v * 65_536.0).round() as i32;
        Yuv { y0, ky: fx(ys), rv: fx(2.0 * (1.0 - kr) * cs), gu: fx(2.0 * kb * (1.0 - kb) / kg * cs), gv: fx(2.0 * kr * (1.0 - kr) / kg * cs), bu: fx(2.0 * (1.0 - kb) * cs) }
    }

    pub(crate) fn luma(&self, l: u8) -> u8 {
        ((((i32::from(l) - self.y0) * self.ky) + 32_768) >> 16).clamp(0, 255) as u8
    }

    /// Une ligne : luminance `y`, chrominances `u` et `v` (colonne `cx[x]`).
    pub(crate) fn row(&self, y: &[u8], u: &[u8], v: &[u8], cx: &[usize], out: &mut [u8]) {
        for ((o, &l), &c) in out.as_chunks_mut::<3>().0.iter_mut().zip(y).zip(cx) {
            let (l, cb, cr) = ((i32::from(l) - self.y0) * self.ky + 32_768, i32::from(u[c]) - 128, i32::from(v[c]) - 128);
            let r = (l + self.rv * cr) >> 16;
            let g = (l - self.gu * cb - self.gv * cr) >> 16;
            let b = (l + self.bu * cb) >> 16;
            *o = [r.clamp(0, 255) as u8, g.clamp(0, 255) as u8, b.clamp(0, 255) as u8];
        }
    }
}

/// Plan d'une image décodée, tel que la bibliothèque l'expose.
#[derive(Clone, Copy)]
struct Plane {
    ptr: *const u8,
    w: usize,
    h: usize,
    stride: usize,
    bits: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Gray,
    Yuv,
    /// RGB planaire, plans dans l'ordre G, B, R (AV1 et VP9 en 4:4:4 RGB).
    Gbr,
}

/// Plans décodés → RGB 8 bits, recadré à `w`×`h`.
///
/// SAFETY (appelant) : chaque plan utilisé désigne `h` lignes de `stride`
/// octets lisibles, dont `w` échantillons de 1 octet (8 bits) ou 2 octets
/// (au-delà), et reste valide pendant l'appel.
unsafe fn to_rgb(p: &[Plane; 3], layout: Layout, w: u32, h: u32, yuv: &Yuv) -> Result<Rgb> {
    let planes = if layout == Layout::Gray { 1 } else { 3 };
    for q in &p[..planes] {
        let bytes = if q.bits > 8 { 2 } else { 1 };
        ensure!(!q.ptr.is_null() && q.w > 0 && q.h > 0 && (8..=16).contains(&q.bits), "plan invalide");
        ensure!(q.stride >= q.w * bytes, "pas invalide");
    }
    let (iw, ih) = (p[0].w, p[0].h);
    let (cw, chh) = ((w as usize).min(iw), (h as usize).min(ih));
    // Ligne `y` du plan `c`, ramenée à 8 bits.
    let fill = |c: usize, y: usize, buf: &mut Vec<u8>| {
        let q = p[c];
        // SAFETY : `y` < q.h et la ligne compte q.w échantillons (voir plus haut).
        let row = unsafe { q.ptr.add(y * q.stride) };
        buf.clear();
        if q.bits > 8 {
            let r16 = unsafe { std::slice::from_raw_parts(row, q.w * 2) };
            buf.extend(r16.as_chunks::<2>().0.iter().map(|b| (u16::from_ne_bytes(*b) >> (q.bits - 8)).min(255) as u8));
        } else {
            buf.extend_from_slice(unsafe { std::slice::from_raw_parts(row, q.w) });
        }
    };
    let mut px = vec![0u8; cw * chh * 3];
    let (mut a, mut b, mut c) = (Vec::new(), Vec::new(), Vec::new());
    // Colonne de chaque pixel dans les plans de chrominance (4:2:0, 4:2:2…).
    let cx: Vec<usize> = (0..cw).map(|x| x * p[1].w.max(1) / iw).collect();
    for (y, out) in px.chunks_exact_mut(cw * 3).enumerate() {
        fill(0, y, &mut a);
        let out = out.as_chunks_mut::<3>().0;
        match layout {
            Layout::Gray => {
                for (o, &l) in out.iter_mut().zip(&a) {
                    *o = [yuv.luma(l); 3];
                }
            }
            Layout::Yuv => {
                fill(1, y * p[1].h / ih, &mut b);
                fill(2, y * p[2].h / ih, &mut c);
                yuv.row(&a, &b, &c, &cx, out.as_flattened_mut());
            }
            Layout::Gbr => {
                fill(1, y, &mut b);
                fill(2, y, &mut c);
                for (x, o) in out.iter_mut().enumerate() {
                    *o = [c[x], a[x], b[x]];
                }
            }
        }
    }
    Ok(Rgb { w: cw as u32, h: chh as u32, px })
}

type Ctx = *mut c_void;

struct De265 {
    _lib: libloading::Library,
    new: unsafe extern "C" fn() -> Ctx,
    free: unsafe extern "C" fn(Ctx) -> c_int,
    workers: unsafe extern "C" fn(Ctx, c_int) -> c_int,
    push: unsafe extern "C" fn(Ctx, *const c_void, c_int, i64, *mut c_void) -> c_int,
    flush: unsafe extern "C" fn(Ctx) -> c_int,
    decode: unsafe extern "C" fn(Ctx, *mut c_int) -> c_int,
    next: unsafe extern "C" fn(Ctx) -> *const c_void,
    width: unsafe extern "C" fn(*const c_void, c_int) -> c_int,
    height: unsafe extern "C" fn(*const c_void, c_int) -> c_int,
    bits: unsafe extern "C" fn(*const c_void, c_int) -> c_int,
    chroma: unsafe extern "C" fn(*const c_void) -> c_int,
    plane: unsafe extern "C" fn(*const c_void, c_int, *mut c_int) -> *const u8,
}

impl De265 {
    fn load() -> Option<De265> {
        const NAMES: &[&str] = &["libde265.so.0", "libde265.0.dylib", "/opt/homebrew/lib/libde265.0.dylib", "/usr/local/lib/libde265.0.dylib"];
        // SAFETY : bibliothèque système connue (noms fixes, jamais issus d'une
        // requête) ; les signatures ci-dessous sont celles de l'API C stable
        // de libde265 (libde265/de265.h), inchangée depuis la version 1.0.
        unsafe {
            let lib = NAMES.iter().find_map(|&n| libloading::Library::new(n).ok())?;
            macro_rules! sym {
                ($n:literal) => {
                    *lib.get($n).ok()?
                };
            }
            Some(De265 {
                new: sym!(b"de265_new_decoder"),
                free: sym!(b"de265_free_decoder"),
                workers: sym!(b"de265_start_worker_threads"),
                push: sym!(b"de265_push_data"),
                flush: sym!(b"de265_flush_data"),
                decode: sym!(b"de265_decode"),
                next: sym!(b"de265_get_next_picture"),
                width: sym!(b"de265_get_image_width"),
                height: sym!(b"de265_get_image_height"),
                bits: sym!(b"de265_get_bits_per_pixel"),
                chroma: sym!(b"de265_get_chroma_format"),
                plane: sym!(b"de265_get_image_plane"),
                _lib: lib,
            })
        }
    }

    /// Flux HEVC Annexe B (une image) → RGB, recadré à `w`×`h` (taille
    /// annoncée par le conteneur). `workers` > 1 : rangées décodées en
    /// parallèle quand le flux le permet (WPP, le cas des encodeurs d'Apple).
    fn decode(&self, annexb: &[u8], w: u32, h: u32, colour: (u16, bool), workers: usize) -> Result<Rgb> {
        check_pixels(w, h)?;
        let len = c_int::try_from(annexb.len()).context("image HEVC trop grande")?;
        // SAFETY : contexte créé ici et libéré sur tous les chemins ; les plans
        // ne sont lus qu'à l'intérieur des dimensions, de la profondeur et du
        // pas annoncés par libde265 (vérifiés par `to_rgb`), avant la
        // libération du contexte.
        unsafe {
            let ctx = (self.new)();
            ensure!(!ctx.is_null(), "libde265 : contexte impossible");
            let res = (|| -> Result<Rgb> {
                if workers > 1 {
                    (self.workers)(ctx, workers as c_int);
                }
                (self.push)(ctx, annexb.as_ptr().cast(), len, 0, std::ptr::null_mut());
                (self.flush)(ctx);
                let mut img = std::ptr::null();
                for _ in 0..256 {
                    let mut more: c_int = 0;
                    (self.decode)(ctx, &mut more);
                    img = (self.next)(ctx);
                    if !img.is_null() || more == 0 {
                        break;
                    }
                }
                ensure!(!img.is_null(), "libde265 : aucune image décodée");
                let layout = if (self.chroma)(img) == 0 { Layout::Gray } else { Layout::Yuv };
                let mut p = [Plane { ptr: std::ptr::null(), w: 0, h: 0, stride: 0, bits: 8 }; 3];
                for (c, slot) in p.iter_mut().enumerate().take(if layout == Layout::Gray { 1 } else { 3 }) {
                    let c = c as c_int;
                    let mut stride: c_int = 0;
                    let ptr = (self.plane)(img, c, &mut stride);
                    let (pw, ph, bits) = ((self.width)(img, c), (self.height)(img, c), (self.bits)(img, c));
                    ensure!(pw > 0 && ph > 0 && stride > 0 && bits > 0, "libde265 : plan invalide");
                    *slot = Plane { ptr, w: pw as usize, h: ph as usize, stride: stride as usize, bits: bits as u32 };
                }
                to_rgb(&p, layout, w, h, &Yuv::new(colour))
            })();
            (self.free)(ctx);
            res
        }
    }
}

/// Octets nuls exigés après les données d'un paquet (AV_INPUT_BUFFER_PADDING_SIZE).
const AV_PADDING: usize = 64;

/// libavcodec et libavutil, chargées à l'exécution (aucune dépendance de
/// compilation à ffmpeg).
struct LibAv {
    _codec: libloading::Library,
    _util: libloading::Library,
    find: unsafe extern "C" fn(*const c_char) -> *const c_void,
    alloc_ctx: unsafe extern "C" fn(*const c_void) -> Ctx,
    open: unsafe extern "C" fn(Ctx, *const c_void, *mut *mut c_void) -> c_int,
    free_ctx: unsafe extern "C" fn(*mut Ctx),
    pkt_alloc: unsafe extern "C" fn() -> Ctx,
    pkt_free: unsafe extern "C" fn(*mut Ctx),
    pkt_from_data: unsafe extern "C" fn(Ctx, *mut u8, c_int) -> c_int,
    pkt_unref: unsafe extern "C" fn(Ctx),
    send: unsafe extern "C" fn(Ctx, *const c_void) -> c_int,
    receive: unsafe extern "C" fn(Ctx, Ctx) -> c_int,
    flush: unsafe extern "C" fn(Ctx),
    frame_alloc: unsafe extern "C" fn() -> Ctx,
    frame_free: unsafe extern "C" fn(*mut Ctx),
    frame_unref: unsafe extern "C" fn(Ctx),
    malloc: unsafe extern "C" fn(usize) -> *mut c_void,
    free: unsafe extern "C" fn(*mut c_void),
    opt_int: unsafe extern "C" fn(Ctx, *const c_char, i64, c_int) -> c_int,
    opt_str: unsafe extern "C" fn(Ctx, *const c_char, *const c_char, c_int) -> c_int,
    fmt_name: unsafe extern "C" fn(c_int) -> *const c_char,
}

impl LibAv {
    fn load() -> Option<LibAv> {
        // libavutil va avec libavcodec : majeure de libavcodec moins 2.
        let candidates = |name: &str, major: u32| {
            [
                format!("lib{name}.so.{major}"),
                format!("lib{name}.{major}.dylib"),
                format!("/opt/homebrew/lib/lib{name}.{major}.dylib"),
                format!("/usr/local/lib/lib{name}.{major}.dylib"),
            ]
        };
        // SAFETY : bibliothèques système connues (noms fixes) ; signatures de
        // l'API publique de libavcodec et libavutil, stables de ffmpeg 4.0
        // (2018) à aujourd'hui. Seule la tête d'`AVFrame` est lue directement
        // (voir `AvDecoder::frame`).
        unsafe {
            let (codec, util) = (58..=66).rev().find_map(|major| {
                let codec = candidates("avcodec", major).iter().find_map(|n| libloading::Library::new(n).ok())?;
                let util = candidates("avutil", major - 2).iter().find_map(|n| libloading::Library::new(n).ok())?;
                Some((codec, util))
            })?;
            macro_rules! sym {
                ($lib:expr, $n:literal) => {
                    *$lib.get($n).ok()?
                };
            }
            let quiet: unsafe extern "C" fn(c_int) = sym!(util, b"av_log_set_level");
            quiet(-8); // AV_LOG_QUIET
            Some(LibAv {
                find: sym!(codec, b"avcodec_find_decoder_by_name"),
                alloc_ctx: sym!(codec, b"avcodec_alloc_context3"),
                open: sym!(codec, b"avcodec_open2"),
                free_ctx: sym!(codec, b"avcodec_free_context"),
                pkt_alloc: sym!(codec, b"av_packet_alloc"),
                pkt_free: sym!(codec, b"av_packet_free"),
                pkt_from_data: sym!(codec, b"av_packet_from_data"),
                pkt_unref: sym!(codec, b"av_packet_unref"),
                send: sym!(codec, b"avcodec_send_packet"),
                receive: sym!(codec, b"avcodec_receive_frame"),
                flush: sym!(codec, b"avcodec_flush_buffers"),
                frame_alloc: sym!(util, b"av_frame_alloc"),
                frame_free: sym!(util, b"av_frame_free"),
                frame_unref: sym!(util, b"av_frame_unref"),
                malloc: sym!(util, b"av_malloc"),
                free: sym!(util, b"av_free"),
                opt_int: sym!(util, b"av_opt_set_int"),
                opt_str: sym!(util, b"av_opt_set"),
                fmt_name: sym!(util, b"av_get_pix_fmt_name"),
                _codec: codec,
                _util: util,
            })
        }
    }

    /// Décodeur prêt pour `codec` ; `threads` > 1 : rangées décodées en
    /// parallèle quand le flux le permet.
    fn open(&self, codec: Codec, threads: usize) -> Result<AvDecoder<'_>> {
        // SAFETY : chaque objet alloué est confié à `AvDecoder`, qui le libère
        // (aussi en cas d'erreur, par `Drop`).
        unsafe {
            let c = codec.av_names().iter().map(|n| (self.find)(n.as_ptr())).find(|c| !c.is_null()).with_context(|| format!("libavcodec : pas de décodeur {codec:?}"))?;
            let d = AvDecoder { av: self, ctx: (self.alloc_ctx)(c), pkt: (self.pkt_alloc)(), frame: (self.frame_alloc)() };
            ensure!(!d.ctx.is_null() && !d.pkt.is_null() && !d.frame.is_null(), "libavcodec : mémoire");
            if threads > 1 {
                (self.opt_int)(d.ctx, c"threads".as_ptr(), threads as i64, 0);
                (self.opt_str)(d.ctx, c"thread_type".as_ptr(), c"slice".as_ptr(), 0);
            }
            ensure!((self.open)(d.ctx, c, std::ptr::null_mut()) >= 0, "libavcodec : ouverture impossible");
            // Un AVFrame vierge : sa tête doit correspondre à la disposition lue.
            ensure!(d.head().width == 0 && d.head().format == -1, "libavcodec : AVFrame inattendu");
            Ok(d)
        }
    }
}

/// Tête d'`AVFrame` (libavutil/frame.h), identique de ffmpeg 1.0 à 9.x :
/// `data[8]`, `linesize[8]`, `extended_data`, `width`, `height`,
/// `nb_samples`, `format`.
#[repr(C)]
struct FrameHead {
    data: [*const u8; 8],
    linesize: [c_int; 8],
    extended_data: *const c_void,
    width: c_int,
    height: c_int,
    nb_samples: c_int,
    format: c_int,
}

struct AvDecoder<'a> {
    av: &'a LibAv,
    ctx: Ctx,
    pkt: Ctx,
    frame: Ctx,
}

impl AvDecoder<'_> {
    fn head(&self) -> &FrameHead {
        // SAFETY : `frame` vient d'av_frame_alloc et vit autant que `self` ;
        // les champs lus sont la tête stable d'AVFrame (voir `FrameHead`).
        unsafe { &*(self.frame as *const FrameHead) }
    }

    /// Une image compressée → RGB recadré à `w`×`h`. Le décodeur est vidé
    /// puis remis à zéro : il peut servir à l'image suivante (tuiles).
    fn picture(&mut self, data: &[u8], w: u32, h: u32, colour: (u16, bool)) -> Result<Rgb> {
        let len = c_int::try_from(data.len()).context("image trop grande")?;
        let av = self.av;
        // SAFETY : tampon av_malloc de len + AV_PADDING octets, remis à
        // libavcodec par av_packet_from_data (libéré ici s'il est refusé) ;
        // l'image décodée n'est lue que par `frame` avant av_frame_unref.
        unsafe {
            let buf = (av.malloc)(data.len() + AV_PADDING).cast::<u8>();
            ensure!(!buf.is_null(), "libavcodec : mémoire");
            std::ptr::copy_nonoverlapping(data.as_ptr(), buf, data.len());
            std::ptr::write_bytes(buf.add(data.len()), 0, AV_PADDING);
            if (av.pkt_from_data)(self.pkt, buf, len) < 0 {
                (av.free)(buf.cast());
                bail!("libavcodec : paquet impossible");
            }
            let sent = (av.send)(self.ctx, self.pkt);
            (av.pkt_unref)(self.pkt);
            let res = if sent < 0 {
                Err(anyhow!("libavcodec : image refusée"))
            } else {
                (av.send)(self.ctx, std::ptr::null()); // vidange
                if (av.receive)(self.ctx, self.frame) < 0 { Err(anyhow!("libavcodec : aucune image décodée")) } else { self.frame(w, h, colour) }
            };
            (av.frame_unref)(self.frame);
            (av.flush)(self.ctx);
            res
        }
    }

    /// Image décodée → RGB, d'après son format de pixels (lu par son nom,
    /// stable d'une version à l'autre, contrairement aux numéros).
    ///
    /// SAFETY (appelant) : une image vient d'être reçue dans `self.frame`.
    unsafe fn frame(&self, w: u32, h: u32, (matrix, full): (u16, bool)) -> Result<Rgb> {
        let f = self.head();
        let (fw, fh) = (usize::try_from(f.width)?, usize::try_from(f.height)?);
        ensure!(fw > 0 && fh > 0, "libavcodec : image vide");
        // Garde-fou : la taille décodée doit être celle annoncée par le
        // conteneur, à l'alignement près (sinon, disposition inattendue).
        ensure!(fw.abs_diff(w as usize) <= 64 && fh.abs_diff(h as usize) <= 64, "libavcodec : taille inattendue ({fw}×{fh} au lieu de {w}×{h})");
        let name = unsafe { (self.av.fmt_name)(f.format) };
        ensure!(!name.is_null(), "libavcodec : format inconnu");
        let name = unsafe { CStr::from_ptr(name) }.to_str()?;
        let (layout, dx, dy, bits, jpeg) = pix_format(name).with_context(|| format!("format de pixels non géré : {name}"))?;
        let mut p = [Plane { ptr: std::ptr::null(), w: 0, h: 0, stride: 0, bits }; 3];
        for (c, slot) in p.iter_mut().enumerate().take(if layout == Layout::Gray { 1 } else { 3 }) {
            let (sx, sy) = if c == 0 || layout == Layout::Gbr { (0, 0) } else { (dx, dy) };
            let stride = usize::try_from(f.linesize[c]).context("libavcodec : image à l'envers")?;
            *slot = Plane { ptr: f.data[c], w: (fw + (1 << sx) - 1) >> sx, h: (fh + (1 << sy) - 1) >> sy, stride, bits };
        }
        // Formats « yuvj » (JPEG, MJPEG) : plage pleine.
        unsafe { to_rgb(&p, layout, w, h, &Yuv::new((matrix, full || jpeg))) }
    }
}

impl Drop for AvDecoder<'_> {
    fn drop(&mut self) {
        // SAFETY : objets alloués par `LibAv::open`, libérés une seule fois
        // (les fonctions de libération acceptent un pointeur nul).
        unsafe {
            (self.av.frame_free)(&mut self.frame);
            (self.av.pkt_free)(&mut self.pkt);
            (self.av.free_ctx)(&mut self.ctx);
        }
    }
}

/// Nom de format de pixels libavutil → (disposition, sous-échantillonnage
/// horizontal et vertical en puissance de 2, profondeur, plage pleine).
/// Formats gros-boutistes et semi-planaires (décodeurs matériels) : `None`.
fn pix_format(name: &str) -> Option<(Layout, u32, u32, u32, bool)> {
    let (jpeg, name) = match name.strip_prefix("yuvj") {
        Some(rest) => (true, format!("yuv{rest}")),
        None => (false, name.to_owned()),
    };
    let (base, bits) = match name.strip_suffix("le") {
        Some(n) => {
            let digits = n.bytes().rev().take_while(u8::is_ascii_digit).count();
            (n[..n.len() - digits].to_owned(), n[n.len() - digits..].parse().ok()?)
        }
        None if name.ends_with("be") => return None,
        None => (name, 8),
    };
    if !(8..=16).contains(&bits) {
        return None;
    }
    let (layout, dx, dy) = match base.as_str() {
        "gray" | "ya" => (Layout::Gray, 0, 0),
        "yuv420p" | "yuva420p" => (Layout::Yuv, 1, 1),
        "yuv422p" | "yuva422p" => (Layout::Yuv, 1, 0),
        "yuv444p" | "yuva444p" => (Layout::Yuv, 0, 0),
        "yuv440p" => (Layout::Yuv, 0, 1),
        "yuv411p" => (Layout::Yuv, 2, 0),
        "yuv410p" => (Layout::Yuv, 2, 2),
        "gbrp" | "gbrap" => (Layout::Gbr, 0, 0),
        _ => return None,
    };
    Some((layout, dx, dy, bits, jpeg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_formats_by_name() {
        assert!(matches!(pix_format("yuv420p"), Some((Layout::Yuv, 1, 1, 8, false))));
        assert!(matches!(pix_format("yuvj422p"), Some((Layout::Yuv, 1, 0, 8, true))));
        assert!(matches!(pix_format("yuv420p10le"), Some((Layout::Yuv, 1, 1, 10, false))));
        assert!(matches!(pix_format("yuv444p12le"), Some((Layout::Yuv, 0, 0, 12, false))));
        assert!(matches!(pix_format("gray10le"), Some((Layout::Gray, 0, 0, 10, false))));
        assert!(matches!(pix_format("gbrp"), Some((Layout::Gbr, 0, 0, 8, false))));
        assert!(pix_format("yuv420p10be").is_none());
        assert!(pix_format("nv12").is_none());
        assert!(pix_format("rgb24").is_none());
    }

    #[test]
    fn colour_conversion_follows_range_and_matrix() {
        let px = |yuv: &Yuv, y: u8, u: u8, v: u8| {
            let mut out = [0u8; 3];
            yuv.row(&[y], &[u], &[v], &[0], &mut out);
            out
        };
        // Plage réduite (vidéo) : 16 → noir, 235 → blanc.
        let tv = Yuv::new((1, false));
        assert_eq!(px(&tv, 16, 128, 128), [0, 0, 0]);
        assert_eq!(px(&tv, 235, 128, 128), [255, 255, 255]);
        // Rouge BT.709 plage réduite (Y 63, Cb 102, Cr 240).
        let r = px(&tv, 63, 102, 240);
        assert!(r[0] > 250 && r[1] < 5 && r[2] < 5, "{r:?}");
        // Plage pleine BT.601 (photos) : rouge pur (Y 76, Cb 85, Cr 255).
        let r = px(&Yuv::new((6, true)), 76, 85, 255);
        assert!(r[0] > 250 && r[1] < 5 && r[2] < 5, "{r:?}");
        assert_eq!(Yuv::new((6, true)).luma(16), 16);
        assert_eq!(tv.luma(16), 0);
    }
}
