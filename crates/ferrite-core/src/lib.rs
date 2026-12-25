//! Cœur de Ferrite : tout ce qui touche au système de fichiers local.
//!
//! - [`list`] : listing de dossiers ultra-rapide. Sur macOS on utilise
//!   `getattrlistbulk(2)` (un seul appel noyau renvoie des centaines d'entrées
//!   avec leurs attributs) au lieu d'un `lstat` par fichier.
//! - [`copy`] : moteur de copie locale parallèle (clonage APFS instantané,
//!   `F_NOCACHE` pour les gros fichiers, conservation des métadonnées).
//! - [`progress`] : compteurs partagés sans verrou pour l'UI.

pub mod copy;
pub mod entry;
pub mod list;
pub mod progress;
pub mod sparse;
pub mod util;

pub use entry::{Entry, EntryKind};
pub use progress::{Phase, Progress};

/// Suffixe des fichiers en cours de réception (écriture atomique puis renommage).
pub const PART_SUFFIX: &str = ".ferrite-part";
