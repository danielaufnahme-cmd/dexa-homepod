//! Web Control Panel API for the Tools tab. Chained at the end of the route chain (after `web_media`).
//!
//! There is NO terminal endpoint: the terminal exists on the device screen only.
//!
//! - `GET  /api/tunnels`                saved SSH servers (port forwards optional) with live state · `POST /api/tunnels {id?,name,host,user,port,forwards,key_path,expose}`
//!   `POST /api/tunnels/start {id}` · `.../stop {id}` · `DELETE /api/tunnels?id=`            [lock area: tunnels]
//!   quick commands of a server: `POST /api/tunnels/commands {id, command: {id?, name, command}}` (id 0 = new)
//!   · `DELETE /api/tunnels/commands?id=&cmd=` (they run on the device screen only)
//! - `GET  /api/cinema`                 library with resume marks and the playback state · `POST /api/cinema/scan`
//!   `POST /api/cinema/play {id}` · `.../ctl {action,value}` · `.../watched {id,watched}`   [lock area: desktop]
//! - `GET  /api/usb`                    ejectable USB partitions · `POST /api/usb/eject {device}` (one drive; no "eject all")
//! - `GET  /api/hotspot`                on, name, clients, ad-block, exit node · `POST /api/hotspot/off`
//! - `GET  /api/mixer[?refresh=1]`      app streams, monitor, night light, PC outputs · `POST /api/mixer/stream {id,percent?,muted?}`
//!   `POST /api/mixer/monitor {percent}` · `.../nightlight {on,temperature}` · `.../pc/brightness {output,percent}` · `.../pc/nightlight {on,temperature}`
//!
//! Open to whoever can reach the panel's port, like the rest of the panel; the protected areas answer 423 while the lock is closed.

use std::sync::Arc;

use serde_json::{json, Value};
use tokio::net::TcpStream;

use crate::bus::Command;
use crate::services::tooltypes::{SavedCommand, TunnelSpec};
use crate::services::web_panel::{bad_request, ok, respond_json, Request};
use crate::services::{toolhub, ServiceState};

fn body(req: &Request) -> Value {
    serde_json::from_slice(&req.body).unwrap_or(Value::Null)
}

async fn err(stream: &mut TcpStream, status: &str, msg: &str) -> anyhow::Result<()> {
    respond_json(stream, status, &json!({"error": msg})).await
}

