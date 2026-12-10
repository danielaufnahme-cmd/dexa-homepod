//! Voice tools for the music library, alarm songs, playback speed, summary language, offline AI,
//! "look at my PC screen", the privacy lock and split audio routing.

use serde_json::{json, Value};

use crate::bus::Command;
use crate::services::lock::{self, Area};
use crate::services::offline_ai::{self, Mode};
use crate::services::{self, alarmsong, audio_route, musicsync, pcscreen, playspeed, stretch};

use crate::tools::{async_trait_shim::BoxFuture, Tool, ToolCtx};

fn str_arg<'a>(input: &'a Value, key: &str) -> &'a str {
    input.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

pub struct MusicLibraryTool;
impl Tool for MusicLibraryTool {
    fn spec(&self) -> Value {
        json!({
            "name": "music_library",
            "description": "The offline music library on the device: save the playing song (or a playlist link) for offline use, play from the offline library, sync the personal music server, check the status.",
            "input_schema": {"type": "object", "properties": {
                "action": {"type": "string", "enum": ["status", "pin_current", "unpin_current", "pin_playlist", "play_offline", "sync_server", "retry_failed"]},
                "playlist_url": {"type": "string", "description": "Playlist link for pin_playlist"},
                "query": {"type": "string", "description": "Optional words for play_offline"}
            }, "required": ["action"]}
        })
    }
    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let st = services::state_or_init(&ctx);
            let lib = musicsync::global()
                .ok_or_else(|| anyhow::anyhow!("The music library is not running"))?;
            match str_arg(&input, "action") {
                "pin_current" => {
                    let (t, _) = st.music.current_track_and_lyrics();
                    let t = t.ok_or_else(|| anyhow::anyhow!("Nothing is playing"))?;
                    let name = t.title.clone();
                    musicsync::pin_track(&st, t)?;
                    Ok(format!(
                        "Saving {name} for offline listening. It will not be removed."
                    ))
                }
                "unpin_current" => {
                    let (t, _) = st.music.current_track_and_lyrics();
                    let t = t.ok_or_else(|| anyhow::anyhow!("Nothing is playing"))?;
                    lib.set_pinned(&t.id, false);
                    Ok(format!("{} is no longer pinned.", t.title))
                }
                "pin_playlist" => {
                    let url = str_arg(&input, "playlist_url");
                    anyhow::ensure!(!url.is_empty(), "Which playlist link?");
                    let n = musicsync::pin_playlist(&st, url).await?;
                    Ok(format!(
                        "Saving {n} songs from the playlist for offline listening."
                    ))
                }
                "play_offline" => {
                    let q = str_arg(&input, "query");
                    musicsync::play_library(&st, (!q.is_empty()).then_some(q)).await
                }
                "sync_server" => musicsync::sync_now(&st).await,
                "retry_failed" => Ok(format!("Retrying {} failed downloads.", lib.retry_failed())),
                _ => {
                    let i = lib.info();
                    Ok(format!(
                        "Library: {} songs ({} pinned), {:.1} GB used, {} waiting, {} failed. Music server: {}.",
                        i.tracks, i.pinned, i.bytes as f64 / 1e9, i.queued, i.failed, i.server
                    ))
                }
            }
        })
    }
}

pub struct AlarmSongTool;
impl Tool for AlarmSongTool {
    fn spec(&self) -> Value {
        json!({
            "name": "alarm_song",
            "description": "Make an alarm wake the user with a fresh song each morning (never one of the last 7), from the offline library, a playlist link or favorites. Use timer_alarm_reminder to find the alarm id.",
            "input_schema": {"type": "object", "properties": {
                "alarm_id": {"type": "integer"},
                "mode": {"type": "string", "enum": ["fresh", "off"]},
                "source": {"type": "string", "enum": ["library", "playlist", "favorites"]},
                "playlist_url": {"type": "string"}
            }, "required": ["alarm_id", "mode"]}
        })
    }
    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let st = services::state_or_init(&ctx);
            let id = input
                .get("alarm_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("Which alarm?"))?;
            let query = match str_arg(&input, "mode") {
                "off" => None,
                _ => Some(alarmsong::spec_string(&match str_arg(&input, "source") {
                    "playlist" => {
                        let u = str_arg(&input, "playlist_url");
                        anyhow::ensure!(!u.is_empty(), "Which playlist link?");
                        alarmsong::Source::Playlist(u.to_owned())
                    }
                    "favorites" => alarmsong::Source::Playlist("favorites".into()),
                    _ => alarmsong::Source::Library,
                })),
            };
            let on = query.is_some();
            anyhow::ensure!(
                st.timers.set_alarm_music(id, query)?,
                "No alarm with id {id}"
            );
            Ok(if on {
                "That alarm now plays a fresh song each morning.".into()
            } else {
                "That alarm no longer plays a song.".into()
            })
        })
    }
}

