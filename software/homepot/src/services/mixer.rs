//! Per-app PipeWire mixer, monitor brightness and night light (Tools tab).
//!
//! * Local app streams: `pw-dump` (parsed by `parse_pw_dump`) lists the playing apps with volume and mute; changes go through
//!   `wpctl set-volume` / `wpctl set-mute` (argument lists, ids checked against the list just read).
//! * The monitor on the Pi's second HDMI: brightness through `ddcutil getvcp/setvcp 10`, night light through a `gammastep -O`
//!   child that stays alive while the warm colour is wanted.
//! * The main PC's monitors through the PC link: per-output brightness and night light (link `Brightness` / `NightLight`). The
//!   link does not report output names, so list them in `[mixer] pc_outputs = ["DP-1", "HDMI-A-1"]`.
//!
//! One event, `Event::Mixer(MixerView)`, carries every slider. Commands: `MixerRefresh`, `MixerStreamVolume`,
//! `MixerStreamMute`, `MixerMonitorBrightness`, `MixerNightLight`, `MixerPcBrightness`, `MixerPcNightLight`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Result};
use serde::Deserialize;
use serde_json::Value;

use crate::bus::{Bus, Command, Event};
use crate::services::tooltypes::{MixerOutput, MixerStream, MixerView};
use crate::services::{link, ServiceState};

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct MixerConfig {
    pub pc_outputs: Vec<String>,
}

// ---------------------------------------------------------------------------------------------------- pure parsing

