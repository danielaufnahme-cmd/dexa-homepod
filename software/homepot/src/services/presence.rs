//! Wi-Fi Welcome Home presence monitor via `/proc/net/arp` + optional fast TCP probe.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Deserialize;
use tokio::net::TcpStream;

use crate::bus::{Bus, Command};
use crate::config::Config;
use crate::services::ServiceState;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PresenceConfig {
    pub phone_ip: String,
    pub phone_mac: String,
    pub welcome_playlist: String,
    pub away_timeout_s: u64,
    pub poll_interval_s: u64,
}

impl Default for PresenceConfig {
    fn default() -> Self {
        Self {
            phone_ip: String::new(),
            phone_mac: String::new(),
            welcome_playlist: String::new(),
            away_timeout_s: 300,
            poll_interval_s: 15,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceStatus {
    Unknown,
    Home,
    Away,
}

/// Hysteresis state machine for arrival / departure detection.
pub struct PresenceTracker {
    status: PresenceStatus,
    seen_streak: u8,
    last_seen: Option<Instant>,
    away_timeout: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceTransition {
    None,
    Arrived,
    Departed,
}

impl PresenceTracker {
    pub fn new(away_timeout: Duration) -> Self {
        Self {
            status: PresenceStatus::Unknown,
            seen_streak: 0,
            last_seen: None,
            away_timeout,
        }
    }

    pub fn update(&mut self, seen_now: bool, now: Instant) -> PresenceTransition {
        if seen_now {
            self.last_seen = Some(now);
            self.seen_streak = self.seen_streak.saturating_add(1);
            match self.status {
                PresenceStatus::Unknown => {
                    self.status = PresenceStatus::Home;
                    PresenceTransition::None
                }
                PresenceStatus::Away if self.seen_streak >= 2 => {
                    self.status = PresenceStatus::Home;
                    PresenceTransition::Arrived
                }
                _ => PresenceTransition::None,
            }
        } else {
            self.seen_streak = 0;
            match self.status {
                PresenceStatus::Unknown => {
                    self.status = PresenceStatus::Away;
                    PresenceTransition::None
                }
                PresenceStatus::Home => {
                    let elapsed = self
                        .last_seen
                        .map(|t| now.saturating_duration_since(t))
                        .unwrap_or(self.away_timeout);
                    if elapsed >= self.away_timeout {
                        self.status = PresenceStatus::Away;
                        PresenceTransition::Departed
                    } else {
                        PresenceTransition::None
                    }
                }
                PresenceStatus::Away => PresenceTransition::None,
            }
        }
    }
}

/// Parse `/proc/net/arp` content and return true if `phone_ip` or `phone_mac` is active (flags != 0x0).
pub fn is_present_in_arp(arp_contents: &str, phone_ip: &str, phone_mac: &str) -> bool {
    let want_ip = phone_ip.trim();
    let want_mac = phone_mac.trim();
    if want_ip.is_empty() && want_mac.is_empty() {
        return false;
    }
    for line in arp_contents.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        let ip = cols[0];
        let flags = cols[2];
        let mac = cols[3];
        if flags == "0x0" || mac == "00:00:00:00:00:00" {
            continue;
        }
        let ip_match = !want_ip.is_empty() && ip == want_ip;
        let mac_match = !want_mac.is_empty() && mac.eq_ignore_ascii_case(want_mac);
        if ip_match || mac_match {
            return true;
        }
    }
    false
}

async fn check_phone_seen(cfg: &PresenceConfig) -> bool {
    if !cfg.phone_ip.trim().is_empty() {
        // Quick 400ms TCP probe to iPhone lockdownd (62078) or HTTP (80) to refresh ARP cache.
        for port in [62078u16, 80u16] {
            let addr = (cfg.phone_ip.trim(), port);
            if let Ok(Ok(_)) =
                tokio::time::timeout(Duration::from_millis(400), TcpStream::connect(addr)).await
            {
                return true;
            }
        }
    }
    if let Ok(arp) = tokio::fs::read_to_string("/proc/net/arp").await {
        return is_present_in_arp(&arp, &cfg.phone_ip, &cfg.phone_mac);
    }
    false
}

pub fn spawn(bus: Bus, config: Arc<Config>, state: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let cfg: PresenceConfig = config.section("presence");
    if cfg.phone_ip.trim().is_empty() && cfg.phone_mac.trim().is_empty() {
        tracing::info!("presence: disabled (neither phone_ip nor phone_mac configured)");
        return;
    }
    rt.spawn(async move {
        let interval_s = cfg.poll_interval_s.max(5);
        let mut tracker = PresenceTracker::new(Duration::from_secs(cfg.away_timeout_s.max(30)));
        let mut ticker = tokio::time::interval(Duration::from_secs(interval_s));
        loop {
            ticker.tick().await;
            let seen = check_phone_seen(&cfg).await;
            match tracker.update(seen, Instant::now()) {
                // Do Not Disturb: no greeting and no welcome playlist.
                PresenceTransition::Arrived if bus.dnd() => {
                    tracing::info!("presence: arrived (quiet: Do Not Disturb)")
                }
                PresenceTransition::Arrived => {
                    tracing::info!("presence: welcome home triggered");
                    bus.send(Command::Speak("Welcome home!".into()));
                    if !cfg.welcome_playlist.trim().is_empty() {
                        let _ = state
                            .music
                            .play_query(cfg.welcome_playlist.trim(), false)
                            .await;
                    }
                }
                PresenceTransition::Departed => {
                    tracing::info!("presence: departure detected, stopping music");
                    state.music.stop();
                }
                PresenceTransition::None => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arp_parser_checks_flags_and_mac() {
        let arp = "\
IP address       HW type     Flags       HW address            Mask     Device
192.168.1.42     0x1         0x2         aa:bb:cc:dd:ee:ff     *        wlan0
192.168.1.99     0x1         0x0         11:22:33:44:55:66     *        wlan0
";
        assert!(is_present_in_arp(arp, "192.168.1.42", ""));
        assert!(is_present_in_arp(arp, "", "AA:BB:CC:DD:EE:FF"));
        assert!(!is_present_in_arp(arp, "192.168.1.99", ""));
    }

    #[test]
    fn tracker_hysteresis() {
        let t0 = Instant::now();
        let mut tr = PresenceTracker::new(Duration::from_secs(300));
        // Initial observation sets baseline without firing arrival.
        assert_eq!(tr.update(false, t0), PresenceTransition::None);
        // Requires 2 consecutive sightings for arrival.
        assert_eq!(
            tr.update(true, t0 + Duration::from_secs(10)),
            PresenceTransition::None
        );
        assert_eq!(
            tr.update(true, t0 + Duration::from_secs(25)),
            PresenceTransition::Arrived
        );
        // Brief drop doesn't depart immediately.
        assert_eq!(
            tr.update(false, t0 + Duration::from_secs(60)),
            PresenceTransition::None
        );
        // After away_timeout_s -> Departed.
        assert_eq!(
            tr.update(false, t0 + Duration::from_secs(330)),
            PresenceTransition::Departed
        );
    }
}
