//! Configuration TLS 1.3 / QUIC et sockets optimisées.

use crate::crypto::Fingerprint;
use crate::proto::ALPN;
use anyhow::{Context, Result};
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::{Endpoint, EndpointConfig, TransportConfig, VarInt};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use socket2::{Domain, Protocol, Socket, Type};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// aws-lc-rs : échange de clés hybride post-quantique X25519MLKEM768 préféré,
/// AES-GCM / ChaCha20-Poly1305 uniquement.
pub fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// Flux simultanés et fenêtre de connexion une fois authentifié.
const MAX_STREAMS: u32 = 256;
const CONN_RECEIVE_WINDOW: u32 = 128 * 1024 * 1024;

/// Réglages de transport pensés pour le débit sur LAN comme sur Internet.
///
/// Fenêtres : 4 Mo par flux, soit ~240 Mo/s par fichier à 17 ms de RTT et
/// ~70 Mo/s à 60 ms (8 gros fichiers circulent en parallèle, 128 petits), et
/// une mémoire tamponnée bornée (128 Mo en réception, 64 Mo en émission par
/// connexion) : important sur iPhone, où une app trop gourmande est tuée.
///
/// Pas plus : quinn coupe la connexion (« too many gaps in stream buffer »)
/// quand un flux accumule plus de 1 024 trous, des paquets perdus pas encore
/// renvoyés. Plus la fenêtre est grande, plus un flux a de paquets en vol, donc
/// de trous lors d'une rafale de pertes (démarrage de BBR, Wi-Fi, VPN). Mesuré
/// entre un Mac et un NAS via Tailscale : 32 Mo et 16 Mo coupaient la
/// connexion plusieurs fois par copie de 2 Go, 4 Mo jamais, au même débit.
pub fn transport_config() -> TransportConfig {
    let mut t = TransportConfig::default();
    t.max_concurrent_bidi_streams(VarInt::from_u32(MAX_STREAMS));
    t.max_concurrent_uni_streams(VarInt::from_u32(0));
    t.stream_receive_window(VarInt::from_u32(4 * 1024 * 1024));
    t.receive_window(VarInt::from_u32(CONN_RECEIVE_WINDOW));
    t.send_window(64 * 1024 * 1024);
    // Découverte du MTU jusqu'aux « jumbo frames » (9000 octets, moins les
    // en-têtes IPv6/UDP) : sur un réseau 10 GbE en jumbo ou un pont Thunderbolt,
    // 6× moins de paquets à traiter — le traitement par paquet est le principal
    // coût CPU de QUIC. Sur un réseau classique (1500), les sondes échouent
    // simplement et on reste à ~1450 octets.
    let mut mtu = quinn::MtuDiscoveryConfig::default();
    mtu.upper_bound(8952);
    t.mtu_discovery_config(Some(mtu));
    // Un pair muet depuis 30 s est considéré comme perdu (serveur planté,
    // câble débranché) : le client se reconnecte et reprend les copies au lieu
    // d'attendre une minute. Les « keep-alive » toutes les 5 s gardent la
    // connexion (et les box/NAT) ouverte quand rien ne transite ; ils servent
    // aussi à apprendre vite qu'un serveur a redémarré (il répond par un
    // « stateless reset », voir `server_endpoint`).
    t.max_idle_timeout(Some(VarInt::from_u32(30_000).into()));
    t.keep_alive_interval(Some(Duration::from_secs(5)));
    // BBR : ne s'effondre pas au premier paquet perdu (Wi-Fi, 4G, longue distance).
    t.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    t
}

/// Transport côté serveur : tant qu'un client n'est pas authentifié, il n'a
/// droit qu'à UN flux et à une fenêtre minuscule (un inconnu ne peut ni ouvrir
/// des centaines de flux ni faire tamponner des centaines de Mo). Appeler
/// [`raise_after_auth`] une fois l'authentification réussie.
pub fn server_transport_config() -> TransportConfig {
    let mut t = transport_config();
    t.max_concurrent_bidi_streams(VarInt::from_u32(1));
    t.receive_window(VarInt::from_u32(256 * 1024));
    t
}

/// Rend à une connexion authentifiée ses limites normales.
pub fn raise_after_auth(conn: &quinn::Connection) {
    conn.set_max_concurrent_bi_streams(VarInt::from_u32(MAX_STREAMS));
    conn.set_receive_window(VarInt::from_u32(CONN_RECEIVE_WINDOW));
}

/// Configuration serveur : TLS 1.3 uniquement, ALPN Ferrite.
pub fn server_config(cert: CertificateDer<'static>, key: PrivateKeyDer<'static>) -> Result<quinn::ServerConfig> {
    let mut tls = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .context("certificat serveur invalide")?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    tls.max_early_data_size = 0; // pas de 0-RTT : aucune requête rejouable
    let mut cfg = quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls)?));
    cfg.transport_config(Arc::new(server_transport_config()));
    cfg.migration(true);
    Ok(cfg)
}