pub struct PlaybackSpeedTool;
impl Tool for PlaybackSpeedTool {
    fn spec(&self) -> Value {
        json!({
            "name": "playback_speed",
            "description": "Speed for meeting playback and music, 0.75x to 2.0x in steps of 0.05, pitch kept. Set a value or step faster/slower.",
            "input_schema": {"type": "object", "properties": {
                "speed": {"type": "number", "description": "0.75 to 2.0"},
                "steps": {"type": "integer", "description": "+1 = 0.05 faster, -1 = slower"}
            }, "required": []}
        })
    }
    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let now = if let Some(s) = input.get("speed").and_then(Value::as_f64) {
                stretch::clamp_speed(s as f32)
            } else if let Some(d) = input.get("steps").and_then(Value::as_i64) {
                stretch::step_speed(playspeed::current(), d.clamp(-20, 20) as i32)
            } else {
                return Ok(format!("Playback speed is {:.2}x.", playspeed::current()));
            };
            ctx.bus.send(Command::SetPlaybackSpeed(now));
            playspeed::set(now);
            Ok(format!(
                "Playback speed {now:.2}x for music and recordings, pitch kept."
            ))
        })
    }
}

pub struct SummaryLanguageTool;
impl Tool for SummaryLanguageTool {
    fn spec(&self) -> Value {
        json!({
            "name": "meeting_summary_language",
            "description": "Language of meeting summaries, whatever language was spoken: EN, DE, CS or ES. Sets the default, or one meeting when meeting_id is given.",
            "input_schema": {"type": "object", "properties": {
                "language": {"type": "string", "enum": ["EN", "DE", "CS", "ES"]},
                "meeting_id": {"type": "string"}
            }, "required": ["language"]}
        })
    }
    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let st = services::state_or_init(&ctx);
            anyhow::ensure!(lock::allowed(Area::Meetings), "The privacy lock is closed.");
            let lang = str_arg(&input, "language");
            let id = str_arg(&input, "meeting_id");
            if id.is_empty() {
                let s = st.meetings.set_default_language(lang)?;
                ctx.bus.emit(crate::bus::Event::SummaryLanguage {
                    default: s.summary_language.clone(),
                });
                Ok(format!(
                    "New meeting summaries will be written in {}.",
                    s.summary_language
                ))
            } else {
                st.meetings.set_meeting_language(id, lang)?;
                Ok("That meeting's summary language is set.".into())
            }
        })
    }
}

pub struct OfflineAiTool;
impl Tool for OfflineAiTool {
    fn spec(&self) -> Value {
        json!({
            "name": "offline_ai",
            "description": "The small local AI model that answers when there is no internet: turn it off, or choose 2B (fast) or 3B (smarter), start the download, or check the status including the exact download size.",
            "input_schema": {"type": "object", "properties": {
                "action": {"type": "string", "enum": ["status", "set_mode", "download", "cancel_download"]},
                "mode": {"type": "string", "enum": ["off", "2b", "3b"]}
            }, "required": ["action"]}
        })
    }
    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let st = services::state_or_init(&ctx);
            let ai =
                offline_ai::global().ok_or_else(|| anyhow::anyhow!("Offline AI is not running"))?;
            match str_arg(&input, "action") {
                "set_mode" => {
                    let m = Mode::parse(str_arg(&input, "mode"))
                        .ok_or_else(|| anyhow::anyhow!("Choose off, 2b or 3b"))?;
                    ai.set_mode(m, &ctx.bus).await;
                    let i = ai.info();
                    Ok(if m == Mode::Off {
                        "Offline AI is off.".into()
                    } else if i.downloaded {
                        format!("Offline AI {} is ready.", i.mode)
                    } else {
                        // The exact size now, from the server.
                        let size = match ai.fetch_size(m).await {
                            Ok(n) => offline_ai::size_text(n, true),
                            Err(_) => i.size_text.clone(),
                        };
                        format!("Offline AI {} selected. The model is not downloaded yet: {size}. Say download to start.", i.mode)
                    })
                }
                "download" => {
                    let m = ai.mode();
                    anyhow::ensure!(m != Mode::Off, "Choose 2b or 3b first");
                    ai.start_download(m, ctx.bus.clone(), &st.rt)?;
                    Ok("The offline model download started. You can watch the progress on the screen or the panel.".into())
                }
                "cancel_download" => {
                    ai.cancel_download();
                    Ok("Download cancelled. It can be resumed later.".into())
                }
                _ => {
                    let i = ai.info();
                    Ok(format!(
                        "Offline AI: {}. Model {} ({}), {}. About {} MB of memory while it runs.",
                        i.mode,
                        if i.model.is_empty() {
                            "none".to_owned()
                        } else {
                            i.model.clone()
                        },
                        i.size_text,
                        if i.downloaded {
                            "downloaded"
                        } else {
                            "not downloaded"
                        },
                        i.ram_mb
                    ))
                }
            }
        })
    }
}

