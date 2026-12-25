//! Réglages persistants : `~/Library/Application Support/Ferrite/settings.toml`.

use ferrite_net::TransferOptions;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedServer {
    pub name: String,
    /// `hôte:port`
    pub host: String,
}

/// Présentation d'un panneau, comme les boutons de présentation du Finder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewMode {
    #[default]
    List,
    Icons,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub show_hidden: bool,
    pub dual_pane: bool,
    pub show_transfers: bool,
    /// Présentation de chaque panneau (gauche, droit).
    pub views: [ViewMode; 2],
    /// Taille des icônes en présentation par icônes (points).
    pub icon_size: f32,
    /// Fichiers copiés en parallèle lors d'une copie locale.
    pub local_threads: usize,
    /// Dossiers ouverts au dernier lancement (panneaux gauche et droit).
    pub last_paths: Vec<String>,
    pub transfer: TransferOptions,
    #[serde(rename = "server")]
    pub servers: Vec<SavedServer>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            show_hidden: false,
            dual_pane: true,
            show_transfers: true,
            views: [ViewMode::List; 2],
            icon_size: 64.0,
            local_threads: 8,
            last_paths: Vec::new(),
            transfer: TransferOptions::default(),
            servers: Vec::new(),
        }
    }
}

impl Settings {
    fn path() -> PathBuf {
        ferrite_net::store::config_dir().join("settings.toml")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let dir = ferrite_net::store::config_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(text) = toml::to_string_pretty(self) {
            let tmp = Self::path().with_extension("tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, Self::path());
            }
        }
    }
}