fn jv<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    let t = &st.tools;
    match (req.method.as_str(), req.path.as_str()) {
        // ---- tunnels
        ("GET", "/api/tunnels") => respond_json(stream, "200 OK", &json!({"tunnels": t.tunnels.list(), "ssh_available": toolhub::binary_exists("ssh")})).await?,
        ("POST", "/api/tunnels") => match serde_json::from_value::<TunnelSpec>(body(req)) {
            Ok(spec) => match t.tunnels.save(spec) {
                Ok(saved) => respond_json(stream, "200 OK", &json!({"ok": true, "tunnel": saved})).await?,
                Err(e) => err(stream, "400 Bad Request", &e.to_string()).await?,
            },
            Err(_) => bad_request(stream, "Send {\"name\", \"host\", \"user\", \"port\", \"forwards\": [{\"kind\", \"bind\", \"target\"}]}").await?,
        },
        ("POST", "/api/tunnels/commands") => {
            let b = body(req);
            let id = b.get("id").and_then(Value::as_u64).unwrap_or(0);
            match b.get("command").cloned().map(serde_json::from_value::<SavedCommand>) {
                Some(Ok(c)) => match t.tunnels.save_command(id, c) {
                    Ok(saved) => respond_json(stream, "200 OK", &json!({"ok": true, "command": saved})).await?,
                    Err(e) => err(stream, "400 Bad Request", &e.to_string()).await?,
                },
                _ => bad_request(stream, "Send {\"id\": 1, \"command\": {\"name\", \"command\"}}").await?,
            }
        }
        ("DELETE", "/api/tunnels/commands") => match (req.param("id").parse::<u64>(), req.param("cmd").parse::<u32>()) {
            (Ok(id), Ok(cmd)) => match t.tunnels.delete_command(id, cmd) {
                Ok(true) => ok(stream).await?,
                _ => err(stream, "404 Not Found", "No such command").await?,
            },
            _ => bad_request(stream, "Add ?id=&cmd=").await?,
        },
        ("POST", "/api/tunnels/start") => match body(req).get("id").and_then(Value::as_u64) {
            Some(id) => match t.tunnels.start(id) {
                Ok(()) => ok(stream).await?,
                Err(e) => err(stream, "409 Conflict", &e.to_string()).await?,
            },
            None => bad_request(stream, "Send {\"id\": 1}").await?,
        },
        ("POST", "/api/tunnels/stop") => match body(req).get("id").and_then(Value::as_u64) {
            Some(id) => {
                t.tunnels.stop(id);
                ok(stream).await?
            }
            None => bad_request(stream, "Send {\"id\": 1}").await?,
        },
        ("DELETE", "/api/tunnels") => match req.param("id").parse::<u64>() {
            Ok(id) => match t.tunnels.delete(id) {
                Ok(true) => ok(stream).await?,
                _ => err(stream, "404 Not Found", "No such tunnel").await?,
            },
            Err(_) => bad_request(stream, "Add ?id=").await?,
        },

        // ---- cinema
        ("GET", "/api/cinema") => respond_json(stream, "200 OK", &json!({"library": t.cinema.library_view(), "playback": t.cinema.playback()})).await?,
        ("POST", "/api/cinema/scan") => {
            st.bus.send(Command::CinemaScan);
            ok(stream).await?
        }
        ("POST", "/api/cinema/play") => match t.cinema.play(str_of(&body(req), "id")) {
            Ok(()) => ok(stream).await?,
            Err(e) => err(stream, "409 Conflict", &e.to_string()).await?,
        },
        ("POST", "/api/cinema/ctl") => {
            let b = body(req);
            let action = str_of(&b, "action");
            let value = b.get("value").and_then(Value::as_f64).unwrap_or(0.0);
            let r = match action {
                "stop" => {
                    t.cinema.stop();
                    Ok(())
                }
                "next" => t.cinema.next(),
                _ => t.cinema.ctl(action, value),
            };
            match r {
                Ok(()) => ok(stream).await?,
                Err(e) => err(stream, "409 Conflict", &e.to_string()).await?,
            }
        }
        ("POST", "/api/cinema/watched") => {
            let b = body(req);
            t.cinema.set_watched(str_of(&b, "id"), b.get("watched").and_then(Value::as_bool).unwrap_or(true));
            ok(stream).await?
        }

        // ---- USB drives
        ("GET", "/api/usb") => {
            let list = crate::services::usbdrives::list().await;
            respond_json(stream, "200 OK", &json!({"drives": list.clone().unwrap_or_default(), "available": list.is_some()})).await?
        }
        ("POST", "/api/usb/eject") => match crate::services::usbdrives::eject(str_of(&body(req), "device")).await {
            Ok(message) => respond_json(stream, "200 OK", &json!({"ok": true, "message": message})).await?,
            Err(e) => err(stream, "409 Conflict", &e).await?,
        },

        // ---- hotspot
        ("GET", "/api/hotspot") => respond_json(stream, "200 OK", &jv(&toolhub::hotspot_view(st).await)).await?,
        ("POST", "/api/hotspot/off") => {
            st.bus.send(Command::HotspotOff);
            ok(stream).await?
        }

        // ---- mixer
        ("GET", "/api/mixer") => {
            if req.param("refresh") == "1" {
                t.mixer.refresh(false).await;
            }
            respond_json(stream, "200 OK", &jv(&t.mixer.view())).await?
        }
        ("POST", "/api/mixer/stream") => {
            let b = body(req);
            let Some(id) = b.get("id").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()) else { return bad_request(stream, "Send {\"id\": 71, \"percent\": 40}").await.map(|_| true) };
            let mut r = Ok(());
            if let Some(p) = b.get("percent").and_then(Value::as_u64) {
                r = t.mixer.set_stream_volume(id, p.min(100) as u8).await;
            }
            if let (Ok(()), Some(m)) = (&r, b.get("muted").and_then(Value::as_bool)) {
                r = t.mixer.set_stream_mute(id, m).await;
            }
            match r {
                Ok(()) => ok(stream).await?,
                Err(e) => err(stream, "409 Conflict", &e.to_string()).await?,
            }
        }
        ("POST", "/api/mixer/monitor") => match body(req).get("percent").and_then(Value::as_u64) {
            Some(p) => match t.mixer.set_monitor_brightness(p.min(100) as u8).await {
                Ok(()) => ok(stream).await?,
                Err(e) => err(stream, "409 Conflict", &e.to_string()).await?,
            },
            None => bad_request(stream, "Send {\"percent\": 60}").await?,
        },
        ("POST", "/api/mixer/nightlight") => {
            let b = body(req);
            match t.mixer.set_night_light(b.get("on").and_then(Value::as_bool).unwrap_or(false), b.get("temperature").and_then(Value::as_u64).unwrap_or(4500) as u32).await {
                Ok(()) => ok(stream).await?,
                Err(e) => err(stream, "409 Conflict", &e.to_string()).await?,
            }
        }
        ("POST", "/api/mixer/pc/brightness") => {
            let b = body(req);
            let (out, p) = (str_of(&b, "output").to_owned(), b.get("percent").and_then(Value::as_u64));
            match p {
                Some(p) if crate::services::mixer::valid_output(&out) => match t.mixer.set_pc_brightness(&out, p.min(100) as u8) {
                    Ok(()) => ok(stream).await?,
                    Err(e) => err(stream, "409 Conflict", &e.to_string()).await?,
                },
                _ => bad_request(stream, "Send {\"output\": \"DP-1\", \"percent\": 60}").await?,
            }
        }
        ("POST", "/api/mixer/pc/nightlight") => {
            let b = body(req);
            match t.mixer.set_pc_night_light(b.get("on").and_then(Value::as_bool).unwrap_or(false), b.get("temperature").and_then(Value::as_u64).unwrap_or(4500) as u32) {
                Ok(()) => ok(stream).await?,
                Err(e) => err(stream, "409 Conflict", &e.to_string()).await?,
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}
