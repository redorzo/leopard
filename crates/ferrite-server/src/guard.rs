//! Protection anti-bruteforce et anti-saturation, par adresse IP.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const FAILURE_WINDOW: Duration = Duration::from_secs(600);

#[derive(Default)]
struct IpState {
    failures: u32,
    window_start: Option<Instant>,
    banned_until: Option<Instant>,
    active: u32,
}

pub struct Guard {
    ips: Mutex<HashMap<IpAddr, IpState>>,
    max_failures: u32,
    ban: Duration,
    max_per_ip: u32,
}

/// Regroupe les IPv6 par /64 (un attaquant dispose en général d'un /64 entier).
fn key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return IpAddr::V4(v4);
            }
            let s = v6.segments();
            IpAddr::V6(std::net::Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
        }
        v4 => v4,
    }
}

impl Guard {
    pub fn new(max_failures: u32, ban_secs: u64, max_per_ip: u32) -> Self {
        Guard { ips: Mutex::new(HashMap::new()), max_failures: max_failures.max(1), ban: Duration::from_secs(ban_secs), max_per_ip: max_per_ip.max(1) }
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

    /// Enregistre un échec ; renvoie `true` si l'IP vient d'être bannie.
    pub fn failure(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let mut map = self.ips.lock().unwrap();
        let s = map.entry(key(ip)).or_default();
        if s.window_start.is_none_or(|w| now.duration_since(w) > FAILURE_WINDOW) {
            s.window_start = Some(now);
            s.failures = 0;
        }
        s.failures += 1;
        if s.failures >= self.max_failures {
            s.banned_until = Some(now + self.ban);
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
}
