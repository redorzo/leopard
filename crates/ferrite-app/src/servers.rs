//! Serveurs connus et état des connexions.

use eframe::egui::Color32;
use ferrite_net::{Client, ConnectError, Fingerprint};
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
    /// Jeton d'invitation présenté à chaque tentative de connexion, jusqu'à
    /// ce que le serveur l'accepte ou le refuse explicitement : un délai
    /// dépassé ou une coupure réseau ne doivent pas le perdre, sinon la
    /// tentative suivante part sans lui et se heurte à « clé inconnue ».
    pub invite: Option<String>,
    pub removed: bool,
    /// Numéro de la tentative de connexion attendue. Une déconnexion ou une
    /// nouvelle tentative l'incrémente : le résultat d'une tentative dépassée
    /// (lancée avant qu'on colle un lien d'invitation, par exemple) est ignoré.
    attempt: u64,
}

impl ServerSlot {
    pub fn new(name: String, host: String, fingerprint: Option<Fingerprint>) -> Self {
        ServerSlot { name, host, fingerprint, state: ConnState::Disconnected, invite: None, removed: false, attempt: 0 }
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
        let pending = if self.invite.is_some() { "\nInvitation en attente : présentée à la prochaine connexion" } else { "" };
        match &self.state {
            ConnState::Connected(c) if !c.is_closed() => {
                format!("Connecté en tant que {} · {} ms", c.user, c.rtt().as_millis())
            }
            ConnState::Connected(_) => "Serveur injoignable : reconnexion automatique à la prochaine action".into(),
            ConnState::Connecting => "Connexion…".into(),
            ConnState::Failed(e) => format!("Échec : {e}{pending}"),
            ConnState::Disconnected => format!("Déconnecté{pending}"),
        }
    }

    /// Ferme la connexion et abandonne toute tentative en cours.
    pub fn disconnect(&mut self) {
        if let ConnState::Connected(c) = &self.state {
            c.close();
        }
        self.attempt += 1;
        self.state = ConnState::Disconnected;
    }

    /// Lien d'invitation collé : le jeton remplace l'éventuel précédent et la
    /// connexion repart de zéro, même si une tentative sans invitation est en
    /// cours ou si l'appareil est déjà connecté (sous un autre utilisateur).
    pub fn set_invite(&mut self, token: String) {
        self.invite = Some(token);
        self.disconnect();
    }

    /// Commence une tentative de connexion : renvoie son numéro et le jeton
    /// d'invitation à présenter. Le jeton reste sur l'emplacement.
    pub fn begin_connect(&mut self) -> (u64, Option<String>) {
        self.attempt += 1;
        self.state = ConnState::Connecting;
        (self.attempt, self.invite.clone())
    }

    /// Prend acte de l'issue de la tentative `attempt` (`None` : authentifié).
    /// Renvoie `false` si elle est dépassée : son résultat doit être ignoré.
    ///
    /// L'invitation n'est retirée qu'une fois consommée (authentification
    /// réussie) ou refusée par le serveur. Un délai dépassé, une erreur réseau,
    /// une empreinte à confirmer ou différente la laissent pour la suite.
    pub fn end_connect(&mut self, attempt: u64, error: Option<&ConnectError>) -> bool {
        if attempt != self.attempt {
            return false;
        }
        let consumed = match error {
            None => true,
            Some(ConnectError::Denied(reason)) => !transient_denial(reason),
            Some(_) => false,
        };
        if consumed {
            self.invite = None;
        }
        true
    }
}

/// Refus passager du serveur (verrou de `users.toml` occupé, erreur
/// d'écriture) : l'invitation reste valable, il faut la représenter. Tout
/// autre refus est définitif pour ce jeton (invalide, déjà utilisée, expirée,
/// clé déjà enregistrée sous un autre utilisateur) : le garder bloquerait
/// toutes les connexions suivantes.
fn transient_denial(reason: &str) -> bool {
    let r = reason.to_lowercase();
    ["réessayez", "erreur interne", "enregistrement impossible"].iter().any(|k| r.contains(k))
}

/// Explication d'un refus du serveur, pour la feuille « Accès refusé ».
pub struct DeniedHelp {
    pub text: String,
    /// Commande à faire exécuter sur la machine du serveur (bouton « Copier »).
    pub command: Option<String>,
}

