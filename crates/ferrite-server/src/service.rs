//! Vie du serveur en service : prévenir systemd qu'il est prêt, prouver
//! régulièrement qu'il répond (chien de garde), annoncer l'arrêt.
//!
//! Avec `Type=notify` et `WatchdogSec=` dans l'unité systemd, un serveur figé
//! (blocage, machine saturée) cesse d'envoyer ses signes de vie : systemd le
//! relance tout seul. Sans systemd (macOS, lancement à la main), tout ceci ne
//! fait rien.

use std::time::Duration;

#[cfg(target_os = "linux")]
fn notify(msg: &str) -> bool {
    use std::os::unix::net::{SocketAddr, UnixDatagram};
    let Some(path) = std::env::var_os("NOTIFY_SOCKET") else { return false };
    let Ok(sock) = UnixDatagram::unbound() else { return false };
    let bytes = path.as_encoded_bytes();
    let addr = match bytes.strip_prefix(b"@") {
        // Socket « abstraite » (sans fichier).
        Some(name) => {
            use std::os::linux::net::SocketAddrExt;
            SocketAddr::from_abstract_name(name)
        }
        None => SocketAddr::from_pathname(std::path::Path::new(&path)),
    };
    addr.and_then(|a| sock.send_to_addr(msg.as_bytes(), &a)).is_ok()
}

#[cfg(not(target_os = "linux"))]
fn notify(_: &str) -> bool {
    false
}

/// Le serveur écoute : systemd peut considérer le service démarré.
pub fn ready() {
    notify("READY=1\nSTATUS=En service");
}

/// Arrêt en cours (systemd n'interprète plus le silence comme un blocage).
pub fn stopping() {
    notify("STOPPING=1\nSTATUS=Arrêt");
}

/// Signes de vie au rythme demandé par systemd (`WATCHDOG_USEC`), envoyés
/// depuis le moteur asynchrone lui-même : s'il se fige, ils s'arrêtent.
pub fn spawn_watchdog() {
    let Some(usec) = std::env::var("WATCHDOG_USEC").ok().and_then(|v| v.parse::<u64>().ok()) else { return };
    if let Ok(pid) = std::env::var("WATCHDOG_PID")
        && pid.parse::<u32>().ok() != Some(std::process::id())
    {
        return;
    }
    let period = (Duration::from_micros(usec) / 2).max(Duration::from_millis(500));
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(period);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            notify("WATCHDOG=1");
        }
    });
}

/// Attend une demande d'arrêt : Ctrl-C, ou SIGTERM (systemd, launchd, `kill`).
pub async fn stop_requested() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
