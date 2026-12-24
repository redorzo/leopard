//! Utilisateurs, clés d'appareils et invitations (`users.toml`).
//!
//! - Aucun mot de passe : chaque appareil a sa clé Ed25519.
//! - Les invitations ne sont stockées que sous forme de hachage SHA-256 : un vol
//!   du fichier ne permet pas de les utiliser.
//! - Le fichier est rechargé à chaud : `ferrite-server user remove …` révoque un
//!   accès immédiatement, même pour une session déjà ouverte.
//! - Toute modification (CLI ou serveur) se fait sous un verrou `flock` sur
//!   `users.lock`, après relecture du disque, puis par écriture atomique.

use anyhow::{Context, Result, bail};
use ferrite_net::crypto::{b64, parse_public_key, public_key_to_string, random_bytes, sha256};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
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

/// Verrou partagé par la CLI et le serveur : toute modification de
/// `users.toml` se fait sous ce verrou, après relecture du disque.
pub fn lock_path(users_path: &Path) -> PathBuf {
    users_path.with_file_name("users.lock")
}

/// Identité d'une version du fichier : un changement d'inode (renommage
/// atomique), de date ou de taille signale une modification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileSig {
    dev: u64,
    ino: u64,
    mtime: i64,
    mtime_ns: i64,
    size: u64,
}

impl FileSig {
    fn of(md: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        FileSig { dev: md.dev(), ino: md.ino(), mtime: md.mtime(), mtime_ns: md.mtime_nsec(), size: md.size() }
    }
}

fn stat_sig(path: &Path) -> Option<FileSig> {
    std::fs::metadata(path).ok().map(|m| FileSig::of(&m))
}

/// Lit le fichier et la signature du descripteur lu (cohérents entre eux).
fn load_with_sig(path: &Path) -> Result<(UsersFile, Option<FileSig>)> {
    use std::io::Read;
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((UsersFile::default(), None)),
        Err(e) => return Err(e).with_context(|| format!("lecture de {}", path.display())),
    };
    let sig = FileSig::of(&f.metadata()?);
    let mut text = String::new();
    f.read_to_string(&mut text).with_context(|| format!("lecture de {}", path.display()))?;
    let file = toml::from_str(&text).with_context(|| format!("syntaxe de {}", path.display()))?;
    Ok((file, Some(sig)))
}

pub fn load_file(path: &Path) -> Result<UsersFile> {
    load_with_sig(path).map(|(f, _)| f)
}

fn render(file: &UsersFile) -> Result<String> {
    Ok(format!(
        "# Utilisateurs Ferrite — géré par `ferrite-server user …` et `ferrite-server invite …`.\n\
         # Modifiable à la main : rechargé automatiquement par le serveur.\n\n{}",
        toml::to_string_pretty(file)?
    ))
}

/// Écrit sans prendre le verrou (l'appelant le détient).
fn write_unlocked(path: &Path, file: &UsersFile) -> Result<()> {
    crate::fsutil::write_atomic(path, render(file)?.as_bytes()).with_context(|| format!("écriture de {}", path.display()))
}

/// Enregistre `file` (sous le verrou, écriture atomique). Préférez [`modify`],
/// qui relit le disque sous le même verrou.
pub fn save_file(path: &Path, file: &UsersFile) -> Result<()> {
    let _lock = crate::fsutil::lock_file(&lock_path(path), LOCK_WAIT_CLI)?;
    write_unlocked(path, file)
}

/// Attente maximale du verrou : courte côté serveur (une connexion attend),
/// plus longue en ligne de commande.
const LOCK_WAIT_SERVER: std::time::Duration = std::time::Duration::from_secs(5);
const LOCK_WAIT_CLI: std::time::Duration = std::time::Duration::from_secs(30);

