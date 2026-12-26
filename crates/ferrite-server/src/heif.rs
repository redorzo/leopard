//! Lecture minimale des conteneurs HEIF/HEIC (photos d'iPhone).
//!
//! Seule la table des matières (boîte `meta`) est lue : liste des éléments,
//! emplacements, références et propriétés. On en tire, sans parcourir le
//! fichier :
//! - le bloc EXIF (quelques Ko), là où une lecture générique lit souvent les
//!   ~3 Mo de l'image : décisif pour lister des milliers de photos sur disque dur ;
//! - la vignette intégrée (320×240 sur iPhone), décodée en quelques ms au lieu
//!   des ~0,6 s de l'image complète en 12 Mpx.
//!
//! Le fichier vient d'utilisateurs : toutes les lectures sont bornées et
//! vérifiées, toute incohérence donne `None` (l'appelant repasse alors par la
//! méthode générale).

use crate::codecs::{Codec, Coded};
use std::io::{Read, Seek, SeekFrom};

/// Taille maximale de la boîte `meta` lue en mémoire.
const MAX_META: u64 = 1 << 20;
/// Taille maximale d'un élément de métadonnées extrait (EXIF, description de grille).
const MAX_ITEM: u64 = 4 << 20;
/// Taille maximale d'une image compressée (tuile, image AVIF d'un seul bloc),
/// lue seulement par l'assistant des miniatures, à la mémoire bornée.
const MAX_CODED: u64 = 64 << 20;
/// Boîtes de premier niveau examinées avant d'abandonner.
const MAX_TOP_BOXES: usize = 64;
/// Tuiles d'une grille (un iPhone : 48 pour 12 Mpx, 192 pour 48 Mpx).
const MAX_TILES: usize = 1024;
/// Éléments, extents, propriétés : au-delà, le fichier est jugé anormal.
const MAX_ENTRIES: usize = 100_000;

/// Lecteur borné sur un tampon (aussi utilisé pour MP4, même structure de boîtes).
pub(crate) struct Cur<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Cur<'a> {
    pub(crate) fn new(d: &'a [u8]) -> Self {
        Cur { d, p: 0 }
    }
    pub(crate) fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.p.checked_add(n)?;
        let s = self.d.get(self.p..end)?;
        self.p = end;
        Some(s)
    }
    pub(crate) fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    pub(crate) fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }
    pub(crate) fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
    pub(crate) fn u64(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }
    /// Entier de 0, 4 ou 8 octets (tailles variables de `iloc`).
    fn uint(&mut self, size: u8) -> Option<u64> {
        match size {
            0 => Some(0),
            4 => self.u32().map(u64::from),
            8 => self.u64(),
            _ => None,
        }
    }
    /// Identifiant d'élément : 16 bits en version 0, 32 bits sinon.
    fn id(&mut self, wide: bool) -> Option<u32> {
        if wide { self.u32() } else { self.u16().map(u32::from) }
    }
    fn fourcc(&mut self) -> Option<[u8; 4]> {
        self.take(4)?.try_into().ok()
    }
    /// Boîtes filles : (type, contenu) pour tout le reste du tampon. Moins de
    /// 8 octets en fin de tampon ne forment pas une boîte : ignorés (QuickTime
    /// termine certaines listes par 4 octets nuls, Apple le fait toujours).
    pub(crate) fn boxes(mut self) -> Option<Vec<([u8; 4], &'a [u8])>> {
        let mut out = Vec::new();
        while self.d.len() - self.p >= 8 {
            let start = self.p;
            let size = self.u32()? as u64;
            let typ = self.fourcc()?;
            let size = match size {
                1 => self.u64()?,
                0 => (self.d.len() - start) as u64,
                s => s,
            };
            let header = (self.p - start) as u64;
            if size < header {
                return None;
            }
            let body = self.take(usize::try_from(size - header).ok()?)?;
            out.push((typ, body));
            if out.len() > MAX_ENTRIES {
                return None;
            }
        }
        Some(out)
    }
}

/// Référence entre éléments (`iref`) : (type, de, vers…).
type Ref = ([u8; 4], u32, Vec<u32>);

