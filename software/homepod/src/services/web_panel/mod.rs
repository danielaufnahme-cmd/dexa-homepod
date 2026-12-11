//! Local Web Control Panel (`http://homepod:8080`) (#12).
//!
//! Lightweight async HTTP server built directly on `tokio::net::TcpListener`.
//! Bound to `0.0.0.0:8080`, but a central source-address check (`access`) answers 403 to everyone who is not on
//! this machine or on the Tailscale network (plus the optional `[web] allowed_networks`), see below.
//!
//! - `GET/POST /api/settings`            display, clock, night mode and audio settings
//! - `GET /api/wallpapers`, `GET /api/wallpapers/thumb`, `POST /api/wallpapers/select`
//! - `POST /api/wallpaper`               custom JPG/PNG upload
//! - `GET/POST /api/vision`              camera, Face ID toggles and gesture mapper
//! - `GET/DELETE /api/faces`, `GET /api/faces/photo`,
//!   `POST /api/faces/enroll`, `POST /api/faces/enroll-camera`
//! - `GET /api/camera/snapshot`          live camera preview
//! - `GET /api/status`                   device health
//! - `POST /api/update/request`          2-step OTA update (confirmed on the touchscreen)

use std::sync::Arc;

use tokio::net::TcpListener;

use crate::bus::Bus;
use crate::services::ServiceState;

pub mod access;
mod faces;
mod http;
mod page;
mod routes;
mod settings;
mod status;
mod wallpapers;

use page::dashboard;
use routes::handle_conn;

pub(super) use http::{bad_request, ok, respond, respond_json, respond_with, Request};
#[cfg(test)]
pub(crate) use page::dashboard as served_page;
pub use status::spawn_confirmed_ota_update;

const DEFAULT_BIND: &str = "0.0.0.0:8080";
/// The panel's typeface (the same Public Sans the touchscreen uses).
const PANEL_FONT: &[u8] = include_bytes!("../../../assets/fonts/PublicSans.ttf");

/// Start the panel's HTTP server on `HOMEPOD_WEB_BIND` (default `0.0.0.0:8080`).
pub fn spawn(bus: Bus, st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let bind_addr = std::env::var("HOMEPOD_WEB_BIND").unwrap_or_else(|_| DEFAULT_BIND.to_owned());
    let access = Arc::new(access::Access::from_config(&st.config));
    rt.spawn(async move {
        let listener = match TcpListener::bind(&bind_addr).await {
            Ok(l) => {
                tracing::info!("HomePod Web Control Panel listening on http://{bind_addr}");
                l
            }
            Err(e) => {
                tracing::warn!("Web Control Panel bind failed on {bind_addr}: {e}");
                return;
            }
        };

        loop {
            match listener.accept().await {
                Ok((stream, peer)) => {
                    let b = bus.clone();
                    let s = st.clone();
                    let a = access.clone();
                    tokio::spawn(async move {
                        let _ = handle_conn(stream, peer.ip(), b, s, a).await;
                    });
                }
                Err(e) => {
                    tracing::warn!("web_panel accept error: {e}");
                }
            }
        }
    });
}

#[cfg(test)]
mod tests;
