//! Photos et vidéos : métadonnées (date de prise de vue, GPS, dimensions),
//! index en cache et miniatures générées une seule fois.

use anyhow::{Context, Result, bail};
use ferrite_net::proto::{MediaItem, MediaKind};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io::{Read, Seek, SeekFrom};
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

/// Fil courant à basse priorité : processeur (nice 10) et disque (Linux :
/// classe « best effort » la plus basse), pour les travaux de fond.
pub fn lower_thread_priority() {
    // SAFETY : appels système sans pointeur, sur le fil courant (qui = 0).
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
        #[cfg(target_os = "linux")]
        libc::syscall(libc::SYS_ioprio_set, 1 /* IOPRIO_WHO_PROCESS */, 0, (2 << 13) | 7 /* BE, niveau 7 */);
    }
}

/// Métadonnées d'une photo, quel que soit son format : seuls les en-têtes et
/// le bloc EXIF sont lus (quelques Ko), jamais l'image (voir `imgmeta`).
fn read_exif(mut file: std::fs::File) -> Meta {
    use crate::imgmeta::{self, Format};
    // Lecture ponctuelle : pas de lecture anticipée du noyau (sur disque dur,
    // elle doublait les octets lus sans rien apporter).
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY : descripteur valide, simple conseil au noyau.
        unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_RANDOM) };
    }
    let mut buf = vec![0u8; imgmeta::HEAD];
    let n = imgmeta::read_up_to(&mut file, &mut buf);
    let head = &buf[..n];
    let fmt = imgmeta::sniff(head);
    // Un bloc incomplet (TIFF tronqué) donne ce qui a pu être lu.
    let parse = |tiff: Vec<u8>| exif::Reader::new().continue_on_error(true).read_raw(tiff).or_else(|e| e.distill_partial_result(|_| {})).ok();
    if fmt == Format::Heif {
        // Table des matières HEIF : seul le bloc EXIF est lu.
        return crate::heif::Heif::parse(&mut file)
            .and_then(|h| h.exif_tiff(&mut file))
            .and_then(parse)
            .map(|ex| meta_from_exif(&ex))
            .unwrap_or_default();
    }
    let mut src = imgmeta::Src::new(&mut file, head);
    let mut meta = imgmeta::exif_tiff(&mut src, fmt).and_then(parse).map(|ex| meta_from_exif(&ex)).unwrap_or_default();
    // TIFF/RAW dont les IFD utiles dépassent le premier bloc : 1 Mo, pas plus.
    if fmt == Format::Tiff
        && meta.taken.is_none()
        && n == imgmeta::HEAD
        && let Some(ex) = imgmeta::tiff_head(&mut src, imgmeta::TIFF_PREFIX).and_then(parse)
    {
        meta = meta_from_exif(&ex);
    }
    // Sans EXIF (captures d'écran, GIF, WebP) : dimensions de l'en-tête.
    if meta.width.is_none()
        && let Some((w, h)) = imgmeta::dims(&mut src, fmt)
    {
        meta.width = Some(w);
        meta.height = Some(h);
    }
    meta
}

