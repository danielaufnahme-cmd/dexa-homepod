//! One connection of the panel: access check, PC-link and privacy-lock gates, then the route modules in turn.

use std::sync::Arc;

use serde_json::json;
use tokio::net::TcpStream;

use super::http::{read_request, respond, respond_json, respond_with};
use super::{access, dashboard, PANEL_FONT};
use crate::bus::Bus;
use crate::services::ServiceState;

/// `peer` is the address of the TCP connection itself (never a header); tests pass their own.
pub(super) async fn handle_conn(
    mut stream: TcpStream,
    peer: std::net::IpAddr,
    bus: Bus,
    st: Arc<ServiceState>,
    access: Arc<access::Access>,
) -> anyhow::Result<()> {
    let Some(req) = read_request(&mut stream).await? else {
        return Ok(());
    };
    let stream = &mut stream;

    // Tailscale-only: one check before every route. See `access::Access::allows`.
    if !access.allows(peer, &req, &st) {
        access.log_denied(peer, &req);
        return respond_json(
            stream,
            "403 Forbidden",
            &json!({"error": "forbidden: this panel is only reachable over Tailscale"}),
        )
        .await;
    }

    // PC link (token-protected) endpoints answer before the panel's own routes.
    if crate::services::link::early(&req, stream, &st).await? {
        return Ok(());
    }

    // Privacy lock: protected areas answer 423 until Face ID or the PIN opens them.
    if let Some(area) = crate::services::lock::path_area(&req.path) {
        if !crate::services::lock::allowed(area) {
            return respond_json(
                stream,
                "423 Locked",
                &json!({"error": "Locked: use Face ID or your PIN", "area": area.name()}),
            )
            .await;
        }
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") if st.net.is_active() => {
            respond(
                stream,
                "200 OK",
                "text/html; charset=utf-8",
                crate::services::netsetup::SETUP_HTML.as_bytes(),
            )
            .await?;
        }
        ("GET", "/") => {
            respond(
                stream,
                "200 OK",
                "text/html; charset=utf-8",
                dashboard().as_bytes(),
            )
            .await?;
        }
        ("GET", "/fonts/PublicSans.ttf") => {
            respond_with(stream, "200 OK", "font/ttf", "max-age=86400", PANEL_FONT).await?;
        }
        _ => {
            if !super::settings::route(&req, stream, &bus, &st).await?
                && !super::faces::route(&req, stream, &st).await?
                && !super::wallpapers::route(&req, stream, &bus, &st).await?
                && !super::status::route(&req, stream, &bus, &st).await?
                && !crate::services::web_api::route(&req, stream, &bus, &st).await?
                && !crate::services::web_media::route(&req, stream, &st).await?
                && !crate::services::web_tools::route(&req, stream, &st).await?
                && !crate::services::web_school::route(&req, stream, &st).await?
            {
                respond(stream, "404 Not Found", "text/plain", b"Not Found").await?;
            }
        }
    }
    Ok(())
}
