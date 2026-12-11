//! Web Control Panel API for the feature pack (everything `web_panel.rs` does not handle itself).
//!
//! Travel & power
//! - `GET /setup`, `GET /api/wifi/scan`, `POST /api/wifi/connect`   Wi-Fi setup captive portal (#1)
//! - `GET/POST/DELETE /api/music/cache`                             offline travel music (#2)
//! - `GET/POST /api/sleep-sound`                                    white noise & sleep sounds (#4)
//! - `GET /api/power`                                               battery now + 24 h history (#5)
//! - `GET/POST /api/prefs`                                          clock face, slideshow, toggles
//!
//! Screen
//! - `GET/POST/DELETE /api/frame/photos`, `GET /api/frame/photo`    photo frame pictures (#8)

use std::sync::Arc;

use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

use crate::bus::Bus;
use crate::services::music::SleepSoundKind;
use crate::services::netsetup::{self, NetSetup};
use crate::services::web_panel::{bad_request, ok, respond, respond_json, respond_with, Request};
use crate::services::ServiceState;

fn body_json(req: &Request) -> Option<Value> {
    serde_json::from_slice::<Value>(&req.body)
        .ok()
        .filter(Value::is_object)
}

fn str_field<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

async fn server_error(stream: &mut TcpStream, e: impl std::fmt::Display) -> anyhow::Result<()> {
    respond_json(
        stream,
        "500 Internal Server Error",
        &json!({"error": e.to_string()}),
    )
    .await
}

async fn redirect(stream: &mut TcpStream, to: &str) -> anyhow::Result<()> {
    let head = format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n");
    stream.write_all(head.as_bytes()).await?;
    Ok(())
}

