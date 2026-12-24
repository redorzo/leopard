//! Photos et vidéos : métadonnées (date de prise de vue, GPS, dimensions),
//! index en cache et miniatures générées une seule fois.

use anyhow::{Context, Result, bail};
use ferrite_net::proto::{MediaItem, MediaKind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub fn media_kind(name: &str) -> Option<MediaKind> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "heic" | "heif" | "png" | "webp" | "gif" | "tif" | "tiff" | "avif" | "dng" | "cr2" | "cr3"
        | "nef" | "arw" | "raf" | "orf" | "rw2" => Some(MediaKind::Photo),
        "mp4" | "mov" | "m4v" | "3gp" | "avi" | "mkv" | "webm" | "mts" => Some(MediaKind::Video),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub taken: Option<i64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

impl Meta {
    pub fn into_item(self, path: String, kind: MediaKind, size: u64, mtime: Option<i64>) -> MediaItem {
        MediaItem { path, kind, size, mtime, taken: self.taken, width: self.width, height: self.height, lat: self.lat, lon: self.lon }
    }
}

pub fn read_meta(file: std::fs::File, kind: MediaKind) -> Meta {
    match kind {
        MediaKind::Photo => read_exif(file),
        MediaKind::Video => read_video(file),
    }
}

/// Jours depuis 1970-01-01 (algorithme de H. Hinnant).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn naive_unix(y: i64, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> Option<i64> {
    if !(1900..=2200).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, mo, d) * 86_400 + h as i64 * 3600 + mi as i64 * 60 + s as i64)
}

fn read_exif(file: std::fs::File) -> Meta {
    use exif::{In, Tag, Value};
    let mut r = BufReader::new(file);
    let Ok(ex) = exif::Reader::new().read_from_container(&mut r) else {
        return Meta::default();
    };
    let taken = [Tag::DateTimeOriginal, Tag::DateTimeDigitized, Tag::DateTime].iter().find_map(|t| {
        let f = ex.get_field(*t, In::PRIMARY)?;
        let Value::Ascii(v) = &f.value else { return None };
        let dt = exif::DateTime::from_ascii(v.first()?).ok()?;
        naive_unix(dt.year as i64, dt.month as u32, dt.day as u32, dt.hour as u32, dt.minute as u32, dt.second as u32)
    });
    let uint = |t: Tag| ex.get_field(t, In::PRIMARY).and_then(|f| f.value.get_uint(0));
    let deg = |t: Tag, r: Tag, neg: &str| -> Option<f64> {
        let f = ex.get_field(t, In::PRIMARY)?;
        let Value::Rational(v) = &f.value else { return None };
        if v.len() < 3 || v.iter().any(|x| x.denom == 0) {
            return None;
        }
        let mut val = v[0].to_f64() + v[1].to_f64() / 60.0 + v[2].to_f64() / 3600.0;
        if let Some(rf) = ex.get_field(r, In::PRIMARY) {
            if rf.display_value().to_string().contains(neg) {
                val = -val;
            }
        }
        val.is_finite().then_some(val)
    };
    let lat = deg(Tag::GPSLatitude, Tag::GPSLatitudeRef, "S");
    let lon = deg(Tag::GPSLongitude, Tag::GPSLongitudeRef, "W");
    let (lat, lon) = match (lat, lon) {
        (Some(a), Some(b)) if a.abs() <= 90.0 && b.abs() <= 180.0 && (a, b) != (0.0, 0.0) => (Some(a), Some(b)),
        _ => (None, None),
    };
    Meta {
        taken,
        width: uint(Tag::PixelXDimension).or_else(|| uint(Tag::ImageWidth)),
        height: uint(Tag::PixelYDimension).or_else(|| uint(Tag::ImageLength)),
        lat,
        lon,
    }
}

