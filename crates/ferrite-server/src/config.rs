use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Adresse d'écoute UDP. `[::]` = IPv4 + IPv6.
    pub listen: String,
    /// Nom affiché aux clients.
    pub server_name: String,
    /// Nom d'hôte public utilisé dans les liens d'invitation (ex. `fichiers.mondomaine.fr`).
    pub public_host: Option<String>,
    /// Connexions simultanées maximum (toutes IP confondues).
    pub max_connections: usize,
    /// Connexions simultanées maximum par adresse IP.
    pub max_connections_per_ip: u32,
    /// Échecs d'authentification tolérés (fenêtre de 10 min) avant bannissement.
    pub max_auth_failures: u32,
    /// Durée du bannissement, en secondes.
    pub ban_seconds: u64,
    /// Délai maximum pour s'authentifier.
    pub handshake_timeout_secs: u64,
    /// Exige la validation d'adresse QUIC (Retry) : bloque l'usurpation d'IP
    /// et l'amplification, au prix d'un aller-retour à la connexion.
    pub require_address_validation: bool,
    /// `fsync` de chaque fichier reçu (et de son dossier) avant de le publier
    /// (plus lent, plus durable).
    pub fsync: bool,
    /// Taille maximale du cache de miniatures, en Mio (les plus anciennes sont
    /// supprimées au-delà).
    pub thumb_cache_mb: u64,
    /// Au démarrage, indexer les photos et vidéos de chaque partage puis
    /// préparer leurs miniatures, en tâche de fond et à basse priorité.
    pub prepare_on_start: bool,
    /// Cache des découpages pour le transfert différentiel, en Mio, dans le
    /// dossier du serveur (idéalement sur SSD). 0 : désactivé.
    pub signature_cache_mb: u64,
    /// Les fichiers reçus d'au moins cette taille (Mio) sont découpés d'avance,
    /// pendant qu'ils sont encore en RAM.
    pub signature_precompute_mb: u64,
    /// Relire depuis le disque chaque fichier reçu (à partir de 256 Kio) et
    /// le comparer au condensé du client : protège des erreurs de mémoire
    /// vive sur une machine sans ECC. Linux ; tâche de fond à basse priorité.
    pub verify_writes: bool,
    #[serde(rename = "share")]
    pub shares: Vec<ShareConfig>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: format!("[::]:{}", ferrite_net::DEFAULT_PORT),
            server_name: hostname(),
            public_host: None,
            max_connections: 512,
            max_connections_per_ip: 16,
            max_auth_failures: 5,
            ban_seconds: 900,
            handshake_timeout_secs: 10,
            require_address_validation: true,
            fsync: false,
            thumb_cache_mb: 5 * 1024,
            prepare_on_start: true,
            signature_cache_mb: 1024,
            signature_precompute_mb: 64,
            verify_writes: true,
            shares: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareConfig {
    pub name: String,
    pub path: PathBuf,
    #[serde(default)]
    pub read_only: bool,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| format!("lecture de {}", path.display()))?;
        let cfg: Config = toml::from_str(&text).with_context(|| format!("syntaxe de {}", path.display()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = format!(
            "# Configuration du serveur Ferrite.\n# Documentation : README.md, section « Serveur ».\n\n{}",
            toml::to_string_pretty(self)?
        );
        std::fs::write(path, text)?;
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        for s in &self.shares {
            anyhow::ensure!(valid_share_name(&s.name), "nom de partage invalide : « {} » (lettres, chiffres, - _ .)", s.name);
            anyhow::ensure!(seen.insert(&s.name), "partage en double : {}", s.name);
            anyhow::ensure!(s.path.is_absolute(), "le chemin du partage « {} » doit être absolu", s.name);
        }
        self.listen.parse::<std::net::SocketAddr>().with_context(|| format!("adresse d'écoute invalide : {}", self.listen))?;
        anyhow::ensure!(self.max_connections >= 1, "max_connections doit valoir au moins 1");
        anyhow::ensure!(
            self.ban_seconds <= crate::guard::MAX_BAN.as_secs(),
            "ban_seconds trop grand (maximum {} s, soit un an)",
            crate::guard::MAX_BAN.as_secs()
        );
        anyhow::ensure!((1..=300).contains(&self.handshake_timeout_secs), "handshake_timeout_secs doit être compris entre 1 et 300");
        anyhow::ensure!(self.thumb_cache_mb >= 1, "thumb_cache_mb doit valoir au moins 1");
        Ok(())
    }

    pub fn port(&self) -> u16 {
        self.listen.parse::<std::net::SocketAddr>().map(|a| a.port()).unwrap_or(ferrite_net::DEFAULT_PORT)
    }
}

pub fn valid_share_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name != "*"
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn hostname() -> String {
    let mut buf = [0u8; 256];
    let r = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if r == 0 {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let s = String::from_utf8_lossy(&buf[..end]).trim_end_matches(".local").to_string();
        if !s.is_empty() {
            return s;
        }
    }
    "ferrite".into()
}
