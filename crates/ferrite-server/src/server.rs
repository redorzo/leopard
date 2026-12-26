//! Démarrage, acceptation des connexions et authentification.

use crate::config::Config;
use crate::guard::Guard;
use crate::handlers;
use crate::users::{Access, UserView, UsersDb};
use crate::wire;
use anyhow::{Context, Result, bail};
use cap_std::ambient_authority;
use cap_std::fs::Dir;
use ferrite_net::crypto::{self, Fingerprint, random_bytes};
use ferrite_net::proto::{EXPORTER_LABEL, Msg, PROTOCOL_VERSION, ShareInfo};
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
    /// La RAM comme tampon : publication des fichiers remplacés sans attendre le disque.
    pub publisher: crate::tier::Publisher,
    /// Le SSD comme cache : découpages des gros fichiers (transfert différentiel).
    pub sigs: Arc<crate::sigcache::SigCache>,
    /// Relecture depuis le disque des fichiers reçus (erreurs de mémoire vive).
    pub verifier: crate::verify::Verifier,
    /// Opérations lourdes simultanées, tous clients confondus (`Busy` au-delà).
    pub heavy: Semaphore,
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

/// Poignées de main (QUIC + authentification) menées en même temps.
const MAX_HANDSHAKES: usize = 128;
/// Attente maximale d'une place de poignée de main avant refus.
const HANDSHAKE_QUEUE_WAIT: Duration = Duration::from_secs(2);
/// Le client doit envoyer son Hello dans ce délai une fois la connexion établie.
const HELLO_TIMEOUT: Duration = Duration::from_secs(3);
/// Taille maximale d'un message de la poignée de main (avant authentification).
const MAX_AUTH_MSG: usize = 16 * 1024;
/// Requêtes traitées en même temps par session ; les suivantes attendent.
/// Le client en envoie jusqu'à 128 + 8 (petits et gros fichiers) : sur une
/// liaison Internet de 20 ms, c'est ce qui permet de copier des milliers de
/// petits fichiers à la vitesse de la ligne. Le plafond global des opérations
/// lourdes (`handlers::MAX_HEAVY_OPS`) protège toujours le serveur.
pub const MAX_REQUESTS_PER_SESSION: usize = 160;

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

