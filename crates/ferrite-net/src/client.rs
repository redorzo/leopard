//! Client Ferrite.

use crate::crypto::{self, Fingerprint, Identity};
use crate::link::with_default_port;
use crate::delta::{self, Chunk};
use crate::pipe::{self, Basis, ReadItem};
use crate::proto::{self, CHUNK_SIZE, EXPORTER_LABEL, ErrorCode, MediaItem, Msg, PROTOCOL_VERSION, RemoteError, ShareInfo, WriteMode, kind};
use crate::tls;
use anyhow::{Context, Result, anyhow, bail};
use ferrite_core::{Entry, PART_SUFFIX, Progress, entry::{system_time_to_unix, unix_to_system_time}};
use quinn::{Connection, Endpoint};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("serveur inconnu (empreinte {0})")]
    UnknownServer(Fingerprint),
    #[error(
        "ALERTE SÉCURITÉ : l'empreinte du serveur a changé (attendue {expected}, reçue {got}). \
         Possible attaque de l'homme du milieu : connexion refusée."
    )]
    FingerprintMismatch { expected: Fingerprint, got: Fingerprint },
    #[error("accès refusé : {0}")]
    Denied(String),
    #[error("{0:#}")]
    Other(#[from] anyhow::Error),
}

/// Attente maximale d'une reconnexion pendant une action interactive
/// (navigation, renommage…). Une copie attend bien plus longtemps : voir
/// [`RECONNECT_WINDOW`].
const INTERACTIVE_RECONNECT: Duration = Duration::from_secs(15);

/// Attente maximale du retour d'un serveur pendant une copie : le temps qu'un
/// NAS redémarre (BIOS, disques, services), avec de la marge.
pub const RECONNECT_WINDOW: Duration = Duration::from_secs(15 * 60);

pub struct Client {
    /// Point d'accès et connexion QUIC courants : remplacés ensemble quand le
    /// serveur redémarre ou que le réseau coupe (voir [`Client::reconnect_after`]).
    endpoint: RwLock<Endpoint>,
    conn: RwLock<Connection>,
    /// De quoi se ré-authentifier seul : la clé d'appareil (jamais envoyée,
    /// seule une signature part) et le nom d'appareil.
    identity: Identity,
    device: String,
    /// Une seule reconnexion à la fois ; les autres tâches attendent son issue.
    redial: tokio::sync::Mutex<()>,
    /// Fermé volontairement : plus aucune reconnexion.
    shut: AtomicBool,
    reconnects: AtomicU64,
    /// Fichiers repris depuis zéro (partiel faux ou périmé).
    restarted: AtomicU64,
    pub user: String,
    pub shares: Vec<ShareInfo>,
    pub fingerprint: Fingerprint,
    pub addr: SocketAddr,
    pub host: String,
    /// Serveur sans transfert différentiel (version antérieure) : on n'essaie plus.
    delta_off: AtomicBool,
    /// Octets qui n'ont pas eu à voyager grâce au transfert différentiel.
    delta_saved: AtomicU64,
}

async fn resolve(host: &str) -> Result<SocketAddr> {
    let mut addrs: Vec<SocketAddr> = tokio::net::lookup_host(host)
        .await
        .with_context(|| format!("adresse introuvable : {host}"))?
        .collect();
    // IPv4 d'abord : plus souvent joignable derrière une box.
    addrs.sort_by_key(|a| a.is_ipv6());
    addrs.into_iter().next().ok_or_else(|| anyhow!("aucune adresse pour {host}"))
}

