//! Web Control Panel API for the Health tab. Chained at the very end of the route chain (after `web_daily`).
//!
//! - `GET /api/health`        what failed, when and why (the last 50 problems) plus temperature, memory, disk, uptime
//! - `GET /api/selftest`      run the checks that need nobody to press anything (the buttons, the knob, touch and the
//!                            speaker tone are tested on the device screen); without hardware every part says "not available"
//! - `GET /api/backup/usage`  space the backup uses on the device and its limit

use std::sync::Arc;

use serde_json::{json, Value};
use tokio::net::TcpStream;

use crate::services::web_panel::{respond_json, Request};
use crate::services::{health, selftest, ServiceState};

pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/health") => {
            let dir = st.data_dir.clone();
            let view = tokio::task::spawn_blocking(move || health::current_view(&dir, 50)).await?;
            respond_json(stream, "200 OK", &serde_json::to_value(view)?).await?;
        }
        ("GET", "/api/selftest") => {
            let view = selftest::snapshot(st).await;
            respond_json(stream, "200 OK", &serde_json::to_value(view)?).await?;
        }
        ("GET", "/api/backup/usage") => {
            let u = st.backup.usage();
            let mut body: Value = serde_json::to_value(&u)?;
            let l = st.backup.limits();
            body["limits"] = json!({"max_mb": l.max_mb, "keep_daily": l.keep_daily, "keep_weekly": l.keep_weekly, "keep_local": l.keep_local});
            respond_json(stream, "200 OK", &body).await?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}
