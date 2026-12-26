//! Outils système : verrous `flock`, écriture atomique, renommage exclusif.

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Nom temporaire unique à côté de `path` (`.nom.<aléa>.tmp`).
pub fn unique_tmp(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let rand: String = ferrite_net::crypto::random_bytes::<8>().iter().map(|b| format!("{b:02x}")).collect();
    path.with_file_name(format!(".{name}.{rand}.tmp"))
}

/// Synchronise un dossier sur disque (rend durable un renommage).
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Écrit `data` dans `path` de façon atomique : fichier temporaire au nom
/// unique (0600), `fsync`, renommage, puis `fsync` du dossier.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = unique_tmp(path);
    let res = (|| {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return res;
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = sync_dir(parent);
    }
    Ok(())
}

/// Tente de poser un verrou `flock` exclusif sans attendre.
/// `Ok(false)` si un autre descripteur le détient déjà.
pub fn try_lock_exclusive(f: &File) -> io::Result<bool> {
    loop {
        // SAFETY : descripteur valide pendant tout l'appel.
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(true);
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EINTR) => continue,
            Some(libc::EWOULDBLOCK) => return Ok(false),
            _ => return Err(e),
        }
    }
}

/// Verrou exclusif sur un fichier dédié, libéré à la destruction.
pub struct LockFile {
    _file: File,
}

/// Prend le verrou `flock` exclusif de `path` (créé au besoin, 0600), en
/// attendant au plus `wait`.
pub fn lock_file(path: &Path, wait: Duration) -> io::Result<LockFile> {
    let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600).open(path)?;
    let deadline = Instant::now() + wait;
    loop {
        if try_lock_exclusive(&file)? {
            return Ok(LockFile { _file: file });
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, format!("{} est verrouillé par un autre processus", path.display())));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn cname(name: &Path) -> io::Result<CString> {
    // Un seul composant, jamais `.` ni `..` : le renommage reste dans le dossier ouvert.
    let ok = name.components().count() == 1 && matches!(name.components().next(), Some(std::path::Component::Normal(_)));
    if !ok {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "nom de fichier invalide"));
    }
    CString::new(name.as_os_str().as_bytes()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "caractère NUL"))
}

/// Renomme `from` (dans le dossier `fd_from`) en `to` (dans `fd_to`) sans
/// jamais écraser : échoue avec `AlreadyExists` si la destination existe,
/// de façon atomique. `Unsupported` si le système de fichiers ne le permet
/// pas (l'appelant choisit alors un repli).
pub fn rename_noreplace(fd_from: &impl AsRawFd, from: &Path, fd_to: &impl AsRawFd, to: &Path) -> io::Result<()> {
    let (cf, ct) = (cname(from)?, cname(to)?);
    let r = raw_rename_excl(fd_from.as_raw_fd(), &cf, fd_to.as_raw_fd(), &ct)?;
    if r == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    match e.raw_os_error() {
        Some(libc::EINVAL) | Some(libc::ENOTSUP) | Some(libc::ENOSYS) => {
            Err(io::Error::new(io::ErrorKind::Unsupported, "renommage exclusif non géré par ce système de fichiers"))
        }
        #[allow(unreachable_patterns)]
        Some(libc::EOPNOTSUPP) => Err(io::Error::new(io::ErrorKind::Unsupported, "renommage exclusif non géré par ce système de fichiers")),
        _ => Err(e),
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn raw_rename_excl(from_fd: libc::c_int, from: &CStr, to_fd: libc::c_int, to: &CStr) -> io::Result<libc::c_int> {
    // SAFETY : chaînes C valides, descripteurs ouverts pendant l'appel.
    Ok(unsafe { libc::renameatx_np(from_fd, from.as_ptr(), to_fd, to.as_ptr(), libc::RENAME_EXCL) })
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn raw_rename_excl(from_fd: libc::c_int, from: &CStr, to_fd: libc::c_int, to: &CStr) -> io::Result<libc::c_int> {
    // Appel système direct : `renameat2` n'est pas exposé par toutes les libc.
    // SAFETY : chaînes C valides, descripteurs ouverts pendant l'appel.
    let r = unsafe { libc::syscall(libc::SYS_renameat2, from_fd, from.as_ptr(), to_fd, to.as_ptr(), libc::RENAME_NOREPLACE) };
    Ok(r as libc::c_int)
}

#[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "linux", target_os = "android")))]
fn raw_rename_excl(_: libc::c_int, _: &CStr, _: libc::c_int, _: &CStr) -> io::Result<libc::c_int> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "renommage exclusif indisponible"))
}

