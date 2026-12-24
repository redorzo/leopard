//! Listing de dossiers.
//!
//! Le Finder et `ls -l` font un `readdir` puis un `lstat` par entrée : sur un
//! dossier de 100 000 fichiers, c'est 100 000 appels système. Sur macOS on
//! utilise `getattrlistbulk(2)` qui renvoie, en un appel, des centaines
//! d'entrées avec type, taille, date, drapeaux et même le nombre d'éléments des
//! sous-dossiers. Ailleurs (ou si le système de fichiers ne le gère pas), repli
//! sur `read_dir` + `lstat` parallélisés.

use crate::entry::Entry;
use rayon::prelude::*;
use std::fs;
use std::io;
use std::path::Path;

/// Résultat complet d'un listing : les entrées lisibles, et celles qui n'ont
/// pas pu être lues (au lieu de les faire disparaître en silence).
#[derive(Debug, Default)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// Entrées illisibles : (nom, erreur). Le nom est vide s'il est inconnu.
    pub errors: Vec<(String, io::Error)>,
}

/// Liste un dossier (sans suivre les liens symboliques des entrées).
/// Les entrées illisibles sont ignorées : voir [`list_dir_detailed`] pour les connaître.
pub fn list_dir(path: &Path) -> io::Result<Vec<Entry>> {
    list_dir_detailed(path).map(|l| l.entries)
}

/// Comme [`list_dir`], mais signale aussi les entrées illisibles.
pub fn list_dir_detailed(path: &Path) -> io::Result<Listing> {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        let dir = open_dir(path)?;
        match macos::list_fd(dir.as_raw_fd()) {
            Ok(v) => return Ok(v),
            // Système de fichiers exotique (FUSE, certains montages réseau…) : repli.
            Err(e) if e.raw_os_error() == Some(libc::ENOTSUP) || e.raw_os_error() == Some(libc::EINVAL) => {}
            Err(e) => return Err(e),
        }
    }
    list_dir_std_detailed(path)
}

/// Liste un dossier déjà ouvert (utilisé par le serveur, dont les dossiers sont
/// ouverts dans un bac à sable `cap-std`). Le descripteur n'est pas fermé.
#[cfg(target_os = "macos")]
pub fn list_fd(fd: std::os::fd::RawFd) -> io::Result<Vec<Entry>> {
    macos::list_fd(fd).map(|l| l.entries)
}

/// Comme [`list_fd`], mais signale aussi les entrées illisibles.
#[cfg(target_os = "macos")]
pub fn list_fd_detailed(fd: std::os::fd::RawFd) -> io::Result<Listing> {
    macos::list_fd(fd)
}

#[cfg(target_os = "macos")]
fn open_dir(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(path)
}

/// Implémentation portable : `read_dir` puis `lstat` en parallèle.
pub fn list_dir_std(path: &Path) -> io::Result<Vec<Entry>> {
    list_dir_std_detailed(path).map(|l| l.entries)
}

/// Comme [`list_dir_std`], mais signale aussi les entrées illisibles.
pub fn list_dir_std_detailed(path: &Path) -> io::Result<Listing> {
    let mut listing = Listing::default();
    let mut raw = Vec::new();
    for de in fs::read_dir(path)? {
        match de {
            Ok(de) => raw.push(de),
            Err(e) => listing.errors.push((String::new(), e)),
        }
    }
    let results: Vec<Result<Entry, (String, io::Error)>> = raw
        .par_iter()
        .filter_map(|de| {
            let name = de.file_name().to_string_lossy().into_owned();
            match de.metadata() {
                // `DirEntry::metadata` ne suit pas les liens.
                Ok(md) => Some(Ok(Entry::from_metadata(name, &md))),
                // Supprimé entre `readdir` et `lstat` : l'entrée n'existe plus, rien à signaler.
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => Some(Err((name, e))),
            }
        })
        .collect();
    for r in results {
        match r {
            Ok(e) => listing.entries.push(e),
            Err(err) => listing.errors.push(err),
        }
    }
    Ok(listing)
}