/// Handle one request. `Ok(false)` = not one of ours (the caller answers 404).
pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    bus: &Bus,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    match (req.method.as_str(), req.path.as_str()) {
        // ------------------------------------------------ #1 Wi-Fi setup portal
        ("GET", "/setup") => {
            respond(
                stream,
                "200 OK",
                "text/html; charset=utf-8",
                netsetup::SETUP_HTML.as_bytes(),
            )
            .await?
        }
        ("GET", "/api/wifi/scan") => {
            let info = st.net.snapshot();
            respond_json(
                stream,
                "200 OK",
                &json!({"active": info.active, "networks": st.net.networks()}),
            )
            .await?;
        }
        ("POST", "/api/wifi/connect") => {
            // Only while the setup hotspot is up: this is not a general "change my Wi-Fi" endpoint.
            if !st.net.is_active() {
                return bad_request(stream, "Wi-Fi setup is not active")
                    .await
                    .map(|_| true);
            }
            let Some(v) = body_json(req) else {
                return bad_request(stream, "invalid json").await.map(|_| true);
            };
            let (ssid, password) = (
                str_field(&v, "ssid").to_owned(),
                str_field(&v, "password").to_owned(),
            );
            if let Err(e) = NetSetup::check_credentials(&ssid, &password) {
                return bad_request(stream, &e.to_string()).await.map(|_| true);
            }
            // Answer first: joining the network takes the hotspot (and this connection) down.
            ok(stream).await?;
            let net = st.net.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                let _ = net.connect(&ssid, &password).await;
            });
        }

        // ------------------------------------------------ #2 offline music cache
        ("GET", "/api/music/cache") => {
            let cache = &st.music.cache;
            let favorites = st.music.favorites();
            let missing = favorites.iter().filter(|t| !cache.contains(&t.id)).count();
            respond_json(
                stream,
                "200 OK",
                &json!({
                    "tracks": cache.list(),
                    "bytes": cache.total_bytes(),
                    "job": cache.job(),
                    "favorites": favorites.len(),
                    "favorites_missing": missing,
                }),
            )
            .await?;
        }
        ("POST", "/api/music/cache") => {
            let Some(v) = body_json(req) else {
                return bad_request(stream, "invalid json").await.map(|_| true);
            };
            let tracks = match str_field(&v, "what") {
                "favorites" => st.music.favorites(),
                "current" => st.music.queue_state().2.into_iter().collect(),
                "queue" => st.music.queue_state().0,
                "playlist" => match st.music.playlist_tracks(str_field(&v, "playlist")).await {
                    Ok(t) => t,
                    Err(e) => return bad_request(stream, &e.to_string()).await.map(|_| true),
                },
                _ => {
                    return bad_request(
                        stream,
                        "what must be favorites, current, queue or playlist",
                    )
                    .await
                    .map(|_| true)
                }
            };
            match st.music.cache_tracks(tracks) {
                Ok(n) => respond_json(stream, "200 OK", &json!({"ok": true, "queued": n})).await?,
                Err(e) => {
                    respond_json(stream, "409 Conflict", &json!({"error": e.to_string()})).await?
                }
            }
        }
        ("DELETE", "/api/music/cache") => {
            if st.music.cache.remove(req.param("id")) {
                ok(stream).await?
            } else {
                respond_json(
                    stream,
                    "404 Not Found",
                    &json!({"error": "Not in the offline cache"}),
                )
                .await?
            }
        }

        // ------------------------------------------------ #4 sleep sounds
        ("GET", "/api/sleep-sound") => {
            respond_json(
                stream,
                "200 OK",
                &json!({
                    "current": current_sleep_sound(st),
                    "kinds": ["rain", "brown_noise", "white_noise", "ocean", "forest"],
                }),
            )
            .await?;
        }
        ("POST", "/api/sleep-sound") => {
            let Some(v) = body_json(req) else {
                return bad_request(stream, "invalid json").await.map(|_| true);
            };
            let kind = str_field(&v, "kind");
            let minutes = v
                .get("minutes")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(12 * 60);
            match start_sleep_sound(st, kind, minutes) {
                Ok(msg) => {
                    respond_json(stream, "200 OK", &json!({"ok": true, "message": msg})).await?
                }
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }

        // ------------------------------------------------ #5 power analytics
        ("GET", "/api/power") => {
            let (now, history) = (st.power.snapshot(), st.power.history());
            let runtime = now.runtime_min.map(crate::services::power::format_runtime);
            respond_json(
                stream,
                "200 OK",
                &json!({"now": now, "runtime": runtime, "history": history}),
            )
            .await?;
        }

        // ------------------------------------------------ preferences
        ("GET", "/api/prefs") => {
            respond_json(
                stream,
                "200 OK",
                &serde_json::to_value(st.prefs.snapshot())?,
            )
            .await?
        }
        ("POST", "/api/prefs") => {
            let Some(Value::Object(map)) = body_json(req) else {
                return bad_request(stream, "invalid json").await.map(|_| true);
            };
            for (key, value) in &map {
                let text = match value {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                if let Err(e) = st.prefs.set(key, &text) {
                    return bad_request(stream, &e.to_string()).await.map(|_| true);
                }
            }
            ok(stream).await?;
        }

        // ------------------------------------------------ #8 photo frame
        ("GET", "/api/frame/photos") => {
            let p = st.prefs.snapshot();
            respond_json(
                stream,
                "200 OK",
                &json!({"photos": st.frame.list(), "slideshow": p.slideshow, "interval_s": p.slideshow_interval_s}),
            )
            .await?;
        }
        ("GET", "/api/frame/photo") => {
            let name = req.param("file").to_owned();
            let thumb = req.param("thumb") == "1";
            let st2 = st.clone();
            let bytes = tokio::task::spawn_blocking(move || {
                if thumb {
                    st2.frame.thumbnail(&name)
                } else {
                    st2.frame.path_of(&name).and_then(|p| std::fs::read(p).ok())
                }
            })
            .await?;
            match bytes {
                Some(b) => respond_with(stream, "200 OK", "image/jpeg", "max-age=3600", &b).await?,
                None => respond(stream, "404 Not Found", "text/plain", b"No such photo").await?,
            }
        }
        ("POST", "/api/frame/photos") => {
            let (st2, body) = (st.clone(), req.body.clone());
            match tokio::task::spawn_blocking(move || st2.frame.add(&body)).await? {
                Ok(name) => {
                    respond_json(stream, "200 OK", &json!({"ok": true, "file": name})).await?
                }
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }
        ("DELETE", "/api/frame/photos") => match st.frame.remove(req.param("file")) {
            Ok(true) => ok(stream).await?,
            Ok(false) => {
                respond_json(stream, "404 Not Found", &json!({"error": "No such photo"})).await?
            }
            Err(e) => server_error(stream, e).await?,
        },

        // While the setup hotspot is up, phones probing for internet land on the setup page.
        ("GET", path)
            if st.net.is_active() && !path.starts_with("/api/") && !path.starts_with("/fonts/") =>
        {
            redirect(stream, "/setup").await?;
        }
        _ => {
            let _ = bus;
            return crate::services::web_cam::route(req, stream, st).await;
        }
    }
    Ok(true)
}

/// Kind of the sleep sound that is looping right now ("" = none).
pub fn current_sleep_sound(st: &ServiceState) -> String {
    st.music
        .queue_state()
        .2
        .and_then(|t| t.id.strip_prefix("sleep:").map(str::to_owned))
        .unwrap_or_default()
}

/// Start a sleep sound, or stop it with kind "" / "stop". `minutes` 0 = until stopped.
pub fn start_sleep_sound(
    st: &Arc<ServiceState>,
    kind: &str,
    minutes: u64,
) -> anyhow::Result<String> {
    if matches!(kind.trim(), "" | "stop" | "off" | "none") {
        if !current_sleep_sound(st).is_empty() {
            st.music.stop();
        }
        return Ok("Sleep sound stopped.".into());
    }
    let kind = SleepSoundKind::parse(kind)?;
    st.music
        .play_sleep_sound(kind, (minutes > 0).then_some(minutes))
}

/// `Command::SleepSound` from the touchscreen quick panel.
/// A picked sound is remembered: the bedtime routine starts it.
pub fn handle_sleep_command(st: &Arc<ServiceState>, kind: &str, minutes: u32) {
    match start_sleep_sound(st, kind, minutes as u64) {
        Ok(_) => {
            let kind = kind.trim();
            if SleepSoundKind::parse(kind).is_ok() && st.prefs.snapshot().sleep_sound != kind {
                let _ = st.prefs.set("sleep_sound", kind);
            }
        }
        Err(e) => st.bus.emit(crate::bus::Event::Toast(e.to_string())),
    }
}
