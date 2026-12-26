//! Identités et empreintes.

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use std::fmt;
use std::path::Path;
use std::str::FromStr;

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    SystemRandom::new().fill(&mut b).expect("générateur aléatoire système indisponible");
    b
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let d = ring::digest::digest(&ring::digest::SHA256, data);
    let mut out = [0u8; 32];
    out.copy_from_slice(d.as_ref());
    out
}

pub fn b64(data: &[u8]) -> String {
    B64.encode(data)
}

pub fn unb64(s: &str) -> Result<Vec<u8>> {
    B64.decode(s.trim()).context("base64 invalide")
}

/// Empreinte SHA-256 du certificat du serveur. C'est son identité : le client
/// l'épingle (comme `known_hosts` en SSH) et refuse tout autre certificat.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint(pub [u8; 32]);

impl Fingerprint {
    pub fn of_cert(der: &[u8]) -> Self {
        Fingerprint(sha256(der))
    }

    /// Forme courte et lisible pour comparer à l'œil : `A1B2-C3D4-…` (8 groupes).
    pub fn short(&self) -> String {
        let hex: Vec<String> = self.0[..16].chunks(2).map(|c| format!("{:02X}{:02X}", c[0], c[1])).collect();
        hex.join("-")
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SHA256:{}", b64(&self.0))
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl FromStr for Fingerprint {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        let s = s.trim();
        let s = s.strip_prefix("SHA256:").unwrap_or(s);
        let v = unb64(s)?;
        let arr: [u8; 32] = v.try_into().map_err(|_| anyhow!("empreinte de longueur invalide"))?;
        Ok(Fingerprint(arr))
    }
}

/// Clé d'appareil Ed25519 (côté client). Jamais transmise : seule la clé publique sort.
pub struct Identity {
    pkcs8: Vec<u8>,
    keypair: Ed25519KeyPair,
}

impl Clone for Identity {
    fn clone(&self) -> Self {
        // Clé déjà validée à la création : la relire ne peut pas échouer.
        Self::from_pkcs8(&self.pkcs8).expect("clé d'appareil valide")
    }
}

impl Identity {
    pub fn generate() -> Result<Self> {
        let doc = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).map_err(|_| anyhow!("génération de clé impossible"))?;
        Self::from_pkcs8(doc.as_ref())
    }

    pub fn from_pkcs8(bytes: &[u8]) -> Result<Self> {
        let keypair = Ed25519KeyPair::from_pkcs8(bytes).map_err(|e| anyhow!("clé invalide : {e}"))?;
        Ok(Identity { pkcs8: bytes.to_vec(), keypair })
    }

    /// Charge la clé ou la crée (fichier en 0600).
    pub fn load_or_create(path: &Path) -> Result<Self> {
        if path.exists() {
            check_private_perms(path)?;
            let bytes = std::fs::read(path)?;
            return Self::from_pkcs8(&bytes);
        }
        let id = Self::generate()?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        write_private(path, &id.pkcs8)?;
        Ok(id)
    }

    pub fn public_key(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        out.copy_from_slice(self.keypair.public_key().as_ref());
        out
    }

    /// Format texte d'une clé publique : `ed25519:<base64url>`.
    pub fn public_key_string(&self) -> String {
        public_key_to_string(&self.public_key())
    }

    pub fn sign(&self, msg: &[u8]) -> Vec<u8> {
        self.keypair.sign(msg).as_ref().to_vec()
    }
}

pub fn public_key_to_string(pk: &[u8]) -> String {
    format!("ed25519:{}", b64(pk))
}

pub fn parse_public_key(s: &str) -> Result<[u8; 32]> {
    let s = s.trim();
    let body = s.strip_prefix("ed25519:").unwrap_or(s);
    let v = unb64(body)?;
    v.try_into().map_err(|_| anyhow!("clé publique Ed25519 de longueur invalide"))
}

pub fn verify(public_key: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    UnparsedPublicKey::new(&ED25519, public_key).verify(msg, sig).is_ok()
}

/// Ce que le client signe : lié au canal TLS (exporter), à un nonce frais du
/// serveur et à sa propre clé. Rejouer ou relayer cette signature est inutile.
pub fn auth_transcript(exporter: &[u8; 32], nonce: &[u8; 32], public_key: &[u8]) -> Vec<u8> {
    let mut t = Vec::with_capacity(16 + 32 + 32 + public_key.len());
    t.extend_from_slice(b"ferrite-auth-v1\0");
    t.extend_from_slice(exporter);
    t.extend_from_slice(nonce);
    t.extend_from_slice(public_key);
    t
}

/// Écrit un fichier secret lisible par son seul propriétaire.
pub fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Refuse une clé privée lisible par d'autres (comme OpenSSH).
pub fn check_private_perms(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)?.permissions().mode();
    if mode & 0o077 != 0 {
        bail!(
            "permissions trop ouvertes sur {} ({:o}) : exécutez `chmod 600 {}`",
            path.display(),
            mode & 0o777,
            path.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_verify_and_formats() {
        let id = Identity::generate().unwrap();
        let t = auth_transcript(&[1; 32], &[2; 32], &id.public_key());
        let sig = id.sign(&t);
        assert!(verify(&id.public_key(), &t, &sig));
        let t2 = auth_transcript(&[9; 32], &[2; 32], &id.public_key());
        assert!(!verify(&id.public_key(), &t2, &sig), "la signature doit être liée au canal");
        assert_eq!(parse_public_key(&id.public_key_string()).unwrap(), id.public_key());

        let fp = Fingerprint::of_cert(b"cert");
        assert_eq!(fp.to_string().parse::<Fingerprint>().unwrap(), fp);
        assert_eq!(fp.short().len(), 39);
    }
}
