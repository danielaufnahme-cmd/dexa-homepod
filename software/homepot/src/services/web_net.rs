//! Web Control Panel API for the messaging and network services. Chained at the end of the route chain.
//!
//! - `GET  /api/net`                    link failover, hotspot (SSID, password, Wi-Fi QR text, clients), ad-block, exit node, USB-C link
//! - `POST /api/net/hotspot`            `{"on": true|false}`
//! - `POST /api/net/adblock`            `{"action": "on"|"off"|"refresh"}`
//! - `POST /api/net/exitnode`           `{"on": true|false}` (Tailscale exit node)
//! - `GET  /api/net/wifi-qr.png`        the hotspot's Wi-Fi QR code
//! - `GET  /api/watchdog`               servers and their state
//! - `POST /api/watchdog`               `{servers:[{name,kind,target,enabled}], interval_secs?, failures_to_down?}` or `{"check_now":true}`
//! - `GET  /api/ntfy`                   is ntfy set up
//! - `POST /api/ntfy`                   `{"action":"find_phone"|"test"}`
//! - `GET  /api/matrix`                 Matrix status (connected, encrypted rooms, calls)
//! - `POST /api/later/flush`           send the queue to the PC now (also automatic when the PC link connects)
//! - `GET/DELETE /api/later`            the "send to desktop later" queue (`?id=` one item, `?all=1` all)
//! - `GET  /api/clipboard`              the PC's clipboard history
//! - `GET  /api/pc`                     PC link state: connected, telemetry, drop box
//! - `POST /api/pc/chat|brightness|nightlight|screenshot|voice-note|git-sync`
//!
//! These routes, like the rest of the panel, are open to whoever can reach the panel's port (the home LAN
//! and the hotspot). The token-protected PC link endpoints are in `link.rs`.

use std::sync::Arc;

use serde_json::{json, Value};
use tokio::net::TcpStream;

use crate::services::link::{self, LinkHub};
use crate::services::watchdog::{self, ServerCfg};
use crate::services::web_panel::{bad_request, ok, respond, respond_json, Request};
use crate::services::{matrix, netsetup, ntfy, ServiceState};

fn body(req: &Request) -> Value {
    serde_json::from_slice(&req.body).unwrap_or(Value::Null)
}

async fn failed(stream: &mut TcpStream, msg: &str) -> anyhow::Result<()> {
    respond_json(stream, "502 Bad Gateway", &json!({"error": msg})).await
}

async fn with_hub(stream: &mut TcpStream) -> anyhow::Result<Option<Arc<LinkHub>>> {
    match link::hub().filter(|h| h.enabled()) {
        Some(h) => Ok(Some(h)),
        None => {
            respond_json(
                stream,
                "503 Service Unavailable",
                &json!({"error": "PC link is off (set DEXA_LINK_TOKEN in secrets.toml)"}),
            )
            .await?;
            Ok(None)
        }
    }
}

async fn queued(stream: &mut TcpStream, r: Result<(), String>) -> anyhow::Result<()> {
    match r {
        Ok(()) => ok(stream).await,
        Err(e) => respond_json(stream, "409 Conflict", &json!({"error": e})).await,
    }
}

pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    match (req.method.as_str(), req.path.as_str()) {
        // ---- network
        ("GET", "/api/net") => {
            respond_json(
                stream,
                "200 OK",
                &netsetup::overview(&st.net, &st.config, &st.data_dir).await,
            )
            .await?
        }
        ("POST", "/api/net/hotspot") => match body(req).get("on").and_then(Value::as_bool) {
            Some(on) => match netsetup::hotspot_toggle(&st.net, &st.config, &st.data_dir, on).await
            {
                Ok(msg) => {
                    respond_json(stream, "200 OK", &json!({"ok": true, "message": msg})).await?
                }
                Err(e) => failed(stream, &format!("{e:#}")).await?,
            },
            None => bad_request(stream, "Send {\"on\": true|false}").await?,
        },
        ("POST", "/api/net/adblock") => match body(req).get("action").and_then(Value::as_str) {
            Some(a) if matches!(a, "on" | "off" | "refresh") => match netsetup::adblock(a).await {
                Ok(msg) => {
                    respond_json(stream, "200 OK", &json!({"ok": true, "message": msg})).await?
                }
                Err(e) => failed(stream, &format!("{e:#}")).await?,
            },
            _ => bad_request(stream, "Send {\"action\": \"on\"|\"off\"|\"refresh\"}").await?,
        },
        ("POST", "/api/net/exitnode") => match body(req).get("on").and_then(Value::as_bool) {
            Some(on) => match netsetup::exit_node(on).await {
                Ok(msg) => {
                    respond_json(stream, "200 OK", &json!({"ok": true, "message": msg})).await?
                }
                Err(e) => failed(stream, &format!("{e:#}")).await?,
            },
            None => bad_request(stream, "Send {\"on\": true|false}").await?,
        },
        ("GET", "/api/net/wifi-qr.png") => {
            let (ssid, pass) = netsetup::hotspot_credentials(&st.config, &st.data_dir);
            let path = st.data_dir.join("state").join("hotspot_qr.png");
            let png = match netsetup::write_qr_png(&netsetup::wifi_qr_payload(&ssid, &pass), &path)
            {
                Ok(()) => tokio::fs::read(&path).await.ok(),
                Err(_) => None,
            };
            match png {
                Some(b) => respond(stream, "200 OK", "image/png", &b).await?,
                None => {
                    respond(
                        stream,
                        "500 Internal Server Error",
                        "text/plain",
                        b"QR code failed",
                    )
                    .await?
                }
            }
        }

        // ---- watchdog
        ("GET", "/api/watchdog") => {
            let v = match watchdog::instance() {
                Some(d) => d.snapshot(),
                None => json!({"enabled": false, "servers": []}),
            };
            respond_json(stream, "200 OK", &v).await?;
        }
        ("POST", "/api/watchdog") => {
            let Some(dog) = watchdog::instance() else {
                return bad_request(stream, "The watchdog is not running")
                    .await
                    .map(|_| true);
            };
            let v = body(req);
            if v.get("check_now").and_then(Value::as_bool) == Some(true) {
                dog.check_now();
                return ok(stream).await.map(|_| true);
            }
            let Some(list) = v
                .get("servers")
                .and_then(|s| serde_json::from_value::<Vec<ServerCfg>>(s.clone()).ok())
            else {
                return bad_request(
                    stream,
                    "Send {\"servers\": [{name, kind, target, enabled}]}",
                )
                .await
                .map(|_| true);
            };
            let interval = v.get("interval_secs").and_then(Value::as_u64);
            let fails = v
                .get("failures_to_down")
                .and_then(Value::as_u64)
                .map(|n| n.min(100) as u32);
            match dog.set_servers(list, interval, fails) {
                Ok(()) => respond_json(stream, "200 OK", &dog.snapshot()).await?,
                Err(e) => bad_request(stream, &e).await?,
            }
        }

        // ---- ntfy, Matrix, later queue
        ("GET", "/api/ntfy") => respond_json(stream, "200 OK", &ntfy::status_json()).await?,
        ("POST", "/api/ntfy") => match body(req).get("action").and_then(Value::as_str) {
            Some("find_phone") => match ntfy::find_phone().await {
                Ok(true) => ok(stream).await?,
                Ok(false) => {
                    respond_json(
                        stream,
                        "200 OK",
                        &json!({"ok": true, "note": "Already sent a moment ago"}),
                    )
                    .await?
                }
                Err(e) => failed(stream, &format!("{e:#}")).await?,
            },
            Some("test") => match ntfy::send(
                "Dexa HomePod",
                "Test notification from the web panel.",
                ntfy::PRIORITY_LOW,
                &["white_check_mark"],
            )
            .await
            {
                Ok(_) => ok(stream).await?,
                Err(e) => failed(stream, &format!("{e:#}")).await?,
            },
            _ => bad_request(stream, "Send {\"action\": \"find_phone\"|\"test\"}").await?,
        },
        ("GET", "/api/matrix") => respond_json(stream, "200 OK", &matrix::status_json()).await?,
        ("GET", "/api/later") => {
            let items = matrix::later().map(|q| q.list()).unwrap_or_default();
            respond_json(stream, "200 OK", &json!({"items": items})).await?;
        }
        // Send the queue to the PC now (links open there, text goes to its chat). It also runs when the PC connects.
        ("POST", "/api/later/flush") => match link::flush_later() {
            Ok((sent, left)) => {
                respond_json(
                    stream,
                    "200 OK",
                    &json!({"ok": true, "sent": sent, "left": left}),
                )
                .await?
            }
            Err(e) => respond_json(stream, "409 Conflict", &json!({"error": e})).await?,
        },
        ("DELETE", "/api/later") => {
            let Some(q) = matrix::later() else {
                return bad_request(stream, "The queue is not running")
                    .await
                    .map(|_| true);
            };
            if req.param("all") == "1" {
                respond_json(stream, "200 OK", &json!({"ok": true, "removed": q.clear()})).await?;
            } else {
                match req.param("id").parse::<u64>() {
                    Ok(id) if q.remove(id) => ok(stream).await?,
                    Ok(_) => {
                        respond_json(stream, "404 Not Found", &json!({"error": "No such item"}))
                            .await?
                    }
                    Err(_) => bad_request(stream, "Give ?id=<number> or ?all=1").await?,
                }
            }
        }

        // ---- PC link
        ("GET", "/api/clipboard") => {
            let entries = link::hub().map(|h| h.clipboard()).unwrap_or_default();
            respond_json(stream, "200 OK", &json!({"entries": entries})).await?;
        }
        ("GET", "/api/pc") => {
            let v = link::hub()
                .map(|h| h.state_json())
                .unwrap_or_else(|| json!({"enabled": false, "connected": false}));
            respond_json(stream, "200 OK", &v).await?;
        }
        ("POST", "/api/pc/chat") => {
            let Some(h) = with_hub(stream).await? else {
                return Ok(true);
            };
            match body(req).get("text").and_then(Value::as_str) {
                Some(t) => queued(stream, h.send_chat(t)).await?,
                None => bad_request(stream, "Send {\"text\": \"...\"}").await?,
            }
        }
        ("POST", "/api/pc/brightness") => {
            let Some(h) = with_hub(stream).await? else {
                return Ok(true);
            };
            let v = body(req);
            match (
                v.get("output").and_then(Value::as_str),
                v.get("percent").and_then(Value::as_u64),
            ) {
                (Some(o), Some(p)) if p <= 100 => {
                    queued(stream, h.send_brightness(o, p as u8)).await?
                }
                _ => bad_request(stream, "Send {\"output\": \"DP-1\", \"percent\": 0-100}").await?,
            }
        }
        ("POST", "/api/pc/nightlight") => {
            let Some(h) = with_hub(stream).await? else {
                return Ok(true);
            };
            let v = body(req);
            match v.get("on").and_then(Value::as_bool) {
                Some(on) => {
                    queued(
                        stream,
                        h.send_night_light(
                            on,
                            v.get("temperature")
                                .and_then(Value::as_u64)
                                .map(|t| t.min(10_000) as u32),
                        ),
                    )
                    .await?
                }
                None => {
                    bad_request(stream, "Send {\"on\": true|false, \"temperature\": 4500}").await?
                }
            }
        }
        ("POST", "/api/pc/screenshot") => {
            let Some(h) = with_hub(stream).await? else {
                return Ok(true);
            };
            match h.request_screenshot() {
                Ok(id) => {
                    respond_json(stream, "200 OK", &json!({"ok": true, "request_id": id})).await?
                }
                Err(e) => respond_json(stream, "409 Conflict", &json!({"error": e})).await?,
            }
        }
        ("POST", "/api/pc/voice-note") => {
            let Some(h) = with_hub(stream).await? else {
                return Ok(true);
            };
            match body(req).get("markdown").and_then(Value::as_str) {
                Some(md) => queued(stream, h.send_voice_note(md)).await?,
                None => bad_request(stream, "Send {\"markdown\": \"...\"}").await?,
            }
        }
        ("POST", "/api/pc/git-sync") => {
            let Some(h) = with_hub(stream).await? else {
                return Ok(true);
            };
            match h.request_git_sync() {
                Ok(id) => {
                    respond_json(stream, "200 OK", &json!({"ok": true, "request_id": id})).await?
                }
                Err(e) => respond_json(stream, "409 Conflict", &json!({"error": e})).await?,
            }
        }
        _ => return crate::services::web_daily::route(req, stream, st).await,
    }
    Ok(true)
}