/// Lecture-modification-écriture sûre : verrou exclusif, relecture du disque,
/// modification, écriture atomique. Rien n'est écrit si `f` échoue.
pub fn modify<T>(path: &Path, f: impl FnOnce(&mut UsersFile) -> Result<T>) -> Result<T> {
    let _lock = crate::fsutil::lock_file(&lock_path(path), LOCK_WAIT_CLI)?;
    let mut file = load_file(path)?;
    let out = f(&mut file)?;
    write_unlocked(path, &file)?;
    Ok(out)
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
    if let Some(owner) = file.users.iter().find(|u| u.keys.iter().any(|k| k.public_key == key_str))
        && owner.name != user
    {
        bail!("cette clé appartient déjà à l'utilisateur « {} »", owner.name);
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
    by_key: HashMap<[u8; 32], usize>,
}

impl Loaded {
    fn new(file: UsersFile) -> Self {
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
        Loaded { file, by_key }
    }

    fn view(&self, pk: &[u8; 32]) -> Option<UserView> {
        let u = &self.file.users[*self.by_key.get(pk)?];
        Some(UserView { name: u.name.clone(), shares: u.shares.clone() })
    }
}

struct Snapshot {
    loaded: Arc<Loaded>,
    /// Signature de la dernière version vue sur disque, même si elle était
    /// invalide : on ne la réanalyse pas (ni ne journalise) à chaque requête.
    sig: Option<FileSig>,
}

/// Base d'utilisateurs partagée par toutes les connexions.
pub struct UsersDb {
    path: PathBuf,
    state: RwLock<Snapshot>,
}

impl UsersDb {
    pub fn open(path: &Path) -> Result<Self> {
        let (file, sig) = load_with_sig(path)?;
        Ok(UsersDb { path: path.to_path_buf(), state: RwLock::new(Snapshot { loaded: Arc::new(Loaded::new(file)), sig }) })
    }

    fn snapshot(&self) -> Option<Arc<Loaded>> {
        self.state.read().ok().map(|s| s.loaded.clone())
    }

    /// Recharge le fichier s'il a été modifié (édition manuelle ou CLI).
    fn refresh(&self) {
        let sig = stat_sig(&self.path);
        let Ok(seen) = self.state.read().map(|s| s.sig) else { return };
        if seen == sig {
            return;
        }
        // Analyse hors verrou : les autres connexions continuent de lire l'ancienne version.
        match load_with_sig(&self.path) {
            Ok((file, sig)) => {
                let loaded = Arc::new(Loaded::new(file));
                // Si une autre tâche a installé une version entre-temps (écriture
                // du serveur), on ne la remplace pas par une lecture plus ancienne.
                if let Ok(mut s) = self.state.write()
                    && s.sig == seen
                {
                    *s = Snapshot { loaded, sig };
                    tracing::info!("users.toml rechargé");
                }
            }
            Err(e) => {
                if let Ok(mut s) = self.state.write()
                    && s.sig != sig
                {
                    s.sig = sig;
                    tracing::error!("users.toml invalide, ancienne version conservée : {e:#}");
                }
            }
        }
    }

    pub fn lookup_key(&self, pk: &[u8; 32]) -> Option<UserView> {
        self.refresh();
        self.snapshot()?.view(pk)
    }

    /// Utilise une invitation : enregistre la clé de l'appareil et renvoie
    /// l'utilisateur. Bloquant (verrou, `fsync`) : à appeler hors du runtime async.
    pub fn redeem_invite(&self, token: &str, pk: &[u8; 32], device: &str) -> Result<UserView, String> {
        const INVALID: &str = "invitation invalide, déjà utilisée ou expirée";
        let _lock = crate::fsutil::lock_file(&lock_path(&self.path), LOCK_WAIT_SERVER)
            .map_err(|_| "serveur occupé, réessayez dans un instant".to_string())?;
        // Sous le verrou, on relit toujours le disque : une invitation déjà
        // consommée ou un utilisateur supprimé par la CLI ne peut pas revenir.
        let (mut file, _) = load_with_sig(&self.path).map_err(|e| {
            tracing::error!("users.toml illisible : {e:#}");
            "erreur interne du serveur".to_string()
        })?;
        let hash = hex(&sha256(token.as_bytes()));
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
        let loaded = self.persist(file).map_err(|e| format!("enregistrement impossible : {e:#}"))?;
        tracing::info!(target: "audit", user = %inv.user, invite = %inv.id, %device, "invitation utilisée, appareil enregistré");
        loaded.view(pk).ok_or_else(|| "utilisateur désactivé".to_string())
    }

    /// Écrit le fichier (verrou déjà pris) et installe la nouvelle version.
    fn persist(&self, file: UsersFile) -> Result<Arc<Loaded>> {
        write_unlocked(&self.path, &file)?;
        let loaded = Arc::new(Loaded::new(file));
        if let Ok(mut s) = self.state.write() {
            *s = Snapshot { loaded: loaded.clone(), sig: stat_sig(&self.path) };
        }
        Ok(loaded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ferrite-users-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("users.toml")
    }

    fn all() -> BTreeMap<String, Access> {
        BTreeMap::from([("*".to_string(), Access::Rw)])
    }

    #[test]
    fn invites_cannot_be_resurrected_or_double_spent() {
        let path = tmp("invite");
        let token = modify(&path, |f| Ok(create_invite(f, "alice", all(), 3600, 1))).unwrap();
        let db = Arc::new(UsersDb::open(&path).unwrap());
        // Une seule utilisation, même avec des connexions simultanées.
        let ok = std::thread::scope(|s| {
            let hs: Vec<_> = (0..8u8)
                .map(|i| {
                    let (db, token) = (db.clone(), token.clone());
                    s.spawn(move || db.redeem_invite(&token, &[i + 1; 32], "x").is_ok())
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).filter(|&ok| ok).count()
        });
        assert_eq!(ok, 1);
        // La CLI relit le disque sous le verrou : l'invitation consommée ne revient pas.
        modify(&path, |f| add_key(f, "bob", &[42; 32], "", &all())).unwrap();
        assert!(load_file(&path).unwrap().invites.is_empty());
        assert!(db.redeem_invite(&token, &[9; 32], "x").is_err());
        assert!(db.lookup_key(&[42; 32]).is_some(), "modification de la CLI vue par le serveur");
    }

    #[test]
    fn redeem_rereads_the_disk_under_the_lock() {
        let path = tmp("revoked");
        let token = modify(&path, |f| Ok(create_invite(f, "alice", all(), 3600, 1))).unwrap();
        let db = UsersDb::open(&path).unwrap();
        // Révocation par la CLI sans que le serveur ait encore rechargé.
        modify(&path, |f| {
            f.invites.clear();
            Ok(())
        })
        .unwrap();
        assert!(db.redeem_invite(&token, &[1; 32], "x").is_err());
        // Suppression d'un utilisateur : jamais annulée par une écriture du serveur.
        let t2 = modify(&path, |f| {
            add_key(f, "carol", &[7; 32], "", &all())?;
            Ok(create_invite(f, "dave", all(), 3600, 1))
        })
        .unwrap();
        let _ = db.lookup_key(&[7; 32]); // le serveur voit carol
        modify(&path, |f| {
            f.users.retain(|u| u.name != "carol");
            Ok(())
        })
        .unwrap();
        db.redeem_invite(&t2, &[8; 32], "x").unwrap();
        let f = load_file(&path).unwrap();
        assert!(f.users.iter().all(|u| u.name != "carol"), "carol ne doit pas revenir");
        assert!(db.lookup_key(&[7; 32]).is_none());
    }

    #[test]
    fn invalid_file_keeps_old_version_and_is_parsed_once() {
        let path = tmp("invalid");
        modify(&path, |f| add_key(f, "alice", &[1; 32], "", &all())).unwrap();
        let db = UsersDb::open(&path).unwrap();
        std::fs::write(&path, "pas du [toml").unwrap();
        assert!(db.lookup_key(&[1; 32]).is_some(), "ancienne version conservée");
        let sig = db.state.read().unwrap().sig;
        assert_eq!(sig, stat_sig(&path), "version invalide mémorisée : pas de nouvelle analyse");
        // Le serveur n'écrase pas un fichier invalide en cours d'édition.
        assert!(db.redeem_invite("x", &[2; 32], "x").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "pas du [toml");
    }
}
