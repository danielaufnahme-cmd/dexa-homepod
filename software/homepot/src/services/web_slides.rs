//! Web Control Panel API for the top-level slides (see `services/slides.rs`).
//!
//! - `GET /api/notifications`            the feed, newest first
//! - `DELETE /api/notifications[?id=N]`  clear the feed, or remove one entry
//! - `GET /api/cheatsheets`              list; `?name=x` the parsed sheet; `?name=x&raw=1` the file itself
//! - `POST /api/cheatsheets`             `{"name": "keys.md", "text": "…"}` or `{"name": "board.png", "data_base64": "…"}`
//! - `DELETE /api/cheatsheets?name=x`    take a sheet off the slide (moved to `cheatsheets/.removed/`)
//! - `GET /api/deck`                     tiles + icon names; `POST /api/deck` `{"tiles": [...]}` or `{"reset": true}`
//! - `GET /api/watchlist`                FX + watchlist with the last quotes; `POST` `{"symbol": "TSLA"}`;
//!                                       `DELETE ?symbol=TSLA`

use std::sync::Arc;

use base64::Engine;
use serde_json::{json, Value};
use tokio::net::TcpStream;

use crate::services::slides::{self, DeckTile};
use crate::services::web_panel::{bad_request, ok, respond, respond_json, Request};
use crate::services::ServiceState;

async fn not_found(stream: &mut TcpStream, what: &str) -> anyhow::Result<()> {
    respond_json(
        stream,
        "404 Not Found",
        &json!({"ok": false, "error": format!("No such {what}")}),
    )
    .await
}

pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    let body = || serde_json::from_slice::<Value>(&req.body).unwrap_or(Value::Null);
    match (req.method.as_str(), req.path.as_str()) {
        // ---- notification feed
        ("GET", "/api/notifications") => {
            respond_json(
                stream,
                "200 OK",
                &json!({ "items": st.slides.notifications(), "max": slides::FEED_MAX }),
            )
            .await?
        }
        ("DELETE", "/api/notifications") => match req.param("id") {
            "" => {
                st.slides.clear_notifications();
                ok(stream).await?
            }
            id => match id.parse::<u64>() {
                Ok(n) if st.slides.remove_notification(n) => ok(stream).await?,
                _ => not_found(stream, "notification").await?,
            },
        },

        // ---- cheat sheets
        ("GET", "/api/cheatsheets") => {
            let dir = st.slides.cheat_dir();
            match req.param("name") {
                "" => respond_json(stream, "200 OK", &json!({ "sheets": slides::list_cheatsheets(&dir), "max_bytes": slides::CHEAT_MAX_BYTES })).await?,
                name => {
                    let view = slides::read_cheatsheet(&dir, name);
                    if !view.error.is_empty() {
                        not_found(stream, "cheat sheet").await?;
                    } else if req.param("raw") == "1" {
                        let path = dir.join(&view.name);
                        let bytes = tokio::fs::read(&path).await.unwrap_or_default();
                        let ctype = match view.name.rsplit('.').next().unwrap_or("") {
                            "png" => "image/png",
                            "jpg" | "jpeg" => "image/jpeg",
                            "md" => "text/markdown; charset=utf-8",
                            _ => "text/plain; charset=utf-8",
                        };
                        respond(stream, "200 OK", ctype, &bytes).await?;
                    } else {
                        respond_json(stream, "200 OK", &serde_json::to_value(view)?).await?;
                    }
                }
            }
        }
        ("POST", "/api/cheatsheets") => {
            let v = body();
            let name = v.get("name").and_then(Value::as_str).unwrap_or("");
            let bytes = if let Some(text) = v.get("text").and_then(Value::as_str) {
                Ok(text.as_bytes().to_vec())
            } else if let Some(b64) = v.get("data_base64").and_then(Value::as_str) {
                // Accept a data URL ("data:image/png;base64,....") as well.
                let raw = b64.split_once(',').map(|(_, d)| d).unwrap_or(b64);
                base64::engine::general_purpose::STANDARD
                    .decode(raw.trim())
                    .map_err(|_| "The file data is not valid base64".to_string())
            } else {
                Err("Send {\"name\": \"x.md\", \"text\": \"…\"} or {\"name\": \"x.png\", \"data_base64\": \"…\"}".to_string())
            };
            match bytes {
                Err(e) => bad_request(stream, &e).await?,
                Ok(bytes) => {
                    let dir = st.slides.cheat_dir();
                    let n = name.to_owned();
                    match tokio::task::spawn_blocking(move || {
                        slides::save_cheatsheet(&dir, &n, &bytes)
                    })
                    .await?
                    {
                        Ok(stored) => {
                            st.slides.emit_cheatsheets();
                            respond_json(stream, "200 OK", &json!({"ok": true, "name": stored}))
                                .await?
                        }
                        Err(e) => bad_request(stream, &e.to_string()).await?,
                    }
                }
            }
        }
        ("DELETE", "/api/cheatsheets") => {
            match slides::remove_cheatsheet(&st.slides.cheat_dir(), req.param("name")) {
                Ok(true) => {
                    st.slides.emit_cheatsheets();
                    ok(stream).await?
                }
                Ok(false) => not_found(stream, "cheat sheet").await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }

        // ---- Stream Deck
        ("GET", "/api/deck") => {
            respond_json(stream, "200 OK", &deck_json(&st.slides.deck())).await?
        }
        ("POST", "/api/deck") => {
            let v = body();
            let tiles: Result<Vec<DeckTile>, String> =
                if v.get("reset").and_then(Value::as_bool) == Some(true) {
                    Ok(slides::default_deck())
                } else {
                    match v.get("tiles") {
                        Some(t) => serde_json::from_value(t.clone())
                            .map_err(|e| format!("Tiles are not valid: {e}")),
                        None => Err("Send {\"tiles\": [...]} or {\"reset\": true}".into()),
                    }
                };
            match tiles.map(|t| st.slides.set_deck(t).map_err(|e| e.to_string())) {
                Ok(Ok(saved)) => respond_json(stream, "200 OK", &deck_json(&saved)).await?,
                Ok(Err(e)) | Err(e) => bad_request(stream, &e).await?,
            }
        }

        // ---- markets
        ("GET", "/api/watchlist") => respond_json(stream, "200 OK", &markets_json(st)).await?,
        ("POST", "/api/watchlist") => {
            let v = body();
            match st
                .slides
                .watch_add(v.get("symbol").and_then(Value::as_str).unwrap_or(""))
            {
                Ok(_) => respond_json(stream, "200 OK", &markets_json(st)).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }
        ("DELETE", "/api/watchlist") => match st.slides.watch_remove(req.param("symbol")) {
            Ok(true) => respond_json(stream, "200 OK", &markets_json(st)).await?,
            Ok(false) => not_found(stream, "ticker").await?,
            Err(e) => bad_request(stream, &e.to_string()).await?,
        },
        _ => return crate::services::web_net::route(req, stream, st).await,
    }
    Ok(true)
}

fn deck_json(tiles: &[DeckTile]) -> Value {
    json!({
        "tiles": tiles,
        "icons": slides::DECK_ICONS,
        "max_tiles": slides::DECK_MAX_TILES,
        "actions": ["macro", "wol", "restart_pc", "screenshot_qr", "audio_switch", "lock_pc"],
    })
}

fn markets_json(st: &Arc<ServiceState>) -> Value {
    let snap = st.slides.market_snapshot();
    json!({
        "watchlist": st.slides.watchlist(),
        "fx": snap.fx,
        "stocks": snap.stocks,
        "updated": snap.updated,
        "stale": snap.stale,
        "max": slides::WATCHLIST_MAX,
    })
}