impl Client {
    /// Se connecte, vérifie l'empreinte du serveur, puis s'authentifie avec la
    /// clé d'appareil (ou utilise une invitation pour l'enregistrer).
    pub async fn connect(
        host: &str,
        expected: Option<Fingerprint>,
        identity: &Identity,
        invite: Option<&str>,
        device: &str,
    ) -> Result<Client, ConnectError> {
        let host = with_default_port(host);
        let addr = resolve(&host).await?;
        let endpoint = tls::client_endpoint(addr)?;
        let seen = Arc::new(Mutex::new(None));
        let cfg = tls::client_config(expected, seen.clone())?;
        let connecting = endpoint.connect_with(cfg, addr, "ferrite").map_err(anyhow::Error::from)?;
        let conn = match tokio::time::timeout(Duration::from_secs(10), connecting).await {
            Err(_) => return Err(anyhow!("délai dépassé en joignant {host} (pare-feu ? port UDP fermé ?)").into()),
            Ok(Err(e)) => {
                let got = *seen.lock().unwrap();
                return Err(match (expected, got) {
                    (None, Some(g)) => ConnectError::UnknownServer(g),
                    (Some(exp), Some(g)) if exp != g => ConnectError::FingerprintMismatch { expected: exp, got: g },
                    _ => anyhow!("connexion à {host} impossible : {e}").into(),
                });
            }
            Ok(Ok(c)) => c,
        };
        let fingerprint = seen.lock().unwrap().context("empreinte absente")?;
        let auth = tokio::time::timeout(Duration::from_secs(15), authenticate(&conn, identity, invite, device)).await;
        let (user, shares) = match auth {
            Err(_) => return Err(anyhow!("délai d'authentification dépassé").into()),
            Ok(r) => r?,
        };
        Ok(Client {
            endpoint: RwLock::new(endpoint),
            conn: RwLock::new(conn),
            identity: identity.clone(),
            device: device.to_string(),
            redial: tokio::sync::Mutex::new(()),
            shut: AtomicBool::new(false),
            reconnects: AtomicU64::new(0),
            restarted: AtomicU64::new(0),
            user,
            shares,
            fingerprint,
            addr,
            host,
            delta_off: AtomicBool::new(false),
            delta_saved: AtomicU64::new(0),
        })
    }

    /// Récupère l'empreinte d'un serveur sans s'authentifier (première connexion).
    pub async fn probe(host: &str) -> Result<Fingerprint> {
        let host = with_default_port(host);
        let addr = resolve(&host).await?;
        let endpoint = tls::client_endpoint(addr)?;
        let seen = Arc::new(Mutex::new(None));
        let cfg = tls::client_config(None, seen.clone())?;
        let connecting = endpoint.connect_with(cfg, addr, "ferrite")?;
        let _ = tokio::time::timeout(Duration::from_secs(10), connecting).await;
        endpoint.close(0u32.into(), b"");
        let fp = *seen.lock().unwrap();
        fp.ok_or_else(|| anyhow!("aucune réponse de {host} (pare-feu ? port UDP fermé ?)"))
    }

