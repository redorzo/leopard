//! Liens `ferrite://hôte:port/partage/chemin?fp=…&invite=…`.

use crate::crypto::Fingerprint;
use crate::proto::DEFAULT_PORT;
use anyhow::{Result, bail};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// `hôte:port` (IPv6 entre crochets).
    pub host: String,
    pub fingerprint: Option<Fingerprint>,
    pub invite: Option<String>,
    pub share: Option<String>,
    pub path: String,
}

impl Link {
    /// Accepte `ferrite://…` ou simplement `hôte[:port]`.
    ///
    /// Le partage, le chemin et les valeurs sont décodés (`%20` → espace). Le
    /// parsing est volontairement strict : un `#` ou un paramètre inconnu est
    /// refusé plutôt qu'ignoré, sinon `ferrite://nas/docs/projet#2` (ou
    /// `…/quoi?.txt`) viserait en silence `docs/projet` — grave pour un `rm`.
    /// Un `#` ou un `?` littéral dans un nom s'écrit `%23` / `%3F`.
    pub fn parse(s: &str) -> Result<Self> {
        let s = s.trim();
        let rest = match s.get(..SCHEME.len()) {
            Some(p) if p.eq_ignore_ascii_case(SCHEME) => &s[SCHEME.len()..],
            _ => s,
        };
        if rest.contains('#') {
            bail!("caractère « # » inattendu dans le lien (écrivez %23 pour un # dans un nom)");
        }
        let (main, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (host, path) = match main.find('/') {
            Some(i) => (&main[..i], &main[i + 1..]),
            None => (main, ""),
        };
        if host.is_empty() {
            bail!("adresse du serveur manquante");
        }
        if host.chars().any(|c| c.is_whitespace() || c == '@' || c == '%') {
            bail!("adresse invalide");
        }
        let mut link = Link { host: with_default_port(host), fingerprint: None, invite: None, share: None, path: String::new() };
        let mut parts = path.splitn(2, '/');
        if let Some(share) = parts.next().filter(|s| !s.is_empty()) {
            link.share = Some(percent_decode(share)?);
        }
        link.path = percent_decode(parts.next().unwrap_or(""))?.trim_matches('/').to_string();
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let v = percent_decode(v)?;
            match k {
                "fp" => link.fingerprint = Some(v.parse()?),
                "invite" => link.invite = Some(v),
                _ => bail!("paramètre inconnu « {k} » dans le lien (écrivez %3F pour un ? dans un nom)"),
            }
        }
        Ok(link)
    }

    pub fn to_url(&self) -> String {
        let mut s = format!("{SCHEME}{}", self.host);
        if let Some(share) = &self.share {
            s.push('/');
            s.push_str(&percent_encode(share, false));
            if !self.path.is_empty() {
                s.push('/');
                s.push_str(&percent_encode(&self.path, true));
            }
        }
        let mut q = Vec::new();
        if let Some(fp) = &self.fingerprint {
            q.push(format!("fp={}", percent_encode(&crate::crypto::b64(&fp.0), false)));
        }
        if let Some(inv) = &self.invite {
            q.push(format!("invite={}", percent_encode(inv, false)));
        }
        if !q.is_empty() {
            s.push('?');
            s.push_str(&q.join("&"));
        }
        s
    }
}

const SCHEME: &str = "ferrite://";

/// Encode selon la RFC 3986 : tout sauf les caractères non réservés
/// (et `/` si `keep_slash`, pour un chemin).
fn percent_encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') || (keep_slash && b == b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> Result<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
            match hex {
                Some(v) => out.push(v),
                None => bail!("encodage « % » invalide dans le lien"),
            }
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| anyhow::anyhow!("lien non UTF-8"))
}

/// Ajoute le port par défaut si absent (`nas.local` → `nas.local:7744`).
pub fn with_default_port(host: &str) -> String {
    if host.starts_with('[') {
        if host.contains("]:") { host.to_string() } else { format!("{host}:{DEFAULT_PORT}") }
    } else if host.matches(':').count() == 1 {
        host.to_string()
    } else if host.matches(':').count() > 1 {
        format!("[{host}]:{DEFAULT_PORT}") // IPv6 nue
    } else {
        format!("{host}:{DEFAULT_PORT}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_links() {
        let fp = Fingerprint([7; 32]);
        let l = Link {
            host: "nas.local:7744".into(),
            fingerprint: Some(fp),
            invite: Some("abc".into()),
            share: Some("media".into()),
            path: "films/2024".into(),
        };
        assert_eq!(Link::parse(&l.to_url()).unwrap(), l);
        assert_eq!(Link::parse("nas.local").unwrap().host, "nas.local:7744");
        assert_eq!(Link::parse("[::1]:9000").unwrap().host, "[::1]:9000");
        assert_eq!(Link::parse("10.0.0.2:1234/docs").unwrap().share.as_deref(), Some("docs"));
        assert!(Link::parse("ferrite://").is_err());
    }

    #[test]
    fn encoding_and_strictness() {
        let l = Link {
            host: "nas.local:7744".into(),
            fingerprint: None,
            invite: None,
            share: Some("Mes Films".into()),
            path: "Été 2024/projet #2?.mov".into(),
        };
        let url = l.to_url();
        assert!(!url.contains(' ') && !url.contains('#'), "{url}");
        assert_eq!(Link::parse(&url).unwrap(), l);
        assert_eq!(Link::parse("FERRITE://nas/docs/a%20b").unwrap().path, "a b");
        // Jamais de cible tronquée en silence.
        assert!(Link::parse("ferrite://nas/docs/projet#2").is_err());
        assert!(Link::parse("ferrite://nas/docs/quoi?.txt").is_err());
        assert!(Link::parse("ferrite://nas/docs/a%zz").is_err());
    }
}