fn meta_from_exif(ex: &exif::Exif) -> Meta {
    use exif::{In, Tag, Value};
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
/// 1080 : la largeur du fil de l'app (comme Instagram) ; elle était arrondie
/// à 2048, soit des images 3,6 fois plus lourdes que nécessaire.
pub const THUMB_SIZES: [u32; 5] = [128, 256, 512, 1080, 2048];

pub fn round_thumb_size(max: u32) -> u32 {
    THUMB_SIZES.iter().copied().find(|&s| max <= s).unwrap_or(2048)
}

/// Cache disque des miniatures + limite de générations simultanées.
pub struct Thumbs {
    pub dir: PathBuf,
    pub sem: tokio::sync::Semaphore,
    /// Générations d'avance simultanées (au plus la moitié de `sem` : les
    /// demandes de l'app trouvent toujours des places libres).
    pub background: std::sync::Arc<tokio::sync::Semaphore>,
    /// Préparations d'avance en cours (partage + dossier) : une seule à la fois.
    pub warming: Mutex<HashSet<String>>,
    /// Miniatures impossibles à produire (format non pris en charge, fichier
    /// abîmé) : on ne relance pas l'outil à chaque demande. La clé inclut
    /// taille et date du fichier : un fichier modifié est retenté.
    pub failed: Mutex<HashSet<String>>,
    /// Verrous par miniature (répartis par condensé de la clé) : deux demandes
    /// de la même miniature ne la génèrent qu'une fois, la seconde attend.
    locks: Vec<tokio::sync::Mutex<()>>,
    /// Taille maximale du cache, en octets.
    pub max_bytes: u64,
}

/// Sous-dossier des copies privées et images intermédiaires (jamais servi).
const WORK_DIR: &str = ".work";

impl Thumbs {
    pub fn new(dir: PathBuf, max_bytes: u64) -> Self {
        // Outils lancés avec un seul fil d'exécution chacun : la moitié des cœurs
        // en parallèle occupe bien la machine sans l'étouffer.
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        let n = (cores / 2).clamp(2, 12);
        Thumbs {
            dir,
            sem: tokio::sync::Semaphore::new(n),
            background: std::sync::Arc::new(tokio::sync::Semaphore::new((n / 2).max(1))),
            warming: Mutex::new(HashSet::new()),
            failed: Mutex::new(HashSet::new()),
            locks: (0..1024).map(|_| tokio::sync::Mutex::new(())).collect(),
            max_bytes,
        }
    }

    /// Verrou de génération de la miniature `key` (condensé hexadécimal).
    pub fn lock_for(&self, key: &str) -> &tokio::sync::Mutex<()> {
        let n = usize::from_str_radix(&key[..4], 16).unwrap_or(0);
        &self.locks[n % self.locks.len()]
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
async fn run(cmd: impl AsRef<OsStr>, args: &[&OsStr], input: Option<&OwnedFd>) -> Result<()> {
    let cmd = cmd.as_ref();
    let name = Path::new(cmd).file_name().unwrap_or(cmd).to_string_lossy().into_owned();
    let mut c = tokio::process::Command::new(cmd);
    c.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    c.kill_on_drop(true);
    // Priorité basse : les miniatures ne doivent jamais ralentir les autres
    // services de la machine (sites, machines virtuelles…).
    // Mémoire plafonnée (Linux) : une image piégée ou démesurée fait échouer
    // l'outil au lieu d'épuiser la machine.
    #[cfg(target_os = "linux")]
    let limit = crate::memguard::helper_limit() as libc::rlim_t;
    // SAFETY : `setpriority` et `setrlimit` sont de simples appels système,
    // sûrs entre fork et exec (aucune allocation, aucun verrou).
    unsafe {
        c.pre_exec(move || {
            libc::setpriority(libc::PRIO_PROCESS, 0, 10);
            #[cfg(target_os = "linux")]
            libc::setrlimit(libc::RLIMIT_DATA, &libc::rlimit { rlim_cur: limit, rlim_max: limit });
            Ok(())
        });
    }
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
        .with_context(|| format!("{name} introuvable"))?;
    if !status.success() {
        bail!("{name} a échoué ({status})");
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
#[cfg(target_os = "macos")]
fn safe_ext(ext: &str) -> String {
    let e: String = ext.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect::<String>().to_ascii_lowercase();
    if e.is_empty() { "img".into() } else { e }
}

/// Plafond de la copie privée quand le clonage instantané est impossible.
#[cfg(target_os = "macos")]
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
    // Photos et vidéos courantes : décodées dans un processus assistant (voir
    // thumb.rs), 2 à 14 fois plus vite que par les outils ci-dessous, qui
    // restent le recours (MKV, MTS, JPEG CMJN, images transparentes…).
    let native = match kind {
        MediaKind::Photo => native_ext(ext),
        MediaKind::Video => matches!(ext.to_ascii_lowercase().as_str(), "mov" | "mp4" | "m4v" | "3gp" | "3g2" | "avi"),
    };
    if native && generate_native(&fd, max, out).await.is_ok() && out.exists() {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        // sips peut répondre 0 sans rien produire : on vérifie la sortie.
        if generate_apple(&file, &fd, ext, kind, max, out, work).await.is_ok() && out.exists() {
            return Ok(());
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        // Linux, NAS : ImageMagick pour JPEG (décodage directement à la taille
        // utile, ~4× plus rapide que ffmpeg) et HEIC (photos d'iPhone, que le
        // ffmpeg des distributions courantes ne sait pas lire).
        // RAW : aperçu JPEG intégré (le décodage de l'image brute n'est pas
        // à la portée d'ImageMagick ni de ffmpeg sans outils en plus).
        if kind == MediaKind::Photo
            && is_raw(ext)
            && generate_raw_preview(&file, max, out, work).await.is_ok()
            && out.exists()
        {
            return Ok(());
        }
        // HEIC en petite taille : vignette intégrée (320×240 sur iPhone),
        // décodée en quelques ms au lieu de ~0,6 s pour l'image complète.
        if kind == MediaKind::Photo
            && magick_coder(ext) == Some("heic")
            && generate_heif_embedded(&file, max, out, work).await.is_ok()
            && out.exists()
        {
            return Ok(());
        }
        if kind == MediaKind::Photo
            && let Some(coder) = magick_coder(ext)
            && let Some(bin) = magick()
            && generate_magick(bin, &fd, coder, max, out, None).await.is_ok()
            && out.exists()
        {
            return Ok(());
        }
    }
    generate_ffmpeg(&fd, kind, max, out).await
}

static THUMB_HELPER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Exécutable à relancer en assistant de miniatures (`thumb::HELPER_ARG`) : le
/// serveur lui-même. Sans cet appel (bibliothèque, tests), seuls les outils
/// externes servent.
pub fn set_thumbnail_helper(exe: PathBuf) {
    let _ = THUMB_HELPER.set(exe);
}

/// Formats que l'assistant décode lui-même.
fn native_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "jpe" | "png" | "gif" | "webp" | "tif" | "tiff" | "heic" | "heif" | "hif" | "avif" | "dng" | "cr2" | "nef" | "nrw" | "arw" | "orf" | "rw2" | "raf" | "pef" | "srw"
    )
}

async fn generate_native(fd: &OwnedFd, max: u32, out: &Path) -> Result<()> {
    let exe = THUMB_HELPER.get().context("assistant de miniatures non configuré")?;
    rewind(fd);
    let max = max.to_string();
    run(exe, &[OsStr::new(crate::thumb::HELPER_ARG), OsStr::new(&max), out.as_os_str()], Some(fd)).await
}

/// Miniature depuis la vignette HEVC intégrée au HEIC, si elle est assez
/// grande pour la taille demandée (rotation et miroir d'affichage appliqués).
#[cfg(not(target_os = "macos"))]
async fn generate_heif_embedded(file: &std::fs::File, max: u32, out: &Path, work: &Path) -> Result<()> {
    use crate::heif::{Heif, Transform};
    let mut f = file;
    f.seek(SeekFrom::Start(0))?;
    let h = Heif::parse(&mut f).context("table HEIF illisible")?;
    let t = h.thumbnail(&mut f).context("pas de vignette intégrée")?;
    if t.pic.codec != crate::codecs::Codec::Hevc {
        bail!("vignette intégrée non HEVC");
    }
    // Assez grande (à 20 % près) : sinon l'image complète, pour ne rien flouter.
    if (t.pic.width.max(t.pic.height) as f64) < max as f64 * 0.8 {
        bail!("vignette intégrée trop petite");
    }
    let tmp = private_tmp(work, "hevc", &t.pic.data)?;
    let mut filters: Vec<String> = t
        .transforms
        .iter()
        .map(|tr| {
            match tr {
                Transform::Rotate(1) => "transpose=2",
                Transform::Rotate(2) => "hflip,vflip",
                Transform::Rotate(3) => "transpose=1",
                Transform::Rotate(_) => "null",
                Transform::MirrorHorizontal => "hflip",
                Transform::MirrorVertical => "vflip",
            }
            .to_string()
        })
        .collect();
    filters.push(format!("scale='min({max},iw)':'min({max},ih)':force_original_aspect_ratio=decrease,format=yuvj420p"));
    let args = [
        os("-nostdin"),
        os("-loglevel"),
        os("error"),
        os("-y"),
        os("-threads"),
        os("1"),
        os("-f"),
        os("hevc"),
        os("-i"),
        tmp.as_os_str().to_owned(),
        os("-frames:v"),
        os("1"),
        os("-vf"),
        os(&filters.join(",")),
        os("-q:v"),
        os("4"),
        out.as_os_str().to_owned(),
    ];
    let refs: Vec<&OsStr> = args.iter().map(|a| a.as_os_str()).collect();
    let res = run("ffmpeg", &refs, None).await;
    let _ = std::fs::remove_file(&tmp);
    res
}

/// Décodeur ImageMagick imposé selon l'extension. Toujours explicite : un
/// fichier nommé `.jpg` qui contiendrait autre chose (SVG, PostScript…) n'est
/// jamais confié à un autre décodeur (attaques de type « ImageTragick »).
#[cfg(not(target_os = "macos"))]
fn magick_coder(ext: &str) -> Option<&'static str> {
    // Mesuré sur un NAS : ImageMagick est 1,3 à 3,6 fois plus rapide que
    // ffmpeg sur chacun de ces formats (et ffmpeg ne lit pas le HEIC).
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "jpe" => Some("jpeg"),
        "heic" | "heif" | "hif" => Some("heic"),
        "png" => Some("png"),
        "webp" => Some("webp"),
        "gif" => Some("gif"),
        "tif" | "tiff" => Some("tiff"),
        "avif" => Some("avif"),
        _ => None,
    }
}

/// Formats RAW d'appareils photo.
#[cfg(not(target_os = "macos"))]
fn is_raw(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "dng" | "cr2" | "nef" | "arw" | "raf" | "orf" | "rw2")
}

