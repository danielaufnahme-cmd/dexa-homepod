//! Panel routes for the camera, Face ID users and the gesture mapper (`/api/vision`, `/api/faces*`, camera snapshot).

use std::sync::Arc;

use serde_json::json;
use tokio::net::TcpStream;

use super::http::{bad_request, ok, respond, respond_json, Request};
use crate::services::vision::{self, FaceCheck, VisionPatch};
use crate::services::ServiceState;

/// Enroll a Face ID user. Every failure here is a rejected request: no user is created.
async fn enroll_face(
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
    name: &str,
    role: &str,
    image: Vec<u8>,
) -> anyhow::Result<()> {
    if name.trim().is_empty() {
        return bad_request(stream, "A name is required").await;
    }
    if image.is_empty() || image::guess_format(&image).is_err() {
        return bad_request(stream, "A valid face photo (JPG or PNG) is required").await;
    }
    let checked = vision::check_face(&image, &st.data_dir.join("vision")).await;
    if checked == FaceCheck::NotFound {
        return bad_request(
            stream,
            "No face found in the photo. Use a clear, front-facing picture.",
        )
        .await;
    }
    let st2 = st.clone();
    let (name, role) = (name.to_owned(), role.to_owned());
    let result =
        tokio::task::spawn_blocking(move || st2.vision.enroll(&name, &role, &image)).await?;
    match result {
        Ok(user) => {
            respond_json(
                stream,
                "200 OK",
                &json!({"ok": true, "user": user, "face_checked": checked == FaceCheck::Found}),
            )
            .await
        }
        Err(e) => bad_request(stream, &e.to_string()).await,
    }
}

/// Answer the vision and Face ID routes; `false` when the request is not one of them.
pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/vision") => {
            let json = serde_json::to_string(&st.vision.snapshot()).unwrap_or_else(|_| "{}".into());
            respond(stream, "200 OK", "application/json", json.as_bytes()).await?;
        }
        ("POST", "/api/vision") => match serde_json::from_slice::<VisionPatch>(&req.body) {
            Ok(patch) => match st.vision.apply_patch(patch) {
                Ok(()) => ok(stream).await?,
                Err(e) => {
                    respond_json(
                        stream,
                        "500 Internal Server Error",
                        &json!({"error": e.to_string()}),
                    )
                    .await?
                }
            },
            Err(_) => bad_request(stream, "invalid vision json").await?,
        },
        ("GET", "/api/camera/snapshot") => match st.vision.fresh_camera_frame() {
            Some(bytes) => respond(stream, "200 OK", "image/jpeg", &bytes).await?,
            None => {
                respond(
                    stream,
                    "404 Not Found",
                    "text/plain",
                    b"No live camera frame",
                )
                .await?
            }
        },
        ("GET", "/api/faces") => {
            let users = st.vision.snapshot().users;
            let camera = st.vision.fresh_camera_frame().is_some();
            respond_json(
                stream,
                "200 OK",
                &json!({"users": users, "camera_available": camera}),
            )
            .await?;
        }
        ("GET", "/api/faces/photo") => {
            let bytes = match st.vision.face_photo_path(req.param("id")) {
                Some(path) => tokio::fs::read(path).await.ok(),
                None => None,
            };
            match bytes {
                Some(b) => respond(stream, "200 OK", "image/jpeg", &b).await?,
                None => respond(stream, "404 Not Found", "text/plain", b"No such user").await?,
            }
        }
        ("DELETE", "/api/faces") => match st.vision.remove_user(req.param("id")) {
            Ok(true) => ok(stream).await?,
            Ok(false) => {
                respond_json(stream, "404 Not Found", &json!({"error": "No such user"})).await?
            }
            Err(e) => {
                respond_json(
                    stream,
                    "500 Internal Server Error",
                    &json!({"error": e.to_string()}),
                )
                .await?
            }
        },
        ("POST", "/api/faces/enroll") => {
            // Name and role in the query string, the photo itself as the request body.
            enroll_face(
                stream,
                st,
                req.param("name"),
                req.param("role"),
                req.body.clone(),
            )
            .await?;
        }
        ("POST", "/api/faces/enroll-camera") => {
            if req.param("name").trim().is_empty() {
                return bad_request(stream, "A name is required")
                    .await
                    .map(|()| true);
            }
            match st.vision.fresh_camera_frame() {
                Some(frame) => {
                    enroll_face(stream, st, req.param("name"), req.param("role"), frame).await?
                }
                None => {
                    bad_request(
                        stream,
                        "No live camera frame. Connect the camera or upload a face photo.",
                    )
                    .await?
                }
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}
