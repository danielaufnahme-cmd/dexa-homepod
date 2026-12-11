//! mpv command line, its JSON status lines and the player controls.

use super::*;

pub(super) fn safe_arg(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 120
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/_:.,-".contains(c))
}

/// The mpv argument list for one file (never run through a shell).
pub fn build_mpv_argv(path: &str, start_s: f64, ipc: &str, cfg: &MoviesConfig) -> Vec<String> {
    let mut a: Vec<String> = [
        "--hwdec=auto",
        "--fs",
        "--no-terminal",
        "--idle=no",
        "--keep-open=no",
        "--save-position-on-quit=no",
        "--input-default-bindings=yes",
        "--sub-auto=fuzzy",
    ]
    .map(String::from)
    .to_vec();
    a.push(format!("--input-ipc-server={ipc}"));
    if start_s > 0.0 {
        a.push(format!("--start={:.1}", start_s));
    }
    if safe_arg(&cfg.vo) {
        a.push(format!("--vo={}", cfg.vo));
    }
    let name = if !cfg.output_name.is_empty() {
        cfg.output_name.clone()
    } else {
        match cfg.output.as_str() {
            "hdmi" => "HDMI-A-1".into(),
            "dsi" => "DSI-1".into(),
            _ => String::new(),
        }
    };
    if safe_arg(&name) {
        if cfg.vo == "drm" {
            a.push(format!("--drm-connector={name}"));
        } else {
            a.push(format!("--fs-screen-name={name}"));
        }
    }
    if safe_arg(&cfg.audio_device) {
        a.push(format!("--audio-device={}", cfg.audio_device));
    }
    if safe_arg(&cfg.slang) {
        a.push(format!("--slang={}", cfg.slang));
    }
    if safe_arg(&cfg.alang) {
        a.push(format!("--alang={}", cfg.alang));
    }
    a.push("--".into());
    a.push(path.to_owned());
    a
}

#[derive(Debug, PartialEq)]
pub enum MpvMsg {
    Prop(String, Value),
    EndFile(String),
    Other,
}

/// One line of mpv's JSON IPC.
pub fn parse_mpv_line(line: &str) -> MpvMsg {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return MpvMsg::Other;
    };
    match v.get("event").and_then(Value::as_str) {
        Some("property-change") => MpvMsg::Prop(
            v.get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            v.get("data").cloned().unwrap_or(Value::Null),
        ),
        Some("end-file") => MpvMsg::EndFile(
            v.get("reason")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
        ),
        _ => MpvMsg::Other,
    }
}

pub fn parse_tracks(list: &Value) -> (Vec<CinemaTrack>, Vec<CinemaTrack>) {
    let (mut subs, mut audio) = (Vec::new(), Vec::new());
    for t in list.as_array().into_iter().flatten() {
        let track = CinemaTrack {
            id: t.get("id").and_then(Value::as_i64).unwrap_or(0),
            title: t
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(60)
                .collect(),
            lang: t
                .get("lang")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(8)
                .collect(),
            selected: t.get("selected").and_then(Value::as_bool).unwrap_or(false),
        };
        match t.get("type").and_then(Value::as_str) {
            Some("sub") => subs.push(track),
            Some("audio") => audio.push(track),
            _ => {}
        }
    }
    (subs, audio)
}

/// Apply one observed property. Returns true when something visible changed.
pub fn apply_prop(pb: &mut CinemaPlayback, name: &str, data: &Value) -> bool {
    match name {
        "time-pos" => data
            .as_f64()
            .is_some_and(|v| std::mem::replace(&mut pb.position_s, v) != v),
        "duration" => data
            .as_f64()
            .is_some_and(|v| std::mem::replace(&mut pb.duration_s, v) != v),
        "volume" => data
            .as_f64()
            .is_some_and(|v| std::mem::replace(&mut pb.volume, v) != v),
        "pause" => match data.as_bool() {
            Some(p) => {
                let s = if p { "paused" } else { "playing" };
                pb.state != s && {
                    pb.state = s.into();
                    true
                }
            }
            None => false,
        },
        "track-list" => {
            let (s, a) = parse_tracks(data);
            let changed = pb.subtitle_tracks != s || pb.audio_tracks != a;
            pb.subtitle_tracks = s;
            pb.audio_tracks = a;
            changed
        }
        _ => false,
    }
}

/// mpv IPC command for a UI action; None = unknown or out of range.
pub fn ctl_to_mpv(action: &str, value: f64) -> Option<Value> {
    Some(match action {
        "toggle" => json!({"command": ["cycle", "pause"]}),
        "pause" => json!({"command": ["set_property", "pause", true]}),
        "play" => json!({"command": ["set_property", "pause", false]}),
        "seek" if value.abs() <= 36_000.0 => json!({"command": ["seek", value, "relative"]}),
        "seek_abs" if (0.0..=360_000.0).contains(&value) => {
            json!({"command": ["seek", value, "absolute"]})
        }
        "volume" if (0.0..=130.0).contains(&value) => {
            json!({"command": ["set_property", "volume", value]})
        }
        "subtitle" => {
            json!({"command": ["set_property", "sid", if value < 0.0 { Value::from("no") } else { Value::from(value as i64) }]})
        }
        "audio" if value >= 1.0 => json!({"command": ["set_property", "aid", value as i64]}),
        "subtitle_next" => json!({"command": ["cycle", "sub"]}),
        "audio_next" => json!({"command": ["cycle", "audio"]}),
        _ => return None,
    })
}
