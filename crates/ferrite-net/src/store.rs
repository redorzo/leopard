//! Données côté client, partagées par l'app et la CLI :
//! `~/Library/Application Support/Ferrite/` (macOS).
//! - `identity.key` : clé Ed25519 de l'appareil (0600) ;
//! - `known_servers.toml` : empreintes épinglées (équivalent de `known_hosts`).

use crate::crypto::{Fingerprint, Identity};
use anyhow::Result;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

static CONFIG_DIR: OnceLock<PathBuf> = OnceLock::new();
static DEVICE_NAME: OnceLock<String> = OnceLock::new();

/// Fixe le dossier de données (ex. conteneur de l'app sur iOS). Premier appel gagnant.
pub fn set_config_dir(dir: PathBuf) {
    let _ = CONFIG_DIR.set(dir);
}

/// Fixe le nom d'appareil présenté au serveur (ex. `UIDevice.current.name`).
pub fn set_device_name(name: String) {
    let _ = DEVICE_NAME.set(name);
}

pub fn config_dir() -> PathBuf {
    if let Some(d) = CONFIG_DIR.get() {
        return d.clone();
    }
    if let Some(d) = std::env::var_os("FERRITE_CLIENT_DIR") {
        return PathBuf::from(d);
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("Ferrite")
}

pub fn identity() -> Result<Identity> {
    Identity::load_or_create(&config_dir().join("identity.key"))
}

/// Nom de l'appareil présenté au serveur (affiché dans `ferrite-server user list`).
pub fn device_name() -> String {
    if let Some(n) = DEVICE_NAME.get() {
        return n.clone();
    }
    let out = std::process::Command::new("scutil").args(["--get", "ComputerName"]).output();
    if let Ok(o) = out {
        let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if !s.is_empty() {
            return s;
        }
    }
    std::env::var("USER").map(|u| format!("Mac de {u}")).unwrap_or_else(|_| "Mac".into())
}

#[derive(Debug, Default)]
pub struct KnownServers {
    map: BTreeMap<String, String>,
}

impl KnownServers {
    fn path() -> PathBuf {
        config_dir().join("known_servers.toml")
    }

    pub fn load() -> Self {
        let map = std::fs::read_to_string(Self::path()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default();
        KnownServers { map }
    }

    pub fn get(&self, host: &str) -> Option<Fingerprint> {
        self.map.get(host).and_then(|s| s.parse().ok())
    }

    /// Empreinte à exiger pour `link`, par ordre de confiance :
    /// 1. celle que l'utilisateur vient d'accepter explicitement (`trusted`) ;
    /// 2. celle déjà épinglée pour cet hôte ;
    /// 3. celle du lien (première connexion par invitation).
    ///
    /// Un lien ne remplace JAMAIS en silence une empreinte épinglée : un lien
    /// forgé (`ferrite://nas.local?fp=<attaquant>`, hôte usurpé sur le réseau
    /// local) aboutit alors à `FingerprintMismatch`, que l'utilisateur doit
    /// trancher lui-même.
    pub fn expected_for(&self, link: &crate::Link, trusted: Option<Fingerprint>) -> Option<Fingerprint> {
        trusted.or_else(|| self.get(&link.host)).or(link.fingerprint)
    }

    pub fn set(&mut self, host: &str, fp: Fingerprint) -> Result<()> {
        self.map.insert(host.to_string(), fp.to_string());
        std::fs::create_dir_all(config_dir())?;
        crate::crypto::write_private(&Self::path(), toml::to_string_pretty(&self.map)?.as_bytes())
    }

    pub fn remove(&mut self, host: &str) -> Result<()> {
        self.map.remove(host);
        crate::crypto::write_private(&Self::path(), toml::to_string_pretty(&self.map)?.as_bytes())
    }
}
