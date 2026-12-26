//! Serveurs connus et état des connexions.

use eframe::egui::Color32;
use ferrite_net::{Client, Fingerprint};
use std::sync::Arc;

pub enum ConnState {
    Disconnected,
    Connecting,
    Connected(Arc<Client>),
    Failed(String),
}

pub struct ServerSlot {
    pub name: String,
    /// `hôte:port`
    pub host: String,
    pub fingerprint: Option<Fingerprint>,
    pub state: ConnState,
    /// Jeton d'invitation à présenter à la prochaine connexion.
    pub invite: Option<String>,
    pub removed: bool,
}

impl ServerSlot {
    pub fn new(name: String, host: String, fingerprint: Option<Fingerprint>) -> Self {
        ServerSlot { name, host, fingerprint, state: ConnState::Disconnected, invite: None, removed: false }
    }

    /// Client du serveur, même si sa connexion vient d'être perdue : la
    /// prochaine requête se reconnecte toute seule (même empreinte, même clé).
    pub fn client(&self) -> Option<Arc<Client>> {
        match &self.state {
            ConnState::Connected(c) => Some(c.clone()),
            _ => None,
        }
    }

    pub fn is_connecting(&self) -> bool {
        matches!(self.state, ConnState::Connecting)
    }

    pub fn status_color(&self) -> Color32 {
        match &self.state {
            ConnState::Connected(c) if !c.is_closed() => Color32::from_rgb(52, 199, 89),
            ConnState::Connected(_) | ConnState::Connecting => Color32::from_rgb(255, 159, 10),
            ConnState::Failed(_) => Color32::from_rgb(255, 69, 58),
            _ => Color32::from_gray(140),
        }
    }

    pub fn status_text(&self) -> String {
        match &self.state {
            ConnState::Connected(c) if !c.is_closed() => {
                format!("Connecté en tant que {} · {} ms", c.user, c.rtt().as_millis())
            }
            ConnState::Connected(_) => "Serveur injoignable : reconnexion automatique à la prochaine action".into(),
            ConnState::Connecting => "Connexion…".into(),
            ConnState::Failed(e) => format!("Échec : {e}"),
            ConnState::Disconnected => "Déconnecté".into(),
        }
    }

    pub fn disconnect(&mut self) {
        if let ConnState::Connected(c) = &self.state {
            c.close();
        }
        self.state = ConnState::Disconnected;
    }
}