/// `fsync` d'un dossier ouvert dans le bac à sable. Sous Linux, `cap-std`
/// ouvre les dossiers en `O_PATH`, sur lequel `fsync` échoue (`EBADF`) : on
/// rouvre « . » en lecture, relativement à ce descripteur.
pub fn sync_dir_fd(dir: &impl AsRawFd) -> io::Result<()> {
    let dot = CString::new(".").unwrap();
    // SAFETY : chaîne C valide, descripteur ouvert pendant l'appel ; le
    // descripteur obtenu est aussitôt confié à un `File`.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), dot.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY : `fd` vient d'être ouvert et n'appartient à personne d'autre.
    let f = unsafe { <File as std::os::fd::FromRawFd>::from_raw_fd(fd) };
    f.sync_all()
}

/// Échange atomique de deux entrées d'un même dossier ouvert
/// (`renameat2(RENAME_EXCHANGE)` / `renameatx_np(RENAME_SWAP)`). Sur ext4,
/// contrairement à un renommage qui écrase, il n'attend pas que les données
/// du fichier soient écrites sur le disque.
pub fn exchange(dir: &impl AsRawFd, a: &Path, b: &Path) -> io::Result<()> {
    let (ca, cb) = (cname(a)?, cname(b)?);
    let fd = dir.as_raw_fd();
    #[cfg(any(target_os = "linux", target_os = "android"))]
    // SAFETY : chaînes C valides, descripteur ouvert pendant l'appel.
    let r = unsafe { libc::syscall(libc::SYS_renameat2, fd, ca.as_ptr(), fd, cb.as_ptr(), libc::RENAME_EXCHANGE) as libc::c_int };
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    // SAFETY : chaînes C valides, descripteur ouvert pendant l'appel.
    let r = unsafe { libc::renameatx_np(fd, ca.as_ptr(), fd, cb.as_ptr(), libc::RENAME_SWAP) };
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios")))]
    let r = {
        let _ = (fd, ca, cb);
        return Err(io::Error::new(io::ErrorKind::Unsupported, "échange atomique indisponible"));
    };
    if r == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Renommage classique (peut écraser) entre deux dossiers ouverts.
pub fn rename_at(fd_from: &impl AsRawFd, from: &Path, fd_to: &impl AsRawFd, to: &Path) -> io::Result<()> {
    let (cf, ct) = (cname(from)?, cname(to)?);
    // SAFETY : chaînes C valides, descripteurs ouverts.
    if unsafe { libc::renameat(fd_from.as_raw_fd(), cf.as_ptr(), fd_to.as_raw_fd(), ct.as_ptr()) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sous Linux, un dossier ouvert par `cap-std` (`O_PATH`) refuse `fsync` :
    /// `sync_dir_fd` doit quand même réussir.
    #[test]
    fn directory_sync_works_on_sandboxed_dirs() {
        let d = tmpdir("syncdir");
        let dir = cap_std::fs::Dir::open_ambient_dir(&d, cap_std::ambient_authority()).unwrap();
        sync_dir_fd(&dir).unwrap();
        sync_dir_fd(&dir.open_dir(".").unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ferrite-fsutil-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn exclusive_rename_and_locks() {
        let d = tmpdir("rn");
        let dir = File::open(&d).unwrap();
        std::fs::write(d.join("a"), b"a").unwrap();
        std::fs::write(d.join("b"), b"b").unwrap();
        match rename_noreplace(&dir, Path::new("a"), &dir, Path::new("b")) {
            Err(e) if e.kind() == io::ErrorKind::Unsupported => {}
            Err(e) => assert_eq!(e.kind(), io::ErrorKind::AlreadyExists),
            Ok(()) => panic!("la destination ne doit pas être écrasée"),
        }
        assert_eq!(std::fs::read(d.join("b")).unwrap(), b"b");
        assert!(rename_noreplace(&dir, Path::new("../x"), &dir, Path::new("c")).is_err(), "un seul composant");
        assert!(rename_noreplace(&dir, Path::new("a"), &dir, Path::new("..")).is_err());

        let l1 = lock_file(&d.join("l.lock"), Duration::ZERO).unwrap();
        assert!(lock_file(&d.join("l.lock"), Duration::from_millis(50)).is_err(), "verrou déjà pris");
        drop(l1);
        // Un processus lancé au même moment par un autre test (fork, puis exec)
        // garde une copie du descripteur, donc le verrou, jusqu'à son exec :
        // quelques ms d'attente tolérées.
        assert!(lock_file(&d.join("l.lock"), Duration::from_secs(2)).is_ok());

        sync_dir(&d).expect("fsync d'un dossier (F_FULLFSYNC sous macOS)");
        write_atomic(&d.join("w"), b"un").unwrap();
        write_atomic(&d.join("w"), b"deux").unwrap();
        assert_eq!(std::fs::read(d.join("w")).unwrap(), b"deux");
        let left: Vec<_> = std::fs::read_dir(&d).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).collect();
        assert!(left.is_empty(), "aucun temporaire laissé");
        let _ = std::fs::remove_dir_all(&d);
    }
}
