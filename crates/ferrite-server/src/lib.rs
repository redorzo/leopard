//! Serveur de fichiers Ferrite.
//!
//! Comparé à Samba : un seul port UDP, TLS 1.3 (post-quantique hybride)
//! obligatoire, aucun mot de passe, invitations à usage unique, bac à sable
//! `cap-std` par partage, bannissement automatique, révocation instantanée,
//! journal d'audit, et un code 100 % Rust côté protocole.

pub mod avi;
pub mod codecs;
pub mod config;
pub mod fsutil;
pub mod guard;
pub mod handlers;
pub mod heif;
pub mod imgmeta;
pub mod maintenance;
pub mod media;
pub mod memguard;
pub mod mp4;
pub mod server;
pub mod service;
pub mod sigcache;
pub mod thumb;
pub mod tier;
pub mod users;
pub mod verify;
pub mod wire;

pub use config::{Config, ShareConfig};
pub use server::{Running, start};

use std::path::PathBuf;

/// Dossier de données par défaut : `$FERRITE_DIR` ou `~/.ferrite-server`.
pub fn default_data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("FERRITE_DIR") {
        return PathBuf::from(d);
    }
    dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".ferrite-server")
}
