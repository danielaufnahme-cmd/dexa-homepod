//! Web Control Panel API: Remote DJ, status LEDs, alarms and hardware diagnostics.
//!
//! - `GET /api/music/state`, `POST /api/music/search|play|queue|queue/reorder|seek|control`,
//!   `DELETE /api/music/queue`                                   Remote DJ (#23)
//! - `GET/POST /api/leds`                                        LED colours (#21)
//! - `GET /api/alarms`, `POST /api/alarms/oversleep`             anti-oversleep per alarm (#22)
//! - `GET /api/diag/status`, `POST /api/diag/speaker-sweep|led-test|touch-test|camera-test`   (#25)

use std::sync::Arc;

use serde_json::{json, Value};
use tokio::net::TcpStream;

use crate::bus::{Command, Track};
use crate::services::web_panel::{bad_request, ok, respond_json, Request};
use crate::services::{diag, ServiceState};

fn body_json(req: &Request) -> Value {
    serde_json::from_slice(&req.body).unwrap_or(Value::Null)
}

fn track_of(v: &Value) -> Option<Track> {
    serde_json::from_value(v.get("track")?.clone()).ok()
}

fn music_state(st: &ServiceState) -> Value {
    let (queue, pos, current, playing, position_s) = st.music.queue_state();
    json!({
        "current": current, "playing": playing, "position_s": position_s,
        "queue": queue, "queue_pos": pos,
        "volume": st.music.current_volume(),
        "favorites": st.music.favorites(),
    })
}

async fn music_play(st: &Arc<ServiceState>, v: &Value) -> anyhow::Result<Value> {
    if let Some(index) = v.get("index").and_then(Value::as_u64) {
        return Ok(json!({"ok": true, "track": st.music.play_index(index as usize).await?}));
    }
    if let Some(tracks) = v.get("tracks") {
        let tracks: Vec<Track> = serde_json::from_value(tracks.clone())?;
        let start = v.get("start").and_then(Value::as_u64).unwrap_or(0) as usize;
        return Ok(json!({"ok": true, "track": st.music.play_tracks(tracks, start).await?}));
    }
    if let Some(track) = track_of(v) {
        return Ok(json!({"ok": true, "track": st.music.play_tracks(vec![track], 0).await?}));
    }
    let query = v.get("query").and_then(Value::as_str).unwrap_or("").trim();
    anyhow::ensure!(
        !query.is_empty(),
        "Send a track, an index in the queue, or a query"
    );
    Ok(json!({"ok": true, "message": st.music.play_query(query, false).await?}))
}

async fn music_control(st: &Arc<ServiceState>, v: &Value) -> anyhow::Result<()> {
    match v.get("action").and_then(Value::as_str).unwrap_or("") {
        "toggle" => {
            st.music.toggle_play();
        }
        "next" => {
            st.music.next_track().await?;
        }
        "prev" => {
            st.music.prev_track().await?;
        }
        "favorite" => st.bus.send(Command::MusicToggleFavorite),
        "volume" => {
            let value = v
                .get("value")
                .and_then(Value::as_f64)
                .ok_or_else(|| anyhow::anyhow!("volume needs a value from 0 to 1"))?;
            st.bus
                .send(Command::SetVolume(value.clamp(0.0, 1.0) as f32));
        }
        other => anyhow::bail!("Unknown action '{other}' (toggle, next, prev, favorite, volume)"),
    }
    Ok(())
}

pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    let v = if req.method == "POST" {
        body_json(req)
    } else {
        Value::Null
    };
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/music/state") => respond_json(stream, "200 OK", &music_state(st)).await?,
        ("POST", "/api/music/search") => {
            let query = v.get("query").and_then(Value::as_str).unwrap_or("");
            match st.music.search(query, 12).await {
                Ok(tracks) => respond_json(stream, "200 OK", &json!({"tracks": tracks})).await?,
                Err(e) => bad_request(stream, &format!("{e:#}")).await?,
            }
        }
        ("POST", "/api/music/play") => match music_play(st, &v).await {
            Ok(r) => respond_json(stream, "200 OK", &r).await?,
            Err(e) => bad_request(stream, &format!("{e:#}")).await?,
        },
        ("POST", "/api/music/queue") => match track_of(&v) {
            Some(track) => match st
                .music
                .enqueue(
                    track,
                    v.get("next").and_then(Value::as_bool).unwrap_or(false),
                )
                .await
            {
                Ok(at) => respond_json(stream, "200 OK", &json!({"ok": true, "index": at})).await?,
                Err(e) => bad_request(stream, &format!("{e:#}")).await?,
            },
            None => bad_request(stream, "Send {\"track\": …}").await?,
        },
        ("POST", "/api/music/queue/reorder") => {
            let index = |key: &str| v.get(key).and_then(Value::as_u64).map(|n| n as usize);
            match (index("from"), index("to")) {
                (Some(from), Some(to)) => match st.music.reorder_queue(from, to) {
                    Ok(()) => respond_json(stream, "200 OK", &music_state(st)).await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                },
                _ => bad_request(stream, "Send {\"from\": n, \"to\": m}").await?,
            }
        }
        ("DELETE", "/api/music/queue") => match req.param("index").parse::<usize>() {
            Ok(i) => match st.music.remove_from_queue(i) {
                Ok(()) => ok(stream).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            },
            Err(_) => bad_request(stream, "index must be a number").await?,
        },
        ("POST", "/api/music/seek") => match v.get("position_s").and_then(Value::as_f64) {
            Some(pos) if pos >= 0.0 => {
                st.music.seek(pos);
                ok(stream).await?
            }
            _ => bad_request(stream, "Send {\"position_s\": seconds}").await?,
        },
        ("POST", "/api/music/control") => match music_control(st, &v).await {
            Ok(()) => respond_json(stream, "200 OK", &music_state(st)).await?,
            Err(e) => bad_request(stream, &format!("{e:#}")).await?,
        },

        ("GET", "/api/leds") => {
            respond_json(
                stream,
                "200 OK",
                &json!({"colors": st.leds.colors(), "available": st.leds.available()}),
            )
            .await?;
        }
        ("POST", "/api/leds") => match st.leds.set_colors(&v) {
            Ok(c) => respond_json(stream, "200 OK", &serde_json::to_value(c)?).await?,
            Err(e) => bad_request(stream, &e.to_string()).await?,
        },

        ("GET", "/api/alarms") => {
            let (_, alarms, _) = st.timers.list_all();
            respond_json(stream, "200 OK", &json!({"alarms": alarms, "anti_oversleep_all": st.prefs.snapshot().anti_oversleep})).await?;
        }
        ("POST", "/api/alarms/oversleep") => {
            let (id, on) = (
                v.get("id").and_then(Value::as_u64),
                v.get("on").and_then(Value::as_bool).unwrap_or(true),
            );
            match id.map(|id| st.timers.set_alarm_anti_oversleep(id, on)) {
                Some(Ok(true)) => ok(stream).await?,
                Some(Ok(false)) => {
                    respond_json(stream, "404 Not Found", &json!({"error": "No such alarm"}))
                        .await?
                }
                Some(Err(e)) => bad_request(stream, &e.to_string()).await?,
                None => bad_request(stream, "Send {\"id\": n, \"on\": true}").await?,
            }
        }

        ("GET", "/api/diag/status") => {
            respond_json(stream, "200 OK", &diag::status(st).await).await?
        }
        ("POST", "/api/diag/speaker-sweep") => {
            diag::speaker_sweep(st);
            ok(stream).await?;
        }
        ("POST", "/api/diag/led-test") => match st.leds.test() {
            Ok(()) => ok(stream).await?,
            Err(e) => bad_request(stream, &e.to_string()).await?,
        },
        ("POST", "/api/diag/touch-test") => {
            diag::touch_test(st, v.get("on").and_then(Value::as_bool).unwrap_or(true));
            ok(stream).await?;
        }
        ("POST", "/api/diag/camera-test") => match diag::camera_test(st).await {
            Ok(r) => respond_json(stream, "200 OK", &r).await?,
            Err(e) => bad_request(stream, &format!("{e:#}")).await?,
        },
        _ => return crate::services::web_meet::route(req, stream, st).await,
    }
    Ok(true)
}
