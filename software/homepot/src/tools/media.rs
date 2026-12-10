//! Music, sleep sounds, playback control, and song lyrics tools.

use serde_json::{json, Value};

use crate::services;
use crate::services::dexa_link::DexaLinkClient;
use crate::services::music::SleepSoundKind;
use crate::tools::{async_trait_shim::BoxFuture, Tool, ToolCtx};

pub struct PlayMusicTool;
impl Tool for PlayMusicTool {
    fn spec(&self) -> Value {
        json!({
            "name": "play_music",
            "description": "Play a song, artist, album, playlist, mood (e.g. 'Christmas songs'), PC playlist, or smart radio based on taste/history. Set everywhere=true only when the user explicitly asks to play everywhere or also on the PC.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Song, artist, playlist name, or mood to play"
                    },
                    "smart_radio": {
                        "type": "boolean",
                        "description": "If true, start taste-based smart radio (optionally seeded by query)"
                    },
                    "everywhere": {
                        "type": "boolean",
                        "description": "If true, also start playback on the paired PC via Dexa link"
                    }
                },
                "required": ["query"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let query = input
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let smart_radio = input
                .get("smart_radio")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let everywhere = input
                .get("everywhere")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            if smart_radio {
                let seed = (!query.is_empty()).then_some(query.as_str());
                return state.music.smart_radio(seed).await;
            }

            // If user asks for a PC playlist explicitly and PC is reachable, check PC playlists when helpful.
            if query.to_lowercase().contains("pc playlist") {
                let link = DexaLinkClient::from_config(&ctx.config);
                if let Ok(pls) = link.list_playlists().await {
                    if !pls.is_empty() {
                        let names: Vec<String> = pls.into_iter().map(|p| p.name).collect();
                        return Ok(format!(
                            "PC playlists available: {}. Ask to play a specific one!",
                            names.join(", ")
                        ));
                    }
                }
            }

            state.music.play_query(&query, everywhere).await
        })
    }
}

pub struct MusicControlTool;
impl Tool for MusicControlTool {
    fn spec(&self) -> Value {
        json!({
            "name": "music_control",
            "description": "Control music playback, volume, or music sleep timer: pause, resume, toggle, stop, next, previous, volume_up, volume_down, set_volume, or sleep_timer.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["pause", "resume", "toggle", "stop", "next", "previous", "volume_up", "volume_down", "set_volume", "sleep_timer"],
                        "description": "Playback, volume, or sleep timer action"
                    },
                    "volume_percent": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 100,
                        "description": "Target volume (0-100) when action is set_volume"
                    },
                    "sleep_timer_minutes": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 480,
                        "description": "Minutes until currently playing music fades out and stops (0 cancels)"
                    }
                },
                "required": ["action"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let action = input.get("action").and_then(Value::as_str).unwrap_or("");
            if action == "sleep_timer"
                || (action.is_empty() && input.get("sleep_timer_minutes").is_some())
            {
                let mins = input
                    .get("sleep_timer_minutes")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| {
                        anyhow::anyhow!("sleep_timer_minutes is required for sleep_timer")
                    })?;
                return state.music.set_music_sleep_timer(mins);
            }
            match action {
                "pause" => {
                    state.music.pause();
                    Ok("Paused playback.".into())
                }
                "resume" => {
                    state.music.resume();
                    Ok("Resumed playback.".into())
                }
                "toggle" => {
                    let playing = state.music.toggle_play();
                    Ok(if playing {
                        "Resumed playback.".into()
                    } else {
                        "Paused playback.".into()
                    })
                }
                "stop" => {
                    state.music.stop();
                    Ok("Stopped music.".into())
                }
                "next" => match state.music.next_track().await? {
                    Some(t) => Ok(format!("Skipped to {} by {}.", t.title, t.artist)),
                    None => Ok("Reached the end of the queue.".into()),
                },
                "previous" => match state.music.prev_track().await? {
                    Some(t) => Ok(format!(
                        "Playing previous track: {} by {}.",
                        t.title, t.artist
                    )),
                    None => Ok("No previous track available.".into()),
                },
                "volume_up" => {
                    let v = state.music.adjust_volume(0.15);
                    Ok(format!("Volume set to {}%.", (v * 100.0).round() as u32))
                }
                "volume_down" => {
                    let v = state.music.adjust_volume(-0.15);
                    Ok(format!("Volume set to {}%.", (v * 100.0).round() as u32))
                }
                "set_volume" => {
                    let pct = input
                        .get("volume_percent")
                        .and_then(Value::as_f64)
                        .unwrap_or(50.0);
                    let v = state.music.set_volume((pct as f32 / 100.0).clamp(0.0, 1.0));
                    Ok(format!("Volume set to {}%.", (v * 100.0).round() as u32))
                }
                other => anyhow::bail!("Unknown music_control action '{other}'"),
            }
        })
    }
}

pub struct AudioEqTool;
impl Tool for AudioEqTool {
    fn spec(&self) -> Value {
        json!({
            "name": "audio_eq",
            "description": "Get or set the audio EQ preset (normal, bass, voice, late_night).",
            "input_schema": {
                "type": "object",
                "properties": {
                    "preset": {
                        "type": "string",
                        "enum": ["normal", "bass", "voice", "late_night"],
                        "description": "EQ preset to apply and persist"
                    }
                },
                "required": ["preset"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let preset = input
                .get("preset")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("preset is required"))?;
            let applied = state.settings.set_eq_preset(preset)?;
            Ok(format!("Audio EQ preset set to {applied}."))
        })
    }
}

pub struct SleepSoundsTool;
impl Tool for SleepSoundsTool {
    fn spec(&self) -> Value {
        json!({
            "name": "sleep_sounds",
            "description": "Play ambient sleep sounds (rain, brown_noise, white_noise, ocean, forest) with an optional fade-out timer in minutes.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "kind": {
                        "type": "string",
                        "enum": ["rain", "brown_noise", "white_noise", "ocean", "forest"],
                        "description": "Type of ambient sleep sound"
                    },
                    "duration_minutes": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 480,
                        "description": "Optional duration in minutes before fading out and stopping"
                    }
                },
                "required": ["kind"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let kind_str = input.get("kind").and_then(Value::as_str).unwrap_or("rain");
            let kind = SleepSoundKind::parse(kind_str)?;
            let mins = input.get("duration_minutes").and_then(Value::as_u64);
            state.music.play_sleep_sound(kind, mins)
        })
    }
}

pub struct SongLyricsTool;
impl Tool for SongLyricsTool {
    fn spec(&self) -> Value {
        json!({
            "name": "song_lyrics",
            "description": "Get the currently playing song's title, artist, album, and lyrics so you can answer questions like 'what is this song about'.",
            "input_schema": {
                "type": "object",
                "properties": {},
                "required": []
            }
        })
    }

    fn call(&self, ctx: ToolCtx, _input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let (track, lyrics) = state.music.current_track_and_lyrics();
            let Some(t) = track else {
                return Ok("No song is currently playing.".into());
            };
            if lyrics.is_empty() {
                return Ok(format!(
                    "Currently playing '{}' by {} (album: {}), but lyrics are not available for this track.",
                    t.title, t.artist, t.album
                ));
            }
            let text: String = lyrics
                .iter()
                .map(|l| l.text.as_str())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            Ok(format!(
                "Track: {} — {} (Album: {})\n\nLyrics:\n{}",
                t.title, t.artist, t.album, text
            ))
        })
    }
}
