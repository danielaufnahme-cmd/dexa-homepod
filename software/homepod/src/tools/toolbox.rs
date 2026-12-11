//! Assistant tools for the Tools tab: SSH tunnels, cinema, USB eject, mixer and hotspot. (No terminal tool: the
//! terminal is on the device screen only.)
//!
//! Tool names that the privacy lock knows (`lock::tool_area`): `ssh_tunnels` (tunnels area), `cinema` (desktop area), `mixer`, `hotspot` and `usb_drives` (their own areas).

use serde_json::{json, Value};

use crate::bus::Command;
use crate::services::lock::{self, Area};
use crate::services::tooltypes::{CinemaItem, CinemaLibrary};
use crate::services::{self, cinema, tunnels, usbdrives};
use crate::tools::{async_trait_shim::BoxFuture, Tool, ToolCtx};

fn spec(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({ "name": name, "description": description, "input_schema": { "type": "object", "properties": properties, "required": required } })
}

fn s<'a>(input: &'a Value, key: &str) -> &'a str {
    input.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

macro_rules! tool {
    ($name:ident, $spec:expr, |$st:ident, $input:ident| $body:expr) => {
        pub struct $name;
        impl Tool for $name {
            fn spec(&self) -> Value {
                $spec
            }
            fn call(
                &self,
                ctx: ToolCtx,
                input: Value,
            ) -> BoxFuture<'static, anyhow::Result<String>> {
                Box::pin(async move {
                    let $st = services::state_or_init(&ctx);
                    let $input = input;
                    $body
                })
            }
        }
    };
}

/// A library title that matches what the user said: exact title, then "show + season/episode", then a contained word run.
pub fn find_title(lib: &CinemaLibrary, query: &str) -> Option<CinemaItem> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let episodes = lib
        .shows
        .iter()
        .flat_map(|s| s.seasons.iter())
        .flat_map(|s| s.episodes.iter());
    let all: Vec<&CinemaItem> = lib.movies.iter().chain(episodes).collect();
    let label = |i: &CinemaItem| {
        if i.kind == "movie" {
            i.title.to_lowercase()
        } else {
            format!("{} s{:02}e{:02} {}", i.show, i.season, i.episode, i.title).to_lowercase()
        }
    };
    if let Some(i) = all.iter().find(|i| i.title.to_lowercase() == q) {
        return Some((*i).clone());
    }
    // A show name alone: continue where the user stopped, else the first unwatched, else the first episode.
    let resume = |show: &crate::services::tooltypes::CinemaShow| {
        let eps: Vec<&CinemaItem> = show
            .seasons
            .iter()
            .flat_map(|s| s.episodes.iter())
            .collect();
        eps.iter()
            .find(|e| e.position_s > 10.0 && !e.watched)
            .or_else(|| eps.iter().find(|e| !e.watched))
            .or_else(|| eps.first())
            .map(|e| (*e).clone())
    };
    if let Some(show) = lib.shows.iter().find(|s| s.name.to_lowercase() == q) {
        return resume(show);
    }
    if let Some(i) = all.iter().find(|i| label(i).contains(&q)) {
        return Some((*i).clone());
    }
    lib.shows
        .iter()
        .find(|s| s.name.to_lowercase().contains(&q))
        .and_then(resume)
}

