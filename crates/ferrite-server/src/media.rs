//! Photos et vidéos : métadonnées (date de prise de vue, GPS, dimensions),
//! index en cache et miniatures générées une seule fois.

use anyhow::{Context, Result, bail};
use ferrite_net::proto::{MediaItem, MediaKind};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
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

/// Octets lus au plus pour trouver l'EXIF : `kamadak-exif` charge les TIFF
/// et RAW en entier (et un HEIF forgé peut le pousser à faire de même).
pub const EXIF_READ_LIMIT: u64 = 16 * 1024 * 1024;

/// Lecteur tronqué à `cap` octets : au-delà, fin de fichier. `Seek` est
/// conservé (et calculé sur la longueur tronquée pour `SeekFrom::End`).
pub struct Capped<R> {
    inner: R,
    pos: u64,
    cap: u64,
}

impl<R: Read + Seek> Capped<R> {
    pub fn new(mut inner: R, cap: u64) -> std::io::Result<Self> {
        let pos = inner.stream_position()?;
        Ok(Capped { inner, pos, cap })
    }
}

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.cap.saturating_sub(self.pos);
        if left == 0 || buf.is_empty() {
            return Ok(0);
        }
        let want = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..want])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl<R: Seek> Seek for Capped<R> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let target = match pos {
            SeekFrom::Start(p) => p,
            SeekFrom::Current(d) => self.pos.checked_add_signed(d).ok_or(std::io::ErrorKind::InvalidInput)?,
            SeekFrom::End(d) => {
                let len = self.inner.seek(SeekFrom::End(0))?.min(self.cap);
                len.checked_add_signed(d).ok_or(std::io::ErrorKind::InvalidInput)?
            }
        };
        self.pos = self.inner.seek(SeekFrom::Start(target))?;
        Ok(self.pos)
    }
}