    fn conn(&self) -> Connection {
        self.conn.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn is_closed(&self) -> bool {
        self.conn().close_reason().is_some()
    }

    /// Identifiant de la connexion courante, à relever avant une opération :
    /// voir [`Client::connection_lost`].
    pub fn conn_id(&self) -> usize {
        self.conn().stable_id()
    }

    /// La connexion `id` est-elle perdue (fermée, ou déjà remplacée par une
    /// reconnexion) ? Une opération qui a échoué dans ce cas peut être rejouée.
    pub fn connection_lost(&self, id: usize) -> bool {
        let c = self.conn();
        c.stable_id() != id || c.close_reason().is_some()
    }

    /// Nombre de reconnexions automatiques depuis la connexion initiale.
    pub fn reconnects(&self) -> u64 {
        self.reconnects.load(Ordering::Relaxed)
    }

    /// Nombre de fichiers repartis de zéro faute de partiel réutilisable.
    pub fn restarted_files(&self) -> u64 {
        self.restarted.load(Ordering::Relaxed)
    }

    pub(crate) fn note_restart(&self) {
        self.restarted.fetch_add(1, Ordering::Relaxed);
    }

    pub fn rtt(&self) -> Duration {
        self.conn().rtt()
    }

    /// Statistiques QUIC de la connexion (paquets, octets, pertes, ACK…).
    pub fn stats(&self) -> quinn::ConnectionStats {
        self.conn().stats()
    }

    pub fn close(&self) {
        self.shut.store(true, Ordering::Relaxed);
        self.conn().close(0u32.into(), b"bye");
        self.endpoint.read().unwrap_or_else(|e| e.into_inner()).close(0u32.into(), b"bye");
    }

    /// Après la perte de la connexion `lost` (serveur redémarré, réseau coupé,
    /// Mac sorti de veille…), en rouvre une, en réessayant avec un délai
    /// croissant (0,5 s → 10 s) pendant au plus `window`.
    ///
    /// La nouvelle connexion exige la MÊME empreinte de serveur et se
    /// ré-authentifie avec la clé d'appareil : une reconnexion ne peut ni
    /// tomber sur un imposteur ni contourner les droits. Renvoie `true` si une
    /// connexion ouverte est disponible (rouverte ici ou par une autre tâche).
    pub async fn reconnect_after(&self, lost: usize, window: Duration, cancelled: &(dyn Fn() -> bool + Sync)) -> bool {
        let deadline = Instant::now() + window;
        let Ok(_guard) = tokio::time::timeout(window, self.redial.lock()).await else {
            return !self.connection_lost(lost) || !self.is_closed();
        };
        // Une autre tâche a peut-être déjà rouvert la connexion pendant l'attente.
        if !self.is_closed() {
            return true;
        }
        let mut delay = Duration::from_millis(500);
        loop {
            if cancelled() || self.shut.load(Ordering::Relaxed) {
                return false;
            }
            match self.dial().await {
                Ok((endpoint, conn)) => {
                    *self.conn.write().unwrap_or_else(|e| e.into_inner()) = conn;
                    let old = std::mem::replace(&mut *self.endpoint.write().unwrap_or_else(|e| e.into_inner()), endpoint);
                    old.close(0u32.into(), b"bye");
                    self.reconnects.fetch_add(1, Ordering::Relaxed);
                    return true;
                }
                // Ni l'attente ni l'insistance n'y changeront rien.
                Err(ConnectError::FingerprintMismatch { .. } | ConnectError::Denied(_)) => return false,
                Err(_) => {}
            }
            let wake = Instant::now() + delay;
            if wake >= deadline {
                return false;
            }
            while Instant::now() < wake {
                if cancelled() {
                    return false;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            delay = (delay * 2).min(Duration::from_secs(10));
        }
    }

    /// Ouvre une nouvelle connexion authentifiée vers le même serveur (adresse
    /// résolue à nouveau : une IP publique dynamique a pu changer).
    async fn dial(&self) -> Result<(Endpoint, Connection), ConnectError> {
        let addr = resolve(&self.host).await?;
        let endpoint = tls::client_endpoint(addr)?;
        let seen = Arc::new(Mutex::new(None));
        let cfg = tls::client_config(Some(self.fingerprint), seen.clone())?;
        let connecting = endpoint.connect_with(cfg, addr, "ferrite").map_err(anyhow::Error::from)?;
        let conn = match tokio::time::timeout(Duration::from_secs(10), connecting).await {
            Err(_) => return Err(anyhow!("délai dépassé en joignant {}", self.host).into()),
            Ok(Err(e)) => {
                let got = *seen.lock().unwrap();
                return Err(match got {
                    Some(got) if got != self.fingerprint => ConnectError::FingerprintMismatch { expected: self.fingerprint, got },
                    _ => anyhow!("connexion à {} impossible : {e}", self.host).into(),
                });
            }
            Ok(Ok(c)) => c,
        };
        match tokio::time::timeout(Duration::from_secs(15), authenticate(&conn, &self.identity, None, &self.device)).await {
            Err(_) => Err(anyhow!("délai d'authentification dépassé").into()),
            Ok(Err(e)) => Err(e),
            Ok(Ok(_)) => Ok((endpoint, conn)),
        }
    }

    /// Ouvre un flux de requête. Si la connexion est déjà perdue, la requête
    /// n'est pas encore partie : on peut sans risque se reconnecter et la
    /// passer sur la nouvelle connexion, même pour un renommage ou une
    /// suppression.
    async fn open(&self) -> Result<(quinn::SendStream, quinn::RecvStream)> {
        let c = self.conn();
        match c.open_bi().await {
            Ok(s) => Ok(s),
            Err(e) => {
                if self.reconnect_after(c.stable_id(), INTERACTIVE_RECONNECT, &|| false).await {
                    Ok(self.conn().open_bi().await?)
                } else {
                    Err(anyhow::Error::from(e).context("serveur injoignable"))
                }
            }
        }
    }

    async fn call(&self, req: &Msg) -> Result<Msg> {
        let (mut send, mut recv) = self.open().await?;
        proto::write_msg(&mut send, req).await?;
        send.finish()?;
        proto::check(proto::read_msg(&mut recv).await?)
    }

    async fn expect_ok(&self, req: &Msg) -> Result<()> {
        match self.call(req).await? {
            Msg::Ok => Ok(()),
            other => bail!("réponse inattendue : {other:?}"),
        }
    }

    async fn collect_entries(&self, req: &Msg) -> Result<Vec<Entry>> {
        let (mut send, mut recv) = self.open().await?;
        proto::write_msg(&mut send, req).await?;
        send.finish()?;
        let mut out = Vec::new();
        loop {
            match proto::check(proto::read_msg(&mut recv).await?)? {
                Msg::Entries { entries, done } => {
                    out.extend(entries);
                    if out.len() > MAX_LISTED {
                        bail!("réponse du serveur trop volumineuse (plus de {MAX_LISTED} éléments)");
                    }
                    if done {
                        return Ok(out);
                    }
                }
                other => bail!("réponse inattendue : {other:?}"),
            }
        }
    }

    pub async fn shares(&self) -> Result<Vec<ShareInfo>> {
        match self.call(&Msg::Shares).await? {
            Msg::ShareList(s) => Ok(s),
            other => bail!("réponse inattendue : {other:?}"),
        }
    }

    pub async fn list(&self, share: &str, path: &str) -> Result<Vec<Entry>> {
        self.collect_entries(&Msg::List { share: share.into(), path: path.into() }).await
    }

    /// Parcours récursif : noms relatifs à `path`, séparés par `/`.
    pub async fn walk(&self, share: &str, path: &str) -> Result<Vec<Entry>> {
        self.collect_entries(&Msg::Walk { share: share.into(), path: path.into() }).await
    }

    pub async fn stat(&self, share: &str, path: &str) -> Result<Entry> {
        match self.call(&Msg::Stat { share: share.into(), path: path.into() }).await? {
            Msg::StatResult(e) => Ok(e),
            other => bail!("réponse inattendue : {other:?}"),
        }
    }

    /// `Ok(None)` si le chemin n'existe pas.
    pub async fn try_stat(&self, share: &str, path: &str) -> Result<Option<Entry>> {
        match self.stat(share, path).await {
            Ok(e) => Ok(Some(e)),
            Err(e) if is_not_found(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Toutes les photos et vidéos sous `path` (récursif), avec métadonnées.
    pub async fn media(&self, share: &str, path: &str) -> Result<Vec<MediaItem>> {
        let (mut send, mut recv) = self.open().await?;
        proto::write_msg(&mut send, &Msg::Media { share: share.into(), path: path.into() }).await?;
        send.finish()?;
        let mut out = Vec::new();
        loop {
            match proto::check(proto::read_msg(&mut recv).await?)? {
                Msg::MediaEntries { items, done } => {
                    out.extend(items);
                    if out.len() > MAX_LISTED {
                        bail!("réponse du serveur trop volumineuse (plus de {MAX_LISTED} éléments)");
                    }
                    if done {
                        return Ok(out);
                    }
                }
                other => bail!("réponse inattendue : {other:?}"),
            }
        }
    }

    /// Miniature JPEG/PNG générée par le serveur. Renvoie `(type MIME, octets)`.
    pub async fn thumbnail(&self, share: &str, path: &str, max: u32) -> Result<(String, Vec<u8>)> {
        let (mut send, mut recv) = self.open().await?;
        proto::write_msg(&mut send, &Msg::Thumb { share: share.into(), path: path.into(), max }).await?;
        send.finish()?;
        let (mime, len) = match proto::check(proto::read_msg(&mut recv).await?)? {
            Msg::ThumbData { mime, len } => (mime, len),
            other => bail!("réponse inattendue : {other:?}"),
        };
        let mut buf = Vec::new();
        match proto::read_frame(&mut recv, &mut buf).await? {
            Some((kind::RAW, n)) if n as u64 == len => {
                buf.truncate(n);
                Ok((mime, buf))
            }
            _ => bail!("miniature invalide"),
        }
    }

    pub async fn mkdir(&self, share: &str, path: &str) -> Result<()> {
        self.expect_ok(&Msg::Mkdir { share: share.into(), path: path.into() }).await
    }

    pub async fn remove(&self, share: &str, path: &str) -> Result<()> {
        self.expect_ok(&Msg::Remove { share: share.into(), path: path.into() }).await
    }

    pub async fn rename(&self, share: &str, from: &str, to: &str) -> Result<()> {
        self.expect_ok(&Msg::Rename { share: share.into(), from: from.into(), to: to.into() }).await
    }

    /// Le transfert différentiel vaut-il d'être tenté avec ce serveur ?
    pub fn delta_enabled(&self) -> bool {
        !self.delta_off.load(Ordering::Relaxed)
    }

    /// Le serveur ne sait pas faire de différentiel (ou a échoué de façon
    /// inexpliquée) : envois complets désormais.
    pub fn disable_delta(&self) {
        self.delta_off.store(true, Ordering::Relaxed);
    }

    /// Octets épargnés au réseau par le transfert différentiel depuis la connexion.
    pub fn delta_saved(&self) -> u64 {
        self.delta_saved.load(Ordering::Relaxed)
    }

    /// Télécharge un fichier vers `dest` (écrit dans un `.nom.ferrite-part`
    /// caché, vérifié en BLAKE3, puis renommé de façon atomique).
    ///
    /// `basis` : version locale existante du fichier et taille du fichier
    /// distant ; seules les parties qui diffèrent voyagent (transfert
    /// différentiel, sans reprise). Le découpage suit la taille distante,
    /// comme celui que le serveur garde en cache.
    #[allow(clippy::too_many_arguments)]
    pub async fn download_file(
        &self,
        share: &str,
        remote: &str,
        dest: &Path,
        compress: bool,
        resume: bool,
        progress: &Arc<Progress>,
        basis: Option<(&Path, u64)>,
    ) -> Result<()> {
        // Tout ce que cette tentative ajoute à la progression (partiel repris
        // compris) : retiré si elle échoue. La tentative suivante (reprise
        // après une coupure, envoi complet après un différentiel raté) recompte
        // elle-même le partiel : rien n'est compté deux fois.
        let tally = Arc::new(AtomicU64::new(0));
        let res = self.download_inner(share, remote, dest, compress, resume, progress, basis, &tally).await;
        if res.is_err() {
            progress.sub_bytes(tally.load(Ordering::Relaxed));
        }
        res
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_inner(
        &self,
        share: &str,
        remote: &str,
        dest: &Path,
        compress: bool,
        resume: bool,
        progress: &Arc<Progress>,
        basis: Option<(&Path, u64)>,
        tally: &pipe::Tally,
    ) -> Result<()> {
        let part = part_path(dest);
        // Différentiel : découpage de la version locale (disque local, rapide).
        let delta = match basis {
            Some((b, remote_size)) => {
                let b = b.to_path_buf();
                let (file, avg, chunks) = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
                    let f = std::fs::File::open(&b)?;
                    let avg = delta::average_for(remote_size);
                    let chunks = delta::signature(&f, avg)?;
                    Ok((f, avg, chunks))
                })
                .await??;
                Some((file, avg, chunks))
            }
            None => None,
        };
        let resume = resume && delta.is_none();
        let want_offset = if resume { std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0) } else { 0 };
        let (mut send, mut recv) = self.open().await?;
        match &delta {
            Some((_, avg, chunks)) => {
                let msg = Msg::ReadDelta { share: share.into(), path: remote.into(), compress, avg: *avg, count: chunks.len() as u32 };
                proto::write_msg(&mut send, &msg).await?;
                proto::write_frame(&mut send, kind::RAW, &delta::encode_hashes(chunks)).await?;
            }
            None => {
                proto::write_msg(&mut send, &Msg::Read { share: share.into(), path: remote.into(), offset: want_offset, compress }).await?;
            }
        }
        send.finish()?;
        let (size, mtime, offset, exec) = match proto::check(proto::read_msg(&mut recv).await?)? {
            Msg::ReadStart { size, mtime, offset, exec } => (size, mtime, offset, exec),
            other => bail!("réponse inattendue : {other:?}"),
        };
        if offset > size || offset > want_offset {
            bail!("reprise incohérente");
        }

        let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&part)?;
        // Sans reprise prévue, le partiel disparaît sur tout échec (erreur,
        // annulation, futur abandonné) : pas de fichier caché de 50 Go oublié.
        let mut guard = PartGuard { path: part.clone(), armed: !resume };
        // Tronquer seulement si nécessaire : sous Linux, ext4 force l'écriture
        // sur disque à la fermeture de tout fichier tronqué à 0 puis réécrit
        // (`auto_da_alloc`), soit ~15 ms par petit fichier.
        if file.metadata()?.len() != offset {
            file.set_len(offset)?;
        }
        progress.add_bytes(offset);
        tally.fetch_add(offset, Ordering::Relaxed);
        let basis = delta.map(|(file, _, chunks)| Basis { file, chunks: chunks.iter().map(|c| (c.offset, c.len)).collect() });
        let (tx, writer) = pipe::spawn_writer_counted(file, offset, Some(size - offset), Some(progress.clone()), basis, Some(tally.clone()));

        let mut cancel = Canceller::new(progress);
        let mut frames = proto::FrameReader::new(None);
        let mut buf = Vec::with_capacity(CHUNK_SIZE + 64);
        let outcome: Result<([u8; 32], u64)> = async {
            loop {
                match cancel.run(frames.read_frame(&mut recv, &mut buf, proto::MAX_FRAME)).await? {
                    None => bail!("flux terminé prématurément"),
                    Some(kind::MSG) => match proto::check(proto::decode(&buf)?)? {
                        Msg::ReadDone { hash, bytes } => return Ok((hash, bytes)),
                        other => bail!("réponse inattendue : {other:?}"),
                    },
                    Some(k) => {
                        let data = std::mem::replace(&mut buf, Vec::with_capacity(CHUNK_SIZE + 64));
                        cancel
                            .run(async { tx.send((k, data)).await.map_err(|_| anyhow!("écriture locale interrompue")) })
                            .await?;
                    }
                }
            }
        }
        .await;
        if outcome.is_err() {
            let _ = recv.stop(0u32.into());
        }
        drop(tx);
        let written = writer.await?;

        let (hash, bytes) = match outcome {
            Ok(v) => v,
            Err(e) => {
                // Une erreur d'écriture locale est plus parlante que « flux interrompu ».
                if let Err(we) = written {
                    return Err(anyhow!(we).context(format!("écriture de {}", dest.display())));
                }
                return Err(e);
            }
        };
        let w = written.with_context(|| format!("écriture de {}", dest.display()))?;
        if w.hash != hash || w.bytes != bytes || offset + bytes != size {
            // Contenu faux : inutile de le garder pour une reprise. Les octets
            // comptés sont retirés par l'appelant : il peut relancer depuis zéro.
            guard.armed = true;
            return Err(RemoteError { code: ErrorCode::Integrity, message: "somme de contrôle BLAKE3 invalide".into() }.into());
        }
        if exec {
            let _ = pipe::add_exec(&w.file);
        }
        if let Some(m) = mtime {
            let _ = w.file.set_modified(unix_to_system_time(m));
        }
        let copied = w.copied;
        drop(w);
        std::fs::rename(&part, dest).with_context(|| format!("renommage vers {}", dest.display()))?;
        guard.armed = false;
        self.delta_saved.fetch_add(copied, Ordering::Relaxed);
        Ok(())
    }

    /// Empreintes des morceaux d'un fichier du serveur (version de base d'un
    /// envoi différentiel) et la taille moyenne de morceau choisie.
    async fn signature(&self, share: &str, path: &str) -> Result<(u32, Vec<Chunk>)> {
        let (mut send, mut recv) = self.open().await?;
        proto::write_msg(&mut send, &Msg::Signature { share: share.into(), path: path.into() }).await?;
        send.finish()?;
        let (avg, count) = match proto::check(proto::read_msg(&mut recv).await?)? {
            Msg::SignatureResult { avg, count } => (avg, count as usize),
            other => bail!("réponse inattendue : {other:?}"),
        };
        let mut frames = proto::FrameReader::new(None);
        let (mut lengths, mut hashes) = (Vec::new(), Vec::new());
        for buf in [&mut lengths, &mut hashes] {
            if frames.read_frame(&mut recv, buf, proto::MAX_FRAME).await? != Some(kind::RAW) {
                bail!("signature attendue");
            }
        }
        Ok((avg, delta::decode_signature(&lengths, &hashes, count)?))
    }

    /// Envoie un fichier local. Le serveur écrit dans un fichier partiel, vérifie
    /// le BLAKE3 du fichier complet puis renomme de façon atomique.
    ///
    /// `basis` : fichier existant du partage dont le nouveau diffère peu ;
    /// seules les parties modifiées voyagent (transfert différentiel).
    #[allow(clippy::too_many_arguments)]
    pub async fn upload_file(
        &self,
        local: &Path,
        share: &str,
        remote: &str,
        mode: WriteMode,
        compress: bool,
        resume: bool,
        progress: &Arc<Progress>,
        basis: Option<&str>,
    ) -> Result<()> {
        let file = std::fs::File::open(local).with_context(|| format!("ouverture de {}", local.display()))?;
        let md = file.metadata()?;
        let size = md.len();
        let mtime = md.modified().ok().map(system_time_to_unix);
        let exec = pipe::is_exec(&md);
        // Différentiel : empreintes de la version du serveur d'abord.
        let delta = match basis {
            Some(b) => Some((b, self.signature(share, b).await?)),
            None => None,
        };
        let resume = resume && delta.is_none();
        let (mut send, mut recv) = self.open().await?;
        match &delta {
            Some((b, (_, chunks))) => {
                let msg = Msg::WriteDelta { share: share.into(), path: remote.into(), size, mtime, mode, exec, basis: (*b).into(), count: chunks.len() as u32 };
                proto::write_msg(&mut send, &msg).await?;
                proto::write_frame(&mut send, kind::RAW, &delta::encode_lengths(chunks)).await?;
            }
            None => {
                proto::write_msg(&mut send, &Msg::Write { share: share.into(), path: remote.into(), size, mtime, resume, mode, exec }).await?;
            }
        }
        // Sans reprise, le serveur commence forcément à 0 : les données partent
        // tout de suite, sans attendre `WriteReady` (un aller-retour réseau de
        // gagné par fichier — décisif pour des milliers de petits fichiers sur
        // Internet). Le serveur les trouve dans le flux une fois prêt ; s'il
        // refuse, il ferme le flux et sa réponse d'erreur est lue plus bas.
        let eager = !resume && delta.is_none();
        let offset = if eager {
            0
        } else {
            match proto::check(proto::read_msg(&mut recv).await?)? {
                Msg::WriteReady { offset } if offset <= size => offset,
                other => bail!("réponse inattendue : {other:?}"),
            }
        };
        progress.add_bytes(offset);
        let mut counted = offset;
        let mut saved = 0u64;
        let mut rx = match delta {
            Some((_, (avg, chunks))) => {
                let mut have = std::collections::HashMap::with_capacity(chunks.len());
                for (i, c) in chunks.iter().enumerate() {
                    have.entry(c.hash).or_insert(i as u32);
                }
                delta::spawn_delta_reader(file, avg, have, compress, None)
            }
            None => pipe::spawn_reader(file, offset, Some(size - offset), compress),
        };

        let mut cancel = Canceller::new(progress);
        let sent: Result<()> = async {
            loop {
                match cancel.run(async { Ok(rx.recv().await) }).await? {
                    Some(Ok(ReadItem::Chunk { kind: k, data, raw_len })) => {
                        cancel.run(proto::write_frame(&mut send, k, &data)).await?;
                        progress.add_bytes(raw_len as u64);
                        counted += raw_len as u64;
                        if k == kind::COPY {
                            saved += raw_len as u64;
                        }
                    }
                    Some(Ok(ReadItem::End { hash, bytes })) => {
                        cancel.run(proto::write_msg(&mut send, &Msg::WriteDone { hash, bytes })).await?;
                        send.finish()?;
                        return Ok(());
                    }
                    Some(Err(e)) => return Err(anyhow!(e).context(format!("lecture de {}", local.display()))),
                    None => bail!("lecture interrompue"),
                }
            }
        }
        .await;
        if sent.is_err() {
            let _ = send.reset(0u32.into());
        }

        // Réponse(s) du serveur : `WriteReady` d'abord en envoi direct, puis `Ok`
        // ou une erreur (qui explique souvent un échec d'envoi).
        let replies = async {
            if eager {
                match proto::read_msg(&mut recv).await? {
                    Msg::WriteReady { offset: 0 } => {}
                    Msg::Error { code, message } => return Ok(Msg::Error { code, message }),
                    other => bail!("réponse inattendue : {other:?}"),
                }
            }
            proto::read_msg(&mut recv).await
        };
        let reply = cancel
            .run(async {
                Ok(if sent.is_ok() {
                    // Pas de délai tant que des données attendent d'être acquittées (le
                    // tampon d'envoi peut contenir des dizaines de Mo sur une liaison
                    // lente ; un serveur disparu est détecté par le délai d'inactivité
                    // QUIC), puis 120 s pour finir d'écrire et vérifier.
                    let mut replies = std::pin::pin!(replies);
                    tokio::select! {
                        r = &mut replies => Ok(r),
                        _ = send.stopped() => tokio::time::timeout(Duration::from_secs(120), &mut replies).await,
                    }
                } else {
                    tokio::time::timeout(Duration::from_secs(2), replies).await
                })
            })
            .await;
        let result = match (sent, reply) {
            (_, Ok(Ok(Ok(Msg::Error { code, message })))) => Err(RemoteError { code, message }.into()),
            (Ok(()), Ok(Ok(Ok(Msg::Ok)))) => Ok(()),
            (Ok(()), Ok(Ok(Ok(other)))) => Err(anyhow!("réponse inattendue : {other:?}")),
            (Ok(()), Ok(Ok(Err(e)))) => Err(e),
            (Ok(()), Ok(Err(_))) => Err(anyhow!("le serveur n'a pas confirmé l'écriture")),
            (_, Err(e)) => Err(e),
            (Err(e), _) => Err(e),
        };
        if result.is_err() {
            // Fichier non écrit : ses octets ne comptent pas (une relance les recomptera).
            progress.sub_bytes(counted);
        } else {
            self.delta_saved.fetch_add(saved, Ordering::Relaxed);
        }
        result
    }
}

async fn authenticate(
    conn: &Connection,
    identity: &Identity,
    invite: Option<&str>,
    device: &str,
) -> Result<(String, Vec<ShareInfo>), ConnectError> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(anyhow::Error::from)?;
    proto::write_msg(&mut send, &Msg::Hello { version: PROTOCOL_VERSION, client: format!("ferrite/{}", env!("CARGO_PKG_VERSION")) })
        .await?;
    let nonce = match proto::read_msg(&mut recv).await? {
        Msg::Challenge { nonce, .. } => nonce,
        Msg::Denied { reason } => return Err(ConnectError::Denied(reason)),
        other => return Err(anyhow!("réponse inattendue : {other:?}").into()),
    };
    let mut exporter = [0u8; 32];
    conn.export_keying_material(&mut exporter, EXPORTER_LABEL, b"")
        .map_err(|_| anyhow!("exporter TLS indisponible"))?;
    let pk = identity.public_key();
    let signature = identity.sign(&crypto::auth_transcript(&exporter, &nonce, &pk));
    proto::write_msg(
        &mut send,
        &Msg::Auth { public_key: pk.to_vec(), signature, device: device.into(), invite: invite.map(str::to_string) },
    )
    .await?;
    let res = match proto::read_msg(&mut recv).await? {
        Msg::Welcome { user, shares } => Ok((user, shares)),
        Msg::Denied { reason } => Err(ConnectError::Denied(reason)),
        other => Err(anyhow!("réponse inattendue : {other:?}").into()),
    };
    let _ = send.finish();
    res
}

/// Nombre maximal d'éléments accepté dans une liste envoyée par le serveur
/// (un serveur malveillant ne doit pas pouvoir épuiser la mémoire du client).
const MAX_LISTED: usize = 5_000_000;

/// Attend un futur, mais rend la main dès que l'utilisateur annule (vérifié
/// toutes les 100 ms) : une lecture ou une écriture réseau bloquée ne retient
/// plus l'annulation pendant des minutes.
struct Canceller<'a> {
    progress: &'a Progress,
    tick: tokio::time::Interval,
}

impl<'a> Canceller<'a> {
    fn new(progress: &'a Progress) -> Self {
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        Canceller { progress, tick }
    }