/// Playing-app streams out of `pw-dump` JSON. wpctl's volume is the cube root of PipeWire's linear channel volume.
pub fn parse_pw_dump(text: &str) -> Vec<MixerStream> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut out: Vec<MixerStream> = items
        .iter()
        .filter_map(|o| {
            let info = o.get("info")?;
            let props = info.get("props")?;
            if props.get("media.class")?.as_str()? != "Stream/Output/Audio" {
                return None;
            }
            let id = u32::try_from(o.get("id")?.as_u64()?).ok()?;
            let name = ["application.name", "node.name", "media.name"]
                .iter()
                .find_map(|k| {
                    props
                        .get(*k)
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or("Stream");
            let p = info
                .get("params")
                .and_then(|p| p.get("Props"))
                .and_then(Value::as_array)
                .and_then(|a| {
                    a.iter()
                        .find(|x| x.get("volume").is_some() || x.get("channelVolumes").is_some())
                });
            let lin = p
                .and_then(|p| {
                    p.get("channelVolumes")
                        .and_then(Value::as_array)
                        .filter(|a| !a.is_empty())
                        .map(|a| a.iter().filter_map(Value::as_f64).sum::<f64>() / a.len() as f64)
                        .or_else(|| p.get("volume").and_then(Value::as_f64))
                })
                .unwrap_or(1.0);
            let muted = p
                .and_then(|p| p.get("mute"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some(MixerStream {
                id,
                name: name.chars().filter(|c| !c.is_control()).take(40).collect(),
                volume_pct: (lin.max(0.0).cbrt() * 100.0).round() as u32,
                muted,
            })
        })
        .collect();
    out.sort_by_key(|s| s.id);
    out
}

/// `(current, max)` out of `ddcutil getvcp 10 --brief` ("VCP 10 C 45 100").
pub fn parse_vcp_brief(text: &str) -> Option<(u32, u32)> {
    let w: Vec<&str> = text.split_whitespace().collect();
    let i = w.iter().position(|x| *x == "VCP")?;
    if w.get(i + 1) != Some(&"10") || w.get(i + 2) != Some(&"C") {
        return None;
    }
    let (cur, max) = (w.get(i + 3)?.parse().ok()?, w.get(i + 4)?.parse().ok()?);
    (max > 0).then_some((cur, max))
}

/// `wpctl set-volume` argument for a stream (never above 100 %).
pub fn wpctl_volume_args(id: u32, percent: u8) -> Vec<String> {
    vec![
        "set-volume".into(),
        id.to_string(),
        format!("{:.2}", f64::from(percent.min(100)) / 100.0),
    ]
}

pub fn wpctl_mute_args(id: u32, muted: bool) -> Vec<String> {
    vec![
        "set-mute".into(),
        id.to_string(),
        if muted { "1" } else { "0" }.into(),
    ]
}

pub fn ddcutil_set_args(percent: u8, max: u32) -> Vec<String> {
    let v = (u32::from(percent.min(100)) * max.max(1) + 50) / 100;
    vec!["setvcp".into(), "10".into(), v.to_string()]
}

pub fn gammastep_args(temperature: u32) -> Vec<String> {
    vec!["-O".into(), temperature.clamp(1000, 10000).to_string()]
}

pub fn valid_output(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

// ---------------------------------------------------------------------------------------------------- service

struct Local {
    streams: Vec<MixerStream>,
    monitor: Option<(u32, u32)>,
    gammastep: Option<tokio::process::Child>,
    night_temp: u32,
    pc_brightness: std::collections::HashMap<String, u8>,
    pc_night: (bool, u32),
}

pub struct MixerService {
    bus: Bus,
    cfg: MixerConfig,
    inner: Mutex<Local>,
    async_lock: tokio::sync::Mutex<()>,
}

async fn run(prog: &str, args: &[String], secs: u64) -> Result<String> {
    let out = tokio::time::timeout(
        Duration::from_secs(secs),
        tokio::process::Command::new(prog)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output(),
    )
    .await
    .map_err(|_| anyhow::anyhow!("{prog} took too long"))?
    .map_err(|_| anyhow::anyhow!("{prog} is not available on this machine"))?;
    if !out.status.success() {
        bail!(
            "{prog}: {}",
            String::from_utf8_lossy(&out.stderr)
                .lines()
                .last()
                .unwrap_or("failed")
                .chars()
                .filter(|c| !c.is_control())
                .take(100)
                .collect::<String>()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

impl MixerService {
    pub fn new(bus: Bus, config: &crate::config::Config) -> Self {
        let cfg: MixerConfig = config.section("mixer");
        Self {
            bus,
            cfg,
            inner: Mutex::new(Local {
                streams: Vec::new(),
                monitor: None,
                gammastep: None,
                night_temp: 4500,
                pc_brightness: Default::default(),
                pc_night: (false, 4500),
            }),
            async_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn view(&self) -> MixerView {
        let g = self.inner.lock().unwrap();
        let hub = link::hub();
        MixerView {
            streams: g.streams.clone(),
            pipewire_available: crate::services::toolhub::binary_exists("wpctl")
                && crate::services::toolhub::binary_exists("pw-dump"),
            monitor_brightness: g
                .monitor
                .map(|(c, m)| ((c * 100 + m / 2) / m).min(100) as u8),
            monitor_available: crate::services::toolhub::binary_exists("ddcutil"),
            night_light_available: crate::services::toolhub::binary_exists("gammastep"),
            night_light_on: g.gammastep.is_some(),
            night_light_temp: g.night_temp,
            pc_connected: hub.as_ref().is_some_and(|h| h.connected()),
            pc_outputs: self
                .cfg
                .pc_outputs
                .iter()
                .filter(|o| valid_output(o))
                .map(|o| MixerOutput {
                    name: o.clone(),
                    percent: g.pc_brightness.get(o).copied().unwrap_or(100),
                })
                .collect(),
            pc_night_light_on: g.pc_night.0,
            pc_night_light_temp: g.pc_night.1,
        }
    }

    pub fn emit(&self) {
        self.bus.emit(Event::Mixer(self.view()));
    }

    /// Re-read streams (pw-dump) and, when `slow`, the monitor brightness (ddcutil can take seconds).
    pub async fn refresh(&self, slow: bool) {
        if crate::services::toolhub::binary_exists("pw-dump") {
            if let Ok(t) = run("pw-dump", &[], 6).await {
                self.inner.lock().unwrap().streams = parse_pw_dump(&t);
            }
        }
        if slow && crate::services::toolhub::binary_exists("ddcutil") {
            if let Ok(t) = run(
                "ddcutil",
                &["getvcp".into(), "10".into(), "--brief".into()],
                20,
            )
            .await
            {
                self.inner.lock().unwrap().monitor = parse_vcp_brief(&t);
            }
        }
        self.emit();
    }

    async fn stream_known(&self, id: u32) -> Result<()> {
        if !self
            .inner
            .lock()
            .unwrap()
            .streams
            .iter()
            .any(|s| s.id == id)
        {
            self.refresh(false).await;
        }
        if self
            .inner
            .lock()
            .unwrap()
            .streams
            .iter()
            .any(|s| s.id == id)
        {
            Ok(())
        } else {
            bail!("That app is not playing any more")
        }
    }

    pub async fn set_stream_volume(&self, id: u32, percent: u8) -> Result<()> {
        let _g = self.async_lock.lock().await;
        self.stream_known(id).await?;
        run("wpctl", &wpctl_volume_args(id, percent), 5).await?;
        if let Some(s) = self
            .inner
            .lock()
            .unwrap()
            .streams
            .iter_mut()
            .find(|s| s.id == id)
        {
            s.volume_pct = u32::from(percent.min(100));
        }
        self.emit();
        Ok(())
    }

    pub async fn set_stream_mute(&self, id: u32, muted: bool) -> Result<()> {
        let _g = self.async_lock.lock().await;
        self.stream_known(id).await?;
        run("wpctl", &wpctl_mute_args(id, muted), 5).await?;
        if let Some(s) = self
            .inner
            .lock()
            .unwrap()
            .streams
            .iter_mut()
            .find(|s| s.id == id)
        {
            s.muted = muted;
        }
        self.emit();
        Ok(())
    }

    pub async fn set_monitor_brightness(&self, percent: u8) -> Result<()> {
        let _g = self.async_lock.lock().await;
        let max = self.inner.lock().unwrap().monitor.map_or(100, |m| m.1);
        run("ddcutil", &ddcutil_set_args(percent, max), 20).await?;
        self.inner.lock().unwrap().monitor =
            Some((((u32::from(percent.min(100)) * max) + 50) / 100, max));
        self.emit();
        Ok(())
    }

    pub async fn set_night_light(&self, on: bool, temperature: u32) -> Result<()> {
        let _g = self.async_lock.lock().await;
        let old = self.inner.lock().unwrap().gammastep.take();
        if let Some(mut c) = old {
            let _ = c.kill().await;
        }
        if on {
            let child = tokio::process::Command::new("gammastep")
                .args(gammastep_args(temperature))
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(|_| anyhow::anyhow!("gammastep is not available on this machine"))?;
            let mut g = self.inner.lock().unwrap();
            g.gammastep = Some(child);
            g.night_temp = temperature.clamp(1000, 10000);
        } else if crate::services::toolhub::binary_exists("gammastep") {
            let _ = run("gammastep", &["-x".into()], 5).await; // reset the screen colour
        }
        self.emit();
        Ok(())
    }

    pub fn set_pc_brightness(&self, output: &str, percent: u8) -> Result<()> {
        let Some(h) = link::hub() else {
            bail!("PC link is off")
        };
        h.send_brightness(output, percent)
            .map_err(|e| anyhow::anyhow!(e))?;
        self.inner
            .lock()
            .unwrap()
            .pc_brightness
            .insert(output.to_owned(), percent.min(100));
        self.emit();
        Ok(())
    }

    pub fn set_pc_night_light(&self, on: bool, temperature: u32) -> Result<()> {
        let Some(h) = link::hub() else {
            bail!("PC link is off")
        };
        h.send_night_light(on, Some(temperature))
            .map_err(|e| anyhow::anyhow!(e))?;
        self.inner.lock().unwrap().pc_night = (on, temperature.clamp(1000, 10000));
        self.emit();
        Ok(())
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            let cmd = match rx.recv().await {
                Ok(c) => c,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            };
            let st = st.clone();
            // Privacy lock: a mixer command from the touch screen is refused while the area is closed.
            if matches!(
                cmd,
                Command::MixerRefresh
                    | Command::MixerStreamVolume { .. }
                    | Command::MixerStreamMute { .. }
                    | Command::MixerMonitorBrightness { .. }
                    | Command::MixerNightLight { .. }
                    | Command::MixerPcBrightness { .. }
                    | Command::MixerPcNightLight { .. }
            ) && !crate::services::lock::allowed(crate::services::lock::Area::Mixer)
            {
                st.bus
                    .emit(Event::Toast("Locked: use Face ID or your PIN".into()));
                continue;
            }
            let result: Option<Result<()>> = match cmd {
                Command::MixerRefresh => {
                    let st2 = st.clone();
                    tokio::spawn(async move { st2.tools.mixer.refresh(true).await });
                    None
                }
                Command::MixerStreamVolume { id, percent } => {
                    Some(st.tools.mixer.set_stream_volume(id, percent).await)
                }
                Command::MixerStreamMute { id, muted } => {
                    Some(st.tools.mixer.set_stream_mute(id, muted).await)
                }
                Command::MixerMonitorBrightness { percent } => {
                    Some(st.tools.mixer.set_monitor_brightness(percent).await)
                }
                Command::MixerNightLight { on, temperature } => {
                    Some(st.tools.mixer.set_night_light(on, temperature).await)
                }
                Command::MixerPcBrightness { output, percent } => Some(if valid_output(&output) {
                    st.tools.mixer.set_pc_brightness(&output, percent)
                } else {
                    Err(anyhow::anyhow!("Bad output name"))
                }),
                Command::MixerPcNightLight { on, temperature } => {
                    Some(st.tools.mixer.set_pc_night_light(on, temperature))
                }
                _ => None,
            };
            if let Some(Err(e)) = result {
                st.bus.emit(Event::Toast(format!("Mixer: {e}")));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_streams_from_pw_dump() {
        let dump = r#"[
          {"id":40,"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Audio/Sink","node.name":"alsa_output"}}},
          {"id":71,"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Stream/Output/Audio","application.name":"Firefox","media.name":"Tab"},
             "params":{"Props":[{"volume":1.0,"mute":false,"channelVolumes":[0.125,0.125]}]}}},
          {"id":65,"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Stream/Output/Audio","node.name":"mpd"},
             "params":{"Props":[{"mute":true,"channelVolumes":[1.0,1.0]}]}}},
          {"id":90,"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Stream/Input/Audio","application.name":"Mic"}}}
        ]"#;
        let s = parse_pw_dump(dump);
        assert_eq!(
            s.iter()
                .map(|x| (x.id, x.name.as_str(), x.volume_pct, x.muted))
                .collect::<Vec<_>>(),
            [(65, "mpd", 100, true), (71, "Firefox", 50, false)]
        );
        assert!(parse_pw_dump("garbage").is_empty());
        assert!(parse_pw_dump("[]").is_empty());
    }

    #[test]
    fn parses_ddcutil_and_builds_argument_lists() {
        assert_eq!(parse_vcp_brief("VCP 10 C 45 100\n"), Some((45, 100)));
        assert_eq!(parse_vcp_brief("VCP 12 C 45 100"), None);
        assert_eq!(parse_vcp_brief("Display not found"), None);
        assert_eq!(parse_vcp_brief("VCP 10 C 5 0"), None);
        assert_eq!(wpctl_volume_args(71, 35), ["set-volume", "71", "0.35"]);
        assert_eq!(wpctl_volume_args(71, 250), ["set-volume", "71", "1.00"]);
        assert_eq!(wpctl_mute_args(71, true), ["set-mute", "71", "1"]);
        assert_eq!(ddcutil_set_args(50, 100), ["setvcp", "10", "50"]);
        assert_eq!(ddcutil_set_args(50, 255), ["setvcp", "10", "128"]);
        assert_eq!(gammastep_args(4500), ["-O", "4500"]);
        assert_eq!(gammastep_args(99999), ["-O", "10000"]);
        assert!(
            valid_output("DP-4")
                && valid_output("HDMI-A-1")
                && !valid_output("DP 4")
                && !valid_output("-x;")
                && !valid_output("")
        );
    }

    #[test]
    fn view_lists_the_configured_pc_outputs_only() {
        let cfg: crate::config::Config = Default::default();
        let m = MixerService::new(Bus::new(), &cfg);
        let v = m.view();
        assert!(
            v.pc_outputs.is_empty() && v.streams.is_empty() && !v.pc_connected && !v.night_light_on
        );
    }
}
