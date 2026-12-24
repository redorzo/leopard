use serde::{Deserialize, Serialize};
use std::fs::Metadata;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
    Other,
}

/// Une entrée de dossier, locale ou distante (sérialisée telle quelle sur le réseau).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Nom du fichier (ou chemin relatif avec `/` pour les parcours récursifs).
    pub name: String,
    pub kind: EntryKind,
    /// Taille logique en octets (0 pour les dossiers).
    pub size: u64,
    /// Date de modification, secondes Unix.
    pub mtime: Option<i64>,
    /// Fichier caché (nom commençant par `.` ou drapeau `UF_HIDDEN`).
    pub hidden: bool,
    /// Nombre d'éléments pour un dossier, si le système le fournit gratuitement.
    pub items: Option<u32>,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.kind == EntryKind::Dir
    }

    pub fn from_metadata(name: String, md: &Metadata) -> Self {
        let ft = md.file_type();
        let kind = if ft.is_symlink() {
            EntryKind::Symlink
        } else if ft.is_dir() {
            EntryKind::Dir
        } else if ft.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        };
        let hidden = name.starts_with('.') || is_hidden_flag(md);
        Entry {
            size: if kind == EntryKind::Dir { 0 } else { md.len() },
            mtime: md.modified().ok().map(system_time_to_unix),
            name,
            kind,
            hidden,
            items: None,
        }
    }

    /// Extension en minuscules, sans le point.
    pub fn extension(&self) -> Option<String> {
        let base = self.name.rsplit('/').next().unwrap_or(&self.name);
        let (stem, ext) = base.rsplit_once('.')?;
        if stem.is_empty() || ext.is_empty() {
            return None;
        }
        Some(ext.to_ascii_lowercase())
    }
}

#[cfg(target_os = "macos")]
fn is_hidden_flag(md: &Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    md.st_flags() & 0x8000 != 0 // UF_HIDDEN
}

#[cfg(not(target_os = "macos"))]
fn is_hidden_flag(_md: &Metadata) -> bool {
    false
}

pub fn system_time_to_unix(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

pub fn unix_to_system_time(secs: i64) -> SystemTime {
    if secs >= 0 {
        UNIX_EPOCH + std::time::Duration::from_secs(secs as u64)
    } else {
        UNIX_EPOCH - std::time::Duration::from_secs(secs.unsigned_abs())
    }
}
