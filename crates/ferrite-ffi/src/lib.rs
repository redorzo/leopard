//! Pont C ↔ Rust pour l'app Ferrite Photos (iOS / macOS).
//!
//! Volontairement simple : fonctions bloquantes (Swift les appelle depuis des
//! tâches d'arrière-plan), entrées en chaînes C, sorties en JSON. Toute la
//! sécurité (TLS épinglé, clé d'appareil, vérification BLAKE3) reste côté Rust.

use anyhow::Context;
use ferrite_net::store::{self, KnownServers};
use ferrite_net::{Client, ConnectError, Fingerprint, Link};
use ferrite_core::Progress;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

fn rt() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .thread_name("ferrite")
            .build()
            .expect("runtime tokio")
    })
}

fn clients() -> &'static Mutex<HashMap<u64, Arc<Client>>> {
    static C: OnceLock<Mutex<HashMap<u64, Arc<Client>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

/// Erreur transmise à Swift : `kind` permet d'afficher le bon écran.
struct FfiError {
    kind: &'static str,
    message: String,
    extra: Value,
}

impl FfiError {
    fn other(e: impl std::fmt::Display) -> Self {
        FfiError { kind: "other", message: e.to_string(), extra: Value::Null }
    }
}

impl From<anyhow::Error> for FfiError {
    fn from(e: anyhow::Error) -> Self {
        FfiError::other(format!("{e:#}"))
    }
}

fn respond<T: Serialize>(r: Result<T, FfiError>) -> *mut c_char {
    let v = match r {
        Ok(value) => json!({ "ok": true, "value": value }),
        Err(e) => {
            let mut err = json!({ "kind": e.kind, "message": e.message });
            if let (Value::Object(m), Value::Object(extra)) = (&mut err, e.extra) {
                m.extend(extra);
            }
            json!({ "ok": false, "error": err })
        }
    };
    CString::new(v.to_string()).unwrap_or_default().into_raw()
}

/// # Safety
/// `p` doit être nul ou pointer vers une chaîne C valide.
unsafe fn arg(p: *const c_char) -> Result<String, FfiError> {
    if p.is_null() {
        return Ok(String::new());
    }
    unsafe { CStr::from_ptr(p) }.to_str().map(str::to_string).map_err(|_| FfiError::other("chaîne non UTF-8"))
}

fn client(handle: u64) -> Result<Arc<Client>, FfiError> {
    let mut map = clients().lock().map_err(|_| FfiError::other("verrou"))?;
    let c = map.get(&handle).cloned().ok_or(FfiError { kind: "disconnected", message: "non connecté".into(), extra: Value::Null })?;
    if c.is_closed() {
        // Connexion morte : on la retire de la table, sinon chaque reconnexion
        // de l'app laisserait un client de plus derrière elle.
        map.remove(&handle);
        c.close();
        return Err(FfiError { kind: "disconnected", message: "connexion perdue".into(), extra: Value::Null });
    }
    Ok(c)
}

/// Téléchargements en cours, annulables par jeton (0 = pas de jeton).
fn transfers() -> &'static Mutex<HashMap<u64, Arc<Progress>>> {
    static T: OnceLock<Mutex<HashMap<u64, Arc<Progress>>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Une erreur réseau sur une connexion fermée devient « disconnected » :
/// l'app se reconnecte alors toute seule.
fn net_err(c: &Client, e: anyhow::Error) -> FfiError {
    if c.is_closed() {
        FfiError { kind: "disconnected", message: format!("{e:#}"), extra: Value::Null }
    } else {
        FfiError::from(e)
    }
}

/// Initialise le dossier de données et le nom d'appareil ; renvoie la clé publique.
///
/// # Safety
/// Paramètres : chaînes C valides (ou nulles).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferrite_init(config_dir: *const c_char, device_name: *const c_char) -> *mut c_char {
    respond((|| {
        let dir = unsafe { arg(config_dir)? };
        let name = unsafe { arg(device_name)? };
        if !dir.is_empty() {
            std::fs::create_dir_all(&dir).map_err(FfiError::other)?;
            store::set_config_dir(PathBuf::from(dir));
        }
        if !name.is_empty() {
            store::set_device_name(name);
        }
        let id = store::identity()?;
        Ok(json!({ "public_key": id.public_key_string() }))
    })())
}

