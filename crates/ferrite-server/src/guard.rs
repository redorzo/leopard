//! Protection anti-bruteforce et anti-saturation, par adresse IP.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const FAILURE_WINDOW: Duration = Duration::from_secs(600);
/// Bannissement maximal : au-delà, `Instant + durée` pourrait déborder.
pub const MAX_BAN: Duration = Duration::from_secs(365 * 86_400);

/// Poignées de main en attente tolérées par préfixe : un attaquant qui dispose
/// d'un bloc d'adresses ne peut pas occuper toutes les places du serveur.
const PENDING_PER_64: u32 = 2;
const PENDING_PER_48: u32 = 8;
const PENDING_PER_V4_24: u32 = 8;

#[derive(Default)]
struct IpState {
    failures: u32,
    window_start: Option<Instant>,
    banned_until: Option<Instant>,
    active: u32,
}

pub struct Guard {
    ips: Mutex<HashMap<IpAddr, IpState>>,
    /// Poignées de main en cours, par préfixe (adresse masquée, longueur).
    pending: Mutex<HashMap<(IpAddr, u8), u32>>,
    max_failures: u32,
    ban: Duration,
    max_per_ip: u32,
}

/// Adresse IPv4 réelle d'une adresse IPv6 « mappée » (`::ffff:a.b.c.d`).
fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    }
}

fn mask_v6(v6: Ipv6Addr, bits: u8) -> IpAddr {
    let m = u128::MAX.checked_shl(128 - u32::from(bits)).unwrap_or(0);
    IpAddr::V6(Ipv6Addr::from(u128::from(v6) & m))
}

/// Regroupe les IPv6 par /64 (un attaquant dispose en général d'un /64 entier).
fn key(ip: IpAddr) -> IpAddr {
    match canonical(ip) {
        IpAddr::V6(v6) => mask_v6(v6, 64),
        v4 => v4,
    }
}

/// Préfixes comptés pour les poignées de main en attente, avec leur plafond.
fn prefixes(ip: IpAddr) -> Vec<((IpAddr, u8), u32)> {
    match canonical(ip) {
        IpAddr::V6(v6) => vec![((mask_v6(v6, 64), 64), PENDING_PER_64), ((mask_v6(v6, 48), 48), PENDING_PER_48)],
        IpAddr::V4(v4) => {
            let m = Ipv4Addr::from(u32::from(v4) & 0xFFFF_FF00);
            vec![((IpAddr::V4(m), 24), PENDING_PER_V4_24)]
        }
    }
}

/// Place de poignée de main réservée pour un préfixe ; libérée à la destruction.
pub struct HandshakeSlot<'a> {
    guard: &'a Guard,
    ip: IpAddr,
}

impl Drop for HandshakeSlot<'_> {
    fn drop(&mut self) {
        let mut map = self.guard.pending.lock().unwrap();
        for (k, _) in prefixes(self.ip) {
            if let Some(n) = map.get_mut(&k) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    map.remove(&k);
                }
            }
        }
    }
}

impl Guard {
    pub fn new(max_failures: u32, ban_secs: u64, max_per_ip: u32) -> Self {
        Guard {
            ips: Mutex::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
            max_failures: max_failures.max(1),
            ban: Duration::from_secs(ban_secs).min(MAX_BAN),
            max_per_ip: max_per_ip.max(1),
        }
    }

    pub fn is_banned(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let map = self.ips.lock().unwrap();
        map.get(&key(ip)).and_then(|s| s.banned_until).is_some_and(|t| t > now)
    }

    /// Réserve un emplacement de connexion pour cette IP.
    pub fn try_open(&self, ip: IpAddr) -> bool {
        let mut map = self.ips.lock().unwrap();
        let s = map.entry(key(ip)).or_default();
        if s.active >= self.max_per_ip {
            return false;
        }
        s.active += 1;
        true
    }

    pub fn close(&self, ip: IpAddr) {
        let mut map = self.ips.lock().unwrap();
        if let Some(s) = map.get_mut(&key(ip)) {
            s.active = s.active.saturating_sub(1);
        }
    }

