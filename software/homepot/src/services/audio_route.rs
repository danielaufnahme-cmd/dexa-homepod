//! Dual-audio split routing: music goes to a connected Bluetooth headphone while alarms, timers,
//! assistant speech and urgent alerts stay on the built-in speaker.
//!
//! - `route()` is the pure policy: sound class x available sinks x setting -> which sink.
//! - `parse_pw_dump()` reads `pw-dump` (PipeWire, JSON) into sinks and our own output streams.
//! - `plan_moves()` decides which stream goes to which sink; `move_argv()` is the `pw-metadata` command
//!   that sets the stream's `target.object` (what WirePlumber honours).
//!
//! All of the apps' sounds come from the one `homepot` process, so a stream cannot be told apart by name.
//! Rule used: while music is playing, our OLDEST output stream is the music (the player keeps its
//! stream open for the whole session), every newer one (chime, TTS, alarm tone) is an alert. With no
//! music playing every stream is an alert. Idle on a PC without PipeWire or without a Bluetooth sink.

use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bus::{Command, Event};
use crate::services::ServiceState;

#[allow(dead_code)] // all classes belong to the policy table; the stream planner only tells music from alert
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundClass {
    /// Songs, podcasts, audiobooks, meeting playback.
    Music,
    /// The assistant's voice.
    Voice,
    Alarm,
    Timer,
    /// Power cuts, smoke alarm, anything that must be heard in the room.
    Urgent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SinkKind {
    Builtin,
    Bluetooth,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sink {
    pub id: u32,
    pub serial: u32,
    pub name: String,
    pub description: String,
    pub kind: SinkKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    pub id: u32,
    pub serial: u32,
    pub app: String,
    /// The sink it is playing to now (node id), if linked.
    pub target: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Built-in speaker.
    Speaker,
    /// The connected Bluetooth sink.
    Headphone,
    /// Leave it where the system sends it.
    Default,
}

/// The policy. With split routing off, or no Bluetooth sink, nothing is moved. Only music follows the headphone.
pub fn route(class: SoundClass, sinks: &[Sink], split_on: bool) -> Target {
    if !split_on || !sinks.iter().any(|s| s.kind == SinkKind::Bluetooth) {
        return Target::Default;
    }
    match class {
        SoundClass::Music => Target::Headphone,
        SoundClass::Voice | SoundClass::Alarm | SoundClass::Timer | SoundClass::Urgent => {
            Target::Speaker
        }
    }
}

fn pick_sink<'a>(sinks: &'a [Sink], kind: SinkKind, prefer: &str) -> Option<&'a Sink> {
    let p = prefer.trim().to_lowercase();
    if !p.is_empty() {
        if let Some(s) = sinks.iter().find(|s| {
            s.kind == kind
                && (s.name.to_lowercase().contains(&p) || s.description.to_lowercase().contains(&p))
        }) {
            return Some(s);
        }
    }
    sinks.iter().find(|s| s.kind == kind)
}

/// One planned move: stream id -> sink (id, serial).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub stream_id: u32,
    pub sink_serial: u32,
    pub sink_name: String,
}

/// Which of our streams to move where. `streams` are our own output streams, `music_playing` from the player.
pub fn plan_moves(
    sinks: &[Sink],
    streams: &[Stream],
    music_playing: bool,
    split_on: bool,
    speaker_hint: &str,
    headphone_hint: &str,
) -> Vec<Move> {
    let mut sorted: Vec<&Stream> = streams.iter().collect();
    sorted.sort_by_key(|s| s.serial);
    let speaker = pick_sink(sinks, SinkKind::Builtin, speaker_hint);
    let phones = pick_sink(sinks, SinkKind::Bluetooth, headphone_hint);
    let mut out = Vec::new();
    for (i, st) in sorted.iter().enumerate() {
        let class = if music_playing && i == 0 {
            SoundClass::Music
        } else {
            SoundClass::Alarm
        };
        let want = match route(class, sinks, split_on) {
            Target::Headphone => phones,
            Target::Speaker => speaker,
            Target::Default => None,
        };
        if let Some(sink) = want {
            if st.target != Some(sink.id) {
                out.push(Move {
                    stream_id: st.id,
                    sink_serial: sink.serial,
                    sink_name: sink.name.clone(),
                });
            }
        }
    }
    out
}

