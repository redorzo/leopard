//! Utilisateurs, clés d'appareils et invitations (`users.toml`).
//!
//! - Aucun mot de passe : chaque appareil a sa clé Ed25519.
//! - Les invitations ne sont stockées que sous forme de hachage SHA-256 : un vol
//!   du fichier ne permet pas de les utiliser.
//! - Le fichier est rechargé à chaud : `ferrite-server user remove …` révoque un
//!   accès immédiatement, même pour une session déjà ouverte.

use anyhow::{Context, Result, bail};
use ferrite_net::crypto::{b64, parse_public_key, public_key_to_string, random_bytes, sha256, write_private};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Ro,
    Rw,
}

impl std::str::FromStr for Access {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "ro" | "r" | "read" => Ok(Access::Ro),
            "rw" | "w" | "write" => Ok(Access::Rw),
            _ => bail!("accès invalide « {s} » (ro ou rw)"),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsersFile {
    #[serde(default, rename = "user")]
    pub users: Vec<User>,
    #[serde(default, rename = "invite")]
    pub invites: Vec<Invite>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub name: String,
    #[serde(default)]
    pub disabled: bool,
    /// Partage → accès. La clé `*` vaut pour tous les partages.
    #[serde(default)]
    pub shares: BTreeMap<String, Access>,
    #[serde(default, rename = "key")]
    pub keys: Vec<DeviceKey>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceKey {
    /// `ed25519:<base64url>`
    pub public_key: String,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub added: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Invite {
    /// Identifiant court (pour lister / révoquer).
    pub id: String,
    /// SHA-256 hexadécimal du jeton.
    pub token_hash: String,
    pub user: String,
    /// Expiration, secondes Unix.
    pub expires: i64,
    pub uses_left: u32,
    #[serde(default)]
    pub shares: BTreeMap<String, Access>,
}

/// Vue d'un utilisateur autorisé, utilisée pour les contrôles d'accès.
#[derive(Debug, Clone)]
pub struct UserView {
    pub name: String,
    pub shares: BTreeMap<String, Access>,
}

impl UserView {
    pub fn access(&self, share: &str) -> Option<Access> {
        self.shares.get(share).or_else(|| self.shares.get("*")).copied()
    }
}

pub fn now() -> i64 {
    ferrite_core::entry::system_time_to_unix(SystemTime::now())
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn load_file(path: &Path) -> Result<UsersFile> {
    if !path.exists() {
        return Ok(UsersFile::default());
    }
    let text = std::fs::read_to_string(path)?;
    toml::from_str(&text).with_context(|| format!("syntaxe de {}", path.display()))
}

pub fn save_file(path: &Path, file: &UsersFile) -> Result<()> {
    let text = format!(
        "# Utilisateurs Ferrite — géré par `ferrite-server user …` et `ferrite-server invite …`.\n\
         # Modifiable à la main : rechargé automatiquement par le serveur.\n\n{}",
        toml::to_string_pretty(file)?
    );
    write_private(path, text.as_bytes())
}

/// Crée une invitation ; renvoie le jeton en clair (affiché une seule fois).
pub fn create_invite(file: &mut UsersFile, user: &str, shares: BTreeMap<String, Access>, ttl_secs: i64, uses: u32) -> String {
    let token = b64(&random_bytes::<16>());
    let hash = hex(&sha256(token.as_bytes()));
    file.invites.retain(|i| i.expires > now() && i.uses_left > 0); // ménage
    file.invites.push(Invite {
        id: hash[..8].to_string(),
        token_hash: hash,
        user: user.to_string(),
        expires: now() + ttl_secs,
        uses_left: uses.max(1),
        shares,
    });
    token
}

/// Ajoute (ou met à jour) une clé d'appareil pour un utilisateur.
pub fn add_key(file: &mut UsersFile, user: &str, pk: &[u8; 32], device: &str, shares: &BTreeMap<String, Access>) -> Result<()> {
    let key_str = public_key_to_string(pk);
    if let Some(owner) = file.users.iter().find(|u| u.keys.iter().any(|k| k.public_key == key_str)) {
        if owner.name != user {
            bail!("cette clé appartient déjà à l'utilisateur « {} »", owner.name);
        }
    }
    let idx = match file.users.iter().position(|u| u.name == user) {
        Some(i) => i,
        None => {
            file.users.push(User { name: user.to_string(), disabled: false, shares: BTreeMap::new(), keys: Vec::new() });
            file.users.len() - 1
        }
    };
    let u = &mut file.users[idx];
    for (s, a) in shares {
        u.shares.insert(s.clone(), *a);
    }
    if !u.keys.iter().any(|k| k.public_key == key_str) {
        u.keys.push(DeviceKey { public_key: key_str, device: device.to_string(), added: now() });
    }
    Ok(())
}

struct Loaded {
    file: UsersFile,
    mtime: Option<SystemTime>,
    by_key: HashMap<[u8; 32], usize>,
}

impl Loaded {
    fn new(file: UsersFile, mtime: Option<SystemTime>) -> Self {
        let mut by_key = HashMap::new();
        for (i, u) in file.users.iter().enumerate() {
            if u.disabled {
                continue;
            }
            for k in &u.keys {
                match parse_public_key(&k.public_key) {
                    Ok(pk) => {
                        by_key.insert(pk, i);
                    }
                    Err(e) => tracing::warn!("clé ignorée pour {} : {e}", u.name),
                }
            }
        }
        Loaded { file, mtime, by_key }
    }
}

/// Base d'utilisateurs partagée par toutes les connexions.
pub struct UsersDb {
    path: PathBuf,
    state: RwLock<Loaded>,
    write_lock: Mutex<()>,
}

impl UsersDb {
    pub fn open(path: &Path) -> Result<Self> {
        let file = load_file(path)?;
        let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        Ok(UsersDb { path: path.to_path_buf(), state: RwLock::new(Loaded::new(file, mtime)), write_lock: Mutex::new(()) })
    }

    /// Recharge le fichier s'il a été modifié (édition manuelle ou CLI).
    fn refresh(&self) {
        let mtime = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        if self.state.read().map(|s| s.mtime == mtime).unwrap_or(true) {
            return;
        }
        match load_file(&self.path) {
            Ok(file) => {
                if let Ok(mut s) = self.state.write() {
                    *s = Loaded::new(file, mtime);
                    tracing::info!("users.toml rechargé");
                }
            }
            Err(e) => tracing::error!("users.toml invalide, ancienne version conservée : {e:#}"),
        }
    }

    pub fn lookup_key(&self, pk: &[u8; 32]) -> Option<UserView> {
        self.refresh();
        let s = self.state.read().ok()?;
        let idx = *s.by_key.get(pk)?;
        let u = &s.file.users[idx];
        Some(UserView { name: u.name.clone(), shares: u.shares.clone() })
    }

    /// Utilise une invitation : enregistre la clé de l'appareil et renvoie l'utilisateur.
    pub fn redeem_invite(&self, token: &str, pk: &[u8; 32], device: &str) -> Result<UserView, String> {
        const INVALID: &str = "invitation invalide, déjà utilisée ou expirée";
        self.refresh();
        let _guard = self.write_lock.lock().map_err(|_| "erreur interne".to_string())?;
        let hash = hex(&sha256(token.as_bytes()));
        let mut file = self.state.read().map_err(|_| "erreur interne")?.file.clone();
        let Some(pos) = file.invites.iter().position(|i| i.token_hash == hash) else {
            return Err(INVALID.into());
        };
        let inv = file.invites[pos].clone();
        if inv.expires <= now() || inv.uses_left == 0 {
            file.invites.remove(pos);
            let _ = self.persist(file);
            return Err(INVALID.into());
        }
        add_key(&mut file, &inv.user, pk, device, &inv.shares).map_err(|e| e.to_string())?;
        if inv.uses_left <= 1 {
            file.invites.remove(pos);
        } else {
            file.invites[pos].uses_left -= 1;
        }
        self.persist(file).map_err(|e| format!("enregistrement impossible : {e}"))?;
        tracing::info!(target: "audit", user = %inv.user, invite = %inv.id, %device, "invitation utilisée, appareil enregistré");
        self.lookup_key(pk).ok_or_else(|| "utilisateur désactivé".to_string())
    }

    fn persist(&self, file: UsersFile) -> Result<()> {
        save_file(&self.path, &file)?;
        let mtime = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        if let Ok(mut s) = self.state.write() {
            *s = Loaded::new(file, mtime);
        }
        Ok(())
    }
}
