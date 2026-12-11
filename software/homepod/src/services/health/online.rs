//! Connectivity monitor (`Event::Offline`), the local address and the periodic system-stats event.

use super::status::read_system_status;
use crate::bus::{Bus, Event};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpStream;

pub(super) async fn check_online() -> bool {
    let targets: [SocketAddr; 2] = [([1, 1, 1, 1], 443).into(), ([8, 8, 8, 8], 53).into()];
    check_online_at(&targets, Duration::from_secs(3)).await
}

/// Can any of `targets` be reached within `limit` each? (Split out so a test can point it at a closed port.)
pub async fn check_online_at(targets: &[SocketAddr], limit: Duration) -> bool {
    for addr in targets {
        if let Ok(Ok(_)) = tokio::time::timeout(limit, TcpStream::connect(addr)).await {
            return true;
        }
    }
    false
}

/// Spawn lightweight connectivity check every 60s emitting `Event::Offline(bool)`.
pub fn spawn(bus: Bus, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        let mut last_offline: Option<bool> = None;
        let mut rx = bus.subscribe();
        loop {
            let offline = !check_online().await;
            if last_offline != Some(offline) {
                last_offline = Some(offline);
                bus.emit(Event::Offline(offline));
            }
            // Check again sooner while offline, so the cloud voice comes back quickly.
            let wait = Duration::from_secs(if offline { 15 } else { 60 });
            let sleep = tokio::time::sleep(wait);
            tokio::pin!(sleep);
            loop {
                tokio::select! {
                    _ = &mut sleep => break,
                    // The voice loop also reports what it sees: keep in step with it.
                    ev = rx.recv() => match ev {
                        Ok(Event::Offline(off)) => last_offline = Some(off),
                        Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    },
                }
            }
        }
    });
}

/// This device's address on the local network (no packet is sent to find it).
pub fn local_ip() -> String {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("192.0.2.1:9")?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_default()
}

/// Emit `Event::SystemStats` every 10 s for the stats home card (#9).
pub fn spawn_stats(bus: Bus, data_dir: std::path::PathBuf, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(10));
        loop {
            ticker.tick().await;
            let dir = data_dir.clone();
            let Ok(s) = tokio::task::spawn_blocking(move || read_system_status(&dir)).await else {
                continue;
            };
            bus.emit(Event::SystemStats(crate::bus::SystemStats {
                cpu_temp_c: s.cpu_temp_c.unwrap_or(0.0),
                load_1m: s.load_1m.unwrap_or(0.0),
                rss_mb: s.rss_mb.unwrap_or(0.0),
                wifi_pct: s.wifi_link_pct.unwrap_or(0),
                disk_free_mb: s.disk_free_mb.unwrap_or(0),
                uptime_s: s.uptime_s.unwrap_or(0),
                ip: local_ip(),
            }));
        }
    });
}