/// `pw-metadata` argv that points a stream at a sink.
pub fn move_argv(m: &Move) -> Vec<String> {
    [
        "pw-metadata",
        "-n",
        "default",
        &m.stream_id.to_string(),
        "target.object",
        &m.sink_serial.to_string(),
        "Spa:Id",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// Read `pw-dump` JSON: audio sinks, and output streams of the program whose name contains `app_hint`.
pub fn parse_pw_dump(json: &str, app_hint: &str) -> (Vec<Sink>, Vec<Stream>) {
    let Ok(Value::Array(objs)) = serde_json::from_str::<Value>(json) else {
        return (vec![], vec![]);
    };
    let mut sinks = Vec::new();
    let mut streams = Vec::new();
    let mut links: Vec<(u32, u32)> = Vec::new(); // (output node, input node)
    for o in &objs {
        let ty = o.get("type").and_then(Value::as_str).unwrap_or("");
        let id = o.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
        let info = &o["info"];
        let props = &info["props"];
        let s = |k: &str| {
            props
                .get(k)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        };
        if ty.ends_with("Link") {
            let a = props.get("link.output.node").and_then(Value::as_u64);
            let b = props.get("link.input.node").and_then(Value::as_u64);
            if let (Some(a), Some(b)) = (a, b) {
                links.push((a as u32, b as u32));
            }
        } else if ty.ends_with("Node") {
            let class = s("media.class");
            let serial = props
                .get("object.serial")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32;
            if class == "Audio/Sink" {
                let name = s("node.name");
                let bt = s("device.api") == "bluez5"
                    || name.starts_with("bluez_output")
                    || props.get("api.bluez5.address").is_some();
                sinks.push(Sink {
                    id,
                    serial,
                    description: s("node.description"),
                    name,
                    kind: if bt {
                        SinkKind::Bluetooth
                    } else {
                        SinkKind::Builtin
                    },
                });
            } else if class == "Stream/Output/Audio" {
                let app = [
                    s("application.name"),
                    s("application.process.binary"),
                    s("node.name"),
                ]
                .join(" ")
                .to_lowercase();
                if !app_hint.is_empty() && app.contains(&app_hint.to_lowercase()) {
                    streams.push(Stream {
                        id,
                        serial,
                        app: s("application.name"),
                        target: None,
                    });
                }
            }
        }
    }
    for st in &mut streams {
        st.target = links
            .iter()
            .find(|(from, _)| *from == st.id)
            .map(|(_, to)| *to);
    }
    (sinks, streams)
}

// ------------------------------------------------------------------ service

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    /// Music to the connected Bluetooth headphone, alerts on the speaker.
    pub split_routing: bool,
    /// Part of the built-in sink's name or description ("" = first non-Bluetooth sink).
    pub speaker_sink: String,
    pub headphone_sink: String,
    /// Part of our program name in PipeWire.
    pub app_name: String,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            split_routing: false,
            speaker_sink: String::new(),
            headphone_sink: String::new(),
            app_name: "homepot".into(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
struct Saved {
    split_routing: Option<bool>,
}

/// What the screen and panel show.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RouteInfo {
    pub split: bool,
    /// Name of the connected Bluetooth headphone ("" = none).
    pub headphone: String,
    pub speaker: String,
    pub active: bool,
}

pub struct AudioRoute {
    cfg: AudioConfig,
    split: Mutex<bool>,
    info: Mutex<RouteInfo>,
}

static GLOBAL: OnceLock<Arc<AudioRoute>> = OnceLock::new();

pub fn global() -> Option<Arc<AudioRoute>> {
    GLOBAL.get().cloned()
}

impl AudioRoute {
    pub fn info(&self) -> RouteInfo {
        self.info.lock().unwrap().clone()
    }
    pub fn split(&self) -> bool {
        *self.split.lock().unwrap()
    }
    pub fn set_split(&self, on: bool) {
        *self.split.lock().unwrap() = on;
        let _ = crate::config::save_state(
            "audio_route",
            &Saved {
                split_routing: Some(on),
            },
        );
        let mut i = self.info.lock().unwrap();
        i.split = on;
    }
}

async fn run_capture(argv: &[&str]) -> Option<String> {
    let out = tokio::process::Command::new(argv[0])
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let cfg: AudioConfig = st.config.section("audio");
    let saved: Saved = crate::config::load_state("audio_route");
    let split = saved.split_routing.unwrap_or(cfg.split_routing);
    let svc = Arc::new(AudioRoute {
        info: Mutex::new(RouteInfo {
            split,
            headphone: String::new(),
            speaker: String::new(),
            active: false,
        }),
        split: Mutex::new(split),
        cfg,
    });
    let _ = GLOBAL.set(svc.clone());
    let svc = GLOBAL.get().cloned().unwrap_or(svc);
    let mut cmds = st.bus.subscribe_commands();
    let svc_cmd = svc.clone();
    let bus = st.bus.clone();
    rt.spawn(async move {
        while let Ok(c) = cmds.recv().await {
            match c {
                Command::SetSplitRouting(on) => {
                    svc_cmd.set_split(on);
                    bus.emit(Event::AudioRoute {
                        split: on,
                        headphone: svc_cmd.info().headphone,
                        speaker: svc_cmd.info().speaker,
                    });
                }
                Command::UiReady => {
                    let i = svc_cmd.info();
                    bus.emit(Event::AudioRoute {
                        split: svc_cmd.split(),
                        headphone: i.headphone,
                        speaker: i.speaker,
                    });
                }
                _ => {}
            }
        }
    });
    let st2 = st.clone();
    rt.spawn(async move {
        let mut warned = false;
        let mut last = RouteInfo {
            split: false,
            headphone: String::new(),
            speaker: String::new(),
            active: false,
        };
        loop {
            tokio::time::sleep(Duration::from_secs(3)).await;
            let Some(json) = run_capture(&["pw-dump"]).await else {
                if !warned {
                    warned = true;
                    tracing::info!("split routing idle: pw-dump is not available");
                }
                continue;
            };
            let (sinks, streams) = parse_pw_dump(&json, &svc.cfg.app_name);
            let split = svc.split();
            let playing = st2.music.queue_state().3;
            let moves = if split {
                plan_moves(
                    &sinks,
                    &streams,
                    playing,
                    true,
                    &svc.cfg.speaker_sink,
                    &svc.cfg.headphone_sink,
                )
            } else {
                vec![]
            };
            for m in &moves {
                let argv = move_argv(m);
                let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
                if run_capture(&refs).await.is_none() {
                    tracing::info!("split routing: could not move stream {}", m.stream_id);
                }
            }
            let info = RouteInfo {
                split,
                headphone: pick_sink(&sinks, SinkKind::Bluetooth, &svc.cfg.headphone_sink)
                    .map(|s| s.description.clone())
                    .unwrap_or_default(),
                speaker: pick_sink(&sinks, SinkKind::Builtin, &svc.cfg.speaker_sink)
                    .map(|s| s.description.clone())
                    .unwrap_or_default(),
                active: split && !moves.is_empty(),
            };
            *svc.info.lock().unwrap() = info.clone();
            if info.split != last.split
                || info.headphone != last.headphone
                || info.speaker != last.speaker
            {
                st2.bus.emit(Event::AudioRoute {
                    split: info.split,
                    headphone: info.headphone.clone(),
                    speaker: info.speaker.clone(),
                });
            }
            last = info;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sink(id: u32, name: &str, kind: SinkKind) -> Sink {
        Sink {
            id,
            serial: id + 1000,
            name: name.into(),
            description: name.into(),
            kind,
        }
    }

    #[test]
    fn policy_table() {
        let both = [
            sink(1, "alsa_output.analog", SinkKind::Builtin),
            sink(2, "bluez_output.AA", SinkKind::Bluetooth),
        ];
        let only_builtin = [sink(1, "alsa_output.analog", SinkKind::Builtin)];
        for class in [
            SoundClass::Alarm,
            SoundClass::Timer,
            SoundClass::Urgent,
            SoundClass::Voice,
        ] {
            assert_eq!(route(class, &both, true), Target::Speaker, "{class:?}");
            assert_eq!(route(class, &both, false), Target::Default);
        }
        assert_eq!(route(SoundClass::Music, &both, true), Target::Headphone);
        assert_eq!(route(SoundClass::Music, &both, false), Target::Default);
        assert_eq!(
            route(SoundClass::Music, &only_builtin, true),
            Target::Default
        );
        assert_eq!(
            route(SoundClass::Alarm, &only_builtin, true),
            Target::Default
        );
        assert_eq!(route(SoundClass::Music, &[], true), Target::Default);
    }

    #[test]
    fn plan_moves_the_oldest_stream_while_music_plays() {
        let sinks = [
            sink(1, "alsa_output.analog", SinkKind::Builtin),
            sink(2, "bluez_output.AA", SinkKind::Bluetooth),
        ];
        let streams = [
            Stream {
                id: 60,
                serial: 900,
                app: "homepot".into(),
                target: Some(1),
            }, // newer: a chime
            Stream {
                id: 50,
                serial: 800,
                app: "homepot".into(),
                target: Some(1),
            }, // oldest: the player
        ];
        let m = plan_moves(&sinks, &streams, true, true, "", "");
        assert_eq!(
            m,
            vec![Move {
                stream_id: 50,
                sink_serial: 1002,
                sink_name: "bluez_output.AA".into()
            }]
        );
        // Music stopped: everything belongs on the speaker, and the stream that sat on the headphone moves back.
        let streams = [Stream {
            id: 50,
            serial: 800,
            app: "homepot".into(),
            target: Some(2),
        }];
        let m = plan_moves(&sinks, &streams, false, true, "", "");
        assert_eq!(
            m,
            vec![Move {
                stream_id: 50,
                sink_serial: 1001,
                sink_name: "alsa_output.analog".into()
            }]
        );
        // Split off: nothing.
        assert!(plan_moves(&sinks, &streams, true, false, "", "").is_empty());
    }

    #[test]
    fn argv_for_pw_metadata() {
        let a = move_argv(&Move {
            stream_id: 50,
            sink_serial: 1002,
            sink_name: "x".into(),
        });
        assert_eq!(
            a,
            [
                "pw-metadata",
                "-n",
                "default",
                "50",
                "target.object",
                "1002",
                "Spa:Id"
            ]
        );
    }

    #[test]
    fn parses_a_pw_dump() {
        let dump = r#"[
          {"id":40,"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Audio/Sink","node.name":"alsa_output.pci.analog","node.description":"Built-in Audio","object.serial":140}}},
          {"id":41,"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Audio/Sink","node.name":"bluez_output.AA_BB.1","node.description":"AirPods","device.api":"bluez5","object.serial":141}}},
          {"id":50,"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Stream/Output/Audio","application.name":"homepot","object.serial":150}}},
          {"id":51,"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Stream/Output/Audio","application.name":"Firefox","object.serial":151}}},
          {"id":70,"type":"PipeWire:Interface:Link","info":{"props":{"link.output.node":50,"link.input.node":40}}}
        ]"#;
        let (sinks, streams) = parse_pw_dump(dump, "homepot");
        assert_eq!(sinks.len(), 2);
        assert_eq!(sinks[1].kind, SinkKind::Bluetooth);
        assert_eq!(sinks[0].kind, SinkKind::Builtin);
        assert_eq!(
            streams,
            vec![Stream {
                id: 50,
                serial: 150,
                app: "homepot".into(),
                target: Some(40)
            }]
        );
        assert_eq!(parse_pw_dump("not json", "homepot"), (vec![], vec![]));
    }
}
