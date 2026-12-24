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

/// Liste un dossier (sans suivre les liens symboliques des entrées).
pub fn list_dir(path: &Path) -> io::Result<Vec<Entry>> {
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
    list_dir_std(path)
}

/// Liste un dossier déjà ouvert (utilisé par le serveur, dont les dossiers sont
/// ouverts dans un bac à sable `cap-std`). Le descripteur n'est pas fermé.
#[cfg(target_os = "macos")]
pub fn list_fd(fd: std::os::fd::RawFd) -> io::Result<Vec<Entry>> {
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
    let raw: Vec<fs::DirEntry> = fs::read_dir(path)?.filter_map(Result::ok).collect();
    let entries = raw
        .par_iter()
        .filter_map(|de| {
            let name = de.file_name().to_string_lossy().into_owned();
            let md = de.metadata().ok()?; // ne suit pas les liens
            Some(Entry::from_metadata(name, &md))
        })
        .collect();
    Ok(entries)
}

#[cfg(target_os = "macos")]
mod macos {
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
    const ATTR_FILE_TOTALSIZE: u32 = 0x0000_0002;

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

    pub fn list_fd(fd: RawFd) -> io::Result<Vec<Entry>> {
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
            fileattr: ATTR_FILE_TOTALSIZE,
            forkattr: 0,
        };
        // Repart du début du dossier, même si le descripteur a déjà été lu.
        unsafe {
            libc::lseek(fd, 0, libc::SEEK_SET);
        }
        // Tampon aligné sur 8 octets.
        let mut storage = vec![0u64; BUF_SIZE / 8];
        let mut out = Vec::new();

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
                if let Some(entry) = parse_entry(buf, off, off + len)? {
                    out.push(entry);
                }
                off += len;
            }
        }
        Ok(out)
    }

    fn parse_entry(buf: &[u8], start: usize, end: usize) -> io::Result<Option<Entry>> {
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
            let s = (ref_pos as isize + data_off as isize) as usize;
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
        if name.is_empty() || error != 0 {
            // Entrée illisible : on l'ignore plutôt que d'échouer tout le listing.
            return Ok(None);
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
        if ret_file & ATTR_FILE_TOTALSIZE != 0 {
            size = r.i64()?.max(0) as u64;
        }

        let kind = match objtype {
            VREG => EntryKind::File,
            VDIR => EntryKind::Dir,
            VLNK => EntryKind::Symlink,
            _ => EntryKind::Other,
        };
        let hidden = name.starts_with('.') || flags & UF_HIDDEN != 0;
        Ok(Some(Entry {
            name,
            kind,
            size: if kind == EntryKind::Dir { 0 } else { size },
            mtime,
            hidden,
            items: if kind == EntryKind::Dir { items } else { None },
        }))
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
        assert!(fast.iter().find(|e| e.name == ".cache").unwrap().hidden);
        fs::remove_dir_all(&dir).unwrap();
    }
}