pub struct LookAtPcScreenTool;
impl Tool for LookAtPcScreenTool {
    fn spec(&self) -> Value {
        json!({
            "name": "look_at_pc_screen",
            "description": "Look at the user's PC screen (the active window) and explain an error or what to do. Use when they say 'look at my screen', 'what does this error mean' about their PC. Pass their question.",
            "input_schema": {"type": "object", "properties": {"question": {"type": "string"}}, "required": ["question"]}
        })
    }
    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let st = services::state_or_init(&ctx);
            let q = str_arg(&input, "question");
            let q = if q.is_empty() {
                "What is on my screen and what should I do?"
            } else {
                q
            };
            let text = pcscreen::look(&st, q).await?;
            Ok(pcscreen::fenced_answer(&text))
        })
    }
}

pub struct PrivacyLockTool;
impl Tool for PrivacyLockTool {
    fn spec(&self) -> Value {
        json!({
            "name": "privacy_lock",
            "description": "The privacy lock. Lock now, switch guest mode on or off (guest mode locks and needs the PIN to end), or read the state. A PIN can never be spoken or changed by voice: it is typed on the touchscreen or the panel.",
            "input_schema": {"type": "object", "properties": {"action": {"type": "string", "enum": ["status", "lock", "guest_on"]}}, "required": ["action"]}
        })
    }
    fn call(&self, _ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let l =
                lock::global().ok_or_else(|| anyhow::anyhow!("The privacy lock is not running"))?;
            match str_arg(&input, "action") {
                "lock" => {
                    l.lock_now(lock::now_ms())?;
                    Ok("Locked. Meetings, receipts, emails and the PC tools need Face ID or your PIN now.".into())
                }
                "guest_on" => {
                    anyhow::ensure!(l.has_pin(), "Set a PIN first");
                    l.set_guest(true, lock::now_ms());
                    Ok(
                        "Guest mode is on. Everything private is locked until you enter your PIN."
                            .into(),
                    )
                }
                _ => {
                    let i = l.info();
                    Ok(if !i.has_pin {
                        "No PIN is set, so the lock is off.".into()
                    } else if i.locked {
                        "The lock is closed.".into()
                    } else {
                        "The lock is open.".into()
                    })
                }
            }
        })
    }
}

pub struct SplitRoutingTool;
impl Tool for SplitRoutingTool {
    fn spec(&self) -> Value {
        json!({
            "name": "split_routing",
            "description": "Dual audio: music plays on the connected Bluetooth headphones while alarms, timers and urgent alerts stay on the built-in speaker.",
            "input_schema": {"type": "object", "properties": {"on": {"type": "boolean"}}, "required": []}
        })
    }
    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            match input.get("on").and_then(Value::as_bool) {
                Some(on) => {
                    ctx.bus.send(Command::SetSplitRouting(on));
                    Ok(if on {
                        "Split audio is on: music goes to the headphones, alarms stay on the speaker.".into()
                    } else {
                        "Split audio is off.".into()
                    })
                }
                None => {
                    let i = audio_route::global().map(|r| r.info());
                    Ok(match i {
                        Some(i) if !i.headphone.is_empty() => format!(
                            "Split audio is {}. Headphones: {}.",
                            if i.split { "on" } else { "off" },
                            i.headphone
                        ),
                        Some(i) => format!(
                            "Split audio is {}. No Bluetooth headphones are connected.",
                            if i.split { "on" } else { "off" }
                        ),
                        None => "Split audio is not available.".into(),
                    })
                }
            }
        })
    }
}