/// Emplacement d'un élément (`iloc`).
struct Loc {
    id: u32,
    /// 0 : position dans le fichier ; 1 : dans la boîte `idat`.
    method: u8,
    base: u64,
    extents: Vec<(u64, u64)>,
}

/// Table des matières d'un fichier HEIF.
pub struct Heif {
    primary: u32,
    items: Vec<(u32, [u8; 4])>,
    locs: Vec<Loc>,
    refs: Vec<Ref>,
    /// Propriétés `ipco`, numérotées à partir de 1 dans `ipma`.
    props: Vec<([u8; 4], Vec<u8>)>,
    /// (élément, propriétés associées dans l'ordre)
    assoc: Vec<(u32, Vec<u16>)>,
    /// Position absolue et longueur des données de `idat`.
    idat: Option<(u64, u64)>,
}

/// Vignette intégrée, prête à décoder.
pub struct Thumbnail {
    pub pic: Coded,
    /// Transformations d'affichage, dans l'ordre où elles s'appliquent.
    pub transforms: Vec<Transform>,
    /// Couleur déclarée (`colr` nclx) : matrice H.273 et plage pleine.
    pub colour: Option<(u16, bool)>,
}

/// Image principale, prête à décoder : une image HEVC ou AV1, ou une grille
/// de tuiles (le cas des photos d'iPhone, en tuiles HEVC de 512 × 512).
pub struct Primary {
    pub codec: Codec,
    pub bits: u8,
    /// Données autonomes de chaque tuile, ligne par ligne (une seule sans grille).
    pub tiles: Vec<Vec<u8>>,
    pub columns: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    /// Taille finale : la grille assemblée est recadrée à cette taille.
    pub width: u32,
    pub height: u32,
    /// Transformations d'affichage, dans l'ordre où elles s'appliquent.
    pub transforms: Vec<Transform>,
    /// Couleur déclarée (`colr` nclx) : matrice H.273 et plage pleine.
    pub colour: Option<(u16, bool)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transform {
    /// Rotation de `n` quarts de tour dans le sens inverse des aiguilles d'une montre.
    Rotate(u8),
    /// Miroir gauche-droite (axe vertical).
    MirrorHorizontal,
    /// Miroir haut-bas (axe horizontal).
    MirrorVertical,
}

/// Le fichier commence-t-il comme un HEIF/HEIC (`ftyp` avec une marque image) ?
pub fn looks_like_heif(head: &[u8]) -> bool {
    if head.len() < 12 || &head[4..8] != b"ftyp" {
        return false;
    }
    let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    let end = size.min(head.len());
    // Marque principale puis marques compatibles (à partir de l'octet 16).
    let compatible = head.get(16..end).unwrap_or(&[]).as_chunks::<4>().0;
    let brands = std::iter::once(&head[8..12]).chain(compatible.iter().map(|b| &b[..]));
    brands.into_iter().any(|b| matches!(b, b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"mif1" | b"msf1" | b"avif" | b"avis"))
}

impl Heif {
    /// Lit la table des matières : quelques Ko au début du fichier en général
    /// (les boîtes de premier niveau précédentes sont sautées, jamais lues).
    pub fn parse<R: Read + Seek>(r: &mut R) -> Option<Heif> {
        let mut pos = 0u64;
        for _ in 0..MAX_TOP_BOXES {
            r.seek(SeekFrom::Start(pos)).ok()?;
            let mut h = [0u8; 16];
            let got = read_up_to(r, &mut h)?;
            if got < 8 {
                return None;
            }
            let size32 = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
            let typ = [h[4], h[5], h[6], h[7]];
            let (size, header) = match size32 {
                1 if got >= 16 => (u64::from_be_bytes(h[8..16].try_into().ok()?), 16),
                1 => return None,
                0 => return None, // jusqu'à la fin du fichier : pas de `meta` après
                s => (s, 8),
            };
            if size < header {
                return None;
            }
            if &typ == b"meta" {
                if size > MAX_META {
                    return None;
                }
                let body_pos = pos + header;
                r.seek(SeekFrom::Start(body_pos)).ok()?;
                let mut body = vec![0u8; usize::try_from(size - header).ok()?];
                r.read_exact(&mut body).ok()?;
                return Self::parse_meta(&body, body_pos);
            }
            pos = pos.checked_add(size)?;
        }
        None
    }