/// Le message brut de « clé inconnue » propose `ferrite-server user add …`
/// sans dire où l'exécuter : on l'a vu lancé sur le Mac (« command not
/// found »). On précise que c'est sur le serveur, et on rappelle l'invitation.
pub fn denied_help(reason: &str, public_key: &str) -> DeniedHelp {
    let lower = reason.to_lowercase();
    if lower.contains("clé d'appareil inconnue") {
        let command = reason
            .find("ferrite-server ")
            .map(|i| reason[i..].trim().to_string())
            .unwrap_or_else(|| format!("ferrite-server user add <nom> --key {public_key}"));
        return DeniedHelp {
            text: "Cet appareil n'est pas encore enregistré sur ce serveur. Collez le lien d'invitation \
                   (ferrite://…) reçu de l'administrateur dans « Se connecter… », ou demandez-lui \
                   d'exécuter cette commande sur le serveur (pas sur ce Mac) :"
                .into(),
            command: Some(command),
        };
    }
    let mut text: String = reason.chars().take(1).flat_map(char::to_uppercase).chain(reason.chars().skip(1)).collect();
    if lower.contains("ferrite-server ") {
        text.push_str("\n\nLes commandes « ferrite-server » s'exécutent sur le serveur, pas sur ce Mac.");
    } else if lower.contains("appartient déjà") {
        text.push_str("\n\nL'invitation est abandonnée : « Reconnecter » utilisera l'accès existant de cet appareil.");
    } else if lower.contains("invitation") {
        text.push_str("\n\nDemandez un nouveau lien d'invitation à l'administrateur du serveur.");
    }
    DeniedHelp { text, command: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot() -> ServerSlot {
        ServerSlot::new("nas".into(), "203.0.113.7:7744".into(), None)
    }

    fn other(msg: &str) -> ConnectError {
        ConnectError::Other(anyhow::anyhow!("{msg}"))
    }

    const KEY_UNKNOWN: &str = "clé d'appareil inconnue. Demandez une invitation, ou que l'administrateur exécute : \
                               ferrite-server user add <nom> --key ed25519:AAAA";

    #[test]
    fn invite_survives_failed_attempts() {
        let mut s = slot();
        s.set_invite("jeton".into());
        let failures = [
            other("délai dépassé en joignant 203.0.113.7:7744 (pare-feu ? port UDP fermé ?)"),
            other("délai d'authentification dépassé"),
            ConnectError::UnknownServer(Fingerprint([1; 32])),
            ConnectError::FingerprintMismatch { expected: Fingerprint([1; 32]), got: Fingerprint([2; 32]) },
            ConnectError::Denied("serveur occupé, réessayez dans un instant".into()),
            ConnectError::Denied("erreur interne du serveur".into()),
        ];
        for e in &failures {
            let (n, invite) = s.begin_connect();
            assert_eq!(invite.as_deref(), Some("jeton"), "après {e}");
            assert!(s.end_connect(n, Some(e)));
        }
        // « Reconnecter » présente toujours l'invitation.
        assert_eq!(s.begin_connect().1.as_deref(), Some("jeton"));
    }

    #[test]
    fn invite_dropped_once_used() {
        let mut s = slot();
        s.set_invite("jeton".into());
        let (n, _) = s.begin_connect();
        assert!(s.end_connect(n, None));
        assert_eq!(s.invite, None);
        assert_eq!(s.begin_connect().1, None);
    }

    #[test]
    fn invite_dropped_when_server_refuses_it() {
        for reason in ["invitation invalide, déjà utilisée ou expirée", "cette clé appartient déjà à l'utilisateur « bob »"] {
            let mut s = slot();
            s.set_invite("jeton".into());
            let (n, _) = s.begin_connect();
            assert!(s.end_connect(n, Some(&ConnectError::Denied(reason.into()))));
            assert_eq!(s.invite, None, "{reason}");
        }
    }

    #[test]
    fn pasted_invite_supersedes_attempt_in_flight() {
        let mut s = slot();
        // Tentative lancée sans invitation (clic sur l'ancien serveur)…
        let (old, invite) = s.begin_connect();
        assert_eq!(invite, None);
        // … puis le lien d'invitation est collé avant sa réponse.
        s.set_invite("jeton".into());
        assert!(!s.is_connecting() && s.client().is_none(), "open_link doit relancer la connexion");
        let (new, invite) = s.begin_connect();
        assert_eq!(invite.as_deref(), Some("jeton"));
        // Le refus « clé inconnue » de l'ancienne tentative est ignoré.
        assert!(!s.end_connect(old, Some(&ConnectError::Denied(KEY_UNKNOWN.into()))));
        assert!(s.is_connecting());
        assert_eq!(s.invite.as_deref(), Some("jeton"));
        assert!(s.end_connect(new, None));
        assert_eq!(s.invite, None);
    }

    #[test]
    fn disconnect_abandons_attempt() {
        let mut s = slot();
        let (n, _) = s.begin_connect();
        s.disconnect();
        assert!(!s.end_connect(n, None), "un serveur oublié ne doit pas revenir");
    }

    #[test]
    fn unknown_key_says_where_to_run_the_command() {
        let h = denied_help(KEY_UNKNOWN, "ed25519:AAAA");
        assert!(h.text.contains("sur le serveur (pas sur ce Mac)"), "{}", h.text);
        assert!(h.text.contains("lien d'invitation"));
        assert_eq!(h.command.as_deref(), Some("ferrite-server user add <nom> --key ed25519:AAAA"));
    }

    #[test]
    fn other_denials_shown_verbatim_with_hint() {
        let h = denied_help("invitation invalide, déjà utilisée ou expirée", "ed25519:AAAA");
        assert!(h.text.starts_with("Invitation invalide, déjà utilisée ou expirée"));
        assert!(h.text.contains("nouveau lien d'invitation"));
        assert!(h.command.is_none());
        let h = denied_help("utilisateur désactivé", "ed25519:AAAA");
        assert_eq!(h.text, "Utilisateur désactivé");
    }

    #[test]
    fn status_mentions_pending_invite() {
        let mut s = slot();
        s.set_invite("jeton".into());
        let (n, _) = s.begin_connect();
        let e = other("délai dépassé");
        assert!(s.end_connect(n, Some(&e)));
        s.state = ConnState::Failed("délai dépassé".into());
        assert!(s.status_text().contains("Invitation en attente"));
    }
}