#[cfg(target_os = "macos")]
mod macos {
    use super::Listing;
    use crate::entry::{Entry, EntryKind};
    use std::io;
    use std::os::fd::RawFd;

    #[repr(C)]
    struct AttrList {
        bitmapcount: u16,
        reserved: u16,
        commonattr: u32,
        volattr: u32,
        dirattr: u32,
        fileattr: u32,
        forkattr: u32,
    }

    unsafe extern "C" {
        fn getattrlistbulk(
            dirfd: libc::c_int,
            alist: *mut AttrList,
            attribute_buffer: *mut libc::c_void,
            buffer_size: libc::size_t,
            options: u64,
        ) -> libc::c_int;
    }

    const ATTR_BIT_MAP_COUNT: u16 = 5;
    const ATTR_CMN_NAME: u32 = 0x0000_0001;
    const ATTR_CMN_OBJTYPE: u32 = 0x0000_0008;
    const ATTR_CMN_MODTIME: u32 = 0x0000_0400;
    const ATTR_CMN_FLAGS: u32 = 0x0004_0000;
    const ATTR_CMN_ERROR: u32 = 0x2000_0000;
    const ATTR_CMN_RETURNED_ATTRS: u32 = 0x8000_0000;
    const ATTR_DIR_ENTRYCOUNT: u32 = 0x0000_0002;
    /// Taille du seul fork de données (`off_t`), comme `stat.st_size`.
    /// Surtout pas `ATTR_FILE_TOTALSIZE`, qui peut inclure le fork de ressources.
    const ATTR_FILE_DATALENGTH: u32 = 0x0000_0200;

    const VREG: u32 = 1;
    const VDIR: u32 = 2;
    const VLNK: u32 = 5;
    const UF_HIDDEN: u32 = 0x0000_8000;

    const BUF_SIZE: usize = 256 * 1024;