    fn parse_meta(body: &[u8], body_pos: u64) -> Option<Heif> {
        // 4 premiers octets : version et drapeaux de la boîte `meta`.
        let mut heif = Heif { primary: 0, items: Vec::new(), locs: Vec::new(), refs: Vec::new(), props: Vec::new(), assoc: Vec::new(), idat: None };
        let mut c = Cur::new(body);
        c.take(4)?;
        for (typ, data) in c.boxes()? {
            match &typ {
                b"pitm" => {
                    let mut b = Cur::new(data);
                    let v = b.u8()?;
                    b.take(3)?;
                    heif.primary = b.id(v != 0)?;
                }
                b"iinf" => heif.items = parse_iinf(data)?,
                b"iloc" => heif.locs = parse_iloc(data)?,
                b"iref" => heif.refs = parse_iref(data)?,
                b"iprp" => {
                    for (t, d) in Cur::new(data).boxes()? {
                        match &t {
                            b"ipco" => heif.props = Cur::new(d).boxes()?.into_iter().map(|(t, d)| (t, d.to_vec())).collect(),
                            b"ipma" => heif.assoc = parse_ipma(d)?,
                            _ => {}
                        }
                    }
                }
                b"idat" => {
                    // Position absolue : début des données de la boîte dans `body`.
                    let off = (data.as_ptr() as usize).checked_sub(body.as_ptr() as usize)? as u64;
                    heif.idat = Some((body_pos + off, data.len() as u64));
                }
                _ => {}
            }
        }
        (heif.primary != 0).then_some(heif)
    }

    fn item_type(&self, id: u32) -> Option<[u8; 4]> {
        self.items.iter().find(|(i, _)| *i == id).map(|(_, t)| *t)
    }

    fn props_of(&self, id: u32) -> impl Iterator<Item = &([u8; 4], Vec<u8>)> {
        self.assoc
            .iter()
            .filter(move |(i, _)| *i == id)
            .flat_map(|(_, list)| list.iter())
            .filter_map(|&n| self.props.get(usize::from(n).checked_sub(1)?))
    }

    /// Contenu d'un élément, borné à `max` octets.
    fn read_item<R: Read + Seek>(&self, r: &mut R, id: u32, max: u64) -> Option<Vec<u8>> {
        let loc = self.locs.iter().find(|l| l.id == id)?;
        let origin = match loc.method {
            0 => 0,
            1 => self.idat?.0,
            _ => return None,
        };
        let mut out = Vec::new();
        for &(off, len) in &loc.extents {
            if len == 0 || out.len() as u64 + len > max {
                return None;
            }
            if loc.method == 1 {
                let (_, idat_len) = self.idat?;
                if loc.base.checked_add(off)?.checked_add(len)? > idat_len {
                    return None;
                }
            }
            let at = origin.checked_add(loc.base)?.checked_add(off)?;
            r.seek(SeekFrom::Start(at)).ok()?;
            let start = out.len();
            out.resize(start + usize::try_from(len).ok()?, 0);
            r.read_exact(&mut out[start..]).ok()?;
        }
        Some(out)
    }

    /// En-tête TIFF du bloc EXIF (ce qu'attend `exif::Reader::read_raw`).
    pub fn exif_tiff<R: Read + Seek>(&self, r: &mut R) -> Option<Vec<u8>> {
        // L'EXIF de l'image principale (référence `cdsc`), sinon le premier venu.
        let exif_items: Vec<u32> = self.items.iter().filter(|(_, t)| t == b"Exif").map(|(i, _)| *i).collect();
        let id = exif_items
            .iter()
            .copied()
            .find(|i| self.refs.iter().any(|(t, from, to)| t == b"cdsc" && from == i && to.contains(&self.primary)))
            .or_else(|| exif_items.first().copied())?;
        let data = self.read_item(r, id, MAX_ITEM)?;
        // 4 octets : décalage jusqu'à l'en-tête TIFF (souvent après « Exif\0\0 »).
        let mut c = Cur::new(&data);
        let skip = c.u32()? as usize;
        let tiff = data.get(4usize.checked_add(skip)?..)?;
        let tiff = if tiff.starts_with(b"Exif\0\0") { &tiff[6..] } else { tiff };
        (tiff.starts_with(b"II*\0") || tiff.starts_with(b"MM\0*")).then(|| tiff.to_vec())
    }

