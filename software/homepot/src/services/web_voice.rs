//! Web Control Panel API, voice and security features.
//!
//! - `POST /api/intercom`                    `{"text": …}` is spoken; a raw WAV/MP3 body is played (#16)
//! - `GET/POST /api/tutor`                   language tutor state, on/off and language (#17)
//! - `GET/POST/DELETE /api/notes`, `GET/PUT /api/notes/file`, `POST /api/notes/telegram`,
//!   `POST /api/notes/dictation`             dictated notes (#18)
//! - `GET/POST/DELETE /api/routines`, `POST /api/routines/run`   Routine Builder (#19)
//! - `GET/DELETE /api/alerts`, `GET /api/alerts/photo`           Away Mode alert log (#20)

use std::sync::Arc;

use serde_json::{json, Value};
use tokio::net::TcpStream;

use crate::bus::Command;
use crate::services::web_panel::{bad_request, ok, respond, respond_json, respond_with, Request};
use crate::services::{routines, telegram, ServiceState};
use crate::voice::tutor;

const MAX_INTERCOM_CHARS: usize = 600;

fn body_json(req: &Request) -> Value {
    serde_json::from_slice(&req.body).unwrap_or(Value::Null)
}

/// The audio format of an uploaded intercom message, from its first bytes.
pub fn audio_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 12 {
        return None;
    }
    if &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        Some("wav")
    } else if &bytes[..3] == b"ID3" || (bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0) {
        Some("mp3")
    } else {
        None
    }
}