/// Copie privée d'octets à décoder (jamais servie, à supprimer après usage).
#[cfg(not(target_os = "macos"))]
fn private_tmp(work: &Path, ext: &str, bytes: &[u8]) -> Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::create_dir_all(work)?;
    let tmp = work.join(format!("{}.{ext}", ferrite_net::crypto::b64(&ferrite_net::crypto::random_bytes::<9>())));
    let mut w = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    w.write_all(bytes)?;
    Ok(tmp)
}

/// Miniature d'un RAW depuis son plus grand aperçu JPEG intégré, tourné
/// selon l'orientation du RAW (l'aperçu lui-même n'en porte souvent pas).
#[cfg(not(target_os = "macos"))]
async fn generate_raw_preview(file: &std::fs::File, max: u32, out: &Path, work: &Path) -> Result<()> {
    use crate::imgmeta;
    let bin = magick().context("ImageMagick absent")?;
    let mut f = file;
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(0))?;
    let mut head = vec![0u8; imgmeta::HEAD];
    let n = imgmeta::read_up_to(&mut f, &mut head);
    let fmt = imgmeta::sniff(&head[..n]);
    let p = imgmeta::raw_preview(&mut imgmeta::Src::new(&mut f, &head[..n]), fmt).context("pas d'aperçu JPEG intégré")?;
    if p.offset.checked_add(p.len).is_none_or(|end| end > len) {
        bail!("aperçu hors du fichier");
    }
    let jpeg = imgmeta::read_preview(&mut f, &p).context("aperçu illisible")?;
    let tmp = private_tmp(work, "jpg", &jpeg)?;
    let res = async {
        let fd = high_fd(&std::fs::File::open(&tmp)?)?;
        generate_magick(bin, &fd, "jpeg", max, out, p.orientation).await
    }
    .await;
    let _ = std::fs::remove_file(&tmp);
    res
}

