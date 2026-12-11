//! HTTP side of the PC link: request routing, token check and the NDJSON event stream.

use super::hub::LinkHub;
use super::{hub, PING_EVERY};
use crate::services::web_panel::{respond_json, Request};
use crate::services::ServiceState;
use dexa_link::{
    decode_line, encode_line, Frame, HomepodStatus, NowPlaying, ToHomepod, ToPc, PROTOCOL_VERSION,
    TOKEN_HEADER,
};
use serde_json::json;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

/// Is this one of the PC companion link requests (the ones that carry the pairing token)?
pub(super) fn is_link_request(req: &Request) -> bool {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/link/stream") | ("POST", "/api/link/event") => true,
        // The panel's own status call has no token header and keeps its old answer.
        ("GET", "/api/status") => req.header("x-dexa-token").is_some(),
        _ => false,
    }
}

/// A PC link request that presents the valid `X-Dexa-Token`. The web server's source-address check lets exactly
/// these through from any address: the token is their own protection. No token configured = never true.
pub(in crate::services) fn token_authorized(req: &Request) -> bool {
    is_link_request(req) && hub().is_some_and(|h| h.authorized(req.header("x-dexa-token")))
}

/// Called by the web server before its own routes. Returns true when it answered the request.
pub(in crate::services) async fn early(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    let token = req.header("x-dexa-token");
    if !is_link_request(req) {
        return Ok(false);
    }
    let Some(hub) = hub().filter(|h| h.authorized(token)) else {
        tracing::warn!(
            "link: {} {} refused (missing, wrong or unconfigured token)",
            req.method,
            req.path
        );
        respond_json(
            stream,
            "403 Forbidden",
            &json!({"error": format!("forbidden: send the {TOKEN_HEADER} pairing token")}),
        )
        .await?;
        return Ok(true);
    };
    match req.path.as_str() {
        "/api/status" => {
            let power = st.power.snapshot();
            let now_playing = st.music.current_track().map(|t| NowPlaying {
                title: t.title,
                artist: Some(t.artist).filter(|a| !a.is_empty()),
                playing: true,
            });
            let status = HomepodStatus {
                protocol: PROTOCOL_VERSION,
                name: Some("Dexa HomePod".into()),
                version: Some(env!("CARGO_PKG_VERSION").into()),
                battery_percent: power
                    .available
                    .then(|| power.percent.round().clamp(0.0, 100.0) as u8),
                charging: power.available.then_some(power.charging),
                now_playing,
            };
            respond_json(stream, "200 OK", &serde_json::to_value(status)?).await?;
        }
        "/api/link/event" => match std::str::from_utf8(&req.body)
            .map_err(|e| e.to_string())
            .and_then(|t| decode_line::<ToHomepod>(t).map_err(|e| e.to_string()))
        {
            Ok(frame) => {
                hub.handle_frame(frame.msg);
                crate::services::web_panel::respond(stream, "204 No Content", "text/plain", b"")
                    .await?;
            }
            Err(e) => respond_json(stream, "400 Bad Request", &json!({"error": e})).await?,
        },
        _ => serve_stream(&hub, stream).await?,
    }
    Ok(true)
}

pub(super) async fn serve_stream(hub: &Arc<LinkHub>, stream: &mut TcpStream) -> anyhow::Result<()> {
    let peer = stream.peer_addr().ok().map(|a| a.ip());
    let (id, mut rx) = hub.open_stream(peer);
    let result = stream_loop(stream, &mut rx).await;
    hub.close_stream(id);
    result
}

pub(super) async fn stream_loop(
    stream: &mut TcpStream,
    rx: &mut mpsc::UnboundedReceiver<ToPc>,
) -> anyhow::Result<()> {
    let (mut rd, mut wr) = stream.split();
    wr.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n").await?;
    let mut tick = tokio::time::interval(PING_EVERY);
    let mut sink = [0u8; 256];
    loop {
        let msg = tokio::select! {
            _ = tick.tick() => ToPc::Ping,
            m = rx.recv() => match m { Some(m) => m, None => return Ok(()) },
            n = rd.read(&mut sink) => { if n? == 0 { return Ok(()) } else { continue } }
        };
        let line = encode_line(&Frame::new(msg)).map_err(|e| anyhow::anyhow!("{e}"))?;
        wr.write_all(line.as_bytes()).await?;
        wr.write_all(b"\n").await?;
        wr.flush().await?;
    }
}

// -------------------------------------------------------------- Wake-on-LAN
