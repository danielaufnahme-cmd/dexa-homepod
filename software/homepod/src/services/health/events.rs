//! Turns events other services already send into problem-log entries.

use super::problems::{init_log, report};
use super::view::current_view;
use crate::bus::{Bus, Event};
use std::path::PathBuf;
use std::time::Duration;

/// Turn events other services already send into problem entries, so the watchdog, the guards and the update
/// check show up on the Health page without being changed. (The backup and the guards also call [`report`].)
pub fn spawn_log(bus: Bus, data_dir: PathBuf, rt: &tokio::runtime::Handle) {
    init_log(&data_dir);
    // The "ready" marker `deploy/update.sh` waits for: written a few seconds after start-up, once the event loop runs.
    let marker_dir = data_dir.join("health");
    rt.spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let _ = std::fs::create_dir_all(&marker_dir);
        let _ = std::fs::write(
            marker_dir.join("ready"),
            format!("{}\n", chrono::Local::now().to_rfc3339()),
        );
    });
    let mut rx = bus.subscribe();
    let mut cmds = bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            let ev = tokio::select! {
                e = rx.recv() => e,
                c = cmds.recv() => {
                    match c {
                        Ok(crate::bus::Command::HealthRefresh) => {
                            let dir = data_dir.clone();
                            if let Ok(v) = tokio::task::spawn_blocking(move || current_view(&dir, 30)).await {
                                bus.emit(Event::HealthReport(v));
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        _ => {}
                    }
                    continue;
                }
            };
            match ev {
                Ok(Event::Notification { kind, title, text }) if kind == "watchdog" && (title.contains("DOWN") || title.contains("certificate")) => {
                    report("service", "watchdog", &format!("{title}: {text}"));
                }
                Ok(Event::UrgentAlert { title, body }) => report("guard", "guards", &format!("{title}: {body}")),
                Ok(Event::Offline(true)) => report("network", "connectivity", "No internet connection (the device keeps working offline)"),
                Ok(Event::UpdateStatus(msg)) if msg.to_lowercase().contains("fail") || msg.to_lowercase().contains("error") => report("update", "update", &msg),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                _ => {}
            }
        }
    });
}