/// Date de création d'une vidéo MP4/MOV (boîte `moov/mvhd`), sans dépendance.
fn read_video(mut file: std::fs::File) -> Meta {
    fn header(f: &mut std::fs::File, pos: u64, end: u64) -> Option<(u64, [u8; 4], u64)> {
        if pos + 8 > end {
            return None;
        }
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut h = [0u8; 8];
        f.read_exact(&mut h).ok()?;
        let mut size = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
        let typ = [h[4], h[5], h[6], h[7]];
        let mut hdr = 8;
        if size == 1 {
            let mut l = [0u8; 8];
            f.read_exact(&mut l).ok()?;
            size = u64::from_be_bytes(l);
            hdr = 16;
        } else if size == 0 {
            size = end - pos;
        }
        if size < hdr || pos + size > end {
            return None;
        }
        Some((size, typ, hdr))
    }
    let Ok(len) = file.metadata().map(|m| m.len()) else { return Meta::default() };
    let (mut pos, mut end, mut in_moov) = (0u64, len, false);
    for _ in 0..4096 {
        let Some((size, typ, hdr)) = header(&mut file, pos, end) else { break };
        match &typ {
            b"moov" if !in_moov => {
                in_moov = true;
                end = pos + size;
                pos += hdr;
            }
            b"mvhd" if in_moov => {
                let mut v = [0u8; 12];
                if file.read_exact(&mut v).is_err() {
                    break;
                }
                let secs_1904 = if v[0] == 1 {
                    u64::from_be_bytes([v[4], v[5], v[6], v[7], v[8], v[9], v[10], v[11]])
                } else {
                    u32::from_be_bytes([v[4], v[5], v[6], v[7]]) as u64
                };
                let taken = (secs_1904 > 2_082_844_800).then(|| secs_1904 as i64 - 2_082_844_800);
                return Meta { taken, ..Meta::default() };
            }
            _ => pos += size,
        }
    }
    Meta::default()
}

#[derive(Serialize, Deserialize)]
struct CacheEntry {
    size: u64,
    mtime: Option<i64>,
    meta: Meta,
}

/// Index des métadonnées : lire l'EXIF de 20 000 photos ne se fait qu'une fois.
pub struct MediaCache {
    path: PathBuf,
    map: Mutex<HashMap<String, CacheEntry>>,
    dirty: AtomicBool,
}

impl MediaCache {
    pub fn open(path: PathBuf) -> Self {
        let map = std::fs::read(&path).ok().and_then(|b| postcard::from_bytes(&b).ok()).unwrap_or_default();
        MediaCache { path, map: Mutex::new(map), dirty: AtomicBool::new(false) }
    }

    pub fn key(share: &str, rel: &str) -> String {
        format!("{share}\0{rel}")
    }

    pub fn get(&self, key: &str, size: u64, mtime: Option<i64>) -> Option<Meta> {
        let map = self.map.lock().ok()?;
        map.get(key).filter(|e| e.size == size && e.mtime == mtime).map(|e| e.meta.clone())
    }

    pub fn put(&self, key: String, size: u64, mtime: Option<i64>, meta: Meta) {
        if let Ok(mut map) = self.map.lock() {
            map.insert(key, CacheEntry { size, mtime, meta });
            self.dirty.store(true, Ordering::Relaxed);
        }
    }

    pub fn save(&self) {
        if !self.dirty.swap(false, Ordering::Relaxed) {
            return;
        }
        let bytes = match self.map.lock() {
            Ok(map) => postcard::to_allocvec(&*map),
            Err(_) => return,
        };
        if let Ok(bytes) = bytes {
            let tmp = self.path.with_extension("tmp");
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }
}

/// Cache disque des miniatures + limite de générations simultanées.
pub struct Thumbs {
    pub dir: PathBuf,
    pub sem: tokio::sync::Semaphore,
}

impl Thumbs {
    pub fn new(dir: PathBuf) -> Self {
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
        Thumbs { dir, sem: tokio::sync::Semaphore::new(n) }
    }

