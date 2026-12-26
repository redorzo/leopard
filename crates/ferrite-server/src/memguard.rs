//! Garde-fou mémoire : le serveur dimensionne ses tampons selon la RAM dont il
//! dispose vraiment (machine ou limite systemd/conteneur), et lève le pied
//! quand la machine en manque, au lieu d'aggraver la situation jusqu'à
//! l'intervention du noyau (processus tués, machine qui rame ou se fige).
//!
//! Quand la mémoire libre passe sous 5 % (ou 256 Mio), les tâches de fond
//! (miniatures préparées d'avance, découpages pour le transfert différentiel)
//! se mettent en pause ; elles reprennent au-dessus de 10 % (ou 512 Mio).
//! Les demandes des utilisateurs, elles, continuent d'être servies.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const MIB: u64 = 1024 * 1024;

static PRESSURE: AtomicBool = AtomicBool::new(false);

/// La machine manque-t-elle de mémoire en ce moment ?
pub fn under_pressure() -> bool {
    PRESSURE.load(Ordering::Relaxed)
}

/// Mémoire totale et disponible (octets) pour ce processus : la plus petite
/// entre la machine et une éventuelle limite de groupe de contrôle
/// (`MemoryMax=` de systemd, limite Docker).
pub fn snapshot() -> Option<(u64, u64)> {
    let (mut total, mut avail) = machine()?;
    if let Some((max, used)) = cgroup() {
        total = total.min(max);
        avail = avail.min(max.saturating_sub(used));
    }
    Some((total, avail))
}

#[cfg(target_os = "linux")]
fn machine() -> Option<(u64, u64)> {
    let s = std::fs::read_to_string("/proc/meminfo").ok()?;
    let field = |name: &str| {
        s.lines().find_map(|l| l.strip_prefix(name)?.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()).map(|kb| kb * 1024)
    };
    Some((field("MemTotal:")?, field("MemAvailable:")?))
}

#[cfg(not(target_os = "linux"))]
fn machine() -> Option<(u64, u64)> {
    None
}

/// Limite (`memory.max`) et consommation du groupe de contrôle v2 du
/// processus, s'il en a une. Le cache disque compté dans `memory.current`
/// (fichiers lus et écrits) est récupérable : il n'est pas compté comme utilisé.
#[cfg(target_os = "linux")]
fn cgroup() -> Option<(u64, u64)> {
    let cg = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    let rel = cg.lines().find_map(|l| l.strip_prefix("0::"))?.trim();
    let dir = std::path::Path::new("/sys/fs/cgroup").join(rel.trim_start_matches('/'));
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok().and_then(|v| v.trim().parse::<u64>().ok());
    // « max » (pas de limite) ne se lit pas comme un nombre : pas de limite.
    let (max, current) = (read("memory.max")?, read("memory.current")?);
    let file = std::fs::read_to_string(dir.join("memory.stat"))
        .ok()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("file ")?.trim().parse::<u64>().ok()))
        .unwrap_or(0);
    Some((max, current.saturating_sub(file)))
}

#[cfg(not(target_os = "linux"))]
fn cgroup() -> Option<(u64, u64)> {
    None
}

/// Tampon d'écriture (données reçues en attente du disque) : 1/32 de la RAM,
/// entre 32 et 512 Mio. 512 Mio sur un NAS de 16 Go et plus, 64 Mio sur un
/// Raspberry Pi de 2 Go.
pub fn write_buffer(total: u64) -> u64 {
    (total / 32).clamp(32 * MIB, 512 * MIB)
}

/// Mémoire maximale d'un outil de miniature (décodage d'une image, d'une
/// vidéo) : un fichier piégé ou démesuré échoue au lieu d'épuiser la machine.
pub fn helper_limit() -> u64 {
    static LIMIT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| snapshot().map_or(2048 * MIB, |(total, _)| (total / 4).clamp(1024 * MIB, 4096 * MIB)))
}

fn low(total: u64, avail: u64) -> bool {
    avail < (total / 20).max(256 * MIB)
}

fn comfortable(total: u64, avail: u64) -> bool {
    avail > (total / 10).max(512 * MIB)
}

/// Surveille la mémoire toutes les 2 s (fil dédié, quasi gratuit).
pub fn spawn_monitor() {
    if snapshot().is_none() {
        return;
    }
    let _ = std::thread::Builder::new().name("ferrite-memoire".into()).spawn(|| {
        loop {
            if let Some((total, avail)) = snapshot() {
                let was = PRESSURE.load(Ordering::Relaxed);
                if !was && low(total, avail) {
                    PRESSURE.store(true, Ordering::Relaxed);
                    tracing::warn!("mémoire presque épuisée ({} Mio libres sur {}) : tâches de fond en pause", avail / MIB, total / MIB);
                } else if was && comfortable(total, avail) {
                    PRESSURE.store(false, Ordering::Relaxed);
                    tracing::info!("mémoire revenue ({} Mio libres) : tâches de fond reprises", avail / MIB);
                }
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

/// Attend que la pression mémoire retombe (tâches de fond seulement).
pub async fn wait_for_memory() {
    while under_pressure() {
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budgets_follow_the_machine() {
        assert_eq!(write_buffer(32 * 1024 * MIB), 512 * MIB);
        assert_eq!(write_buffer(2 * 1024 * MIB), 64 * MIB);
        assert_eq!(write_buffer(512 * MIB), 32 * MIB);
        // Hystérésis : on n'oscille pas entre pause et reprise.
        let total = 32 * 1024 * MIB;
        assert!(low(total, 1000 * MIB));
        assert!(!comfortable(total, 2000 * MIB));
        assert!(comfortable(total, 4000 * MIB));
        assert!(low(1024 * MIB, 200 * MIB) && !low(1024 * MIB, 300 * MIB));
        if cfg!(target_os = "linux") {
            let (t, a) = snapshot().expect("/proc/meminfo");
            assert!(t > 0 && a <= t);
        }
    }
}