    /// Vignette intégrée de l'image principale.
    pub fn thumbnail<R: Read + Seek>(&self, r: &mut R) -> Option<Thumbnail> {
        let id = self
            .refs
            .iter()
            .filter(|(t, _, to)| t == b"thmb" && to.contains(&self.primary))
            .map(|(_, from, _)| *from)
            .find(|&i| matches!(self.item_type(i), Some(t) if &t == b"hvc1" || &t == b"av01"))?;
        let pic = self.coded_item(r, id)?;
        let colour = self.colour_of(id).or_else(|| self.colour_of(self.primary));
        Some(Thumbnail { pic, transforms: self.transforms_of(id)?, colour })
    }

    /// L'image a-t-elle un plan de transparence (élément auxiliaire `alpha`) ?
    pub fn has_alpha(&self) -> bool {
        self.refs.iter().filter(|(t, _, to)| t == b"auxl" && to.contains(&self.primary)).any(|(_, aux, _)| {
            self.props_of(*aux).any(|(t, d)| {
                let urn = d.get(4..).unwrap_or(&[]);
                t == b"auxC" && (urn.windows(5).any(|w| w == b"alpha") || urn.starts_with(b"urn:mpeg:hevc:2015:auxid:1\0"))
            })
        })
    }

    /// Image principale (HEVC ou AV1, seule ou en grille de tuiles).
    pub fn primary<R: Read + Seek>(&self, r: &mut R) -> Option<Primary> {
        let id = self.primary;
        let transforms = self.transforms_of(id)?;
        match &self.item_type(id)? {
            b"hvc1" | b"av01" => {
                let p = self.coded_item(r, id)?;
                let colour = self.colour_of(id);
                let (w, h) = (p.width, p.height);
                Some(Primary { codec: p.codec, bits: p.bits, tiles: vec![p.data], columns: 1, tile_width: w, tile_height: h, width: w, height: h, transforms, colour })
            }
            b"grid" => {
                // ImageGrid : version, drapeaux, lignes − 1, colonnes − 1, taille finale.
                let desc = self.read_item(r, id, MAX_ITEM)?;
                let mut c = Cur::new(&desc);
                c.u8()?;
                let flags = c.u8()?;
                let rows = u32::from(c.u8()?) + 1;
                let columns = u32::from(c.u8()?) + 1;
                let (width, height) = if flags & 1 == 0 { (u32::from(c.u16()?), u32::from(c.u16()?)) } else { (c.u32()?, c.u32()?) };
                let ids = &self.refs.iter().find(|(t, from, _)| t == b"dimg" && *from == id)?.2;
                if ids.len() != (rows * columns) as usize || ids.len() > MAX_TILES {
                    return None;
                }
                let mut tiles = Vec::with_capacity(ids.len());
                let mut kind = None;
                for &t in ids {
                    let p = self.coded_item(r, t)?;
                    let k = (p.codec, p.bits, p.width, p.height);
                    if *kind.get_or_insert(k) != k {
                        return None;
                    }
                    tiles.push(p.data);
                }
                let (codec, bits, tile_width, tile_height) = kind?;
                // Les tuiles doivent couvrir l'image finale.
                if u64::from(columns) * u64::from(tile_width) < u64::from(width) || u64::from(rows) * u64::from(tile_height) < u64::from(height) {
                    return None;
                }
                let colour = self.colour_of(id).or_else(|| self.colour_of(*ids.first()?));
                Some(Primary { codec, bits, tiles, columns, tile_width, tile_height, width, height, transforms, colour })
            }
            _ => None,
        }
    }

