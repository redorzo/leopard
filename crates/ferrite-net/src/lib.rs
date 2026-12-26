//! Réseau Ferrite.
//!
//! Pourquoi c'est plus rapide que SMB/AFP sur un vrai réseau :
//! - **QUIC** (UDP) : chaque fichier voyage sur son propre flux, sans blocage
//!   en tête de ligne ; des dizaines de fichiers en vol simultanément masquent
//!   la latence (là où SMB enchaîne les allers-retours fichier par fichier) ;
//! - contrôle de congestion **BBR** et grandes fenêtres : plein débit même sur
//!   une liaison longue distance ou avec un peu de perte ;
//! - compression **zstd adaptative** par bloc, désactivée automatiquement pour
//!   les données incompressibles ;
//! - **transfert différentiel** : quand une version d'un fichier existe déjà
//!   de l'autre côté, seules ses parties modifiées voyagent (découpage par le
//!   contenu, comme les meilleurs outils de sauvegarde) ;
//! - **reprise** des transferts interrompus et vérification **BLAKE3**.
//!
//! Pourquoi c'est plus sûr :
//! - TLS 1.3 obligatoire, serveur épinglé par empreinte (pas d'autorité tierce) ;
//! - aucun mot de passe : clés **Ed25519**, signature liée au canal TLS
//!   (exporter RFC 5705) → un relais/MITM ne peut pas réutiliser l'authentification ;
//! - invitations à usage unique, expirantes, stockées hachées.

pub mod client;
pub mod crypto;
pub mod delta;
pub mod link;
pub mod paths;
pub mod pipe;
pub mod proto;
pub mod store;
pub mod tls;
pub mod transfer;

pub use client::{Client, ConnectError};
pub use crypto::{Fingerprint, Identity};
pub use link::Link;
pub use proto::{DEFAULT_PORT, ErrorCode, MediaItem, MediaKind, Msg, RemoteError, ShareInfo, WriteMode};
pub use transfer::{Compression, TransferOptions};
