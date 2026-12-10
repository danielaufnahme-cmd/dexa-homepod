//! Web Control Panel API for the Pi 5 hardware layer.
//!
//! - `GET /api/radar`    state for the live arc: presence, target kind, moving / stationary distance, the
//!                       automation switches, the pet log and the sleep log
//! - `POST /api/radar`   `{"camera_gate": true, ...}`: change automation switches (only the keys sent)
//! - `GET /api/guards`   travel mode, held notifications
//! - `POST /api/guards`  `{"travel_mode": true}`: Travel / Flight battery saver on or off

use std::sync::Arc;

use serde_json::{json, Value};
use tokio::net::TcpStream;

use crate::bus::Command;
use crate::services::web_panel::{bad_request, respond_json, Request};
use crate::services::{guards, ServiceState};

pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/radar") => respond_json(stream, "200 OK", &st.radar.snapshot_json()).await?,
        ("POST", "/api/radar") => {
            let v: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            let Some(map) = v.as_object() else {
                return bad_request(stream, "Send an object like {\"camera_gate\": true}")
                    .await
                    .map(|_| true);
            };
            for (key, value) in map {
                let Some(on) = value.as_bool() else {
                    return bad_request(stream, &format!("{key} must be true or false"))
                        .await
                        .map(|_| true);
                };
                if let Err(e) = st.radar.set_toggle(key, on) {
                    return bad_request(stream, &e.to_string()).await.map(|_| true);
                }
            }
            respond_json(stream, "200 OK", &st.radar.snapshot_json()).await?;
        }
        ("GET", "/api/guards") => respond_json(stream, "200 OK", &guards_json(st)).await?,
        ("POST", "/api/guards") => {
            let v: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            match v.get("travel_mode").and_then(Value::as_bool) {
                Some(on) => {
                    st.bus.send(Command::SetTravelMode(on));
                    // The switch is applied by the guards task; answer with what was asked.
                    let mut body = guards_json(st);
                    body["travel_mode"] = json!(on);
                    respond_json(stream, "200 OK", &body).await?;
                }
                None => bad_request(stream, "Send {\"travel_mode\": true|false}").await?,
            }
        }
        _ => return crate::services::web_slides::route(req, stream, st).await,
    }
    Ok(true)
}

fn guards_json(st: &Arc<ServiceState>) -> Value {
    json!({
        "travel_mode": guards::travel_mode(),
        "held_notifications": st.bus.held_count(),
    })
}
