//! Démarrage, acceptation des connexions et authentification.

use crate::config::Config;
use crate::guard::Guard;
use crate::handlers;
use crate::users::{Access, UserView, UsersDb};
use anyhow::{Context, Result, bail};
use cap_std::ambient_authority;
use cap_std::fs::Dir;
use ferrite_net::crypto::{self, Fingerprint, random_bytes};
use ferrite_net::proto::{self, EXPORTER_LABEL, Msg, PROTOCOL_VERSION, ShareInfo};
use ferrite_net::tls;
use quinn::{Connection, Endpoint, VarInt};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Semaphore;
use tracing::{debug, info, warn};

pub struct Share {
    pub name: String,
    pub path: PathBuf,
    /// Racine du bac à sable : toute résolution de chemin passe par ce
    /// descripteur, les liens symboliques qui sortent sont refusés.
    pub dir: Arc<Dir>,
    pub read_only: bool,
}

pub struct State {
    pub cfg: Config,
    pub shares: HashMap<String, Share>,
    pub users: UsersDb,
    pub guard: Guard,
    pub media: Arc<crate::media::MediaCache>,
    pub thumbs: crate::media::Thumbs,
    handshakes: Semaphore,
    conns: AtomicUsize,
}

impl State {
    /// Partages visibles par un utilisateur.
    pub fn visible_shares(&self, user: &UserView) -> Vec<ShareInfo> {
        let mut v: Vec<ShareInfo> = self
            .shares
            .values()
            .filter_map(|s| {
                let a = user.access(&s.name)?;
                Some(ShareInfo { name: s.name.clone(), writable: a == Access::Rw && !s.read_only })
            })
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }
}

/// Identité d'une session authentifiée.
pub struct Session {
    pub user: String,
    pub key: [u8; 32],
    pub device: String,
    pub ip: IpAddr,
    pub conn: Connection,
}

pub struct Running {
    pub endpoint: Endpoint,
    pub fingerprint: Fingerprint,
    pub local_addr: SocketAddr,
    pub state: Arc<State>,
    task: tokio::task::JoinHandle<()>,
}

impl Running {
    pub async fn wait(self) -> Result<()> {
        self.task.await?;
        Ok(())
    }

    pub fn shutdown(&self) {
        self.endpoint.close(VarInt::from_u32(0), b"arret du serveur");
    }
}

/// Charge (ou génère au premier lancement) le certificat du serveur.
pub fn load_or_create_cert(dir: &Path) -> Result<(CertificateDer<'static>, PrivateKeyDer<'static>)> {
    let cert_path = dir.join("cert.der");
    let key_path = dir.join("key.der");
    if cert_path.exists() && key_path.exists() {
        crypto::check_private_perms(&key_path)?;
        let cert = std::fs::read(&cert_path)?;
        let key = std::fs::read(&key_path)?;
        return Ok((CertificateDer::from(cert), PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key))));
    }
    std::fs::create_dir_all(dir)?;
    let ck = rcgen::generate_simple_self_signed(vec!["ferrite".to_string()]).context("génération du certificat")?;
    let cert = ck.cert.der().to_vec();
    let key = ck.key_pair.serialize_der();
    std::fs::write(&cert_path, &cert)?;
    crypto::write_private(&key_path, &key)?;
    info!("nouveau certificat généré dans {}", dir.display());
    Ok((CertificateDer::from(cert), PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key))))
}

pub fn fingerprint(dir: &Path) -> Result<Fingerprint> {
    let (cert, _) = load_or_create_cert(dir)?;
    Ok(Fingerprint::of_cert(cert.as_ref()))
}

/// Démarre le serveur et rend la main immédiatement.
pub async fn start(cfg: Config, data_dir: &Path) -> Result<Running> {
    cfg.validate()?;
    let (cert, key) = load_or_create_cert(data_dir)?;
    let fp = Fingerprint::of_cert(cert.as_ref());

    let mut shares = HashMap::new();
    for s in &cfg.shares {
        let dir = Dir::open_ambient_dir(&s.path, ambient_authority())
            .with_context(|| format!("partage « {} » : impossible d'ouvrir {}", s.name, s.path.display()))?;
        shares.insert(
            s.name.clone(),
            Share { name: s.name.clone(), path: s.path.clone(), dir: Arc::new(dir), read_only: s.read_only },
        );
    }
    if shares.is_empty() {
        warn!("aucun partage configuré : ajoutez-en avec `ferrite-server share add NOM CHEMIN`");
    }

    let users = UsersDb::open(&data_dir.join("users.toml"))?;
    let addr: SocketAddr = cfg.listen.parse()?;
    let endpoint = tls::server_endpoint(addr, tls::server_config(cert, key)?)?;
    let local_addr = endpoint.local_addr()?;
    let state = Arc::new(State {
        guard: Guard::new(cfg.max_auth_failures, cfg.ban_seconds, cfg.max_connections_per_ip),
        handshakes: Semaphore::new(64),
        conns: AtomicUsize::new(0),
        media: Arc::new(crate::media::MediaCache::open(data_dir.join("media-index.bin"))),
        thumbs: crate::media::Thumbs::new(data_dir.join("thumbs")),
        shares,
        users,
        cfg,
    });

    // Ménage périodique de la table anti-bruteforce.
    let st = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            st.guard.cleanup();
        }
    });

    let task = tokio::spawn(accept_loop(endpoint.clone(), state.clone()));
    Ok(Running { endpoint, fingerprint: fp, local_addr, state, task })
}

