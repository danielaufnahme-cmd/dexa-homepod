//! Web Control Panel API for the music library, voice and local-AI features. Chained after the whole route chain
//! (`web_panel` asks it when `web_api` found nothing).
//!
//! - `GET  /api/music/library`            library numbers, download queue, pinned playlists, server status, songs
//!   `POST /api/music/library/pin {id,title,artist,album,cover_url,duration_s}` or `{playlist: url}` · `.../unpin {id}` · `.../remove {id}`
//!   `POST /api/music/library/retry` · `.../cancel` · `.../sync` · `.../play {query?}`
//! - `GET  /api/alarm-song`               alarms and their "fresh track" setting · `POST {id, mode: "off"|"fresh", source: "library"|"playlist", playlist?}`
//! - `GET  /api/audio-route`              split routing state · `POST {split: bool}`
//! - `GET  /api/speed`                    playback speed · `POST {speed}` or `{delta}` (steps of 0.05)
//!   `GET  /api/meetings/audio?id=&speed=` a meeting's audio, time-stretched with the pitch kept (WAV) [meetings lock area]
//! - `GET  /api/summary-language`         default summary language · `POST {language, id?}`
//! - `GET  /api/offline-ai`               mode, both models with size, free space · `GET /api/offline-ai/size?mode=2b|3b` (HEAD now)
//!   `POST /api/offline-ai/mode {mode}` · `.../download {mode?}` · `.../cancel` · `.../delete {mode}`
//! - `GET  /api/pcscreen` · `POST /api/pcscreen/ask {question}`   look at the PC screen [pc_screenshots lock area]
//! - `GET  /api/lock`                     lock state (never the PIN) · `POST /api/lock/unlock {pin}` · `/lock` · `/guest {on}`
//!   `POST /api/lock/pin {old?, new}` ("" removes) · `POST /api/lock/options {...}` (needs the lock open)
//!
//! The protected areas answer 423 while the lock is closed (checked once in `web_panel`, with `lock::path_area`).

use std::sync::Arc;

use serde_json::{json, Value};
use tokio::net::TcpStream;

use crate::bus::{Command, Track};
use crate::services::lock::{self, Area, PinResult};
use crate::services::offline_ai::{self, Mode};
use crate::services::web_panel::{bad_request, ok, respond, respond_json, Request};
use crate::services::{alarmsong, audio_route, musicsync, playspeed, stretch, ServiceState};

async fn err(stream: &mut TcpStream, status: &str, msg: &str) -> anyhow::Result<()> {
    respond_json(stream, status, &json!({"error": msg})).await
}

fn track_from(v: &Value) -> Option<Track> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let id = s("id");
    (!id.is_empty() && id.len() < 200).then(|| Track {
        id,
        title: s("title"),
        artist: s("artist"),
        album: s("album"),
        cover_url: s("cover_url"),
        duration_s: v.get("duration_s").and_then(Value::as_f64).unwrap_or(0.0),
    })
}

fn lock_json() -> Value {
    match lock::global() {
        Some(l) => {
            let i = l.info();
            json!({
                "locked": i.locked, "has_pin": i.has_pin, "areas": i.areas, "all_areas": Area::ALL.map(|a| a.name()),
                "lockout_until": i.lockout_until, "now": lock::now_ms(), "auto_lock_minutes": i.auto_lock_minutes,
                "lock_on_unknown_face": i.lock_on_unknown_face, "face_unlock": i.face_unlock, "face_names": i.face_names, "guest": i.guest
            })
        }
        None => {
            json!({"locked": false, "has_pin": false, "areas": [], "all_areas": Area::ALL.map(|a| a.name())})
        }
    }
}

/// A meeting's audio as one mono WAV (the chunks in order), sped up with the pitch kept.
fn meeting_wav(dir: &std::path::Path, speed: f32) -> Option<Vec<u8>> {
    let mut files: Vec<_> = std::fs::read_dir(dir.join("chunks"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "wav"))
        .collect();
    files.sort();
    let mut pcm: Vec<f32> = Vec::new();
    for f in files {
        let bytes = std::fs::read(&f).ok()?;
        if bytes.len() > 44 {
            pcm.extend(stretch::pcm16_to_f32(&bytes[44..]));
        }
    }
    (!pcm.is_empty()).then(|| stretch::wav_mono16(16_000, &stretch::stretch(&pcm, 16_000, speed)))
}

pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    let v: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    match (req.method.as_str(), req.path.as_str()) {
        // ---------------------------------------------------------------- music library
        ("GET", "/api/music/library") => {
            let Some(lib) = musicsync::global() else {
                return err(
                    stream,
                    "503 Service Unavailable",
                    "The music library is not running",
                )
                .await
                .map(|_| true);
            };
            let tracks: Vec<Value> = lib
                .tracks()
                .into_iter()
                .take(400)
                .map(|e| json!({"id": e.track.id, "title": e.track.title, "artist": e.track.artist, "album": e.track.album, "bytes": e.bytes, "pinned": e.pinned, "last_played": e.last_played, "source": e.source}))
                .collect();
            let queue: Vec<Value> = lib
                .queue()
                .into_iter()
                .map(|q| json!({"id": q.track.id, "title": q.track.title, "artist": q.track.artist, "state": q.state, "tries": q.tries, "pin": q.pin, "bytes_done": q.bytes_done, "bytes_total": q.bytes_total, "error": q.error}))
                .collect();
            respond_json(stream, "200 OK", &json!({"info": lib.info(), "tracks": tracks, "queue": queue, "playlists": lib.pinned_playlists()})).await?;
        }
        ("POST", "/api/music/library/pin") => {
            if let Some(url) = v
                .get("playlist")
                .and_then(Value::as_str)
                .filter(|u| !u.trim().is_empty())
            {
                if musicsync::global().is_none() {
                    return err(
                        stream,
                        "503 Service Unavailable",
                        "The music library is not running",
                    )
                    .await
                    .map(|_| true);
                }
                st.bus
                    .send(Command::MusicPinPlaylist(url.trim().to_owned()));
                respond_json(
                    stream,
                    "200 OK",
                    &json!({"ok": true, "message": "Reading the playlist"}),
                )
                .await?;
            } else if let Some(t) = track_from(&v) {
                match musicsync::pin_track(st, t) {
                    Ok(()) => ok(stream).await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                }
            } else {
                bad_request(stream, "Send {id,title,artist} or {playlist}").await?;
            }
        }
        ("POST", "/api/music/library/unpin") => {
            if let (Some(url), Some(lib)) = (
                v.get("playlist").and_then(Value::as_str),
                musicsync::global(),
            ) {
                lib.remove_pinned_playlist(url);
            } else {
                st.bus.send(Command::MusicUnpin(text("id")));
            }
            ok(stream).await?;
        }
        ("POST", "/api/music/library/remove") => match musicsync::global() {
            Some(l) if l.remove(&text("id")) => ok(stream).await?,
            _ => bad_request(stream, "Not in the library, or it is playing now").await?,
        },
        ("POST", "/api/music/library/retry") => {
            st.bus.send(Command::MusicRetryDownloads);
            ok(stream).await?;
        }
        ("POST", "/api/music/library/cancel") => {
            let n = musicsync::global().map(|l| l.cancel_queue()).unwrap_or(0);
            respond_json(stream, "200 OK", &json!({"ok": true, "cancelled": n})).await?;
        }
        ("POST", "/api/music/library/sync") => {
            st.bus.send(Command::MusicSync);
            respond_json(
                stream,
                "200 OK",
                &json!({"ok": true, "message": "Sync started"}),
            )
            .await?;
        }
        ("POST", "/api/music/library/play") => {
            let q = text("query");
            match musicsync::play_library(st, (!q.trim().is_empty()).then_some(q.as_str())).await {
                Ok(m) => respond_json(stream, "200 OK", &json!({"ok": true, "message": m})).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }

        // ---------------------------------------------------------------- alarm song
        ("GET", "/api/alarm-song") => {
            let alarms: Vec<Value> = st
                .timers
                .list_all()
                .1
                .into_iter()
                .map(|a| {
                    let spec = a.music_query.as_deref().and_then(alarmsong::parse_spec);
                    json!({"id": a.id, "time": format!("{:02}:{:02}", a.hour, a.minute), "label": a.label, "enabled": a.enabled,
                           "mode": if spec.is_some() { "fresh" } else { "off" }, "music_query": a.music_query,
                           "source": match &spec { Some(alarmsong::Source::Library) => "library", Some(_) => "playlist", None => "" },
                           "playlist": match &spec { Some(alarmsong::Source::Playlist(p)) => p.as_str(), _ => "" }})
                })
                .collect();
            let lib_n = musicsync::global().map(|l| l.tracks().len()).unwrap_or(0);
            respond_json(stream, "200 OK", &json!({"alarms": alarms, "library_tracks": lib_n, "avoid_last": alarmsong::AVOID_LAST, "recent": alarmsong::recent_ids()})).await?;
        }
        ("POST", "/api/alarm-song") => {
            let Some(id) = v.get("id").and_then(Value::as_u64) else {
                return bad_request(stream, "Send {id, mode}").await.map(|_| true);
            };
            let query = match text("mode").as_str() {
                "fresh" => Some(match text("source").as_str() {
                    "playlist" if !text("playlist").trim().is_empty() => alarmsong::spec_string(
                        &alarmsong::Source::Playlist(text("playlist").trim().to_owned()),
                    ),
                    "playlist" => {
                        return bad_request(stream, "Send the playlist link or \"favorites\"")
                            .await
                            .map(|_| true)
                    }
                    _ => alarmsong::spec_string(&alarmsong::Source::Library),
                }),
                "off" => None,
                _ => {
                    return bad_request(stream, "mode is \"fresh\" or \"off\"")
                        .await
                        .map(|_| true)
                }
            };
            match st.timers.set_alarm_music(id, query) {
                Ok(true) => ok(stream).await?,
                Ok(false) => err(stream, "404 Not Found", "No such alarm").await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }

        // ---------------------------------------------------------------- split routing
        ("GET", "/api/audio-route") => match audio_route::global() {
            Some(r) => respond_json(stream, "200 OK", &serde_json::to_value(r.info())?).await?,
            None => {
                respond_json(
                    stream,
                    "200 OK",
                    &json!({"split": false, "headphone": "", "speaker": "", "active": false}),
                )
                .await?
            }
        },
        ("POST", "/api/audio-route") => match v.get("split").and_then(Value::as_bool) {
            Some(on) => {
                st.bus.send(Command::SetSplitRouting(on));
                ok(stream).await?;
            }
            None => bad_request(stream, "Send {\"split\": true or false}").await?,
        },

        // ---------------------------------------------------------------- speed
        ("GET", "/api/speed") => {
            respond_json(stream, "200 OK", &json!({"speed": playspeed::current(), "min": stretch::MIN_SPEED, "max": stretch::MAX_SPEED, "step": stretch::STEP,
                "applies_to": ["meeting playback"], "not_applied_to": ["music player (the vendor player has no tempo control)"]})).await?;
        }
        ("POST", "/api/speed") => {
            if let Some(s) = v.get("speed").and_then(Value::as_f64) {
                st.bus.send(Command::SetPlaybackSpeed(s as f32));
                respond_json(
                    stream,
                    "200 OK",
                    &json!({"ok": true, "speed": playspeed::set(s as f32)}),
                )
                .await?;
            } else if let Some(d) = v.get("delta").and_then(Value::as_i64) {
                let now = stretch::step_speed(playspeed::current(), d.clamp(-20, 20) as i32);
                st.bus.send(Command::SetPlaybackSpeed(now));
                respond_json(
                    stream,
                    "200 OK",
                    &json!({"ok": true, "speed": playspeed::set(now)}),
                )
                .await?;
            } else {
                bad_request(stream, "Send {speed: 0.75-2.0} or {delta: steps}").await?;
            }
        }
        ("GET", "/api/meetings/audio") => {
            let speed = req
                .param("speed")
                .parse::<f32>()
                .map(stretch::clamp_speed)
                .unwrap_or_else(|_| playspeed::current());
            let Some(dir) = st.meetings.meeting_dir(req.param("id")) else {
                return err(stream, "404 Not Found", "No such meeting")
                    .await
                    .map(|_| true);
            };
            match tokio::task::spawn_blocking(move || meeting_wav(&dir, speed)).await? {
                Some(wav) => respond(stream, "200 OK", "audio/wav", &wav).await?,
                None => err(stream, "404 Not Found", "The audio of this meeting is gone").await?,
            }
        }

        // ---------------------------------------------------------------- summary language
        ("GET", "/api/summary-language") => {
            respond_json(stream, "200 OK", &json!({"default": st.meetings.settings().summary_language, "languages": ["EN", "DE", "CS", "ES"]})).await?;
        }
        ("POST", "/api/summary-language") => {
            let lang = text("language");
            let id = text("id");
            if id.is_empty() {
                match st.meetings.set_default_language(&lang) {
                    Ok(s) => {
                        st.bus.emit(crate::bus::Event::SummaryLanguage {
                            default: s.summary_language.clone(),
                        });
                        respond_json(
                            stream,
                            "200 OK",
                            &json!({"ok": true, "default": s.summary_language}),
                        )
                        .await?
                    }
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                }
            } else {
                match st.meetings.set_meeting_language(&id, &lang) {
                    Ok(()) => ok(stream).await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                }
            }
        }

        // ---------------------------------------------------------------- offline AI
        ("GET", "/api/offline-ai") => match offline_ai::global() {
            Some(ai) => {
                let cur = ai.info();
                respond_json(stream, "200 OK", &json!({"current": cur, "models": {"2b": ai.info_for(Mode::Fast), "3b": ai.info_for(Mode::Smart)}})).await?;
            }
            None => {
                err(
                    stream,
                    "503 Service Unavailable",
                    "Offline AI is not running",
                )
                .await?
            }
        },
        ("GET", "/api/offline-ai/size") => {
            let Some(ai) = offline_ai::global() else {
                return err(
                    stream,
                    "503 Service Unavailable",
                    "Offline AI is not running",
                )
                .await
                .map(|_| true);
            };
            let Some(mode) = Mode::parse(req.param("mode")).filter(|m| *m != Mode::Off) else {
                return bad_request(stream, "mode is 2b or 3b").await.map(|_| true);
            };
            match ai.fetch_size(mode).await {
                Ok(n) => respond_json(stream, "200 OK", &json!({"mode": mode.as_str(), "size_bytes": n, "exact": true, "size_text": offline_ai::size_text(n, true), "info": ai.info_for(mode)})).await?,
                Err(e) => respond_json(stream, "200 OK", &json!({"mode": mode.as_str(), "exact": false, "error": e.to_string(), "info": ai.info_for(mode)})).await?,
            }
        }
        ("POST", "/api/offline-ai/mode") => match Mode::parse(&text("mode")) {
            Some(m) => {
                st.bus.send(Command::SetOfflineAi(m.as_str().into()));
                ok(stream).await?;
            }
            None => bad_request(stream, "mode is off, 2b or 3b").await?,
        },
        ("POST", "/api/offline-ai/download") => {
            let Some(ai) = offline_ai::global() else {
                return err(
                    stream,
                    "503 Service Unavailable",
                    "Offline AI is not running",
                )
                .await
                .map(|_| true);
            };
            let mode = Mode::parse(&text("mode"))
                .filter(|m| *m != Mode::Off)
                .unwrap_or_else(|| ai.mode());
            if mode == Mode::Off {
                return bad_request(stream, "Choose 2b or 3b first")
                    .await
                    .map(|_| true);
            }
            if ai.mode() != mode {
                ai.set_mode(mode, &st.bus).await;
            }
            match ai.start_download(mode, st.bus.clone(), &st.rt) {
                Ok(()) => ok(stream).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }
        ("POST", "/api/offline-ai/cancel") => {
            st.bus.send(Command::OfflineAiCancel);
            ok(stream).await?;
        }
        ("POST", "/api/offline-ai/delete") => {
            let Some(ai) = offline_ai::global() else {
                return err(
                    stream,
                    "503 Service Unavailable",
                    "Offline AI is not running",
                )
                .await
                .map(|_| true);
            };
            match Mode::parse(&text("mode")).filter(|m| *m != Mode::Off) {
                Some(m) => {
                    let gone = ai.delete_model(m).await;
                    ai.emit(&st.bus);
                    respond_json(stream, "200 OK", &json!({"ok": gone})).await?
                }
                None => bad_request(stream, "mode is 2b or 3b").await?,
            }
        }

        // ---------------------------------------------------------------- PC screen
        ("GET", "/api/pcscreen") => {
            respond_json(stream, "200 OK", &json!({"allowed": lock::allowed(Area::PcScreenshots), "link": crate::services::link::hub().is_some()})).await?;
        }
        ("POST", "/api/pcscreen/ask") => {
            let q = text("question");
            let q = if q.trim().is_empty() {
                "What is wrong on my screen, and how do I fix it?".to_owned()
            } else {
                q
            };
            match crate::services::pcscreen::look(st, &q).await {
                Ok(t) => respond_json(stream, "200 OK", &json!({"ok": true, "text": t})).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }

        // ---------------------------------------------------------------- privacy lock
        ("GET", "/api/lock") => respond_json(stream, "200 OK", &lock_json()).await?,
        ("POST", "/api/lock/lock") => match lock::global().map(|l| l.lock_now(lock::now_ms())) {
            Some(Ok(())) => ok(stream).await?,
            Some(Err(e)) => bad_request(stream, &e.to_string()).await?,
            None => bad_request(stream, "The lock is not running").await?,
        },
        ("POST", "/api/lock/unlock") => {
            let Some(l) = lock::global() else {
                return bad_request(stream, "The lock is not running")
                    .await
                    .map(|_| true);
            };
            match l.unlock_pin(&text("pin"), lock::now_ms()) {
                PinResult::Ok | PinResult::NoPin => respond_json(stream, "200 OK", &lock_json()).await?,
                PinResult::Wrong { tries_left } => respond_json(stream, "401 Unauthorized", &json!({"error": "Wrong PIN", "tries_left": tries_left})).await?,
                PinResult::LockedOut { secs } => respond_json(stream, "429 Too Many Requests", &json!({"error": "Too many tries", "retry_after_s": secs, "lockout_until": l.info().lockout_until})).await?,
                PinResult::BadFormat => bad_request(stream, "A PIN is exactly 4 digits").await?,
            }
        }
        ("POST", "/api/lock/guest") => {
            if let Some(l) = lock::global() {
                let on = v.get("on").and_then(Value::as_bool).unwrap_or(true);
                l.set_guest(on, lock::now_ms());
                respond_json(stream, "200 OK", &lock_json()).await?;
            } else {
                bad_request(stream, "The lock is not running").await?;
            }
        }
        ("POST", "/api/lock/pin") => {
            let Some(l) = lock::global() else {
                return bad_request(stream, "The lock is not running")
                    .await
                    .map(|_| true);
            };
            let old = v.get("old").and_then(Value::as_str);
            let loopback = stream.peer_addr().is_ok_and(|a| a.ip().is_loopback());
            match lock::pin_change_gate(
                l.has_pin(),
                l.is_locked(),
                loopback,
                old.is_some_and(|o| !o.is_empty()),
            ) {
                lock::PinChangeGate::Allowed => {}
                lock::PinChangeGate::NeedLoopback => {
                    return respond_json(stream, "403 Forbidden", &json!({"error": "The first PIN can only be set on the HomePod itself (open the panel at http://127.0.0.1:8080 on the device)."})).await.map(|_| true);
                }
                lock::PinChangeGate::NeedOldPin => {
                    return respond_json(stream, "403 Forbidden", &json!({"error": "Enter the current PIN to change or remove it from another device."})).await.map(|_| true);
                }
            }
            match l.set_pin(old, &text("new"), lock::now_ms()) {
                Ok(()) => respond_json(stream, "200 OK", &lock_json()).await?,
                Err(e) => {
                    respond_json(stream, "403 Forbidden", &json!({"error": e.to_string()})).await?
                }
            }
        }
        ("POST", "/api/lock/options") => {
            let Some(l) = lock::global() else {
                return bad_request(stream, "The lock is not running")
                    .await
                    .map(|_| true);
            };
            if l.is_locked() {
                return respond_json(stream, "423 Locked", &json!({"error": "Unlock first"}))
                    .await
                    .map(|_| true);
            }
            let areas = v.get("areas").and_then(Value::as_array).map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().and_then(Area::parse))
                    .collect::<Vec<_>>()
            });
            let names = v.get("face_names").and_then(Value::as_array).map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect::<Vec<_>>()
            });
            l.set_options(
                areas,
                v.get("auto_lock_minutes")
                    .and_then(Value::as_u64)
                    .map(|m| m.min(1440) as u32),
                v.get("lock_on_unknown_face").and_then(Value::as_bool),
                v.get("face_unlock").and_then(Value::as_bool),
                names,
            );
            respond_json(stream, "200 OK", &lock_json()).await?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meeting_audio_is_joined_and_stretched() {
        let dir = std::env::temp_dir().join(format!("homepot-webmedia-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("chunks")).unwrap();
        let tone: Vec<f32> = (0..32_000).map(|i| (i as f32 * 0.05).sin() * 0.4).collect();
        for n in 1..=2 {
            std::fs::write(
                dir.join("chunks").join(format!("chunk_{n:04}.wav")),
                stretch::wav_mono16(16_000, &tone),
            )
            .unwrap();
        }
        let normal = meeting_wav(&dir, 1.0).unwrap();
        assert_eq!(normal.len(), 44 + 64_000 * 2);
        let fast = meeting_wav(&dir, 2.0).unwrap();
        let ratio = (normal.len() - 44) as f32 / (fast.len() - 44) as f32;
        assert!((ratio - 2.0).abs() < 0.05, "{ratio}");
        assert!(meeting_wav(&dir.join("nothing"), 1.5).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tracks_need_an_id() {
        assert!(track_from(&json!({"title": "x"})).is_none());
        let t = track_from(&json!({"id": "abc", "title": "T", "duration_s": 12.5})).unwrap();
        assert_eq!((t.id.as_str(), t.duration_s), ("abc", 12.5));
    }
}