    /// Réserve une place de poignée de main pour le préfixe de cette IP
    /// (/64 et /48 en IPv6, /24 en IPv4). `None` si un préfixe est plein.
    pub fn begin_handshake(&self, ip: IpAddr) -> Option<HandshakeSlot<'_>> {
        let mut map = self.pending.lock().unwrap();
        let pre = prefixes(ip);
        if pre.iter().any(|(k, max)| map.get(k).copied().unwrap_or(0) >= *max) {
            return None;
        }
        for (k, _) in pre {
            *map.entry(k).or_insert(0) += 1;
        }
        Some(HandshakeSlot { guard: self, ip })
    }

    /// Enregistre un échec ; renvoie `true` si l'IP vient d'être bannie.
    pub fn failure(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let mut map = self.ips.lock().unwrap();
        let s = map.entry(key(ip)).or_default();
        if s.window_start.is_none_or(|w| now.duration_since(w) > FAILURE_WINDOW) {
            s.window_start = Some(now);
            s.failures = 0;
        }
        s.failures = s.failures.saturating_add(1);
        if s.failures >= self.max_failures {
            // `checked_add` : une durée énorme ne doit jamais faire paniquer le serveur.
            let until = now.checked_add(self.ban).or_else(|| now.checked_add(MAX_BAN)).unwrap_or(now);
            s.banned_until = Some(until);
            s.failures = 0;
            return true;
        }
        false
    }

    pub fn success(&self, ip: IpAddr) {
        let mut map = self.ips.lock().unwrap();
        if let Some(s) = map.get_mut(&key(ip)) {
            s.failures = 0;
            s.window_start = None;
        }
    }

    /// Libère la mémoire des IP inactives (appelé périodiquement).
    pub fn cleanup(&self) {
        let now = Instant::now();
        let mut map = self.ips.lock().unwrap();
        map.retain(|_, s| {
            s.active > 0
                || s.banned_until.is_some_and(|t| t > now)
                || s.window_start.is_some_and(|w| now.duration_since(w) < FAILURE_WINDOW)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bans_after_failures_and_limits_connections() {
        let g = Guard::new(3, 60, 2);
        let ip: IpAddr = "203.0.113.7".parse().unwrap();
        assert!(!g.failure(ip));
        assert!(!g.failure(ip));
        assert!(g.failure(ip));
        assert!(g.is_banned(ip));
        let other: IpAddr = "2001:db8::1".parse().unwrap();
        let same64: IpAddr = "2001:db8::2".parse().unwrap();
        assert!(g.try_open(other));
        assert!(g.try_open(same64));
        assert!(!g.try_open(other), "limite par /64");
        g.close(other);
        assert!(g.try_open(other));
    }

    #[test]
    fn huge_ban_does_not_panic() {
        let g = Guard::new(1, u64::MAX, 1);
        let ip: IpAddr = "198.51.100.1".parse().unwrap();
        assert!(g.failure(ip));
        assert!(g.is_banned(ip));
    }

    #[test]
    fn pending_handshakes_are_capped_per_prefix() {
        let g = Guard::new(5, 60, 16);
        // Deux par /64.
        let a: IpAddr = "2001:db8:1:1::1".parse().unwrap();
        let s1 = g.begin_handshake(a).unwrap();
        let _s2 = g.begin_handshake("2001:db8:1:1::2".parse().unwrap()).unwrap();
        assert!(g.begin_handshake("2001:db8:1:1::3".parse().unwrap()).is_none(), "plafond du /64");
        drop(s1);
        let _s3 = g.begin_handshake(a).expect("place libérée");
        // Huit par /48, quel que soit le /64.
        let mut held = Vec::new();
        for i in 2..8u16 {
            held.push(g.begin_handshake(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, i, 0, 0, 0, 1))).unwrap());
        }
        assert!(g.begin_handshake("2001:db8:1:99::1".parse().unwrap()).is_none(), "plafond du /48");
        assert!(g.begin_handshake("2001:db8:2::1".parse().unwrap()).is_some(), "autre /48 non touché");
        // Huit par /24 en IPv4, adresses mappées comprises.
        let v4: Vec<_> = (1..=8u8).map(|i| g.begin_handshake(IpAddr::V4(Ipv4Addr::new(192, 0, 2, i))).unwrap()).collect();
        assert!(g.begin_handshake("::ffff:192.0.2.200".parse().unwrap()).is_none(), "plafond du /24");
        drop(v4);
        assert!(g.begin_handshake("192.0.2.9".parse().unwrap()).is_some());
    }
}