/// Vérificateur côté client : le certificat du serveur doit avoir exactement
/// l'empreinte attendue. La signature TLS 1.3 est vérifiée normalement, donc le
/// serveur doit réellement détenir la clé privée du certificat épinglé.
#[derive(Debug)]
pub struct PinnedVerifier {
    expected: Option<Fingerprint>,
    seen: Arc<Mutex<Option<Fingerprint>>>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fp = Fingerprint::of_cert(end_entity.as_ref());
        if let Ok(mut s) = self.seen.lock() {
            *s = Some(fp);
        }
        match self.expected {
            Some(e) if e == fp => Ok(ServerCertVerified::assertion()),
            Some(_) => Err(rustls::Error::General("empreinte du serveur différente".into())),
            None => Err(rustls::Error::General("serveur inconnu".into())),
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 refusé".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// Configuration client épinglée. `seen` reçoit l'empreinte présentée par le
/// serveur (utile pour proposer de lui faire confiance la première fois).
pub fn client_config(expected: Option<Fingerprint>, seen: Arc<Mutex<Option<Fingerprint>>>) -> Result<quinn::ClientConfig> {
    let provider = provider();
    let verifier = Arc::new(PinnedVerifier { expected, seen, provider: provider.clone() });
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    tls.enable_early_data = false;
    let mut cfg = quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls)?));
    cfg.transport_config(Arc::new(transport_config()));
    Ok(cfg)
}

/// Socket UDP avec gros tampons noyau (indispensable au-delà de ~1 Gb/s) et
/// double pile IPv4/IPv6.
pub fn bind_udp(addr: SocketAddr) -> std::io::Result<std::net::UdpSocket> {
    let domain = if addr.is_ipv6() { Domain::IPV6 } else { Domain::IPV4 };
    let sock = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
    if addr.is_ipv6() {
        let _ = sock.set_only_v6(false);
    }
    for size in [8 << 20, 4 << 20, 2 << 20] {
        if sock.set_recv_buffer_size(size).is_ok() {
            break;
        }
    }
    for size in [8 << 20, 4 << 20, 2 << 20] {
        if sock.set_send_buffer_size(size).is_ok() {
            break;
        }
    }
    sock.bind(&addr.into())?;
    Ok(sock.into())
}

fn runtime() -> Result<Arc<dyn quinn::Runtime>> {
    quinn::default_runtime().context("aucun runtime async disponible")
}

/// Accepte des paquets jusqu'aux « jumbo frames » : sinon le pair plafonne sa
/// découverte du MTU à 1472 octets, quel que soit le réseau.
fn endpoint_config() -> EndpointConfig {
    let mut c = EndpointConfig::default();
    let _ = c.max_udp_payload_size(8952);
    c
}

/// Clé HMAC des « stateless reset » QUIC.
struct ResetKey(ring::hmac::Key);

impl quinn::crypto::HmacKey for ResetKey {
    fn sign(&self, data: &[u8], out: &mut [u8]) {
        out.copy_from_slice(ring::hmac::sign(&self.0, data).as_ref());
    }

    fn signature_len(&self) -> usize {
        32
    }

    fn verify(&self, data: &[u8], signature: &[u8]) -> Result<(), quinn::crypto::CryptoError> {
        ring::hmac::verify(&self.0, data, signature).map_err(|_| quinn::crypto::CryptoError)
    }
}

/// Point d'accès du serveur. `secret` (32 octets aléatoires gardés dans le
/// dossier du serveur) rend stables d'un démarrage à l'autre les identifiants
/// de connexion et les jetons de « stateless reset » : un serveur qui vient de
/// redémarrer (plantage, mise à jour) reconnaît les paquets d'une connexion
/// d'avant et répond aussitôt « connexion inconnue ». Les clients se
/// reconnectent alors immédiatement, au lieu d'attendre 30 s de silence.
pub fn server_endpoint(addr: SocketAddr, cfg: quinn::ServerConfig, secret: &[u8; 32]) -> Result<Endpoint> {
    let sock = bind_udp(addr).with_context(|| format!("impossible d'écouter sur {addr}"))?;
    let reset = blake3::derive_key("ferrite 2026 quic stateless reset", secret);
    let cid = blake3::derive_key("ferrite 2026 quic connection id", secret);
    let cid_key = u64::from_le_bytes(cid[..8].try_into().expect("8 octets"));
    let mut ec = EndpointConfig::new(std::sync::Arc::new(ResetKey(ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &reset))));
    let _ = ec.max_udp_payload_size(8952);
    ec.cid_generator(move || Box::new(quinn_proto::HashedConnectionIdGenerator::from_key(cid_key)));
    Ok(Endpoint::new(ec, Some(cfg), sock, runtime()?)?)
}

pub fn client_endpoint(remote: SocketAddr) -> Result<Endpoint> {
    let local: SocketAddr = if remote.is_ipv6() { "[::]:0".parse()? } else { "0.0.0.0:0".parse()? };
    let sock = bind_udp(local)?;
    Ok(Endpoint::new(endpoint_config(), None, sock, runtime()?)?)
}
