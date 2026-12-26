//! Format du protocole.
//!
//! Chaque requête ouvre un flux QUIC bidirectionnel dédié. Sur un flux, on
//! échange des trames : `[longueur u32 BE][type u8][charge utile]`.
//! - type 0 : message de contrôle sérialisé (postcard, borné) ;
//! - type 1 : bloc de données brut ;
//! - type 2 : bloc de données compressé zstd (taille décompressée bornée).

use anyhow::{Result, anyhow, bail};
use bytes::Bytes;
use std::collections::VecDeque;
use std::time::Duration;
use ferrite_core::Entry;
use quinn::{RecvStream, SendStream};
use serde::{Deserialize, Serialize};

/// v2 : droit d'exécution transmis (`Write.exec`, `ReadStart.exec`).
pub const PROTOCOL_VERSION: u32 = 2;
pub const ALPN: &[u8] = b"ferrite/1";
pub const DEFAULT_PORT: u16 = 7744;
/// Taille d'un bloc de données (avant compression).
pub const CHUNK_SIZE: usize = 1024 * 1024;
/// Taille maximale d'une trame : rien de plus gros n'est jamais alloué.
pub const MAX_FRAME: usize = 4 * 1024 * 1024;
/// Entrées par trame lors d'un listing.
pub const LIST_BATCH: usize = 2048;
/// Étiquette de l'exporter TLS utilisé pour lier l'authentification au canal.
pub const EXPORTER_LABEL: &[u8] = b"EXPORTER-ferrite-auth-v1";