    /// Tests : configuration `hvcC`, données brutes et taille de la vignette.
    #[cfg(test)]
    pub(crate) fn thumbnail_parts<R: Read + Seek>(&self, r: &mut R) -> Option<(Vec<u8>, Vec<u8>, u32, u32)> {
        let id = self.refs.iter().find(|(t, _, to)| t == b"thmb" && to.contains(&self.primary))?.1;
        let hvcc = self.props_of(id).find(|(t, _)| t == b"hvcC")?.1.clone();
        let p = self.coded_item(r, id)?;
        Some((hvcc, self.read_item(r, id, MAX_ITEM)?, p.width, p.height))
    }

    /// Couleur `colr` de type nclx d'un élément (les profils ICC n'en disent rien).
    fn colour_of(&self, id: u32) -> Option<(u16, bool)> {
        self.props_of(id).filter(|(t, _)| t == b"colr").find_map(|(_, d)| nclx(d))
    }

    /// Rotations et miroirs d'affichage associés à un élément, dans l'ordre.
    fn transforms_of(&self, id: u32) -> Option<Vec<Transform>> {
        let mut out = Vec::new();
        for (t, d) in self.props_of(id) {
            let mut c = Cur::new(d);
            match t {
                b"irot" => out.push(Transform::Rotate(c.u8()? & 3)),
                b"imir" => out.push(if c.u8()? & 1 == 0 { Transform::MirrorHorizontal } else { Transform::MirrorVertical }),
                _ => {}
            }
        }
        Some(out)
    }

