//! Microphone-in-use watch: is an application capturing audio right now?
//!
//! Reads `pw-dump` (JSON) and falls back to `pactl list source-outputs` (text). Both parsers are pure
//! so they are tested with canned output. Only metadata is read, never any audio. The result goes to
//! the HomePod as `ToHomepod::MicInUse` whenever it changes (and again after a reconnect).

use std::time::Duration;

use dexa_link::ToHomepod;
use serde_json::Value;

use crate::config::MicWatchCfg;

/// One capture stream that is not paused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    /// Application name or binary, for the ignore list and logs.
    pub app: String,
}

/// `pw-dump` argv.
pub fn pw_dump_argv() -> Vec<String> {
    vec!["pw-dump".into()]
}

/// `pactl list source-outputs` argv.
pub fn pactl_argv() -> Vec<String> {
    ["pactl", "list", "source-outputs"]
        .map(String::from)
        .to_vec()
}

fn is_true(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// Running capture streams in `pw-dump` JSON (`Stream/Input/Audio` nodes with state `running`,
/// peak-meter / monitor streams skipped).
pub fn parse_pw_dump(json: &str) -> Result<Vec<Capture>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("bad pw-dump output: {e}"))?;
    let arr = v.as_array().ok_or("pw-dump output is not a list")?;
    let mut out = Vec::new();
    for obj in arr {
        let info = &obj["info"];
        let props = &info["props"];
        if props["media.class"].as_str() != Some("Stream/Input/Audio")
            || info["state"].as_str() != Some("running")
        {
            continue;
        }
        if is_true(props.get("stream.monitor")) || is_true(props.get("node.passive")) {
            continue;
        }
        let app = [
            "application.name",
            "application.process.binary",
            "node.name",
        ]
        .iter()
        .find_map(|k| props[*k].as_str())
        .unwrap_or("unknown")
        .to_string();
        out.push(Capture { app });
    }
    Ok(out)
}

/// Running capture streams in the text of `pactl list source-outputs` (`Corked: no`, not a monitor stream).
pub fn parse_pactl(text: &str) -> Vec<Capture> {
    let mut out = Vec::new();
    for block in text.split("Source Output #").skip(1) {
        let mut corked = true;
        let mut monitor = false;
        let (mut name, mut bin) = (None, None);
        for line in block.lines() {
            let line = line.trim();
            if let Some(v) = line.strip_prefix("Corked:") {
                corked = v.trim() != "no";
            } else if let Some(v) = line.strip_prefix("application.name = ") {
                name = Some(v.trim().trim_matches('"').to_string());
            } else if let Some(v) = line.strip_prefix("application.process.binary = ") {
                bin = Some(v.trim().trim_matches('"').to_string());
            } else if line.starts_with("stream.monitor = \"true\"")
                || line.starts_with("node.passive = \"true\"")
            {
                monitor = true;
            }
        }
        if !corked && !monitor {
            out.push(Capture {
                app: name.or(bin).unwrap_or_else(|| "unknown".into()),
            });
        }
    }
    out
}

/// Does any stream count? Streams whose app name contains an `ignore` entry (case-insensitive) do not.
pub fn in_use(captures: &[Capture], ignore: &[String]) -> bool {
    captures.iter().any(|c| {
        let a = c.app.to_lowercase();
        !ignore
            .iter()
            .any(|i| !i.trim().is_empty() && a.contains(&i.trim().to_lowercase()))
    })
}

/// Ask the system once.
pub async fn sample(cfg: &MicWatchCfg) -> Result<bool, String> {
    let t = Duration::from_secs(5);
    let caps = match crate::proc::run(&pw_dump_argv(), t, &[]).await {
        Ok(o) if o.code == 0 => parse_pw_dump(&String::from_utf8_lossy(&o.stdout))?,
        _ => {
            let o = crate::proc::run(&pactl_argv(), t, &[]).await?;
            if o.code != 0 {
                return Err(format!(
                    "pactl failed: {}",
                    crate::proc::short(&o.stderr, 80)
                ));
            }
            parse_pactl(&String::from_utf8_lossy(&o.stdout))
        }
    };
    Ok(in_use(&caps, &cfg.ignore))
}

