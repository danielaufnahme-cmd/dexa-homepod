//! Web Control Panel API, camera features.
//!
//! - `GET /api/camera/stream`                       live MJPEG stream (smart mirror, #12)
//! - `GET /api/camera/state`, `POST /api/camera/mirror`
//! - `GET/POST/DELETE /api/scans`, `GET /api/scans/file`, `POST /api/scans/telegram`   (#11)
//! - `GET/POST /api/briefing/first-sight`           morning window of the first-sight briefing (#15)

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

use crate::services::web_panel::{bad_request, ok, respond, respond_json, respond_with, Request};
use crate::services::{scans, ServiceState};

const BOUNDARY: &str = "homepotframe";
/// One viewer may watch this long; the page reconnects by itself.
const STREAM_MAX: Duration = Duration::from_secs(30 * 60);

fn body_json(req: &Request) -> Value {
    serde_json::from_slice(&req.body).unwrap_or(Value::Null)
}

fn content_type_of(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "jpg" | "jpeg" => "image/jpeg",
        "mp4" => "video/mp4",
        "gif" => "image/gif",
        "md" => "text/markdown; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// One part of the MJPEG stream.
pub fn mjpeg_part(jpeg: &[u8]) -> Vec<u8> {
    let mut part = format!(
        "--{BOUNDARY}\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
        jpeg.len()
    )
    .into_bytes();
    part.extend_from_slice(jpeg);
    part.extend_from_slice(b"\r\n");
    part
}

/// Send camera frames until the viewer goes away. Answers 503 when the camera gives no frames.
async fn stream_camera(stream: &mut TcpStream, st: &Arc<ServiceState>) -> anyhow::Result<()> {
    st.vision.request("live");
    let path = st.vision.live_frame_path();
    let started = tokio::time::Instant::now();
    let mut last_sent: Option<SystemTime> = None;
    let mut last_request = started;
    let mut last_frame = started;
    let mut head_sent = false;
    while started.elapsed() < STREAM_MAX {
        if last_request.elapsed() >= Duration::from_secs(2) {
            st.vision.request("live");
            last_request = tokio::time::Instant::now();
        }
        let modified = std::fs::metadata(&path)
            .ok()
            .and_then(|m| m.modified().ok());
        let fresh =
            modified.is_some_and(|t| t.elapsed().is_ok_and(|age| age < Duration::from_secs(3)));
        if fresh && modified != last_sent {
            if let Ok(jpeg) = tokio::fs::read(&path).await {
                if !head_sent {
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary={BOUNDARY}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
                    );
                    stream.write_all(head.as_bytes()).await?;
                    head_sent = true;
                }
                // A failed write = the viewer closed the page.
                if stream.write_all(&mjpeg_part(&jpeg)).await.is_err() {
                    return Ok(());
                }
                last_sent = modified;
                last_frame = tokio::time::Instant::now();
            }
        } else if last_frame.elapsed() >= Duration::from_secs(5) {
            if !head_sent {
                respond_json(
                    stream,
                    "503 Service Unavailable",
                    &json!({"error": "No camera picture. Is the camera connected?"}),
                )
                .await?;
            }
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/camera/stream") => stream_camera(stream, st).await?,
        ("GET", "/api/camera/state") => {
            let v = json!({
                "mirror": crate::services::mirror_on(),
                "camera": st.vision.fresh_camera_frame().is_some(),
                "sitting_min": st.coach.sitting_minutes(),
                "first_sight": st.first_sight.snapshot(),
                "scans": scans::list(&st.data_dir).into_iter().take(40).collect::<Vec<_>>(),
            });
            respond_json(stream, "200 OK", &v).await?;
        }
        ("POST", "/api/camera/mirror") => {
            let on = body_json(req)
                .get("on")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            crate::services::set_mirror(st, on, &st.rt);
            ok(stream).await?;
        }

        ("GET", "/api/scans") => {
            respond_json(
                stream,
                "200 OK",
                &json!({"scans": scans::list(&st.data_dir)}),
            )
            .await?
        }
        ("POST", "/api/scans") => {
            let forward = body_json(req)
                .get("telegram")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match scans::scan_document(st, None, forward).await {
                Ok(rec) => respond_json(stream, "200 OK", &serde_json::to_value(rec)?).await?,
                Err(e) => bad_request(stream, &format!("{e:#}")).await?,
            }
        }
        ("GET", "/api/scans/file") => match scans::file_of(&st.data_dir, req.param("file")) {
            Some(path) => {
                let name = req.param("file");
                respond_with(
                    stream,
                    "200 OK",
                    content_type_of(name),
                    "max-age=3600",
                    &tokio::fs::read(path).await?,
                )
                .await?
            }
            None => respond(stream, "404 Not Found", "text/plain", b"No such scan").await?,
        },
        ("POST", "/api/scans/telegram") => {
            match scans::forward_to_telegram(st, req.param("id")).await {
                Ok(n) => respond_json(stream, "200 OK", &json!({"ok": true, "sent": n})).await?,
                Err(e) => bad_request(stream, &format!("{e:#}")).await?,
            }
        }
        ("DELETE", "/api/scans") => {
            if scans::remove(&st.data_dir, req.param("id")) {
                ok(stream).await?
            } else {
                respond_json(stream, "404 Not Found", &json!({"error": "No such scan"})).await?
            }
        }

        ("GET", "/api/briefing/first-sight") => {
            respond_json(
                stream,
                "200 OK",
                &serde_json::to_value(st.first_sight.snapshot())?,
            )
            .await?
        }
        ("POST", "/api/briefing/first-sight") => {
            let v = body_json(req);
            let text = |key: &str| v.get(key).and_then(Value::as_str);
            match st.first_sight.configure(
                v.get("enabled").and_then(Value::as_bool),
                text("window_start"),
                text("window_end"),
            ) {
                Ok(s) => respond_json(stream, "200 OK", &serde_json::to_value(s)?).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }
        _ => return crate::services::web_voice::route(req, stream, st).await,
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mjpeg_parts_carry_their_length() {
        let part = mjpeg_part(&[1, 2, 3]);
        assert!(part.starts_with(
            b"--homepotframe\r\nContent-Type: image/jpeg\r\nContent-Length: 3\r\n\r\n\x01\x02\x03"
        ));
        assert!(part.ends_with(b"\r\n"));
        assert_eq!(content_type_of("timelapse.mp4"), "video/mp4");
        assert_eq!(content_type_of("scan-1.md"), "text/markdown; charset=utf-8");
    }
}