/// Secret local du point d'accès QUIC (voir `tls::server_endpoint`), créé au
/// premier lancement, lisible du seul serveur.
fn load_or_create_secret(dir: &Path) -> Result<[u8; 32]> {
    let path = dir.join("endpoint.key");
    if let Ok(bytes) = std::fs::read(&path)
        && let Ok(secret) = <[u8; 32]>::try_from(bytes.as_slice())
    {
        crypto::check_private_perms(&path)?;
        return Ok(secret);
    }
    let secret: [u8; 32] = crypto::random_bytes();
    std::fs::create_dir_all(dir)?;
    crypto::write_private(&path, &secret)?;
    Ok(secret)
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
    let endpoint = tls::server_endpoint(addr, tls::server_config(cert, key)?, &load_or_create_secret(data_dir)?)?;
    let local_addr = endpoint.local_addr()?;
    let thumbs = crate::media::Thumbs::new(data_dir.join("thumbs"), cfg.thumb_cache_mb.saturating_mul(1024 * 1024));
    // Aucune génération en cours au démarrage : le dossier de travail est vidé
    // avant d'accepter la moindre connexion.
    let _ = std::fs::remove_dir_all(thumbs.work_dir());
    // Publications interrompues (coupure de courant) : terminées avant la
    // moindre connexion, et avant le ménage des fichiers partiels.
    // Tampons calés sur la RAM réellement disponible, puis surveillance.
    if let Some((total, avail)) = crate::memguard::snapshot() {
        let buffer = crate::memguard::write_buffer(total);
        ferrite_net::pipe::limit_buffer(buffer);
        info!("mémoire : {} Mio ({} libres), tampon d'écriture {} Mio", total >> 20, avail >> 20, buffer >> 20);
    }
    crate::memguard::spawn_monitor();
    let publisher = crate::tier::Publisher::open(data_dir.join("pending")).context("journal des publications")?;
    let restored = publisher.recover(&shares);
    if restored > 0 {
        warn!("{restored} fichier(s) remis à leur version précédente après une interruption");
    }
    let mib = 1024 * 1024;
    let sigs = Arc::new(crate::sigcache::SigCache::new(
        data_dir.join("signatures"),
        cfg.signature_cache_mb.saturating_mul(mib),
        cfg.signature_precompute_mb.saturating_mul(mib),
    ));
    publisher.verify.store(cfg.verify_writes, std::sync::atomic::Ordering::Relaxed);
    let verifier = crate::verify::Verifier::new(cfg.verify_writes);
    let state = Arc::new(State {
        verifier,
        publisher,
        sigs,
        guard: Guard::new(cfg.max_auth_failures, cfg.ban_seconds, cfg.max_connections_per_ip),
        heavy: Semaphore::new(handlers::MAX_HEAVY_OPS),
        handshakes: Semaphore::new(MAX_HANDSHAKES),
        conns: AtomicUsize::new(0),
        media: Arc::new(crate::media::MediaCache::open(data_dir.join("media-index.bin"))),
        thumbs,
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
    // Cache des miniatures : purge au démarrage puis toutes les heures.
    let st = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            let s = st.clone();
            if let Ok(n @ 1..) = tokio::task::spawn_blocking(move || s.thumbs.purge(false)).await {
                info!("cache des miniatures : {n} fichier(s) supprimé(s)");
            }
        }
    });
    // Envois abandonnés : partiels de plus de 7 jours, au démarrage puis chaque jour.
    let st = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(86_400));
        loop {
            tick.tick().await;
            for sh in st.shares.values().filter(|s| !s.read_only) {
                let (dir, name) = (sh.dir.clone(), sh.name.clone());
                let n = tokio::task::spawn_blocking(move || crate::maintenance::cleanup_partials(&dir, crate::maintenance::PART_MAX_AGE))
                    .await
                    .unwrap_or(0);
                if n > 0 {
                    info!("partage « {name} » : {n} fichier(s) partiel(s) abandonné(s) supprimé(s)");
                }
            }
        }
    });

    // Index des médias et miniatures préparés en tâche de fond.
    if state.cfg.prepare_on_start {
        let st = state.clone();
        tokio::spawn(async move {
            let mut names: Vec<String> = st.shares.keys().cloned().collect();
            names.sort();
            for name in names {
                let (s, n2) = (st.clone(), name.clone());
                let t = std::time::Instant::now();
                match tokio::task::spawn_blocking(move || handlers::prepare_share(&s, &n2)).await {
                    Ok(Some(n)) => info!("partage « {name} » : {n} photos et vidéos indexées en {:.1} s", t.elapsed().as_secs_f64()),
                    _ => info!("partage « {name} » : indexation impossible"),
                }
            }
        });
    }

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
    let ip = incoming.remote_address().ip();
    // Plafond par préfixe (/64 et /48 en IPv6, /24 en IPv4) : quelques blocs
    // d'adresses ne suffisent pas à occuper toutes les places.
    let Some(slot) = state.guard.begin_handshake(ip) else {
        debug!(%ip, "trop de poignées de main en cours pour ce préfixe");
        incoming.refuse();
        return;
    };
    // Attente bornée d'une place, plutôt qu'un refus immédiat dès que c'est plein.
    let permit = match tokio::time::timeout(HANDSHAKE_QUEUE_WAIT, state.handshakes.acquire()).await {
        Ok(Ok(p)) => p,
        _ => {
            debug!(%ip, "serveur saturé de poignées de main");
            incoming.refuse();
            return;
        }
    };
    // Le délai couvre la poignée de main QUIC/TLS ET l'authentification.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(state.cfg.handshake_timeout_secs);
    let connecting = match incoming.accept() {
        Ok(c) => c,
        Err(e) => {
            debug!("connexion refusée : {e}");
            return;
        }
    };
    let conn = match tokio::time::timeout_at(deadline, connecting).await {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => {
            debug!("poignée de main QUIC échouée : {e}");
            return;
        }
        Err(_) => {
            debug!(%ip, "poignée de main QUIC trop lente");
            return;
        }
    };
    let auth = tokio::time::timeout_at(deadline, authenticate(&conn, &state)).await;
    drop(permit);
    drop(slot);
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
    // Avant l'authentification : un seul flux et une petite fenêtre. On les
    // relève maintenant que le client est connu.
    tls::raise_after_auth(&conn);
    info!(target: "audit", user = %session.user, device = %session.device, %ip, "connecté");

    // Nombre de requêtes simultanées borné par session : au-delà, les flux
    // attendent (côté QUIC) qu'une requête se termine.
    let requests = Arc::new(Semaphore::new(MAX_REQUESTS_PER_SESSION));
    loop {
        let permit = tokio::select! {
            p = requests.clone().acquire_owned() => match p {
                Ok(p) => p,
                Err(_) => break,
            },
            _ = conn.closed() => break,
        };
        match conn.accept_bi().await {
            Ok((send, recv)) => {
                let (st, se) = (state.clone(), session.clone());
                tokio::spawn(async move {
                    handlers::handle_stream(send, recv, se, st).await;
                    drop(permit);
                });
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
    if wire::write_msg(send, &Msg::Denied { reason }).await.is_ok() && send.finish().is_ok() {
        let _ = tokio::time::timeout(Duration::from_secs(2), send.stopped()).await;
    }
}

async fn authenticate(conn: &Connection, state: &Arc<State>) -> Result<Session> {
    // Hello exigé rapidement : une connexion muette libère vite sa place.
    let (mut send, mut recv, hello) = tokio::time::timeout(HELLO_TIMEOUT, async {
        let (send, mut recv) = conn.accept_bi().await?;
        let hello = wire::read_msg(&mut recv, MAX_AUTH_MSG).await?;
        anyhow::Ok((send, recv, hello))
    })
    .await
    .map_err(|_| anyhow::anyhow!("Hello non reçu à temps"))??;
    match hello {
        Msg::Hello { version, .. } if version == PROTOCOL_VERSION => {}
        Msg::Hello { version, .. } => {
            deny(&mut send, format!("version de protocole {version} non gérée")).await;
            bail!("version {version}");
        }
        _ => bail!("Hello attendu"),
    }
    let nonce: [u8; 32] = random_bytes();
    wire::write_msg(&mut send, &Msg::Challenge { nonce, server: state.cfg.server_name.clone() }).await?;
    let (public_key, signature, device, invite) = match wire::read_msg(&mut recv, MAX_AUTH_MSG).await? {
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
        Some(token) if token.len() <= 64 => {
            // Verrou de fichier et fsync : hors du runtime async.
            let (st, dev) = (state.clone(), device.clone());
            let res = tokio::task::spawn_blocking(move || st.users.redeem_invite(&token, &pk, &dev))
                .await
                .unwrap_or_else(|_| Err("erreur interne du serveur".into()));
            match res {
                Ok(u) => u,
                Err(reason) => {
                    deny(&mut send, reason.clone()).await;
                    bail!("{reason}");
                }
            }
        }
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
    wire::write_msg(&mut send, &Msg::Welcome { user: user.name.clone(), shares }).await?;
    let _ = send.finish();
    Ok(Session { user: user.name, key: pk, device, ip: conn.remote_address().ip(), conn: conn.clone() })
}