    /// Élément HEVC (`hvc1`) ou AV1 (`av01`) prêt à décoder, avec sa taille
    /// (`ispe`) et sa profondeur.
    fn coded_item<R: Read + Seek>(&self, r: &mut R, id: u32) -> Option<Coded> {
        let typ = self.item_type(id)?;
        let (mut config, mut dims) = (None, None);
        for (t, d) in self.props_of(id) {
            match t {
                b"hvcC" | b"av1C" => config = Some((*t, d.as_slice())),
                b"ispe" => {
                    let mut c = Cur::new(d);
                    c.take(4)?;
                    dims = Some((c.u32()?, c.u32()?));
                }
                _ => {}
            }
        }
        let ((width, height), (kind, conf)) = (dims?, config?);
        let data = self.read_item(r, id, MAX_CODED)?;
        match (&typ, &kind) {
            (b"hvc1", b"hvcC") => Some(Coded { codec: Codec::Hevc, data: annexb(conf, &data)?, width, height, bits: hvcc_bits(conf) }),
            // av1C : 4 octets, puis l'en-tête de séquence à placer devant l'image.
            (b"av01", b"av1C") => Some(Coded { codec: Codec::Av1, data: [conf.get(4..)?, &data].concat(), width, height, bits: av1c_bits(conf) }),
            _ => None,
        }
    }
}

/// Image HEVC (unités NAL préfixées par leur longueur, comme dans HEIF et
/// MP4) → flux Annex B autonome : VPS/SPS/PPS de `hvcC`, puis chaque unité
/// précédée d'un code de départ.
pub(crate) fn annexb(hvcc: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    nal_stream(parameter_sets(hvcc)?, usize::from(hvcc.get(21)? & 3) + 1, data)
}

/// Unités NAL préfixées par leur longueur (`length_size` octets) → Annex B,
/// à la suite des paramètres `out` (déjà en Annex B). Sert à HEVC et H.264.
pub(crate) fn nal_stream(mut out: Vec<u8>, length_size: usize, data: &[u8]) -> Option<Vec<u8>> {
    let mut c = Cur::new(data);
    while c.p < data.len() {
        let len = match length_size {
            1 => u64::from(c.u8()?),
            2 => u64::from(c.u16()?),
            4 => u64::from(c.u32()?),
            _ => return None,
        };
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(c.take(usize::try_from(len).ok()?)?);
    }
    Some(out)
}

/// Profondeur de luminance annoncée par `hvcC` (8 par défaut).
pub(crate) fn hvcc_bits(hvcc: &[u8]) -> u8 {
    hvcc.get(17).map_or(8, |b| 8 + (b & 7))
}

/// Profondeur annoncée par `av1C` (high_bitdepth, twelve_bit).
pub(crate) fn av1c_bits(av1c: &[u8]) -> u8 {
    match av1c.get(2).map_or(0, |b| b & 0x60) {
        0x60 => 12,
        0x40 => 10,
        _ => 8,
    }
}

/// Contenu d'une boîte `colr` → (matrice H.273, plage pleine). `nclx` (ISO)
/// porte la plage ; `nclc` (QuickTime) non : vidéo, donc plage réduite.
pub(crate) fn nclx(colr: &[u8]) -> Option<(u16, bool)> {
    let mut c = Cur::new(colr);
    let kind = c.take(4)?;
    c.u16()?; // primaires
    c.u16()?; // transfert
    let matrix = c.u16()?;
    match kind {
        b"nclx" => Some((matrix, c.u8()? & 0x80 != 0)),
        b"nclc" => Some((matrix, false)),
        _ => None,
    }
}

/// VPS, SPS et PPS de la configuration `hvcC`, en Annex B.
fn parameter_sets(hvcc: &[u8]) -> Option<Vec<u8>> {
    let mut c = Cur::new(hvcc);
    c.take(22)?;
    let arrays = c.u8()?;
    let mut out = Vec::new();
    for _ in 0..arrays {
        c.u8()?; // type de NAL
        let n = c.u16()?;
        for _ in 0..n {
            let len = c.u16()?;
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(c.take(usize::from(len))?);
        }
    }
    (!out.is_empty()).then_some(out)
}

fn parse_iinf(data: &[u8]) -> Option<Vec<(u32, [u8; 4])>> {
    let mut c = Cur::new(data);
    let v = c.u8()?;
    c.take(3)?;
    let _count = if v == 0 { u32::from(c.u16()?) } else { c.u32()? };
    let mut items = Vec::new();
    for (t, d) in c.boxes()? {
        if &t != b"infe" {
            continue;
        }
        let mut e = Cur::new(d);
        let ev = e.u8()?;
        e.take(3)?;
        if ev < 2 {
            continue; // anciennes versions : pas de type d'élément
        }
        let id = e.id(ev >= 3)?;
        e.u16()?; // protection
        items.push((id, e.fourcc()?));
    }
    Some(items)
}

fn parse_iloc(data: &[u8]) -> Option<Vec<Loc>> {
    let mut c = Cur::new(data);
    let v = c.u8()?;
    c.take(3)?;
    if v > 2 {
        return None;
    }
    let a = c.u8()?;
    let b = c.u8()?;
    let (offset_size, length_size, base_size) = (a >> 4, a & 15, b >> 4);
    let index_size = if v >= 1 { b & 15 } else { 0 };
    let count = if v < 2 { u32::from(c.u16()?) } else { c.u32()? } as usize;
    if count > MAX_ENTRIES {
        return None;
    }
    let mut locs = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        let id = c.id(v >= 2)?;
        let method = if v >= 1 { (c.u16()? & 15) as u8 } else { 0 };
        c.u16()?; // référence de données
        let base = c.uint(base_size)?;
        let n = c.u16()? as usize;
        let mut extents = Vec::with_capacity(n.min(1024));
        for _ in 0..n {
            if index_size > 0 {
                c.uint(index_size)?;
            }
            extents.push((c.uint(offset_size)?, c.uint(length_size)?));
        }
        locs.push(Loc { id, method, base, extents });
    }
    Some(locs)
}

fn parse_iref(data: &[u8]) -> Option<Vec<Ref>> {
    let mut c = Cur::new(data);
    let v = c.u8()?;
    c.take(3)?;
    let mut refs = Vec::new();
    for (t, d) in c.boxes()? {
        let mut r = Cur::new(d);
        let from = r.id(v != 0)?;
        let n = r.u16()?;
        let to = (0..n).map(|_| r.id(v != 0)).collect::<Option<Vec<u32>>>()?;
        refs.push((t, from, to));
    }
    Some(refs)
}