/// Poll forever; the config is re-read each round so the switch takes effect without a restart.
pub async fn run(shared: std::sync::Arc<crate::core::Shared>) {
    let mut last_sent: Option<bool> = None;
    let mut warned = false;
    loop {
        let cfg = shared.cfg();
        let mw = &cfg.mic_watch;
        tokio::time::sleep(Duration::from_secs(mw.interval_secs.clamp(1, 120))).await;
        if !mw.enabled {
            last_sent = None;
            continue;
        }
        if !shared.is_connected() {
            last_sent = None; // tell the HomePod the state again once it is back
            continue;
        }
        match sample(mw).await {
            Ok(active) => {
                warned = false;
                if last_sent != Some(active)
                    && shared.post(ToHomepod::MicInUse { active }).await.is_ok()
                {
                    last_sent = Some(active);
                }
            }
            Err(e) => {
                if !warned {
                    tracing::warn!("mic watch: {e}");
                    warned = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PW: &str = r#"[
 {"id":40,"type":"PipeWire:Interface:Node","info":{"state":"running","props":{"media.class":"Audio/Sink","node.name":"alsa_output"}}},
 {"id":77,"type":"PipeWire:Interface:Node","info":{"state":"running","props":{"media.class":"Stream/Input/Audio","application.name":"Firefox","application.process.binary":"firefox"}}},
 {"id":78,"type":"PipeWire:Interface:Node","info":{"state":"idle","props":{"media.class":"Stream/Input/Audio","application.name":"Zoom"}}},
 {"id":79,"type":"PipeWire:Interface:Node","info":{"state":"running","props":{"media.class":"Stream/Input/Audio","application.name":"PulseAudio Volume Control","stream.monitor":true}}},
 {"id":80,"type":"PipeWire:Interface:Port","info":{}}
]"#;

    #[test]
    fn pw_dump_finds_only_running_real_capture_streams() {
        let c = parse_pw_dump(PW).unwrap();
        assert_eq!(
            c,
            vec![Capture {
                app: "Firefox".into()
            }]
        );
        assert!(in_use(&c, &[]));
        assert!(!in_use(&c, &["firefox".into()]), "ignore list wins");
        assert!(parse_pw_dump("[]").unwrap().is_empty());
        assert!(parse_pw_dump("not json").is_err());
        assert!(parse_pw_dump("{}").is_err());
    }

    const PACTL: &str = "Source Output #12
\tDriver: PipeWire
\tCorked: no
\tMute: no
\tProperties:
\t\tapplication.name = \"Discord\"
\t\tapplication.process.binary = \"discord\"
\t\tmedia.class = \"Stream/Input/Audio\"

Source Output #13
\tDriver: PipeWire
\tCorked: yes
\tProperties:
\t\tapplication.name = \"Zoom\"

Source Output #14
\tCorked: no
\tProperties:
\t\tapplication.name = \"PulseAudio Volume Control\"
\t\tstream.monitor = \"true\"
";

    #[test]
    fn pactl_text_is_parsed() {
        let c = parse_pactl(PACTL);
        assert_eq!(
            c,
            vec![Capture {
                app: "Discord".into()
            }]
        );
        assert!(parse_pactl("").is_empty());
        assert!(parse_pactl("No PulseAudio daemon running").is_empty());
    }

    #[test]
    fn ignore_list_is_case_insensitive_and_skips_blanks() {
        let c = vec![Capture {
            app: "Volume Control".into(),
        }];
        let d = MicWatchCfg::default();
        assert!(!in_use(&c, &d.ignore));
        assert!(in_use(&c, &["".into(), "  ".into()]));
    }

    #[test]
    fn argvs() {
        assert_eq!(pw_dump_argv(), ["pw-dump"]);
        assert_eq!(pactl_argv(), ["pactl", "list", "source-outputs"]);
    }
}
