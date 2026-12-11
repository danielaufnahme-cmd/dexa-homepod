//! Web Control Panel API: the "Summarized" section (meeting recorder).
//!
//! - `GET /api/meetings[?q=words]`          saved summaries, newest first, plus the recorder state
//! - `GET /api/meetings/detail?id=`         `summary.json` + `transcript.txt` + `summary.md`
//! - `POST /api/meetings/toggle`            start / stop recording
//! - `POST /api/meetings/rename-speaker`    `{id, from, to}`: "Speaker 1" -> "Dad"
//! - `POST /api/meetings/settings`          `{delete_audio_after_summary}`
//! - `DELETE /api/meetings?id=`             remove a meeting

use std::sync::Arc;

use serde_json::{json, Value};
use tokio::net::TcpStream;

use crate::services::web_panel::{bad_request, ok, respond_json, Request};
use crate::services::{meetings, ServiceState};

async fn not_found(stream: &mut TcpStream) -> anyhow::Result<()> {
    respond_json(
        stream,
        "404 Not Found",
        &json!({"error": "No such meeting"}),
    )
    .await
}

pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    let v: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
    let text = |key: &str| v.get(key).and_then(Value::as_str).unwrap_or("");
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/meetings") => {
            let (recording, summarizing, elapsed_s) = st.meetings.state();
            let body = json!({
                "recording": recording, "summarizing": summarizing, "elapsed_s": elapsed_s,
                "waiting_chunks": st.meetings.pending().len(),
                "settings": st.meetings.settings(),
                "meetings": st.meetings.list(req.param("q")),
            });
            respond_json(stream, "200 OK", &body).await?;
        }
        ("GET", "/api/meetings/detail") => {
            let id = req.param("id");
            match (st.meetings.meta(id), st.meetings.summary(id)) {
                (Some(meta), Some(summary)) => {
                    let body = json!({
                        "id": id, "date": meta.date, "duration_s": meta.duration_s, "participants": meta.participants,
                        "summary": summary, "transcript": st.meetings.transcript(id), "markdown": st.meetings.summary_md(id),
                    });
                    respond_json(stream, "200 OK", &body).await?;
                }
                _ => not_found(stream).await?,
            }
        }
        ("POST", "/api/meetings/toggle") => match meetings::toggle(st) {
            Ok(recording) => {
                respond_json(
                    stream,
                    "200 OK",
                    &json!({"ok": true, "recording": recording}),
                )
                .await?
            }
            Err(e) => bad_request(stream, &e.to_string()).await?,
        },
        ("POST", "/api/meetings/rename-speaker") => {
            if st.meetings.meeting_dir(text("id")).is_none() {
                not_found(stream).await?;
            } else {
                match st
                    .meetings
                    .rename_speaker(text("id"), text("from"), text("to"))
                {
                    Ok(()) => ok(stream).await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                }
            }
        }
        ("POST", "/api/meetings/settings") => {
            match v.get("delete_audio_after_summary").and_then(Value::as_bool) {
                Some(on) => match st.meetings.set_delete_audio(on) {
                    Ok(s) => respond_json(stream, "200 OK", &serde_json::to_value(s)?).await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                },
                None => {
                    bad_request(
                        stream,
                        "Send {\"delete_audio_after_summary\": true or false}",
                    )
                    .await?
                }
            }
        }
        ("DELETE", "/api/meetings") => match st.meetings.delete(req.param("id")) {
            Ok(true) => ok(stream).await?,
            Ok(false) => not_found(stream).await?,
            Err(e) => bad_request(stream, &e.to_string()).await?,
        },
        _ => return crate::services::web_util::route(req, stream, st).await,
    }
    Ok(true)
}