async fn accept_loop(endpoint: Endpoint, state: Arc<State>) {
    while let Some(incoming) = endpoint.accept().await {
        let ip = incoming.remote_address().ip();
        if state.guard.is_banned(ip) {
            debug!(%ip, "connexion refusée : IP bannie");
            incoming.refuse();
            continue;
        }
        if state.cfg.require_address_validation && !incoming.remote_address_validated() && incoming.may_retry() {
            let _ = incoming.retry();
            continue;
        }
        if state.conns.load(Ordering::Relaxed) >= state.cfg.max_connections {
            warn!("limite de connexions atteinte");
            incoming.refuse();
            continue;
        }
        if !state.guard.try_open(ip) {
            debug!(%ip, "trop de connexions depuis cette IP");
            incoming.refuse();
            continue;
        }
        state.conns.fetch_add(1, Ordering::Relaxed);
        let st = state.clone();
        tokio::spawn(async move {
            handle_connection(incoming, st.clone()).await;
            st.guard.close(ip);
            st.conns.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

async fn handle_connection(incoming: quinn::Incoming, state: Arc<State>) {
    let conn = match incoming.await {
        Ok(c) => c,
        Err(e) => {
            debug!("poignée de main QUIC échouée : {e}");
            return;
        }
    };
    let ip = conn.remote_address().ip();
    let Ok(permit) = state.handshakes.try_acquire() else {
        conn.close(VarInt::from_u32(3), b"serveur occupe");
        return;
    };
    let auth = tokio::time::timeout(Duration::from_secs(state.cfg.handshake_timeout_secs), authenticate(&conn, &state)).await;
    drop(permit);
    let session = match auth {
        Ok(Ok(s)) => Arc::new(s),
        Ok(Err(e)) => {
            let banned = state.guard.failure(ip);
            warn!(target: "audit", %ip, banned, "authentification refusée : {e:#}");
            conn.close(VarInt::from_u32(1), b"authentification refusee");
            return;
        }
        Err(_) => {
            state.guard.failure(ip);
            warn!(target: "audit", %ip, "délai d'authentification dépassé");
            conn.close(VarInt::from_u32(1), b"delai depasse");
            return;
        }
    };
    state.guard.success(ip);
    info!(target: "audit", user = %session.user, device = %session.device, %ip, "connecté");

    loop {
        match conn.accept_bi().await {
            Ok((send, recv)) => {
                let (st, se) = (state.clone(), session.clone());
                tokio::spawn(async move { handlers::handle_stream(send, recv, se, st).await });
            }
            Err(e) => {
                info!(target: "audit", user = %session.user, %ip, "déconnecté ({e})");
                break;
            }
        }
    }
}

/// Envoie un refus et attend qu'il soit livré (sinon la fermeture de la
/// connexion QUIC l'effacerait avant son arrivée).
async fn deny(send: &mut quinn::SendStream, reason: String) {
    if proto::write_msg(send, &Msg::Denied { reason }).await.is_ok() && send.finish().is_ok() {
        let _ = tokio::time::timeout(Duration::from_secs(2), send.stopped()).await;
    }
}

async fn authenticate(conn: &Connection, state: &State) -> Result<Session> {
    let (mut send, mut recv) = conn.accept_bi().await?;
    match proto::read_msg(&mut recv).await? {
        Msg::Hello { version, .. } if version == PROTOCOL_VERSION => {}
        Msg::Hello { version, .. } => {
            deny(&mut send, format!("version de protocole {version} non gérée")).await;
            bail!("version {version}");
        }
        _ => bail!("Hello attendu"),
    }
    let nonce: [u8; 32] = random_bytes();
    proto::write_msg(&mut send, &Msg::Challenge { nonce, server: state.cfg.server_name.clone() }).await?;
    let (public_key, signature, device, invite) = match proto::read_msg(&mut recv).await? {
        Msg::Auth { public_key, signature, device, invite } => (public_key, signature, device, invite),
        _ => bail!("Auth attendu"),
    };
    let pk: [u8; 32] = public_key.as_slice().try_into().context("clé publique invalide")?;
    let mut exporter = [0u8; 32];
    conn.export_keying_material(&mut exporter, EXPORTER_LABEL, b"")
        .map_err(|_| anyhow::anyhow!("exporter TLS indisponible"))?;
    if !crypto::verify(&pk, &crypto::auth_transcript(&exporter, &nonce, &pk), &signature) {
        deny(&mut send, "signature invalide".into()).await;
        bail!("signature invalide");
    }
    let device: String = device.chars().filter(|c| !c.is_control()).take(64).collect();

    let user = match invite {
        Some(token) if token.len() <= 64 => match state.users.redeem_invite(&token, &pk, &device) {
            Ok(u) => u,
            Err(reason) => {
                deny(&mut send, reason.clone()).await;
                bail!("{reason}");
            }
        },
        Some(_) => bail!("jeton d'invitation invalide"),
        None => match state.users.lookup_key(&pk) {
            Some(u) => u,
            None => {
                let reason = format!(
                    "clé d'appareil inconnue. Demandez une invitation, ou que l'administrateur exécute : \
                     ferrite-server user add <nom> --key {}",
                    crypto::public_key_to_string(&pk)
                );
                deny(&mut send, reason).await;
                bail!("clé inconnue {}", crypto::public_key_to_string(&pk));
            }
        },
    };
    let shares = state.visible_shares(&user);
    proto::write_msg(&mut send, &Msg::Welcome { user: user.name.clone(), shares }).await?;
    let _ = send.finish();
    Ok(Session { user: user.name, key: pk, device, ip: conn.remote_address().ip(), conn: conn.clone() })
}