/// `magick` (ImageMagick 7) ou `convert` (ImageMagick 6), cherché une fois dans le PATH.
#[cfg(not(target_os = "macos"))]
fn magick() -> Option<&'static str> {
    static FOUND: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        let path = std::env::var_os("PATH")?;
        ["magick", "convert"].into_iter().find(|bin| {
            std::env::split_paths(&path).any(|d| {
                use std::os::unix::fs::PermissionsExt;
                std::fs::metadata(d.join(bin)).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
        })
    })
}

#[cfg(not(target_os = "macos"))]
async fn generate_magick(bin: &str, fd: &OwnedFd, coder: &str, max: u32, out: &Path, orientation: Option<u16>) -> Result<()> {
    let mut args: Vec<std::ffi::OsString> = Vec::new();
    // Bornes de ressources par image, un seul fil (plusieurs images en parallèle).
    for (k, v) in [("memory", "512MiB"), ("map", "1GiB"), ("thread", "1"), ("time", "40")] {
        args.extend([os("-limit"), os(k), os(v)]);
    }
    if coder == "jpeg" {
        // libjpeg décode directement à la taille utile (1/2, 1/4, 1/8).
        args.extend([os("-define"), os(&format!("jpeg:size={}x{}", max * 2, max * 2))]);
    }
    // GIF animé, TIFF multipage : première image seulement.
    let frame = if matches!(coder, "gif" | "tiff" | "webp") { "[0]" } else { "" };
    args.push(os(&format!("{coder}:/dev/fd/{CHILD_FD}{frame}")));
    // Orientation imposée (RAW) : remplace celle que porte l'image.
    if let Some(o) = orientation {
        let name = ["TopLeft", "TopLeft", "TopRight", "BottomRight", "BottomLeft", "LeftTop", "RightTop", "RightBottom", "LeftBottom"];
        args.extend([os("-orient"), os(name.get(o as usize).copied().unwrap_or("TopLeft"))]);
    }
    args.extend([
        // Photos prises de côté : rotation EXIF appliquée.
        os("-auto-orient"),
        // Réduction seulement (jamais d'agrandissement) ; `-thumbnail` retire
        // aussi les métadonnées (aucune position GPS dans les miniatures).
        os("-thumbnail"),
        os(&format!("{max}x{max}>")),
        os("-quality"),
        os("82"),
    ]);
    let mut target = os("jpeg:");
    target.push(out.as_os_str());
    args.push(target);
    let refs: Vec<&OsStr> = args.iter().map(|a| a.as_os_str()).collect();
    rewind(fd);
    run(bin, &refs, Some(fd)).await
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
    // Vidéo : la première image clé, seule décodée (`nokey` : le décodeur
    // n'attend pas les images suivantes), sur un seul fil (plusieurs miniatures
    // sont produites en parallèle). Mesuré sur un NAS, 12 en parallèle :
    // 2 à 4 s au lieu de 10 à 11 s pour 96 vidéos. Avancer d'abord à 1 s ne
    // donnait rien quand la seule image clé est au début (fréquent) et
    // obligeait à relancer ffmpeg. En secours (flux sans image clé marquée) :
    // la première image, décodée normalement.
    let seeks: &[&[&str]] = if kind == MediaKind::Video {
        &[&["-threads", "1", "-skip_frame", "nokey"], &["-threads", "1"]]
    } else {
        &[&["-threads", "1"]]
    };
    for seek in seeks {
        let mut args: Vec<std::ffi::OsString> = vec![os("-nostdin"), os("-loglevel"), os("error"), os("-y")];
        args.extend(seek.iter().map(|a| os(a)));
        args.extend([os("-i"), dev_fd(), os("-frames:v"), os("1"), os("-vf"), os(&scale), os("-q:v"), os("4"), out.as_os_str().to_owned()]);
        let refs: Vec<&OsStr> = args.iter().map(|a| a.as_os_str()).collect();
        rewind(fd);
        run("ffmpeg", &refs, Some(fd)).await.context("aucun générateur de miniatures disponible (installez ffmpeg)")?;
        if out.exists() {
            return Ok(());
        }
    }
    bail!("miniature non produite")
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEIC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/iphone-like.heic");

    /// Métadonnées d'une photo d'iPhone (HEIC) : date de prise de vue et GPS.
    #[test]
    fn heic_metadata_via_table_of_contents() {
        let m = read_meta(std::fs::File::open(HEIC).unwrap(), MediaKind::Photo);
        assert_eq!(m.taken, naive_unix(2024, 7, 14, 18, 30, 5));
        let (lat, lon) = (m.lat.unwrap(), m.lon.unwrap());
        assert!((lat - 48.8584).abs() < 1e-3 && (lon - 2.2945).abs() < 1e-3, "{lat} {lon}");
    }

    /// Linux : miniature HEIC par la vignette intégrée (petite taille) et par
    /// ImageMagick (grande taille), toutes deux dans le bon sens d'affichage :
    /// la photo est « tournée de 90° », le repère rouge doit finir en haut à droite.
    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn heic_thumbnails_on_linux_are_upright() {
        let has = |c: &str| std::process::Command::new(c).arg("-version").output().is_ok_and(|o| o.status.success());
        if !has("ffmpeg") || !has("ffprobe") {
            eprintln!("ffmpeg indisponible : test ignoré");
            return;
        }
        let base = std::env::temp_dir().join(format!("ferrite-heic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        // 256 px : vignette intégrée (320×240 avant rotation).
        let small = base.join("small.jpg");
        generate_heif_embedded(&std::fs::File::open(HEIC).unwrap(), 256, &small, &base.join("work")).await.unwrap();
        let (dims, px) = probe(&small);
        assert_eq!(dims, "192,256", "portrait");
        assert!(red(px), "repère rouge en haut à droite : {px:?}");

        // 1080 px : image complète, par le chemin normal (ImageMagick si présent).
        let big = base.join("big.jpg");
        generate(std::fs::File::open(HEIC).unwrap(), "heic", MediaKind::Photo, 1080, &big, &base.join("work")).await.unwrap();
        let (dims, px) = probe(&big);
        assert_eq!(dims, "810,1080");
        assert!(red(px), "repère rouge en haut à droite : {px:?}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Dimensions (« l,h ») et couleur du pixel proche du coin haut-droit.
    #[cfg(not(target_os = "macos"))]
    fn probe(p: &Path) -> (String, [u8; 3]) {
        let dims = std::process::Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0"])
            .arg(p)
            .output()
            .unwrap();
        let px = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(p)
            .args(["-vf", "format=rgb24,crop=1:1:iw-6:5", "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .output()
            .unwrap();
        (String::from_utf8_lossy(&dims.stdout).trim().to_string(), px.stdout[..3].try_into().unwrap())
    }

    #[cfg(not(target_os = "macos"))]
    fn red(c: [u8; 3]) -> bool {
        c[0] > 180 && c[1] < 90 && c[2] < 90
    }

    /// Linux : miniature d'un RAW par son aperçu JPEG intégré (et non par les
    /// données brutes, plus grandes), tournée selon l'orientation du RAW.
    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn raw_thumbnail_from_embedded_preview_is_upright() {
        let ok = |c: &str| std::process::Command::new(c).arg("-version").output().is_ok_and(|o| o.status.success());
        if !ok("ffmpeg") || magick().is_none() {
            eprintln!("ffmpeg ou ImageMagick indisponible : test ignoré");
            return;
        }
        let base = std::env::temp_dir().join(format!("ferrite-raw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        // Aperçu 320×240, repère rouge en haut à gauche ; RAW « tourné de 90° ».
        let jpg = base.join("p.jpg");
        let st = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "color=c=blue:s=320x240", "-vf", "drawbox=x=0:y=0:w=80:h=60:color=red:t=fill", "-frames:v", "1", "-q:v", "2"])
            .arg(&jpg)
            .status()
            .unwrap();
        assert!(st.success());
        let raw = base.join("x.nef");
        std::fs::write(&raw, crate::imgmeta::tests::fake_raw(&std::fs::read(&jpg).unwrap(), 6)).unwrap();
        let out = base.join("t.jpg");
        generate(std::fs::File::open(&raw).unwrap(), "nef", MediaKind::Photo, 256, &out, &base.join("work")).await.unwrap();
        let (dims, px) = probe(&out);
        assert_eq!(dims, "192,256", "portrait");
        assert!(red(px), "repère rouge en haut à droite : {px:?}");
        assert_eq!(std::fs::read_dir(base.join("work")).unwrap().count(), 0, "copie privée supprimée");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn thumb_sizes_are_rounded_up() {
        assert_eq!(round_thumb_size(0), 128);
        assert_eq!(round_thumb_size(64), 128);
        assert_eq!(round_thumb_size(128), 128);
        assert_eq!(round_thumb_size(129), 256);
        assert_eq!(round_thumb_size(300), 512);
        assert_eq!(round_thumb_size(1024), 1080);
        assert_eq!(round_thumb_size(1080), 1080);
        assert_eq!(round_thumb_size(1500), 2048);
        assert_eq!(round_thumb_size(u32::MAX), 2048);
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