async fn intercom(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<()> {
    if let Some(ext) = audio_ext(&req.body) {
        let bytes = req.body.clone();
        let bus = st.bus.clone();
        bus.emit(crate::bus::Event::WakeScreen);
        bus.emit(crate::bus::Event::Toast("Intercom message".into()));
        // Played in the background: the answer does not wait for the end of the message.
        tokio::task::spawn_blocking(move || {
            bus.send(Command::Duck(true));
            crate::voice::tts::play_chime();
            if let Err(e) = crate::voice::tts::play_audio_bytes(bytes, ext) {
                tracing::warn!("intercom audio failed: {e:#}");
            }
            bus.send(Command::Duck(false));
        });
        return respond_json(stream, "200 OK", &json!({"ok": true, "kind": "audio"})).await;
    }
    let text = body_json(req)
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    if text.is_empty() {
        return bad_request(stream, "Send {\"text\": \"…\"} or a WAV or MP3 recording").await;
    }
    if text.chars().count() > MAX_INTERCOM_CHARS {
        return bad_request(stream, "The message is too long (600 letters at most)").await;
    }
    st.bus.emit(crate::bus::Event::WakeScreen);
    st.bus.send(Command::Speak(text));
    respond_json(stream, "200 OK", &json!({"ok": true, "kind": "text"})).await
}

pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/api/intercom") => intercom(req, stream, st).await?,

        ("GET", "/api/tutor") => {
            let m = st.modes.snapshot();
            let v = json!({
                "on": m.tutor_on, "lang": m.tutor_lang, "streak_days": m.streak_days, "today_min": m.today_seconds / 60,
                "languages": tutor::LANGUAGES.iter().map(|(_, name)| *name).collect::<Vec<_>>(),
            });
            respond_json(stream, "200 OK", &v).await?;
        }
        ("POST", "/api/tutor") => {
            let v = body_json(req);
            let on = v.get("on").and_then(Value::as_bool).unwrap_or(true);
            let lang = match v.get("lang").and_then(Value::as_str) {
                Some(raw) => match tutor::language_name(raw) {
                    Some(name) => Some(name),
                    None => {
                        bad_request(stream, "The tutor teaches English, German or Czech").await?;
                        return Ok(true);
                    }
                },
                None => None,
            };
            match st.modes.set_tutor(on, lang) {
                Ok(_) => ok(stream).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }

        ("GET", "/api/notes") => {
            respond_json(stream, "200 OK", &json!({"notes": st.notes.list(), "dictating": st.notes.is_active(), "draft": st.notes.draft()})).await?;
        }
        ("GET", "/api/notes/file") => match st.notes.read(req.param("file")) {
            Some(text) => {
                respond(
                    stream,
                    "200 OK",
                    "text/markdown; charset=utf-8",
                    text.as_bytes(),
                )
                .await?
            }
            None => respond(stream, "404 Not Found", "text/plain", b"No such note").await?,
        },
        ("PUT", "/api/notes/file") => match st
            .notes
            .write(req.param("file"), &String::from_utf8_lossy(&req.body))
        {
            Ok(()) => ok(stream).await?,
            Err(e) => bad_request(stream, &e.to_string()).await?,
        },
        ("DELETE", "/api/notes") => {
            if st.notes.remove(req.param("file")) {
                ok(stream).await?
            } else {
                respond_json(stream, "404 Not Found", &json!({"error": "No such note"})).await?
            }
        }
        ("POST", "/api/notes/telegram") => match st.notes.read(req.param("file")) {
            Some(text) => match telegram::send_to_allowed(&st.config, &text).await {
                Ok(n) => respond_json(stream, "200 OK", &json!({"ok": true, "sent": n})).await?,
                Err(e) => bad_request(stream, &format!("{e:#}")).await?,
            },
            None => {
                respond_json(stream, "404 Not Found", &json!({"error": "No such note"})).await?
            }
        },
        ("POST", "/api/notes/dictation") => {
            match body_json(req)
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("")
            {
                "start" => st.bus.send(Command::StartDictation),
                "save" => st.bus.send(Command::DictationSave),
                "cancel" => st.bus.send(Command::DictationCancel),
                _ => {
                    bad_request(stream, "action must be start, save or cancel").await?;
                    return Ok(true);
                }
            }
            ok(stream).await?;
        }

        ("GET", "/api/routines") => {
            respond_json(stream, "200 OK", &json!({"routines": st.routines.list()})).await?
        }
        ("POST", "/api/routines") => match serde_json::from_slice::<routines::Routine>(&req.body) {
            Ok(r) => match st.routines.upsert(&r) {
                Ok(saved) => respond_json(stream, "200 OK", &serde_json::to_value(saved)?).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            },
            Err(e) => bad_request(stream, &format!("That is not a routine: {e}")).await?,
        },
        ("POST", "/api/routines/run") => match st
            .routines
            .list()
            .into_iter()
            .find(|r| r.name.eq_ignore_ascii_case(req.param("name")))
        {
            Some(r) => {
                routines::run(st, &r);
                ok(stream).await?
            }
            None => {
                respond_json(
                    stream,
                    "404 Not Found",
                    &json!({"error": "No such routine"}),
                )
                .await?
            }
        },
        ("DELETE", "/api/routines") => match st.routines.remove(req.param("name")) {
            Ok(true) => ok(stream).await?,
            Ok(false) => {
                respond_json(
                    stream,
                    "404 Not Found",
                    &json!({"error": "No such routine"}),
                )
                .await?
            }
            Err(e) => bad_request(stream, &e.to_string()).await?,
        },

        ("GET", "/api/alerts") => {
            let v = st.vision.snapshot();
            respond_json(
                stream,
                "200 OK",
                &json!({"away_mode": v.away_mode, "alerts": st.alerts.list()}),
            )
            .await?;
        }
        ("GET", "/api/alerts/photo") => match st.alerts.photo_path(req.param("file")) {
            Some(path) => {
                respond_with(
                    stream,
                    "200 OK",
                    "image/jpeg",
                    "max-age=3600",
                    &tokio::fs::read(path).await?,
                )
                .await?
            }
            None => respond(stream, "404 Not Found", "text/plain", b"No such picture").await?,
        },
        ("DELETE", "/api/alerts") => {
            st.alerts.clear();
            ok(stream).await?;
        }
        _ => return crate::services::web_sys::route(req, stream, st).await,
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intercom_audio_is_told_from_text() {
        let mut wav = b"RIFF\x24\x00\x00\x00WAVEfmt ".to_vec();
        wav.extend_from_slice(&[0; 8]);
        assert_eq!(audio_ext(&wav), Some("wav"));
        assert_eq!(
            audio_ext(b"ID3\x04\x00\x00\x00\x00\x00\x00\x00\x00"),
            Some("mp3")
        );
        assert_eq!(
            audio_ext(&[0xFF, 0xFB, 0x90, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            Some("mp3")
        );
        assert_eq!(audio_ext(br#"{"text":"Dinner is ready"}"#), None);
        assert_eq!(audio_ext(b""), None);
    }
}