fn read_exif(file: std::fs::File) -> Meta {
    use exif::{In, Tag, Value};
    let Ok(capped) = Capped::new(file, EXIF_READ_LIMIT) else { return Meta::default() };
    let mut r = BufReader::new(capped);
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
        if let Some(rf) = ex.get_field(r, In::PRIMARY)
            && rf.display_value().to_string().contains(neg)
        {
            val = -val;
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

#[derive(Clone, Serialize, Deserialize)]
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
    /// Une seule sauvegarde à la fois (la table, elle, reste disponible).
    save_lock: Mutex<()>,
}

impl MediaCache {
    pub fn open(path: PathBuf) -> Self {
        let map = std::fs::read(&path).ok().and_then(|b| postcard::from_bytes(&b).ok()).unwrap_or_default();
        MediaCache { path, map: Mutex::new(map), dirty: AtomicBool::new(false), save_lock: Mutex::new(()) }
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

    pub fn len(&self) -> usize {
        self.map.lock().map(|m| m.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Après un parcours complet de `share` à partir de `root` (`""` = tout le
    /// partage) : retire les entrées des fichiers qui n'ont pas été revus.
    pub fn prune(&self, share: &str, root: &str, seen: &HashSet<String>) {
        let prefix = if root.is_empty() { Self::key(share, "") } else { Self::key(share, &format!("{root}/")) };
        if let Ok(mut map) = self.map.lock() {
            let before = map.len();
            map.retain(|k, _| !k.starts_with(&prefix) || seen.contains(k));
            if map.len() != before {
                self.dirty.store(true, Ordering::Relaxed);
            }
        }
    }

    /// Sauvegarde atomique (temporaire au nom unique) ; la table est copiée
    /// sous le verrou puis sérialisée hors verrou.
    pub fn save(&self) {
        let Ok(_saving) = self.save_lock.lock() else { return };
        if !self.dirty.swap(false, Ordering::Relaxed) {
            return;
        }
        let snapshot = match self.map.lock() {
            Ok(map) => map.clone(),
            Err(_) => return,
        };
        let ok = postcard::to_allocvec(&snapshot).ok().is_some_and(|bytes| crate::fsutil::write_atomic(&self.path, &bytes).is_ok());
        if !ok {
            self.dirty.store(true, Ordering::Relaxed); // nouvel essai à la prochaine sauvegarde
        }
    }
}

/// Côtés de miniature servis : toute demande est arrondie vers le haut à
/// l'une de ces tailles, ce qui borne le nombre de variantes en cache.
pub const THUMB_SIZES: [u32; 5] = [128, 256, 512, 1024, 2048];

pub fn round_thumb_size(max: u32) -> u32 {
    THUMB_SIZES.iter().copied().find(|&s| max <= s).unwrap_or(2048)
}

/// Cache disque des miniatures + limite de générations simultanées.
pub struct Thumbs {
    pub dir: PathBuf,
    pub sem: tokio::sync::Semaphore,
    /// Taille maximale du cache, en octets.
    pub max_bytes: u64,
}

/// Sous-dossier des copies privées et images intermédiaires (jamais servi).
const WORK_DIR: &str = ".work";

impl Thumbs {
    pub fn new(dir: PathBuf, max_bytes: u64) -> Self {
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
        Thumbs { dir, sem: tokio::sync::Semaphore::new(n), max_bytes }
    }

    pub fn cache_path(&self, key: &str) -> PathBuf {
        self.dir.join(&key[..2]).join(format!("{key}.jpg"))
    }

    /// Dossier de travail privé (copies temporaires des originaux).
    pub fn work_dir(&self) -> PathBuf {
        self.dir.join(WORK_DIR)
    }

    /// Supprime les miniatures les plus anciennes au-delà de `max_bytes`
    /// (jusqu'à 90 % du plafond), ainsi que les fichiers temporaires abandonnés.
    /// `startup` : aucune génération n'est en cours, le dossier de travail est vidé.
    /// Renvoie le nombre de fichiers supprimés.
    pub fn purge(&self, startup: bool) -> usize {
        use std::time::SystemTime;
        let now = SystemTime::now();
        let stale = |t: SystemTime| now.duration_since(t).is_ok_and(|d| d > Duration::from_secs(3600));
        let mut removed = 0;
        let work = self.work_dir();
        if let Ok(rd) = std::fs::read_dir(&work) {
            for e in rd.flatten() {
                let old = e.metadata().and_then(|m| m.modified()).map(stale).unwrap_or(true);
                if startup || old {
                    let p = e.path();
                    let r = if e.file_type().is_ok_and(|t| t.is_dir()) { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
                    removed += usize::from(r.is_ok());
                }
            }
        }
        let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
        let mut total = 0u64;
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return removed };
        for sub in rd.flatten() {
            let name = sub.file_name();
            let name = name.to_string_lossy();
            if name.len() != 2 || !sub.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(sub.path()) else { continue };
            for e in rd.flatten() {
                let Ok(md) = e.metadata() else { continue };
                if !md.is_file() {
                    continue;
                }
                let mtime = md.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                let fname = e.file_name();
                if fname.to_string_lossy().ends_with(".part.jpg") {
                    // Génération interrompue (arrêt brutal) : temporaire orphelin.
                    if (startup || stale(mtime)) && std::fs::remove_file(e.path()).is_ok() {
                        removed += 1;
                    }
                    continue;
                }
                total += md.len();
                files.push((mtime, md.len(), e.path()));
            }
        }
        if total <= self.max_bytes {
            return removed;
        }
        let target = self.max_bytes / 10 * 9;
        files.sort_by_key(|(t, _, _)| *t);
        for (_, len, path) in files {
            if total <= target {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                total -= len;
                removed += 1;
            }
        }
        removed
    }
}

/// Descripteur transmis aux outils externes : ils lisent `/dev/fd/3`.
const CHILD_FD: libc::c_int = 3;

/// Lance un outil externe avec délai maximum (pas de shell : aucune injection
/// possible). Si `input` est fourni, l'outil le reçoit comme descripteur n° 3
/// (`/dev/fd/3`) : il lit exactement le fichier ouvert dans le bac à sable,
/// jamais un chemin qui pourrait être remplacé entre-temps.
async fn run(cmd: &str, args: &[&OsStr], input: Option<&OwnedFd>) -> Result<()> {
    let mut c = tokio::process::Command::new(cmd);
    c.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    c.kill_on_drop(true);
    if let Some(fd) = input {
        let raw = fd.as_raw_fd();
        // SAFETY : la fermeture s'exécute dans l'enfant entre fork et exec ;
        // elle n'appelle que `dup2` et `fcntl`, sûrs à ce moment-là. `fd`
        // reste ouvert dans le parent jusqu'à la fin de la commande.
        unsafe {
            c.pre_exec(move || {
                if raw == CHILD_FD {
                    // Déjà au bon numéro : il suffit de le rendre héritable.
                    let flags = libc::fcntl(raw, libc::F_GETFD);
                    if flags < 0 || libc::fcntl(raw, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                } else if libc::dup2(raw, CHILD_FD) < 0 {
                    // `dup2` crée la copie sans FD_CLOEXEC : elle survit à exec.
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let status = tokio::time::timeout(Duration::from_secs(45), c.status())
        .await
        .context("délai dépassé")?
        .with_context(|| format!("{cmd} introuvable"))?;
    if !status.success() {
        bail!("{cmd} a échoué ({status})");
    }
    Ok(())
}

/// Copie du descripteur au-dessus des descripteurs standard (≥ 10, fermée à
/// l'exec) : elle ne peut pas entrer en collision avec 0, 1, 2 ni 3 dans l'enfant.
fn high_fd(file: &std::fs::File) -> Result<OwnedFd> {
    // SAFETY : `file` est un descripteur valide ; F_DUPFD_CLOEXEC en renvoie un nouveau.
    let fd = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 10) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error()).context("duplication du descripteur");
    }
    // SAFETY : descripteur neuf, possédé uniquement ici.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn rewind(fd: &OwnedFd) {
    // SAFETY : descripteur valide. `/dev/fd/N` partage la position sous macOS.
    unsafe { libc::lseek(fd.as_raw_fd(), 0, libc::SEEK_SET) };
}

/// Extension sûre (alphanumérique, courte) reprise du nom d'origine : ImageIO
/// s'en sert pour reconnaître certains formats RAW.
fn safe_ext(ext: &str) -> String {
    let e: String = ext.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect::<String>().to_ascii_lowercase();
    if e.is_empty() { "img".into() } else { e }
}

/// Plafond de la copie privée quand le clonage instantané est impossible.
const MAX_PRIVATE_COPY: u64 = 1024 * 1024 * 1024;

/// Copie privée du fichier ouvert, dans le dossier de travail du serveur :
/// clone instantané (APFS) si possible, sinon copie depuis le descripteur.
#[cfg(target_os = "macos")]
fn private_copy(file: &std::fs::File, work: &Path, ext: &str) -> Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::create_dir_all(work)?;
    let name = format!("{}.{}", ferrite_net::crypto::b64(&ferrite_net::crypto::random_bytes::<12>()), safe_ext(ext));
    let dest = work.join(&name);
    let dirf = std::fs::File::open(work)?;
    let cname = std::ffi::CString::new(std::ffi::OsStr::new(&name).as_bytes())?;
    // SAFETY : descripteurs valides, nom C valide ; la destination n'existe pas.
    if unsafe { libc::fclonefileat(file.as_raw_fd(), dirf.as_raw_fd(), cname.as_ptr(), 0) } == 0 {
        return Ok(dest);
    }
    if file.metadata()?.len() > MAX_PRIVATE_COPY {
        bail!("fichier trop volumineux pour une miniature");
    }
    let res = (|| -> std::io::Result<()> {
        let mut src = file;
        src.seek(SeekFrom::Start(0))?;
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&dest)?;
        std::io::copy(&mut src.take(MAX_PRIVATE_COPY), &mut out)?;
        Ok(())
    })();
    if let Err(e) = res {
        let _ = std::fs::remove_file(&dest);
        return Err(e).context("copie privée");
    }
    Ok(dest)
}

/// Génère une miniature JPEG de `file` (ouvert par l'appelant dans le bac à
/// sable) dans `out`. Aucun chemin du partage n'est jamais transmis aux outils :
/// - `sips` refuse `/dev/fd/N` (il reconstruit un chemin à partir du
///   descripteur) : il travaille sur une copie privée faite depuis le descripteur ;
/// - `qlmanage` et `ffmpeg` lisent `/dev/fd/3`, hérité du serveur.
pub async fn generate(file: std::fs::File, ext: &str, kind: MediaKind, max: u32, out: &Path, work: &Path) -> Result<()> {
    let fd = high_fd(&file)?;
    #[cfg(target_os = "macos")]
    {
        // sips peut répondre 0 sans rien produire : on vérifie la sortie.
        if generate_apple(&file, &fd, ext, kind, max, out, work).await.is_ok() && out.exists() {
            return Ok(());
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (ext, work, &file);
    generate_ffmpeg(&fd, kind, max, out).await
}

fn os(s: &str) -> std::ffi::OsString {
    std::ffi::OsString::from(s)
}

fn dev_fd() -> std::ffi::OsString {
    os(&format!("/dev/fd/{CHILD_FD}"))
}

/// macOS : ImageIO (sips) pour les photos, Quick Look pour les vidéos.
#[cfg(target_os = "macos")]
async fn generate_apple(file: &std::fs::File, fd: &OwnedFd, ext: &str, kind: MediaKind, max: u32, out: &Path, work: &Path) -> Result<()> {
    let max_s = max.to_string();
    match kind {
        // ImageIO via sips : JPEG, HEIC, RAW, PNG… avec décodage matériel.
        MediaKind::Photo => {
            let (ext, work, src) = (ext.to_string(), work.to_path_buf(), file.try_clone()?);
            let copy = tokio::task::spawn_blocking(move || private_copy(&src, &work, &ext)).await??;
            let r = run(
                "sips",
                &[&os("-s"), &os("format"), &os("jpeg"), &os("-s"), &os("formatOptions"), &os("80"), &os("-Z"), &os(&max_s), copy.as_os_str(), &os("--out"), out.as_os_str()],
                None,
            )
            .await;
            let _ = std::fs::remove_file(&copy);
            r
        }
        // Quick Look produit une image de la vidéo, convertie ensuite en JPEG.
        MediaKind::Video => {
            let tmp = work.join(format!("{}.ql", ferrite_net::crypto::b64(&ferrite_net::crypto::random_bytes::<12>())));
            let r = async {
                std::fs::create_dir_all(&tmp)?;
                rewind(fd);
                run("qlmanage", &[&os("-t"), &os("-s"), &os(&max_s), &os("-o"), tmp.as_os_str(), &dev_fd()], Some(fd)).await?;
                let png = std::fs::read_dir(&tmp)?.filter_map(|e| e.ok()).map(|e| e.path()).next().context("aucune image produite")?;
                run("sips", &[&os("-s"), &os("format"), &os("jpeg"), &os("-s"), &os("formatOptions"), &os("80"), png.as_os_str(), &os("--out"), out.as_os_str()], None).await
            }
            .await;
            let _ = std::fs::remove_dir_all(&tmp);
            r
        }
    }
}

/// Repli universel (Linux, NAS…) : ffmpeg sait lire images et vidéos.
async fn generate_ffmpeg(fd: &OwnedFd, kind: MediaKind, max: u32, out: &Path) -> Result<()> {
    // `format=yuvj420p` : certaines vidéos (YUV « limité ») sont sinon refusées par l'encodeur JPEG.
    let scale = format!("scale='min({max},iw)':'min({max},ih)':force_original_aspect_ratio=decrease,format=yuvj420p");
    let mut args: Vec<std::ffi::OsString> = vec![os("-nostdin"), os("-loglevel"), os("error"), os("-y")];
    if kind == MediaKind::Video {
        args.extend([os("-ss"), os("1")]);
    }
    args.extend([os("-i"), dev_fd(), os("-frames:v"), os("1"), os("-vf"), os(&scale), os("-q:v"), os("4"), out.as_os_str().to_owned()]);
    let refs: Vec<&OsStr> = args.iter().map(|a| a.as_os_str()).collect();
    rewind(fd);
    run("ffmpeg", &refs, Some(fd)).await.context("aucun générateur de miniatures disponible (installez ffmpeg)")?;
    if !out.exists() {
        bail!("miniature non produite");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_sizes_are_rounded_up() {
        assert_eq!(round_thumb_size(0), 128);
        assert_eq!(round_thumb_size(64), 128);
        assert_eq!(round_thumb_size(128), 128);
        assert_eq!(round_thumb_size(129), 256);
        assert_eq!(round_thumb_size(300), 512);
        assert_eq!(round_thumb_size(1024), 1024);
        assert_eq!(round_thumb_size(1500), 2048);
        assert_eq!(round_thumb_size(u32::MAX), 2048);
    }

    /// Flux virtuel de `len` octets (un en-tête TIFF puis des zéros) qui compte
    /// les octets réellement lus, sans rien allouer.
    struct Virtual {
        pos: u64,
        len: u64,
        read: u64,
    }

    impl Read for Virtual {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(self.len.saturating_sub(self.pos) as usize);
            for (i, b) in buf[..n].iter_mut().enumerate() {
                *b = *b"II*\0\x08\0\0\0".get((self.pos as usize) + i).unwrap_or(&0);
            }
            self.pos += n as u64;
            self.read += n as u64;
            Ok(n)
        }
    }

    impl Seek for Virtual {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
            self.pos = match pos {
                SeekFrom::Start(p) => p,
                SeekFrom::End(d) => self.len.checked_add_signed(d).unwrap(),
                SeekFrom::Current(d) => self.pos.checked_add_signed(d).unwrap(),
            };
            Ok(self.pos)
        }
    }

    #[test]
    fn exif_reads_are_capped() {
        // Un « x.jpg » forgé commençant par II*\0 : kamadak-exif lirait tout.
        let mut v = Virtual { pos: 0, len: 256 * 1024 * 1024, read: 0 };
        {
            let capped = Capped::new(&mut v, EXIF_READ_LIMIT).unwrap();
            let _ = exif::Reader::new().read_from_container(&mut BufReader::new(capped));
        }
        assert!(v.read <= EXIF_READ_LIMIT, "{} octets lus", v.read);
        assert!(v.read > 0);

        // Comportement du lecteur tronqué : fin au plafond, Seek conservé.
        let mut c = Capped::new(std::io::Cursor::new(vec![7u8; 100]), 10).unwrap();
        let mut all = Vec::new();
        c.read_to_end(&mut all).unwrap();
        assert_eq!(all.len(), 10);
        assert_eq!(c.seek(SeekFrom::End(-4)).unwrap(), 6);
        assert_eq!(c.read(&mut [0u8; 32]).unwrap(), 4);
        assert_eq!(c.seek(SeekFrom::Start(50)).unwrap(), 50);
        assert_eq!(c.read(&mut [0u8; 32]).unwrap(), 0, "au-delà du plafond : fin de fichier");
    }

    #[test]
    fn media_cache_prunes_after_full_sweep_and_saves_atomically() {
        let dir = std::env::temp_dir().join(format!("ferrite-mcache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let c = MediaCache::open(dir.join("media-index.bin"));
        for k in ["a/1.jpg", "a/2.jpg", "b/3.jpg"] {
            c.put(MediaCache::key("p", k), 1, None, Meta::default());
        }
        c.put(MediaCache::key("autre", "a/1.jpg"), 1, None, Meta::default());
        // Parcours complet de « a » : 2.jpg a disparu.
        c.prune("p", "a", &HashSet::from([MediaCache::key("p", "a/1.jpg")]));
        assert!(c.get(&MediaCache::key("p", "a/2.jpg"), 1, None).is_none());
        assert!(c.get(&MediaCache::key("p", "b/3.jpg"), 1, None).is_some(), "hors du parcours : conservé");
        // Parcours complet du partage entier.
        c.prune("p", "", &HashSet::new());
        assert_eq!(c.len(), 1, "seul l'autre partage reste");
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    c.put(MediaCache::key("autre", "x.jpg"), 2, None, Meta::default());
                    c.save();
                });
            }
        });
        assert_eq!(MediaCache::open(dir.join("media-index.bin")).len(), 2);
        let tmp_left = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).any(|e| e.file_name().to_string_lossy().ends_with(".tmp"));
        assert!(!tmp_left);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn thumbnail_purge_keeps_the_cache_under_its_limit() {
        let dir = std::env::temp_dir().join(format!("ferrite-tpurge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let t = Thumbs::new(dir.clone(), 10_000);
        let now = std::time::SystemTime::now();
        for i in 0..20u64 {
            let key = format!("{:02x}{:062}", i % 4, i);
            let p = t.cache_path(&key);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, vec![0u8; 1000]).unwrap();
            let f = std::fs::File::options().write(true).open(&p).unwrap();
            f.set_modified(now - Duration::from_secs(1000 - i)).unwrap();
        }
        std::fs::create_dir_all(t.work_dir()).unwrap();
        std::fs::write(t.work_dir().join("copie.jpg"), b"x").unwrap();
        let removed = t.purge(true);
        assert!(!t.work_dir().join("copie.jpg").exists(), "dossier de travail vidé au démarrage");
        let left: Vec<_> = (0..20u64).filter(|i| t.cache_path(&format!("{:02x}{:062}", i % 4, i)).exists()).collect();
        assert_eq!(left.len(), 9, "90 % du plafond");
        assert_eq!(left, (11..20).collect::<Vec<_>>(), "les plus récentes sont gardées");
        assert_eq!(removed, 12);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    fn sips_dims(p: &Path) -> (u32, u32) {
        let out = std::process::Command::new("sips").args(["-g", "pixelWidth", "-g", "pixelHeight"]).arg(p).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let get = |k: &str| text.lines().find_map(|l| l.trim().strip_prefix(k)).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
        (get("pixelWidth:"), get("pixelHeight:"))
    }

    /// Les outils ne reçoivent que le descripteur : remplacer le fichier par un
    /// lien vers l'extérieur après l'ouverture ne change pas ce qui est lu.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn thumbnails_use_the_open_descriptor_only() {
        let base = std::env::temp_dir().join(format!("ferrite-thumbfd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("partage")).unwrap();
        let icon = "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/GenericFolderIcon.icns";
        let photo = base.join("partage/carre.jpg");
        let ok = std::process::Command::new("sips").args(["-s", "format", "jpeg", "-Z", "600", icon, "--out"]).arg(&photo).output().is_ok_and(|o| o.status.success());
        if !ok {
            eprintln!("sips indisponible : test ignoré");
            return;
        }
        let wide = base.join("secret-large.jpg");
        assert!(std::process::Command::new("sips").args(["-z", "100", "300"]).arg(&photo).arg("--out").arg(&wide).output().unwrap().status.success());

        let file = std::fs::File::open(&photo).unwrap();
        // Attaque : le chemin désigne maintenant un fichier hors du partage.
        std::fs::rename(&photo, base.join("partage/ailleurs.jpg")).unwrap();
        std::os::unix::fs::symlink(&wide, &photo).unwrap();

        let work = base.join("work");
        let fd = high_fd(&file).unwrap();
        let out = base.join("sips.jpg");
        generate_apple(&file, &fd, "jpg", MediaKind::Photo, 128, &out, &work).await.unwrap();
        assert_eq!(sips_dims(&out), (128, 128), "sips a lu le fichier ouvert, pas le lien");
        assert_eq!(std::fs::read_dir(&work).map(|r| r.count()).unwrap_or(0), 0, "copie privée supprimée");

        if std::process::Command::new("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success()) {
            let out = base.join("ffmpeg.jpg");
            generate_ffmpeg(&fd, MediaKind::Photo, 128, &out).await.unwrap();
            assert_eq!(sips_dims(&out), (128, 128), "ffmpeg a lu /dev/fd/3");
            // Vidéo : Quick Look puis ffmpeg, toujours par le descripteur.
            let video = base.join("partage/clip.mp4");
            let made = std::process::Command::new("ffmpeg")
                .args(["-nostdin", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=duration=2:size=320x240:rate=25", "-pix_fmt", "yuv420p"])
                .arg(&video)
                .status()
                .is_ok_and(|s| s.success());
            assert!(made);
            let vfile = std::fs::File::open(&video).unwrap();
            std::fs::remove_file(&video).unwrap(); // plus aucun chemin : seul le descripteur reste
            let vfd = high_fd(&vfile).unwrap();
            let out = base.join("ql.jpg");
            generate_apple(&vfile, &vfd, "mp4", MediaKind::Video, 256, &out, &work).await.unwrap();
            assert_eq!(sips_dims(&out), (256, 192), "Quick Look a lu /dev/fd/3");
            let out = base.join("ffv.jpg");
            generate_ffmpeg(&vfd, MediaKind::Video, 256, &out).await.unwrap();
            assert_eq!(sips_dims(&out), (256, 192));
        }
        let _ = std::fs::remove_dir_all(&base);
    }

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