pub mod kind {
    pub const MSG: u8 = 0;
    pub const RAW: u8 = 1;
    pub const ZSTD: u8 = 2;
    /// Transfert différentiel : numéros (u32 LE) de morceaux de la version de
    /// base du destinataire, à recopier tels quels.
    pub const COPY: u8 = 3;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareInfo {
    pub name: String,
    pub writable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorCode {
    NotFound,
    PermissionDenied,
    AlreadyExists,
    InvalidPath,
    Io,
    BadRequest,
    Integrity,
    Unsupported,
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WriteMode {
    /// Échoue si la destination existe.
    CreateNew,
    /// Remplace la destination de façon atomique.
    Replace,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Msg {
    // --- Poignée de main (premier flux) ---
    Hello { version: u32, client: String },
    Challenge { nonce: [u8; 32], server: String },
    Auth { public_key: Vec<u8>, signature: Vec<u8>, device: String, invite: Option<String> },
    Welcome { user: String, shares: Vec<ShareInfo> },
    Denied { reason: String },

    // --- Requêtes ---
    Shares,
    List { share: String, path: String },
    Stat { share: String, path: String },
    Walk { share: String, path: String },
    Read { share: String, path: String, offset: u64, compress: bool },
    /// `exec` : le fichier est exécutable (script, binaire) ; le serveur
    /// ajoute le droit d'exécution là où la lecture est permise.
    Write { share: String, path: String, size: u64, mtime: Option<i64>, resume: bool, mode: WriteMode, exec: bool },
    WriteDone { hash: [u8; 32], bytes: u64 },
    Mkdir { share: String, path: String },
    Remove { share: String, path: String },
    Rename { share: String, from: String, to: String },

    // --- Réponses ---
    ShareList(Vec<ShareInfo>),
    Entries { entries: Vec<Entry>, done: bool },
    StatResult(Entry),
    /// `offset` : position réelle de départ (0 si la reprise demandée était invalide).
    ReadStart { size: u64, mtime: Option<i64>, offset: u64, exec: bool },
    ReadDone { hash: [u8; 32], bytes: u64 },
    WriteReady { offset: u64 },
    Ok,
    Error { code: ErrorCode, message: String },

    // --- Photos & vidéos (ajoutés en fin d'énumération : compatibilité) ---
    /// Parcours récursif ne renvoyant que les médias, avec date de prise de vue.
    Media { share: String, path: String },
    MediaEntries { items: Vec<MediaItem>, done: bool },
    /// Miniature générée (et mise en cache) par le serveur ; `max` = plus grand côté en pixels.
    Thumb { share: String, path: String, max: u32 },
    /// Suivi d'une trame de données brute contenant l'image.
    ThumbData { mime: String, len: u64 },

    // --- Transfert différentiel (voir `delta`) ---
    /// Découpage par le contenu d'un fichier du serveur (sa version de base
    /// pour un envoi différentiel).
    Signature { share: String, path: String },
    /// Suivi de deux trames brutes : `count` longueurs (u32 LE), puis `count` empreintes (16 octets).
    SignatureResult { avg: u32, count: u32 },
    /// Lecture différentielle : suivie d'une trame brute de `count` empreintes
    /// (16 octets) des morceaux que le client possède déjà, découpés avec `avg`.
    /// Réponse : comme `Read`, avec des blocs `kind::COPY`.
    ReadDelta { share: String, path: String, compress: bool, avg: u32, count: u32 },
    /// Écriture différentielle à partir de `basis` (fichier du même partage) :
    /// suivie d'une trame brute de `count` longueurs (u32 LE) de ses morceaux,
    /// tels que les a renvoyés `Signature`. Ensuite : comme `Write`.
    WriteDelta { share: String, path: String, size: u64, mtime: Option<i64>, mode: WriteMode, exec: bool, basis: String, count: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    Photo,
    Video,
}

/// Une photo ou une vidéo d'un partage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaItem {
    /// Chemin relatif au dossier demandé, séparé par `/`.
    pub path: String,
    pub kind: MediaKind,
    pub size: u64,
    pub mtime: Option<i64>,
    /// Date de prise de vue (EXIF / en-tête vidéo), heure locale de l'appareil
    /// exprimée en secondes « Unix naïves ».
    pub taken: Option<i64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

impl Msg {
    pub fn error(code: ErrorCode, message: impl Into<String>) -> Self {
        Msg::Error { code, message: message.into() }
    }
}

/// Erreur renvoyée par le serveur.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct RemoteError {
    pub code: ErrorCode,
    pub message: String,
}

/// Transforme une réponse `Error` en erreur Rust.
pub fn check(msg: Msg) -> Result<Msg> {
    match msg {
        Msg::Error { code, message } => Err(RemoteError { code, message }.into()),
        other => Ok(other),
    }
}

pub fn encode(msg: &Msg) -> Result<Vec<u8>> {
    Ok(postcard::to_allocvec(msg)?)
}

pub fn decode(buf: &[u8]) -> Result<Msg> {
    Ok(postcard::from_bytes(buf)?)
}

pub async fn write_frame(s: &mut SendStream, kind: u8, payload: &[u8]) -> Result<()> {
    if payload.len() > MAX_FRAME {
        bail!("trame trop grande");
    }
    let mut hdr = [0u8; 5];
    hdr[..4].copy_from_slice(&(payload.len() as u32).to_be_bytes());
    hdr[4] = kind;
    s.write_all(&hdr).await?;
    s.write_all(payload).await?;
    Ok(())
}

pub async fn write_msg(s: &mut SendStream, msg: &Msg) -> Result<()> {
    let buf = encode(msg)?;
    write_frame(s, kind::MSG, &buf).await
}

/// Lit une trame dans `buf`. Renvoie `None` si le flux s'est terminé proprement
/// entre deux trames, sinon `(type, longueur)` ; les données sont dans `buf[..longueur]`.
pub async fn read_frame(r: &mut RecvStream, buf: &mut Vec<u8>) -> Result<Option<(u8, usize)>> {
    let mut hdr = [0u8; 5];
    let mut got = 0;
    while got < hdr.len() {
        match r.read(&mut hdr[got..]).await? {
            None if got == 0 => return Ok(None),
            None => bail!("flux tronqué"),
            Some(n) => got += n,
        }
    }
    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
    if len > MAX_FRAME {
        bail!("trame trop grande ({len} octets)");
    }
    if buf.len() < len {
        buf.resize(len, 0);
    }
    r.read_exact(&mut buf[..len]).await?;
    Ok(Some((hdr[4], len)))
}

/// Lecteur de trames rapide, pour les boucles de transfert.
///
/// `RecvStream::read` verrouille la connexion QUIC à chaque appel, soit en
/// pratique une fois par paquet (~1,4 Ko) : pour 1 Go, ~750 000 prises de verrou
/// en concurrence avec la tâche qui déchiffre les paquets entrants, et le
/// récepteur devient le goulot (l'émetteur se retrouve bloqué par le contrôle de
/// flux). `read_chunks` récupère jusqu'à 32 morceaux d'un coup sous un seul
/// verrou, sans copie intermédiaire.
///
/// `idle` (côté serveur) : délai maximal sans aucune donnée reçue. Le tampon
/// grandit au rythme des données réellement reçues : annoncer une trame de
/// 4 Mio sans l'envoyer ne fait rien allouer d'avance.
pub struct FrameReader {
    pending: VecDeque<Bytes>,
    idle: Option<Duration>,
}

impl FrameReader {
    pub fn new(idle: Option<Duration>) -> Self {
        FrameReader { pending: VecDeque::new(), idle }
    }

    /// Récupère de nouveaux morceaux ; `false` en fin de flux.
    async fn fill(&mut self, r: &mut RecvStream) -> Result<bool> {
        let mut bufs: [Bytes; 32] = std::array::from_fn(|_| Bytes::new());
        let read = r.read_chunks(&mut bufs);
        let got = match self.idle {
            Some(d) => tokio::time::timeout(d, read).await.map_err(|_| anyhow!("délai d'inactivité dépassé"))??,
            None => read.await?,
        };
        match got {
            Some(n) => {
                self.pending.extend(bufs.into_iter().take(n));
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Ajoute exactement `len` octets du flux à `out`. `Ok(false)` si le flux se
    /// termine avant le premier octet et que `eof_ok` est vrai.
    async fn take(&mut self, r: &mut RecvStream, out: &mut Vec<u8>, len: usize, eof_ok: bool) -> Result<bool> {
        let mut left = len;
        while left > 0 {
            let Some(front) = self.pending.front_mut() else {
                if !self.fill(r).await? {
                    if eof_ok && left == len {
                        return Ok(false);
                    }
                    bail!("flux tronqué");
                }
                continue;
            };
            let n = front.len().min(left);
            out.extend_from_slice(&front[..n]);
            if n == front.len() {
                self.pending.pop_front();
            } else {
                let _ = front.split_to(n);
            }
            left -= n;
        }
        Ok(true)
    }

    /// Lit une trame d'au plus `max` octets : `None` si le flux s'est terminé
    /// proprement entre deux trames, sinon son type ; la charge occupe alors
    /// exactement `buf`.
    pub async fn read_frame(&mut self, r: &mut RecvStream, buf: &mut Vec<u8>, max: usize) -> Result<Option<u8>> {
        let mut hdr = Vec::with_capacity(5);
        if !self.take(r, &mut hdr, 5, true).await? {
            return Ok(None);
        }
        let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
        if len > max.min(MAX_FRAME) {
            bail!("trame trop grande ({len} octets)");
        }
        buf.clear();
        self.take(r, buf, len, false).await?;
        Ok(Some(hdr[4]))
    }
}

/// Lit le prochain message de contrôle (erreur si fin de flux ou données).
pub async fn read_msg(r: &mut RecvStream) -> Result<Msg> {
    let mut buf = Vec::new();
    match read_frame(r, &mut buf).await? {
        Some((kind::MSG, len)) => decode(&buf[..len]),
        Some(_) => bail!("message attendu, données reçues"),
        None => bail!("le pair a fermé le flux"),
    }
}