    pub fn cache_path(&self, key: &str) -> PathBuf {
        self.dir.join(&key[..2]).join(format!("{key}.jpg"))
    }
}

/// Lance un outil externe avec délai maximum (pas de shell : aucune injection possible).
async fn run(cmd: &str, args: &[&std::ffi::OsStr]) -> Result<()> {
    let mut c = tokio::process::Command::new(cmd);
    c.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    c.kill_on_drop(true);
    let status = tokio::time::timeout(Duration::from_secs(45), c.status())
        .await
        .context("délai dépassé")?
        .with_context(|| format!("{cmd} introuvable"))?;
    if !status.success() {
        bail!("{cmd} a échoué ({status})");
    }
    Ok(())
}

/// Génère une miniature JPEG de `input` (chemin absolu vérifié par l'appelant) dans `out`.
pub async fn generate(input: &Path, kind: MediaKind, max: u32, out: &Path) -> Result<()> {
    let max_s = max.to_string();
    let os = |s: &str| std::ffi::OsString::from(s);
    #[cfg(target_os = "macos")]
    {
        let res: Result<()> = match kind {
            // ImageIO via sips : JPEG, HEIC, RAW, PNG… avec décodage matériel.
            MediaKind::Photo => {
                run(
                    "sips",
                    &[&os("-s"), &os("format"), &os("jpeg"), &os("-s"), &os("formatOptions"), &os("80"), &os("-Z"), &os(&max_s), input.as_os_str(), &os("--out"), out.as_os_str()],
                )
                .await
            }
            // Quick Look produit une image de la vidéo, convertie ensuite en JPEG.
            MediaKind::Video => {
                let tmp = out.with_extension("ql");
                let _ = std::fs::create_dir_all(&tmp);
                let r = async {
                    run("qlmanage", &[&os("-t"), &os("-s"), &os(&max_s), &os("-o"), tmp.as_os_str(), input.as_os_str()]).await?;
                    let png = std::fs::read_dir(&tmp)?.filter_map(|e| e.ok()).map(|e| e.path()).next().context("aucune image produite")?;
                    run("sips", &[&os("-s"), &os("format"), &os("jpeg"), &os("-s"), &os("formatOptions"), &os("80"), png.as_os_str(), &os("--out"), out.as_os_str()]).await
                }
                .await;
                let _ = std::fs::remove_dir_all(&tmp);
                r
            }
        };
        if res.is_ok() && out.exists() {
            return Ok(());
        }
    }
    // Repli universel (Linux, NAS…) : ffmpeg sait lire images et vidéos.
    // `format=yuvj420p` : certaines vidéos (YUV « limité ») sont sinon refusées par l'encodeur JPEG.
    let scale = format!("scale='min({max},iw)':'min({max},ih)':force_original_aspect_ratio=decrease,format=yuvj420p");
    let mut args: Vec<std::ffi::OsString> = vec![os("-nostdin"), os("-loglevel"), os("error"), os("-y")];
    if kind == MediaKind::Video {
        args.extend([os("-ss"), os("1")]);
    }
    args.extend([os("-i"), input.as_os_str().to_owned(), os("-frames:v"), os("1"), os("-vf"), os(&scale), os("-q:v"), os("4"), out.as_os_str().to_owned()]);
    let refs: Vec<&std::ffi::OsStr> = args.iter().map(|a| a.as_os_str()).collect();
    run("ffmpeg", &refs).await.context("aucun générateur de miniatures disponible (installez ffmpeg)")?;
    if !out.exists() {
        bail!("miniature non produite");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(naive_unix(1970, 1, 1, 0, 0, 0), Some(0));
        assert_eq!(naive_unix(2024, 8, 3, 14, 30, 0), Some(1_722_695_400));
        assert_eq!(naive_unix(0, 1, 1, 0, 0, 0), None);
        assert_eq!(media_kind("IMG_0001.HEIC"), Some(MediaKind::Photo));
        assert_eq!(media_kind("clip.MOV"), Some(MediaKind::Video));
        assert_eq!(media_kind("notes.txt"), None);
    }
}