/// Se connecte (lien d'invitation ou hôte). `trusted_fingerprint` : empreinte
/// acceptée par l'utilisateur après affichage (première connexion), ou vide.
///
/// # Safety
/// Paramètres : chaînes C valides (ou nulles).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferrite_connect(link: *const c_char, trusted_fingerprint: *const c_char) -> *mut c_char {
    respond((|| {
        let link = Link::parse(&unsafe { arg(link)? })?;
        let trusted = unsafe { arg(trusted_fingerprint)? };
        let trusted: Option<Fingerprint> = if trusted.is_empty() { None } else { Some(trusted.parse()?) };
        let mut known = KnownServers::load();
        let expected = known.expected_for(&link, trusted);
        let id = store::identity()?;
        let device = store::device_name();
        let res = rt().block_on(Client::connect(&link.host, expected, &id, link.invite.as_deref(), &device));
        let c = match res {
            Ok(c) => c,
            Err(ConnectError::UnknownServer(fp)) => {
                return Err(FfiError {
                    kind: "unknown_server",
                    message: format!("Première connexion à {}", link.host),
                    extra: json!({ "fingerprint": fp.to_string(), "short": fp.short() }),
                });
            }
            Err(ConnectError::FingerprintMismatch { expected, got }) => {
                return Err(FfiError {
                    kind: "fingerprint_mismatch",
                    message: "L'identité du serveur a changé : connexion bloquée (possible interception).".into(),
                    // `got_fingerprint` : à repasser en `trusted_fingerprint` si
                    // l'utilisateur confirme que le serveur a bien été réinstallé.
                    extra: json!({ "expected": expected.short(), "got": got.short(), "got_fingerprint": got.to_string() }),
                });
            }
            Err(ConnectError::Denied(reason)) => {
                return Err(FfiError {
                    kind: "denied",
                    message: reason,
                    extra: json!({ "public_key": id.public_key_string() }),
                });
            }
            Err(ConnectError::Other(e)) => return Err(e.into()),
        };
        if known.get(&link.host) != Some(c.fingerprint) {
            known.set(&link.host, c.fingerprint)?;
        }
        let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
        let out = json!({
            "handle": handle,
            "user": c.user,
            "host": c.host,
            "fingerprint": c.fingerprint.to_string(),
            "short": c.fingerprint.short(),
            "shares": c.shares,
            // Lien réutilisable sans le jeton d'invitation (déjà consommé).
            "link": Link { invite: None, fingerprint: Some(c.fingerprint), ..link.clone() }.to_url(),
        });
        clients().lock().map_err(|_| FfiError::other("verrou"))?.insert(handle, Arc::new(c));
        Ok(out)
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn ferrite_shares(handle: u64) -> *mut c_char {
    respond((|| {
        let c = client(handle)?;
        rt().block_on(c.shares()).map_err(|e| net_err(&c, e))
    })())
}

/// # Safety
/// Paramètres : chaînes C valides (ou nulles).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferrite_list(handle: u64, share: *const c_char, path: *const c_char) -> *mut c_char {
    respond((|| {
        let (share, path) = unsafe { (arg(share)?, arg(path)?) };
        let c = client(handle)?;
        rt().block_on(c.list(&share, &path)).map_err(|e| net_err(&c, e))
    })())
}

/// Toutes les photos et vidéos sous `path`, avec date de prise de vue et GPS.
///
/// # Safety
/// Paramètres : chaînes C valides (ou nulles).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferrite_media(handle: u64, share: *const c_char, path: *const c_char) -> *mut c_char {
    respond((|| {
        let (share, path) = unsafe { (arg(share)?, arg(path)?) };
        let c = client(handle)?;
        rt().block_on(c.media(&share, &path)).map_err(|e| net_err(&c, e))
    })())
}

/// Écrit la miniature dans `dest_path` (atomiquement).
///
/// # Safety
/// Paramètres : chaînes C valides (ou nulles).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferrite_thumbnail(
    handle: u64,
    share: *const c_char,
    path: *const c_char,
    max_px: u32,
    dest_path: *const c_char,
) -> *mut c_char {
    respond((|| {
        let (share, path, dest) = unsafe { (arg(share)?, arg(path)?, arg(dest_path)?) };
        let c = client(handle)?;
        let (mime, bytes) = rt().block_on(c.thumbnail(&share, &path, max_px)).map_err(|e| net_err(&c, e))?;
        let dest = PathBuf::from(dest);
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(FfiError::other)?;
        }
        let tmp = dest.with_extension("part");
        std::fs::write(&tmp, &bytes).and_then(|_| std::fs::rename(&tmp, &dest)).map_err(FfiError::other)?;
        Ok(json!({ "mime": mime, "bytes": bytes.len() }))
    })())
}

/// Télécharge l'original (reprise automatique, intégrité BLAKE3 vérifiée).
/// `token` (non nul) permet de l'interrompre avec [`ferrite_cancel`] ; le fichier
/// partiel est alors gardé pour une reprise ultérieure.
///
/// # Safety
/// Paramètres : chaînes C valides (ou nulles).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferrite_download(
    handle: u64,
    share: *const c_char,
    path: *const c_char,
    dest_path: *const c_char,
    token: u64,
) -> *mut c_char {
    respond((|| {
        let (share, path, dest) = unsafe { (arg(share)?, arg(path)?, arg(dest_path)?) };
        let c = client(handle)?;
        let dest = PathBuf::from(dest);
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(FfiError::other)?;
        }
        let p = Arc::new(Progress::new());
        if token != 0 {
            transfers().lock().map_err(|_| FfiError::other("verrou"))?.insert(token, p.clone());
        }
        let res = rt().block_on(c.download_file(&share, &path, &dest, false, true, &p, None));
        if token != 0
            && let Ok(mut t) = transfers().lock() {
                t.remove(&token);
            }
        if p.is_cancelled() {
            return Err(FfiError { kind: "cancelled", message: "téléchargement annulé".into(), extra: Value::Null });
        }
        res.with_context(|| format!("téléchargement de {path}")).map_err(|e| net_err(&c, e))?;
        Ok(json!({ "path": dest.to_string_lossy(), "bytes": p.done_bytes.load(Ordering::Relaxed) }))
    })())
}

/// Interrompt le téléchargement lancé avec ce `token` (sans effet s'il est fini).
#[unsafe(no_mangle)]
pub extern "C" fn ferrite_cancel(token: u64) {
    if let Some(p) = transfers().lock().ok().and_then(|t| t.get(&token).cloned()) {
        p.cancel();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ferrite_disconnect(handle: u64) {
    if let Ok(mut map) = clients().lock()
        && let Some(c) = map.remove(&handle) {
            c.close();
        }
}

/// # Safety
/// `s` doit provenir d'une fonction `ferrite_*` et n'être libéré qu'une fois.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferrite_string_free(s: *mut c_char) {
    if !s.is_null() {
        drop(unsafe { CString::from_raw(s) });
    }
}
