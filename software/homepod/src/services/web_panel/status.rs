//! Panel routes for device status and the two-step software update (`/api/status`, `/api/update/request`).

use std::sync::Arc;

use serde_json::json;
use tokio::net::TcpStream;

use super::http::{respond_json, Request};
use crate::bus::{Bus, Command, Event};
use crate::services::ServiceState;

/// Runs the actual OTA update ONLY after the user taps "Confirm Update" on the physical touchscreen.
pub fn spawn_confirmed_ota_update(bus: Bus, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        bus.emit(Event::UpdateStatus("Updating software...".into()));
        bus.emit(Event::Toast("Updating Dexa HomePod...".into()));

        let status = tokio::process::Command::new("sh")
            .arg("-c")
            .arg("git pull --ff-only && cargo build --release")
            .status()
            .await;

        match status {
            Ok(s) if s.success() => {
                bus.emit(Event::UpdateStatus("Update complete! Restarting...".into()));
                bus.emit(Event::Toast("Update complete!".into()));
            }
            Ok(s) => {
                let msg = format!("Update failed (exit {})", s.code().unwrap_or(-1));
                bus.emit(Event::UpdateStatus(msg.clone()));
                bus.emit(Event::Toast(msg));
            }
            Err(e) => {
                let msg = format!("Update error: {e}");
                bus.emit(Event::UpdateStatus(msg.clone()));
                bus.emit(Event::Toast(msg));
            }
        }
    });
}

/// Answer the status and update routes; `false` when the request is not one of them.
pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    bus: &Bus,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/status") => {
            let dir = st.data_dir.clone();
            let s = tokio::task::spawn_blocking(move || {
                crate::services::health::read_system_status(&dir)
            })
            .await?;
            let payload = json!({
                "version": env!("CARGO_PKG_VERSION"),
                "cpu_temp_c": s.cpu_temp_c,
                "rss_mb": s.rss_mb,
                "wifi_link_pct": s.wifi_link_pct,
                "disk_free_mb": s.disk_free_mb,
                "disk_total_mb": s.disk_total_mb,
                "uptime_s": s.uptime_s,
                "load_1m": s.load_1m,
                // Mistakes found in config.toml at start-up (the defaults are used for those); empty = fine.
                "config_problems": st.config.problems,
            });
            respond_json(stream, "200 OK", &payload).await?;
        }
        ("POST", "/api/update/request") => {
            // 2-Step OTA Update: pop up confirmation on the physical touchscreen!
            bus.emit(Event::WakeScreen);
            bus.send(Command::RequestUpdate {
                version: "latest (git main)".into(),
                summary: "Tap Confirm Update on the Dexa HomePod screen to pull and install."
                    .into(),
            });
            respond_json(
                stream,
                "200 OK",
                &json!({"ok": true, "status": "waiting_for_screen_confirmation"}),
            )
            .await?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}
