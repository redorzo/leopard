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
    pub fn parse(s: &str) -> Result<Self> {
        let s = s.trim();
        let rest = s.strip_prefix("ferrite://").unwrap_or(s);
        let (main, query) = match rest.split_once('?') {
            Some((m, q)) => (m, q),
            None => match rest.split_once('#') {
                Some((m, q)) => (m, q),
                None => (rest, ""),
            },
        };
        let (host, path) = match main.find('/') {
            Some(i) => (&main[..i], &main[i + 1..]),
            None => (main, ""),
        };
        if host.is_empty() {
            bail!("adresse du serveur manquante");
        }
        if host.chars().any(|c| c.is_whitespace() || c == '@') {
            bail!("adresse invalide");
        }
        let mut link = Link { host: with_default_port(host), fingerprint: None, invite: None, share: None, path: String::new() };
        let mut parts = path.splitn(2, '/');
        if let Some(share) = parts.next().filter(|s| !s.is_empty()) {
            link.share = Some(share.to_string());
        }
        link.path = parts.next().unwrap_or("").trim_matches('/').to_string();
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            match k {
                "fp" => link.fingerprint = Some(v.parse()?),
                "invite" => link.invite = Some(v.to_string()),
                _ => {}
            }
        }
        Ok(link)
    }

    pub fn to_url(&self) -> String {
        let mut s = format!("ferrite://{}", self.host);
        if let Some(share) = &self.share {
            s.push('/');
            s.push_str(share);
            if !self.path.is_empty() {
                s.push('/');
                s.push_str(&self.path);
            }
        }
        let mut q = Vec::new();
        if let Some(fp) = &self.fingerprint {
            q.push(format!("fp={}", crate::crypto::b64(&fp.0)));
        }
        if let Some(inv) = &self.invite {
            q.push(format!("invite={inv}"));
        }
        if !q.is_empty() {
            s.push('?');
            s.push_str(&q.join("&"));
        }
        s
    }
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
}