    async fn run<T>(&mut self, fut: impl Future<Output = Result<T>>) -> Result<T> {
        if self.progress.is_cancelled() {
            bail!("annulé");
        }
        tokio::pin!(fut);
        loop {
            tokio::select! {
                biased;
                r = &mut fut => return r,
                _ = self.tick.tick() => {
                    if self.progress.is_cancelled() {
                        bail!("annulé");
                    }
                }
            }
        }
    }
}

/// Supprime le fichier partiel à la sortie tant qu'il est « armé ».
struct PartGuard {
    path: PathBuf,
    armed: bool,
}

impl Drop for PartGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Chemin du fichier partiel caché : `dossier/.nom.ferrite-part`. Si ce nom
/// dépasse la limite des systèmes de fichiers (255 octets), un condensé du nom
/// le remplace : il reste déterministe, donc la reprise fonctionne toujours.
/// Même règle côté client et côté serveur.
pub fn part_path(dest: &Path) -> PathBuf {
    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let part = format!(".{name}{PART_SUFFIX}");
    if part.len() <= crate::paths::MAX_NAME_LEN {
        return dest.with_file_name(part);
    }
    let digest = blake3::hash(name.as_bytes()).to_hex();
    dest.with_file_name(format!(".{}{PART_SUFFIX}", &digest[..32]))
}

pub fn is_not_found(e: &anyhow::Error) -> bool {
    e.downcast_ref::<RemoteError>().is_some_and(|r| r.code == ErrorCode::NotFound)
}