fn parse_ipma(data: &[u8]) -> Option<Vec<(u32, Vec<u16>)>> {
    let mut c = Cur::new(data);
    let v = c.u8()?;
    let flags = c.take(3)?[2];
    let count = c.u32()? as usize;
    if count > MAX_ENTRIES {
        return None;
    }
    let mut out = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        let id = c.id(v >= 1)?;
        let n = c.u8()?;
        let list = (0..n)
            .map(|_| if flags & 1 != 0 { c.u16().map(|x| x & 0x7fff) } else { c.u8().map(|x| u16::from(x & 0x7f)) })
            .collect::<Option<Vec<u16>>>()?;
        out.push((id, list));
    }
    Some(out)
}

/// Lit jusqu'à `buf.len()` octets (moins en fin de fichier).
fn read_up_to<R: Read>(r: &mut R, buf: &mut [u8]) -> Option<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Photo HEIC produite par ImageIO (l'encodeur des iPhone) : grille de 6
    /// tuiles 1200×900, vignette 320×240, EXIF (date, GPS), rotation 90° horaire.
    const FIXTURE: &[u8] = include_bytes!("../tests/data/iphone-like.heic");

    /// Lecteur qui compte les octets réellement lus.
    struct Counting<'a> {
        inner: Cursor<&'a [u8]>,
        read: usize,
    }
    impl Read for Counting<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.read += n;
            Ok(n)
        }
    }
    impl Seek for Counting<'_> {
        fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(p)
        }
    }

    #[test]
    fn reads_table_exif_and_thumbnail() {
        assert!(looks_like_heif(&FIXTURE[..64]));
        let mut r = Counting { inner: Cursor::new(FIXTURE), read: 0 };
        let h = Heif::parse(&mut r).expect("table des matières");
        assert_eq!(h.primary, 7);
        assert_eq!(h.item_type(7), Some(*b"grid"));

        let tiff = h.exif_tiff(&mut r).expect("EXIF");
        let ex = exif::Reader::new().read_raw(tiff).expect("TIFF valide");
        let date = ex.get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY).unwrap().display_value().to_string();
        assert!(date.contains("2024-07-14 18:30:05"), "{date}");
        // Table + EXIF seulement : jamais les tuiles de l'image.
        assert!(r.read < 6_000, "{} octets lus", r.read);

        let t = h.thumbnail(&mut r).expect("vignette intégrée");
        assert_eq!((t.pic.width, t.pic.height), (320, 240));
        assert_eq!(t.transforms, vec![Transform::Rotate(3)]);
        assert_eq!(&t.pic.data[..4], &[0, 0, 0, 1]);
        assert_eq!((t.pic.data[4] >> 1) & 0x3f, 32, "le flux commence par le VPS");
    }

    #[test]
    fn hostile_input_never_panics() {
        assert!(Heif::parse(&mut Cursor::new(&b""[..])).is_none());
        // Fichier tronqué n'importe où, octets altérés : jamais de panique ni
        // d'allocation démesurée, au pire `None`.
        for cut in (0..FIXTURE.len()).step_by(37) {
            let mut r = Cursor::new(&FIXTURE[..cut]);
            if let Some(h) = Heif::parse(&mut r) {
                let _ = h.exif_tiff(&mut r);
                let _ = h.thumbnail(&mut r);
            }
        }
        let mut bad = FIXTURE.to_vec();
        for i in (40..1100).step_by(3) {
            let saved = bad[i];
            for v in [0x00, 0xff, 0x7f, 0x01] {
                bad[i] = v;
                let mut r = Cursor::new(&bad[..]);
                if let Some(h) = Heif::parse(&mut r) {
                    let _ = h.exif_tiff(&mut r);
                    let _ = h.thumbnail(&mut r);
                }
            }
            bad[i] = saved;
        }
        // Une taille de boîte énorme n'entraîne aucune allocation.
        let mut huge = FIXTURE[..36].to_vec();
        huge.extend_from_slice(&[0xff, 0xff, 0xff, 0xf0]);
        huge.extend_from_slice(b"meta");
        assert!(Heif::parse(&mut Cursor::new(&huge[..])).is_none());
    }
}