    struct Reader<'a> {
        buf: &'a [u8],
        start: usize,
        end: usize,
        pos: usize,
    }

    impl Reader<'_> {
        fn take<const N: usize>(&mut self) -> io::Result<[u8; N]> {
            if self.pos + N > self.end {
                return Err(corrupt());
            }
            let mut out = [0u8; N];
            out.copy_from_slice(&self.buf[self.pos..self.pos + N]);
            self.pos += N;
            Ok(out)
        }
        fn u32(&mut self) -> io::Result<u32> {
            Ok(u32::from_ne_bytes(self.take::<4>()?))
        }
        fn i32(&mut self) -> io::Result<i32> {
            Ok(i32::from_ne_bytes(self.take::<4>()?))
        }
        fn i64(&mut self) -> io::Result<i64> {
            Ok(i64::from_ne_bytes(self.take::<8>()?))
        }
    }

    fn corrupt() -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, "réponse getattrlistbulk incohérente")
    }

    pub fn list_fd(fd: RawFd) -> io::Result<Listing> {
        let mut al = AttrList {
            bitmapcount: ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: ATTR_CMN_RETURNED_ATTRS
                | ATTR_CMN_NAME
                | ATTR_CMN_ERROR
                | ATTR_CMN_OBJTYPE
                | ATTR_CMN_MODTIME
                | ATTR_CMN_FLAGS,
            volattr: 0,
            dirattr: ATTR_DIR_ENTRYCOUNT,
            fileattr: ATTR_FILE_DATALENGTH,
            forkattr: 0,
        };
        // Repart du début du dossier, même si le descripteur a déjà été lu.
        unsafe {
            libc::lseek(fd, 0, libc::SEEK_SET);
        }
        // Tampon aligné sur 8 octets.
        let mut storage = vec![0u64; BUF_SIZE / 8];
        let mut out = Listing::default();

        loop {
            let n = unsafe {
                getattrlistbulk(
                    fd,
                    &mut al,
                    storage.as_mut_ptr() as *mut libc::c_void,
                    BUF_SIZE,
                    0,
                )
            };
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(err);
            }
            if n == 0 {
                break;
            }
            let buf: &[u8] = unsafe { std::slice::from_raw_parts(storage.as_ptr() as *const u8, BUF_SIZE) };
            let mut off = 0usize;
            for _ in 0..n {
                if off + 4 > BUF_SIZE {
                    return Err(corrupt());
                }
                let len = u32::from_ne_bytes(buf[off..off + 4].try_into().unwrap()) as usize;
                if len < 24 || off + len > BUF_SIZE {
                    return Err(corrupt());
                }
                match parse_entry(buf, off, off + len)? {
                    Parsed::Entry(e) => out.entries.push(e),
                    Parsed::Error(name, e) => out.errors.push((name, e)),
                    Parsed::Gone => {}
                }
                off += len;
            }
        }
        Ok(out)
    }

    enum Parsed {
        Entry(Entry),
        /// Entrée présente mais illisible : signalée à l'appelant.
        Error(String, io::Error),
        /// Entrée disparue pendant le listing.
        Gone,
    }

    fn parse_entry(buf: &[u8], start: usize, end: usize) -> io::Result<Parsed> {
        let mut r = Reader { buf, start, end, pos: start + 4 };
        // attribute_set_t renvoyé : quels attributs sont réellement présents.
        let ret_common = r.u32()?;
        let _ret_vol = r.u32()?;
        let ret_dir = r.u32()?;
        let ret_file = r.u32()?;
        let _ret_fork = r.u32()?;

        // ATTR_CMN_ERROR est placé juste après l'attribute_set_t.
        let mut error = 0u32;
        if ret_common & ATTR_CMN_ERROR != 0 {
            error = r.u32()?;
        }

        let mut name = String::new();
        if ret_common & ATTR_CMN_NAME != 0 {
            let ref_pos = r.pos;
            let data_off = r.i32()?;
            let data_len = r.u32()? as usize;
            let s = usize::try_from(ref_pos as isize + data_off as isize).map_err(|_| corrupt())?;
            let e = s.checked_add(data_len).ok_or_else(corrupt)?;
            if s < r.start || e > r.end {
                return Err(corrupt());
            }
            let mut bytes = &buf[s..e];
            if let Some(nul) = bytes.iter().position(|&b| b == 0) {
                bytes = &bytes[..nul];
            }
            name = String::from_utf8_lossy(bytes).into_owned();
        }
        if error != 0 {
            // Entrée illisible : signalée, sans faire échouer tout le listing.
            if error == libc::ENOENT as u32 {
                return Ok(Parsed::Gone);
            }
            return Ok(Parsed::Error(name, io::Error::from_raw_os_error(error as i32)));
        }
        if name.is_empty() {
            return Ok(Parsed::Error(name, io::Error::new(io::ErrorKind::InvalidData, "entrée sans nom")));
        }

        let mut objtype = 0u32;
        if ret_common & ATTR_CMN_OBJTYPE != 0 {
            objtype = r.u32()?;
        }
        let mut mtime = None;
        if ret_common & ATTR_CMN_MODTIME != 0 {
            let secs = r.i64()?;
            let _nsec = r.i64()?;
            mtime = Some(secs);
        }
        let mut flags = 0u32;
        if ret_common & ATTR_CMN_FLAGS != 0 {
            flags = r.u32()?;
        }
        let mut items = None;
        if ret_dir & ATTR_DIR_ENTRYCOUNT != 0 {
            items = Some(r.u32()?);
        }
        let mut size = 0u64;
        if ret_file & ATTR_FILE_DATALENGTH != 0 {
            size = r.i64()?.max(0) as u64;
        }

        let kind = match objtype {
            VREG => EntryKind::File,
            VDIR => EntryKind::Dir,
            VLNK => EntryKind::Symlink,
            _ => EntryKind::Other,
        };
        let hidden = name.starts_with('.') || flags & UF_HIDDEN != 0;
        Ok(Parsed::Entry(Entry {
            name,
            kind,
            size: if kind == EntryKind::Dir { 0 } else { size },
            mtime,
            hidden,
            items: if kind == EntryKind::Dir { items } else { None },
        }))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Une entrée renvoyée avec `ATTR_CMN_ERROR` est signalée, pas avalée.
        #[test]
        fn entry_error_is_reported() {
            let mut b = Vec::new();
            b.extend_from_slice(&40u32.to_ne_bytes()); // longueur de l'enregistrement
            for v in [ATTR_CMN_RETURNED_ATTRS | ATTR_CMN_ERROR | ATTR_CMN_NAME, 0, 0, 0, 0] {
                b.extend_from_slice(&v.to_ne_bytes());
            }
            b.extend_from_slice(&(libc::EACCES as u32).to_ne_bytes());
            b.extend_from_slice(&8i32.to_ne_bytes()); // le nom suit l'attrreference_t
            b.extend_from_slice(&2u32.to_ne_bytes());
            b.extend_from_slice(b"x\0\0\0");
            match parse_entry(&b, 0, b.len()).unwrap() {
                Parsed::Error(name, e) => {
                    assert_eq!(name, "x");
                    assert_eq!(e.raw_os_error(), Some(libc::EACCES));
                }
                _ => panic!("l'erreur doit être signalée"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::EntryKind;

    #[test]
    fn bulk_matches_std() {
        let dir = std::env::temp_dir().join(format!("ferrite-list-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sous-dossier")).unwrap();
        fs::write(dir.join("a.txt"), b"bonjour").unwrap();
        fs::write(dir.join(".cache"), b"x").unwrap();
        fs::write(dir.join("sous-dossier/b"), b"12345").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("a.txt", dir.join("lien")).unwrap();
        // Fichier avec fork de ressources (comme `Icon\r`) : seule la taille des
        // données compte, comme `metadata().len()`.
        fs::write(dir.join("avec-fork"), b"abc").unwrap();
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::ffi::OsStrExt;
            let p = std::ffi::CString::new(dir.join("avec-fork").as_os_str().as_bytes()).unwrap();
            let rsrc = vec![0x42u8; 64 * 1024];
            let r = unsafe {
                libc::setxattr(
                    p.as_ptr(),
                    c"com.apple.ResourceFork".as_ptr(),
                    rsrc.as_ptr().cast(),
                    rsrc.len(),
                    0,
                    0,
                )
            };
            assert_eq!(r, 0, "setxattr : {}", io::Error::last_os_error());
        }

        let mut fast = list_dir(&dir).unwrap();
        let mut slow = list_dir_std(&dir).unwrap();
        fast.sort_by(|a, b| a.name.cmp(&b.name));
        slow.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(fast.len(), slow.len());
        for (f, s) in fast.iter().zip(slow.iter()) {
            assert_eq!(f.name, s.name);
            assert_eq!(f.kind, s.kind);
            assert_eq!(f.hidden, s.hidden);
            if f.kind == EntryKind::File {
                assert_eq!(f.size, s.size);
            }
            assert_eq!(f.mtime, s.mtime);
        }
        let sub = fast.iter().find(|e| e.name == "sous-dossier").unwrap();
        assert!(sub.is_dir());
        #[cfg(target_os = "macos")]
        assert_eq!(sub.items, Some(1));
        let a = fast.iter().find(|e| e.name == "a.txt").unwrap();
        assert_eq!(a.size, 7);
        assert_eq!(fast.iter().find(|e| e.name == "avec-fork").unwrap().size, 3);
        assert!(fast.iter().find(|e| e.name == ".cache").unwrap().hidden);
        fs::remove_dir_all(&dir).unwrap();
    }
}