/// Case-insensitive unique match of `query` among `names`.
pub fn unique_match<'a>(names: &'a [String], query: &str) -> Result<&'a String, String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Err("Which one?".into());
    }
    if let Some(n) = names.iter().find(|n| n.to_lowercase() == q) {
        return Ok(n);
    }
    let hits: Vec<&String> = names
        .iter()
        .filter(|n| n.to_lowercase().contains(&q))
        .collect();
    match hits.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("Nothing is called '{query}'")),
        many => Err(format!(
            "More than one matches: {}",
            many.iter()
                .map(|n| n.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

tool!(SshTunnelsTool,
    spec("ssh_tunnels", "List, start or stop the saved SSH tunnels / port forwards (set up in Tools, SSH tunnels). Only saved entries can be started; they use key files, never passwords.",
        json!({ "action": { "type": "string", "enum": ["list", "start", "stop"] }, "name": { "type": "string", "description": "Tunnel name for start / stop" } }), &["action"]),
    |st, input| {
        let list = st.tools.tunnels.list();
        match s(&input, "action") {
            "list" => Ok(if list.is_empty() { "No tunnels are saved.".into() } else {
                list.iter().map(|t| format!("{}: {}{}", t.spec.name, if t.running { "running" } else { "stopped" }, if t.last_error.is_empty() { String::new() } else { format!(" (last error: {})", t.last_error) })).collect::<Vec<_>>().join("\n")
            }),
            a @ ("start" | "stop") => {
                let names: Vec<String> = list.iter().map(|t| t.spec.name.clone()).collect();
                let name = unique_match(&names, s(&input, "name")).map_err(|e| anyhow::anyhow!(e))?;
                let t = list.iter().find(|t| &t.spec.name == name).expect("name came from the list");
                if a == "start" {
                    st.tools.tunnels.start(t.spec.id)?;
                    Ok(format!("Starting tunnel {name}."))
                } else {
                    st.tools.tunnels.stop(t.spec.id);
                    Ok(format!("Stopping tunnel {name}."))
                }
            }
            other => anyhow::bail!("Unknown action '{other}'"),
        }
    }
);

tool!(CinemaTool,
    spec("cinema", "Offline movies and series on the device (mpv). Play a title by name, pause, resume, stop, skip to the next episode, jump by seconds, or list what is in the library.",
        json!({ "action": { "type": "string", "enum": ["list", "play", "pause", "resume", "stop", "next", "seek"] }, "title": { "type": "string", "description": "Movie title, show name or 'Show S01E02'" }, "seconds": { "type": "number", "description": "For seek: seconds forward (+) or back (-)" } }), &["action"]),
    |st, input| {
        let c = &st.tools.cinema;
        match s(&input, "action") {
            "list" => {
                let lib = c.library_view();
                let shows: Vec<String> = lib.shows.iter().map(|s| s.name.clone()).collect();
                let movies: Vec<String> = lib.movies.iter().map(|m| m.title.clone()).collect();
                Ok(format!("Movies ({}): {}\nSeries ({}): {}", movies.len(), movies.iter().take(25).cloned().collect::<Vec<_>>().join(", "), shows.len(), shows.iter().take(25).cloned().collect::<Vec<_>>().join(", ")))
            }
            "play" => {
                let lib = c.library_view();
                let Some(item) = find_title(&lib, s(&input, "title")) else { return Ok("I could not find that title in the library.".into()) };
                c.play(&item.id)?;
                Ok(format!("Playing {}.", if item.kind == "movie" { item.title } else { format!("{} season {} episode {}", item.show, item.season, item.episode) }))
            }
            "pause" => c.ctl("pause", 0.0).map(|_| "Paused.".into()),
            "resume" => c.ctl("play", 0.0).map(|_| "Playing.".into()),
            "stop" => {
                c.stop();
                Ok("Stopped.".into())
            }
            "next" => c.next().map(|_| "Next episode.".into()),
            "seek" => {
                let secs = input.get("seconds").and_then(Value::as_f64).unwrap_or(0.0);
                c.ctl("seek", secs).map(|_| format!("Jumped {secs:+} seconds."))
            }
            other => anyhow::bail!("Unknown action '{other}'"),
        }
    }
);

tool!(UsbEjectTool,
    spec("usb_drives", "List the USB drives that are mounted, or safely eject ONE of them by its name (label). The system disk can never be ejected. There is no 'eject all'.",
        json!({ "action": { "type": "string", "enum": ["list", "eject"] }, "name": { "type": "string", "description": "Drive label or device (/dev/sda1) for eject" } }), &["action"]),
    |_st, input| {
        lock::ensure(Area::Usb)?;
        let Some(list) = usbdrives::list().await else { return Ok("USB drive listing is not available on this machine.".into()) };
        match s(&input, "action") {
            "list" => Ok(if list.is_empty() { "No USB drives are mounted.".into() } else { list.iter().map(|d| format!("{} ({}, {})", d.label_or_device(), d.size, d.device)).collect::<Vec<_>>().join("\n") }),
            "eject" => {
                let names: Vec<String> = list.iter().flat_map(|d| [d.label.clone(), d.device.clone()]).filter(|n| !n.is_empty()).collect();
                let name = unique_match(&names, s(&input, "name")).map_err(|e| anyhow::anyhow!(e))?;
                let drive = list.iter().find(|d| &d.label == name || &d.device == name).expect("name came from the list");
                usbdrives::eject(&drive.device).await.map_err(|e| anyhow::anyhow!(e))
            }
            other => anyhow::bail!("Unknown action '{other}'"),
        }
    }
);

tool!(MixerTool,
    spec("mixer", "Per-app volume on the device (what each playing app does), the brightness of the monitor on the HomePod's HDMI, and night light. Use list first to see the apps.",
        json!({ "action": { "type": "string", "enum": ["list", "app_volume", "app_mute", "app_unmute", "monitor_brightness", "night_light"] },
                "app": { "type": "string" }, "percent": { "type": "integer", "minimum": 0, "maximum": 100 }, "on": { "type": "boolean" }, "temperature": { "type": "integer", "description": "Kelvin, 1000 to 10000" } }), &["action"]),
    |st, input| {
        lock::ensure(Area::Mixer)?;
        let m = &st.tools.mixer;
        m.refresh(false).await;
        let v = m.view();
        let find = |app: &str| -> anyhow::Result<u32> {
            let names: Vec<String> = v.streams.iter().map(|s| s.name.clone()).collect();
            let n = unique_match(&names, app).map_err(|e| anyhow::anyhow!(e))?;
            Ok(v.streams.iter().find(|s| &s.name == n).expect("from list").id)
        };
        match s(&input, "action") {
            "list" => Ok(if v.streams.is_empty() { "No app is playing sound.".into() } else { v.streams.iter().map(|s| format!("{}: {} %{}", s.name, s.volume_pct, if s.muted { " (muted)" } else { "" })).collect::<Vec<_>>().join("\n") }),
            "app_volume" => {
                let p = input.get("percent").and_then(Value::as_u64).ok_or_else(|| anyhow::anyhow!("What percent?"))?.min(100) as u8;
                m.set_stream_volume(find(s(&input, "app"))?, p).await.map(|_| format!("Set to {p} %."))
            }
            "app_mute" => m.set_stream_mute(find(s(&input, "app"))?, true).await.map(|_| "Muted.".into()),
            "app_unmute" => m.set_stream_mute(find(s(&input, "app"))?, false).await.map(|_| "Unmuted.".into()),
            "monitor_brightness" => {
                let p = input.get("percent").and_then(Value::as_u64).ok_or_else(|| anyhow::anyhow!("What percent?"))?.min(100) as u8;
                m.set_monitor_brightness(p).await.map(|_| format!("Monitor brightness {p} %."))
            }
            "night_light" => {
                let on = input.get("on").and_then(Value::as_bool).unwrap_or(true);
                m.set_night_light(on, input.get("temperature").and_then(Value::as_u64).unwrap_or(4500) as u32).await.map(|_| if on { "Night light on." } else { "Night light off." }.into())
            }
            other => anyhow::bail!("Unknown action '{other}'"),
        }
    }
);

tool!(HotspotTool,
    spec("hotspot", "Status of the basement Wi-Fi hotspot (on or off, name, connected devices, ad-block, exit node), or switch it off.",
        json!({ "action": { "type": "string", "enum": ["status", "off"] } }), &["action"]),
    |st, input| {
        lock::ensure(Area::Hotspot)?;
        match s(&input, "action") {
            "status" => {
                let v = services::toolhub::hotspot_view(&st).await;
                Ok(if !v.available { "The hotspot is not available on this machine.".into() } else {
                    format!("Hotspot '{}' is {}. {} devices connected. Ad-block {}. Exit node {}.", v.ssid, if v.on { "on" } else { "off" }, v.clients,
                        v.adblock.map_or("unknown", |b| if b { "on" } else { "off" }), v.exit_node.map_or("unknown", |b| if b { "advertised" } else { "off" }))
                })
            }
            "off" => {
                st.bus.send(Command::HotspotOff);
                Ok("Switching the hotspot off.".into())
            }
            other => anyhow::bail!("Unknown action '{other}'"),
        }
    }
);

#[allow(dead_code)]
fn _uses(_: &tunnels::TunnelConfig, _: &cinema::MoviesConfig) {}

#[cfg(test)]
mod tests;
