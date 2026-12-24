//! Trames du protocole côté serveur, avec délai d'inactivité.
//!
//! Même format que `ferrite_net::proto` (`[longueur u32 BE][type u8][charge]`),
//! mais chaque lecture ou écriture réseau doit progresser en moins de
//! [`IDLE`] : un client qui cesse de lire ou d'écrire libère ses ressources
//! (threads bloquants, places de requête) au lieu de les garder indéfiniment.
//! Le délai porte sur l'absence de progrès, pas sur la durée d'une trame : une
//! liaison lente mais active n'est jamais coupée.

use anyhow::{Result, anyhow, bail};
use ferrite_net::proto::{self, MAX_FRAME, Msg, kind};
use quinn::{RecvStream, SendStream};
use std::time::Duration;
use tokio::time::timeout;

/// Délai maximal sans aucun progrès sur un flux.
pub const IDLE: Duration = Duration::from_secs(30);
/// Taille maximale d'une requête (chemins de 4 Kio au plus : largement suffisant).
pub const MAX_REQUEST: usize = 64 * 1024;
/// Le tampon de réception grandit au rythme des données réellement reçues :
/// annoncer une trame de 4 Mio sans l'envoyer ne fait rien allouer d'avance.
const READ_STEP: usize = 64 * 1024;

fn idle_err() -> anyhow::Error {
    anyhow!("délai d'inactivité dépassé")
}

async fn write_all(s: &mut SendStream, mut buf: &[u8]) -> Result<()> {
    while !buf.is_empty() {
        let n = timeout(IDLE, s.write(buf)).await.map_err(|_| idle_err())??;
        buf = &buf[n..];
    }
    Ok(())
}

pub async fn write_frame(s: &mut SendStream, k: u8, payload: &[u8]) -> Result<()> {
    if payload.len() > MAX_FRAME {
        bail!("trame trop grande");
    }
    let mut hdr = [0u8; 5];
    hdr[..4].copy_from_slice(&(payload.len() as u32).to_be_bytes());
    hdr[4] = k;
    write_all(s, &hdr).await?;
    write_all(s, payload).await
}

pub async fn write_msg(s: &mut SendStream, msg: &Msg) -> Result<()> {
    let buf = proto::encode(msg)?;
    write_frame(s, kind::MSG, &buf).await
}

/// Lit `buf.len()` octets. `Ok(false)` si le flux se termine proprement avant
/// le premier octet et que `eof_ok` est vrai.
async fn read_exact(r: &mut RecvStream, buf: &mut [u8], eof_ok: bool) -> Result<bool> {
    let mut got = 0;
    while got < buf.len() {
        match timeout(IDLE, r.read(&mut buf[got..])).await.map_err(|_| idle_err())?? {
            None if got == 0 && eof_ok => return Ok(false),
            None => bail!("flux tronqué"),
            Some(n) => got += n,
        }
    }
    Ok(true)
}

/// Lit une trame d'au plus `max` octets. Renvoie `None` si le flux s'est
/// terminé proprement entre deux trames, sinon le type ; la charge utile
/// occupe alors exactement `buf`.
pub async fn read_frame(r: &mut RecvStream, buf: &mut Vec<u8>, max: usize) -> Result<Option<u8>> {
    let mut hdr = [0u8; 5];
    if !read_exact(r, &mut hdr, true).await? {
        return Ok(None);
    }
    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
    if len > max.min(MAX_FRAME) {
        bail!("trame trop grande ({len} octets)");
    }
    buf.clear();
    while buf.len() < len {
        let start = buf.len();
        let step = (len - start).min(READ_STEP);
        buf.resize(start + step, 0);
        read_exact(r, &mut buf[start..], false).await?;
    }
    Ok(Some(hdr[4]))
}

/// Lit le prochain message de contrôle, d'au plus `max` octets.
pub async fn read_msg(r: &mut RecvStream, max: usize) -> Result<Msg> {
    let mut buf = Vec::new();
    match read_frame(r, &mut buf, max).await? {
        Some(kind::MSG) => proto::decode(&buf),
        Some(_) => bail!("message attendu, données reçues"),
        None => bail!("le pair a fermé le flux"),
    }
}
