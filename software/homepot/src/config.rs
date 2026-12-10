//! Config: one TOML file (default `/etc/homepot/config.toml`, else `~/.config/homepot/config.toml`,
//! override with `HOMEPOT_CONFIG`). Each module reads ONLY its own section with `section::<T>("name")`,
//! so nobody has to edit a shared struct. Secrets live in a separate file (`secrets.toml`, mode 0600,
//! same folder) read with `secret("ELEVENLABS_API_KEY")`; env vars of the same name win.
//!
//! Settings changed at run time (by voice: 12/24 h, units, night mode, display mode, …) are written to
//! `state.toml` in the data dir with `save_state`, never to config.toml.
//!
//! OWNERSHIP: manager. Agents may add helper functions at the end and must list them in their report.

use std::path::PathBuf;

#[cfg(test)]
use anyhow::Context;
use anyhow::Result;
use serde::{de::DeserializeOwned, Serialize};

#[derive(Debug, Clone, Default)]
pub struct Config {
    table: toml::Table,
    secrets: toml::Table,
    pub dir: PathBuf,
    /// What `validate` found wrong in config.toml at start-up (one sentence each); empty = the file is fine.
    pub problems: Vec<String>,
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = std::env::var_os("HOMEPOT_CONFIG")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let etc = PathBuf::from("/etc/homepot/config.toml");
                if etc.exists() {
                    etc
                } else {
                    dirs::config_dir()
                        .unwrap_or_default()
                        .join("homepot/config.toml")
                }
            });
        let dir = path.parent().map(PathBuf::from).unwrap_or_default();
        let mut problems = Vec::new();
        let mut table = match std::fs::read_to_string(&path) {
            Ok(s) => s.parse::<toml::Table>().unwrap_or_else(|e| {
                // A broken file must not keep the speaker from starting: run on the defaults and say so.
                problems.push(format!(
                    "{}: {}. The whole file is ignored and the defaults are used.",
                    path.display(),
                    e.message().trim()
                ));
                toml::Table::new()
            }),
            Err(_) => toml::Table::new(), // all defaults
        };
        problems.extend(validate(&mut table));
        let secrets = std::fs::read_to_string(dir.join("secrets.toml"))
            .ok()
            .and_then(|s| s.parse::<toml::Table>().ok())
            .unwrap_or_default();
        Ok(Self {
            table,
            secrets,
            dir,
            problems,
        })
    }

    /// A config from TOML text (tests; no files are read).
    #[cfg(test)]
    pub fn from_toml_str(text: &str) -> Result<Self> {
        Ok(Self {
            table: text.parse::<toml::Table>().context("parse config text")?,
            ..Self::default()
        })
    }

    /// A config from TOML text, checked like the real file (tests): the bad keys are dropped and listed in `problems`.
    #[cfg(test)]
    pub fn from_toml_str_checked(text: &str) -> Self {
        let mut table = text.parse::<toml::Table>().unwrap_or_default();
        let problems = validate(&mut table);
        Self {
            table,
            problems,
            ..Self::default()
        }
    }

    /// `[name]` deserialized into T; missing section/fields = T's serde defaults.
    pub fn section<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        match self.table.get(name) {
            Some(v) => v.clone().try_into().unwrap_or_else(|e| {
                tracing::warn!("config [{name}] invalid, using defaults: {e}");
                T::default()
            }),
            None => T::default(),
        }
    }

    pub fn secret(&self, key: &str) -> Option<String> {
        std::env::var(key)
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.secrets
                    .get(key)
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
            })
    }
}

/// Where Homepot keeps its own data (memory, timers, state.toml, music cache).
pub fn data_dir() -> PathBuf {
    std::env::var_os("HOMEPOT_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::data_dir()
                .unwrap_or_else(|| PathBuf::from("/var/lib"))
                .join("homepot")
        })
}

/// Persist a small piece of run-time state as `<data_dir>/state/<name>.toml`.
pub fn save_state<T: Serialize>(name: &str, value: &T) -> Result<()> {
    let dir = data_dir().join("state");
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{name}.toml.tmp"));
    std::fs::write(&tmp, toml::to_string(value)?)?;
    std::fs::rename(tmp, dir.join(format!("{name}.toml")))?;
    Ok(())
}

pub fn load_state<T: DeserializeOwned + Default>(name: &str) -> T {
    std::fs::read_to_string(data_dir().join("state").join(format!("{name}.toml")))
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------------------------
// Start-up check of config.toml. Every problem becomes one plain sentence naming the section, the key and what is
// wrong; the bad key (or, for an unknown name, nothing) is dropped so the default applies and the app still starts.
// ---------------------------------------------------------------------------------------------------------------

use serde::de::{self, Deserialize, Deserializer, Visitor};

/// One settings struct that reads (part of) a section.
struct Reader {
    section: &'static str,
    fields: Vec<&'static str>,
    /// Can this table (only keys of this reader) be turned into the struct?
    check: Box<dyn Fn(&toml::Table) -> Result<(), String>>,
}

/// A deserializer that only reports the field names of the struct it is asked to read.
struct FieldProbe(std::cell::RefCell<Vec<&'static str>>);

#[derive(Debug)]
struct Stop;
impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("probe done")
    }
}
impl std::error::Error for Stop {}
impl de::Error for Stop {
    fn custom<T: std::fmt::Display>(_: T) -> Self {
        Stop
    }
}

impl<'de> Deserializer<'de> for &FieldProbe {
    type Error = Stop;
    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, Stop> {
        *self.0.borrow_mut() = fields.to_vec();
        Err(Stop)
    }
    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Stop> {
        Err(Stop)
    }
    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit unit_struct
        newtype_struct seq tuple tuple_struct map enum identifier ignored_any
    }
}

fn fields_of<T: for<'de> Deserialize<'de>>() -> Vec<&'static str> {
    let p = FieldProbe(Default::default());
    let _ = T::deserialize(&p);
    let v = p.0.borrow().clone();
    v
}

fn reader<T: serde::de::DeserializeOwned>(section: &'static str) -> Reader {
    Reader {
        section,
        fields: fields_of::<T>(),
        check: Box::new(|t| {
            toml::Value::Table(t.clone())
                .try_into::<T>()
                .map(|_| ())
                .map_err(|e| e.message().to_owned())
        }),
    }
}

/// Every section the code reads, with the struct(s) that read it. A new `section("name")` call needs a row here
/// (a test in this file fails otherwise) and its keys belong in `deploy/config.example.toml`.
fn registry() -> Vec<Reader> {
    use crate::services as s;
    vec![
        reader::<crate::voice::VoiceConfig>("voice"),
        reader::<crate::buttons::ButtonsConfig>("buttons"),
        reader::<crate::ui::weather::WeatherConfig>("weather"),
        reader::<s::calendar::CalendarConfig>("calendar"),
        reader::<s::email::EmailConfig>("email"),
        reader::<s::telegram::TelegramConfig>("telegram"),
        reader::<s::presence::PresenceConfig>("presence"),
        reader::<s::briefing::BriefingConfig>("briefing"),
        reader::<s::dexa_link::DexaLinkConfig>("dexa_link"),
        reader::<crate::ui::pack::DisplayConfig>("display"),
        reader::<s::power::PowerConfig>("power"),
        reader::<s::leds::LedConfig>("leds"),
        reader::<crate::voice::offline::OfflineVoiceConfig>("offline_voice"),
        reader::<crate::knob::KnobConfig>("knob"),
        reader::<s::radar::RadarConfig>("radar"),
        reader::<s::matrix::MatrixConfig>("matrix"),
        reader::<s::ntfy::NtfyConfig>("ntfy"),
        reader::<s::watchdog::WatchdogConfig>("watchdog"),
        reader::<s::offline_ai::OfflineAiConfig>("offline_ai"),
        reader::<s::cinema::MoviesConfig>("movies"),
        reader::<s::slides::DesktopConfig>("desktop"),
        reader::<s::link::LinkConfig>("link"),
        reader::<s::guards::FanGuardConfig>("fan_guard"),
        reader::<s::guards::UsbGuardConfig>("usb_guard"),
        reader::<s::guards::TravelModeConfig>("travel_mode"),
        reader::<s::slides::MarketsConfig>("markets"),
        reader::<s::netsetup::HotspotConfig>("hotspot"),
        reader::<s::codes::CodesConfig>("codes"),
        reader::<s::daily::GuestWifiConfig>("guest_wifi"),
        reader::<s::pricewatch::PriceWatchConfig>("pricewatch"),
        reader::<s::receipts::ReceiptsConfig>("receipts"),
        reader::<s::callsign::CallSignConfig>("call_sign"),
        reader::<s::news::NewsConfig>("news"),
        reader::<crate::voice::tts::NightVoiceConfig>("voice_night"),
        reader::<s::voicenotes::VoiceNotesConfig>("voice_notes"),
        reader::<s::term::TermConfig>("terminal"),
        reader::<s::tunnels::TunnelConfig>("tunnels"),
        reader::<s::qrscan::QrScanConfig>("qrscan"),
        reader::<s::wiki::WikiConfig>("wiki"),
        reader::<s::nettest::NetTestConfig>("nettest"),
        reader::<s::dbmeter::DbConfig>("dbmeter"),
        reader::<s::mixer::MixerConfig>("mixer"),
        reader::<s::audio_route::AudioConfig>("audio"),
        reader::<s::musicsync::MusicLibConfig>("music"),
        reader::<s::musicsync::MusicServerConfig>("music_server"),
        reader::<s::lock::LockConfig>("lock"),
        reader::<s::power_save::PowerSaveConfig>("power_save"),
        reader::<s::school::SchoolConfig>("school"),
        reader::<s::lectures::SchoolTimetableHolder>("school"),
        reader::<s::lectures::LecturesConfig>("lectures"),
        reader::<s::carry::CarryConfig>("carry"),
        reader::<s::web_panel::access::WebConfig>("web"),
        reader::<s::backup::BackupConfig>("backup"),
    ]
}

/// Keys the example documents that a script (not Rust) reads.
const SCRIPT_KEYS: &[(&str, &str)] = &[("desktop", "sunshine_host")];

/// A value rule on top of the type: what the number, text or list may be.
#[derive(Clone, Copy)]
enum Rule {
    /// Raspberry Pi header GPIO, BCM numbering.
    Gpio,
    Port,
    /// A whole or fractional number in `lo..=hi`.
    Range(f64, f64, &'static str),
    /// "HH:MM", or empty (not set).
    Clock,
    /// http(s) URL, or empty (not set); a list of them for an array.
    Url,
    /// `aa:bb:cc:dd:ee:ff`, or empty.
    Mac,
    /// Case-insensitive choice of words ("" is allowed when listed).
    OneOf(&'static [&'static str]),
    /// A list of networks in CIDR form.
    Cidrs,
}

const RULES: &[(&str, &str, Rule)] = &[
    ("buttons", "power", Rule::Gpio),
    ("buttons", "mute", Rule::Gpio),
    ("buttons", "mode", Rule::Gpio),
    ("buttons", "aux_mode", Rule::Gpio),
    ("knob", "clk_gpio", Rule::Gpio),
    ("knob", "dt_gpio", Rule::Gpio),
    ("knob", "sw_gpio", Rule::Gpio),
    ("radar", "out_gpio", Rule::Gpio),
    ("power", "charge_cutoff_gpio", Rule::Gpio),
    ("power", "amp_mute_gpio", Rule::Gpio),
    ("power", "radar_power_gpio", Rule::Gpio),
    ("email", "port", Rule::Port),
    ("email", "smtp_port", Rule::Port),
    ("offline_ai", "port", Rule::Port),
    ("desktop", "wol_port", Rule::Port),
    (
        "school",
        "recording_brightness_pct",
        Rule::Range(0.0, 100.0, "a percentage (0 to 100)"),
    ),
    (
        "carry",
        "wake_brightness_pct",
        Rule::Range(0.0, 100.0, "a percentage (0 to 100)"),
    ),
    (
        "carry",
        "usb_cut_percent",
        Rule::Range(0.0, 100.0, "a percentage (0 to 100)"),
    ),
    (
        "carry",
        "charge_limit_pct",
        Rule::Range(0.0, 100.0, "a percentage (0 to 100)"),
    ),
    (
        "carry",
        "sun_boost_pct",
        Rule::Range(0.0, 100.0, "a percentage (0 to 100)"),
    ),
    (
        "power_save",
        "battery_brightness_min",
        Rule::Range(0.0, 100.0, "a percentage (0 to 100)"),
    ),
    (
        "power_save",
        "battery_brightness_max",
        Rule::Range(0.0, 100.0, "a percentage (0 to 100)"),
    ),
    (
        "knob",
        "step_pct",
        Rule::Range(0.0, 100.0, "a percentage (0 to 100)"),
    ),
    (
        "usb_guard",
        "percent",
        Rule::Range(0.0, 100.0, "a percentage (0 to 100)"),
    ),
    (
        "leds",
        "brightness",
        Rule::Range(1.0, 31.0, "a brightness from 1 to 31"),
    ),
    (
        "travel_mode",
        "brightness",
        Rule::Range(0.05, 1.0, "a brightness from 0.05 to 1.0"),
    ),
    (
        "pricewatch",
        "check_hour",
        Rule::Range(0.0, 23.0, "an hour (0 to 23)"),
    ),
    (
        "voice_night",
        "start_hour",
        Rule::Range(0.0, 23.0, "an hour (0 to 23)"),
    ),
    (
        "voice_night",
        "end_hour",
        Rule::Range(0.0, 23.0, "an hour (0 to 23)"),
    ),
    ("backup", "time", Rule::Clock),
    (
        "backup",
        "mode",
        Rule::OneOf(&["git", "tailscale_rsync", "local"]),
    ),
    ("school", "mon_fri_start", Rule::Clock),
    ("school", "mon_fri_end", Rule::Clock),
    ("calendar", "url", Rule::Url),
    ("matrix", "homeserver", Rule::Url),
    ("ntfy", "server", Rule::Url),
    ("dexa_link", "pc_url", Rule::Url),
    ("nettest", "speed_url", Rule::Url),
    ("briefing", "rss_urls", Rule::Url),
    ("link", "pc_mac", Rule::Mac),
    ("desktop", "pc_mac", Rule::Mac),
    ("presence", "phone_mac", Rule::Mac),
    ("usb_guard", "mode", Rule::OneOf(&["cut", "warn"])),
    ("movies", "output", Rule::OneOf(&["auto", "hdmi", "dsi"])),
    (
        "guest_wifi",
        "security",
        Rule::OneOf(&["WPA", "WEP", "nopass"]),
    ),
    (
        "music_server",
        "kind",
        Rule::OneOf(&["", "subsonic", "webdav", "rsync"]),
    ),
    ("web", "allowed_networks", Rule::Cidrs),
];

fn as_number(v: &toml::Value) -> Option<f64> {
    match v {
        toml::Value::Integer(i) => Some(*i as f64),
        toml::Value::Float(f) => Some(*f),
        _ => None,
    }
}

fn clock_ok(t: &str) -> bool {
    let Some((h, m)) = t.split_once(':') else {
        return false;
    };
    let digits = |x: &str, n: usize| x.len() == n && x.bytes().all(|b| b.is_ascii_digit());
    digits(h, 2)
        && digits(m, 2)
        && h.parse::<u8>().is_ok_and(|h| h < 24)
        && m.parse::<u8>().is_ok_and(|m| m < 60)
}

fn url_ok(t: &str) -> bool {
    t.is_empty()
        || url::Url::parse(t)
            .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
}

fn mac_ok(t: &str) -> bool {
    t.is_empty() || {
        let parts: Vec<&str> = t.split([':', '-']).collect();
        parts.len() == 6
            && parts
                .iter()
                .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
    }
}

fn num_text(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{n:.0}")
    } else {
        n.to_string()
    }
}

/// What is wrong with `v` under `rule`, if anything (a short phrase that completes "<key>: ...").
fn rule_problem(rule: Rule, v: &toml::Value) -> Option<String> {
    let text = |v: &toml::Value| v.as_str().map(str::to_owned);
    match rule {
        Rule::Gpio => {
            let n = as_number(v)?;
            (n.fract() != 0.0 || !(0.0..=27.0).contains(&n)).then(|| {
                format!(
                    "{} is not a header pin of the Raspberry Pi (use a GPIO number from 0 to 27)",
                    num_text(n)
                )
            })
        }
        Rule::Port => {
            let n = as_number(v)?;
            (n.fract() != 0.0 || !(1.0..=65535.0).contains(&n))
                .then(|| format!("{} is not a port number (use 1 to 65535)", num_text(n)))
        }
        Rule::Range(lo, hi, what) => {
            let n = as_number(v)?;
            (!(lo..=hi).contains(&n))
                .then(|| format!("{} is out of range, it must be {what}", num_text(n)))
        }
        Rule::Clock => {
            let t = text(v)?;
            (!t.is_empty() && !clock_ok(&t))
                .then(|| format!("\"{t}\" is not a time like 08:00 (24-hour HH:MM)"))
        }
        Rule::Url => match v {
            toml::Value::Array(items) => items.iter().find_map(|i| {
                let t = i.as_str()?;
                (t.is_empty() || !url_ok(t))
                    .then(|| format!("\"{t}\" is not an http:// or https:// address"))
            }),
            _ => {
                let t = text(v)?;
                (!url_ok(t.trim()))
                    .then(|| format!("\"{t}\" is not an http:// or https:// address"))
            }
        },
        Rule::Mac => {
            let t = text(v)?;
            (!mac_ok(&t)).then(|| format!("\"{t}\" is not a MAC address like aa:bb:cc:dd:ee:ff"))
        }
        Rule::OneOf(words) => {
            let t = text(v)?;
            (!words.iter().any(|w| w.eq_ignore_ascii_case(&t))).then(|| {
                let list: Vec<String> = words.iter().map(|w| format!("\"{w}\"")).collect();
                format!("\"{t}\" is not one of {}", list.join(", "))
            })
        }
        Rule::Cidrs => v.as_array()?.iter().find_map(|i| {
            let t = i.as_str()?;
            crate::services::web_panel::access::parse_cidr(t).err()
        }),
    }
}

fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push(
                (prev[j] + usize::from(ca != cb))
                    .min(prev[j + 1] + 1)
                    .min(cur[j] + 1),
            );
        }
        prev = cur;
    }
    prev[b.len()]
}

fn did_you_mean<'a>(name: &str, known: impl IntoIterator<Item = &'a str>) -> String {
    known
        .into_iter()
        .map(|k| (edit_distance(&name.to_ascii_lowercase(), k), k))
        .filter(|(d, _)| *d <= 2)
        .min()
        .map(|(_, k)| format!(" Did you mean `{k}`?"))
        .unwrap_or_default()
}

/// Drop a leading "invalid type"-style noise nobody needs and keep one line.
fn tidy(msg: &str) -> String {
    msg.lines().next().unwrap_or("").trim().to_owned()
}

/// Check `table` against the settings structs. Returns one sentence per problem; the offending keys are removed from
/// `table`, so the default applies to them and everything else in the file still counts.
pub fn validate(table: &mut toml::Table) -> Vec<String> {
    let readers = registry();
    let mut problems = Vec::new();
    let known_sections: Vec<&str> = {
        let mut v: Vec<&str> = readers.iter().map(|r| r.section).collect();
        v.dedup();
        v
    };

    let names: Vec<String> = table.keys().cloned().collect();
    for name in names {
        if !known_sections.contains(&name.as_str()) {
            problems.push(format!(
                "[{name}]: unknown section, ignored.{}",
                did_you_mean(&name, known_sections.iter().copied())
            ));
            table.remove(&name);
            continue;
        }
        let Some(toml::Value::Table(section)) = table.get_mut(&name) else {
            problems.push(format!(
                "[{name}]: must be a section (write [{name}] on its own line), ignored."
            ));
            table.remove(&name);
            continue;
        };
        let these: Vec<&Reader> = readers.iter().filter(|r| r.section == name).collect();
        let known_keys: Vec<&str> = these
            .iter()
            .flat_map(|r| r.fields.iter().copied())
            .collect();
        let keys: Vec<String> = section.keys().cloned().collect();
        for key in keys {
            let value = section[&key].clone();
            let fail = |what: String| format!("[{name}] {key}: {what}. The default is used.");
            // 1. a name the code does not read
            let readers_of_key: Vec<&&Reader> = these
                .iter()
                .filter(|r| r.fields.contains(&key.as_str()))
                .collect();
            if readers_of_key.is_empty() && SCRIPT_KEYS.contains(&(name.as_str(), key.as_str())) {
                continue; // read by a script, not by this program
            }
            if readers_of_key.is_empty() {
                problems.push(format!(
                    "[{name}] {key}: unknown setting, ignored.{}",
                    did_you_mean(&key, known_keys.iter().copied())
                ));
                section.remove(&key);
                continue;
            }
            // 2. the right kind of value (each key alone, so one mistake does not hide another)
            let mut single = toml::Table::new();
            single.insert(key.clone(), value.clone());
            let wrong = readers_of_key.iter().find_map(|r| (r.check)(&single).err());
            if let Some(msg) = wrong.filter(|m| !m.starts_with("missing field")) {
                problems.push(fail(tidy(&msg)));
                section.remove(&key);
                continue;
            }
            // 3. a value the hardware or the network can use
            let rule = RULES
                .iter()
                .find(|(s, k, _)| *s == name && *k == key)
                .map(|r| r.2);
            if let Some(msg) = rule.and_then(|r| rule_problem(r, &value)) {
                problems.push(fail(msg));
                section.remove(&key);
                continue;
            }
            // 4. entries inside the list/table
            if let Some(msg) = nested_problems(&name, &key, &value) {
                problems.extend(msg.0.into_iter().map(|m| format!("[{name}] {key}: {m}.")));
                if msg.1 {
                    section.remove(&key);
                }
            }
        }
    }
    problems
}

/// Problems inside the structured values: the watchdog server list and the school timetable. `true` = drop the whole key.
fn nested_problems(section: &str, key: &str, value: &toml::Value) -> Option<(Vec<String>, bool)> {
    match (section, key) {
        ("watchdog", "servers") => {
            let list: Vec<crate::services::watchdog::ServerCfg> = value.clone().try_into().ok()?;
            let mut out = Vec::new();
            for (i, s) in list.iter().enumerate() {
                if let Err(e) = crate::services::watchdog::validate_server(s) {
                    out.push(format!(
                        "server {} ({}): {e}; this entry is skipped",
                        i + 1,
                        if s.name.trim().is_empty() {
                            "no name"
                        } else {
                            s.name.trim()
                        }
                    ));
                }
            }
            // The watchdog drops invalid entries itself; the others stay.
            (!out.is_empty()).then_some((out, false))
        }
        ("school", "timetable") => {
            let toml::Value::Table(days) = value else {
                return None;
            };
            let mut out = Vec::new();
            for (day, entries) in days {
                if !["mon", "tue", "wed", "thu", "fri", "sat", "sun"].contains(&day.as_str()) {
                    out.push(format!(
                        "day `{day}` is not mon, tue, wed, thu, fri, sat or sun"
                    ));
                    continue;
                }
                for e in entries
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.as_str())
                {
                    let (range, subject) = e.split_once(' ').unwrap_or((e, ""));
                    let ok = range
                        .split_once('-')
                        .is_some_and(|(a, b)| clock_ok(a) && clock_ok(b))
                        && !subject.trim().is_empty();
                    if !ok {
                        out.push(format!(
                            "{day}: \"{e}\" must look like \"08:00-08:45 Math\""
                        ));
                    }
                }
            }
            (!out.is_empty()).then_some((out, false))
        }
        _ => None,
    }
}

/// Tell the owner: the log now, the screen (a toast and a notification card) once the UI is listening, and the web panel
/// (`/api/status` lists `config_problems`). Nothing to do when the file is fine.
pub fn announce_problems(config: &Config, bus: &crate::bus::Bus, rt: &tokio::runtime::Handle) {
    if config.problems.is_empty() {
        return;
    }
    for p in &config.problems {
        tracing::warn!("config: {p}");
    }
    let (bus, problems) = (bus.clone(), config.problems.clone());
    rt.spawn(async move {
        // The screen subscribes a moment after start; events sent before that are lost.
        tokio::time::sleep(std::time::Duration::from_secs(12)).await;
        let n = problems.len();
        bus.emit(crate::bus::Event::Toast(format!(
            "Config: {n} problem{} in config.toml, defaults used",
            if n == 1 { "" } else { "s" }
        )));
        bus.emit(crate::bus::Event::Notification {
            kind: "alert".into(),
            title: "config.toml has problems".into(),
            text: problems.join("\n"),
        });
    });
}

#[cfg(test)]
mod example_tests {
    //! `deploy/config.example.toml` against the real settings structs: every key in the example must be read by the
    //! code, and every key the code reads must be in the example (active or as a commented default).

    use std::collections::{BTreeMap, BTreeSet};

    /// Section name -> the field names of the struct(s) that read it (a section can have several readers).
    fn readers() -> BTreeMap<&'static str, Vec<&'static str>> {
        let mut m: BTreeMap<&'static str, Vec<&'static str>> = BTreeMap::new();
        for r in super::registry() {
            m.entry(r.section)
                .or_default()
                .extend(r.fields.iter().copied());
        }
        m
    }

    /// Remove the comment marker of lines that are commented-out TOML (`# [section]`, `# key = value`);
    /// prose comments stay comments.
    fn uncomment(text: &str) -> String {
        let is_toml = |l: &str| {
            let t = l.trim();
            let table = t.starts_with('[')
                && t.ends_with(']')
                && t.len() > 2
                && t[1..t.len() - 1]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '[' | ']'));
            let kv = t.split_once('=').is_some_and(|(k, v)| {
                let k = k.trim().trim_matches('"');
                !k.is_empty()
                    && k.chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' '))
                    && !k.contains(' ')
                    && {
                        let v = v.trim();
                        v.starts_with([
                            '"', '[', '{', '-', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9',
                        ]) || v == "true"
                            || v == "false"
                            || v.starts_with("true ")
                            || v.starts_with("false ")
                    }
            });
            table || kv
        };
        // The secrets template at the end is names for secrets.toml, not config keys.
        let mut in_secrets = false;
        text.lines()
            .map(|l| {
                in_secrets |= l.contains("Template for secrets.toml");
                match l.strip_prefix('#') {
                    Some(rest) if !in_secrets && is_toml(rest) && !l.starts_with("##") => {
                        rest.trim_start().to_owned()
                    }
                    _ => l.to_owned(),
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn example() -> String {
        std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../deploy/config.example.toml"
        ))
        .expect("deploy/config.example.toml")
    }

    #[test]
    fn the_uncommented_example_parses_into_the_real_config() {
        let cfg = super::Config::from_toml_str(&example()).unwrap();
        // The active sections read back with their documented values.
        let v: crate::voice::VoiceConfig = cfg.section("voice");
        assert_eq!(v.claude_model, "claude-sonnet-5-5");
        let b: crate::buttons::ButtonsConfig = cfg.section("buttons");
        assert_eq!((b.power, b.mute, b.mode, b.aux_mode), (17, 27, 22, 6));
        let p: crate::services::power::PowerConfig = cfg.section("power");
        assert_eq!((p.address, p.cells), (0x40, 3));
    }

    #[test]
    fn every_key_in_the_example_is_read_and_every_key_that_is_read_is_in_the_example() {
        let text = uncomment(&example());
        let table: toml::Table = text
            .parse()
            .unwrap_or_else(|e| panic!("example with comments removed does not parse: {e}"));
        let readers = readers();
        let mut missing_in_example = Vec::new();
        for (section, fields) in &readers {
            let fields: BTreeSet<&str> = fields.iter().copied().collect();
            let Some(toml::Value::Table(t)) = table.get(*section) else {
                missing_in_example.push(format!("[{section}] (whole section)"));
                continue;
            };
            for k in t.keys() {
                assert!(
                    fields.contains(k.as_str()) || super::SCRIPT_KEYS.contains(&(*section, k.as_str())),
                    "[{section}] {k} is in deploy/config.example.toml but the code does not read it (it reads: {fields:?})"
                );
            }
            for f in &fields {
                if !t.contains_key(*f) {
                    missing_in_example.push(format!("[{section}] {f}"));
                }
            }
        }
        assert!(
            missing_in_example.is_empty(),
            "read by the code but not in deploy/config.example.toml: {missing_in_example:?}"
        );
        // No section that nothing reads (bluetooth, ...), apart from the ones owned by another reader below.
        let known: BTreeSet<&str> = readers.keys().copied().collect();
        for name in table.keys() {
            assert!(
                known.contains(name.as_str()),
                "[{name}] is in deploy/config.example.toml but no settings struct reads it"
            );
        }
    }

    #[test]
    fn every_section_the_code_asks_for_has_a_row_in_the_table_above() {
        // Guards the table itself: all `section("name")` calls in the sources name a section that readers() knows.
        let mut asked = BTreeSet::new();
        fn walk(dir: &std::path::Path, out: &mut BTreeSet<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let t = std::fs::read_to_string(&p).unwrap_or_default();
                    // Only the code before the test module counts.
                    let code = t.split("#[cfg(test)]").next().unwrap_or("");
                    for part in code.split("section").skip(1) {
                        let rest = part.trim_start_matches(|c: char| c != '(' && c != '\n');
                        if let Some(r) = rest.strip_prefix("(\"") {
                            if let Some(name) = r.split('"').next() {
                                if name.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                                    && !name.is_empty()
                                {
                                    out.insert(name.to_owned());
                                }
                            }
                        }
                    }
                }
            }
        }
        walk(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut asked,
        );
        let known: BTreeSet<String> = readers().keys().map(|k| (*k).to_owned()).collect();
        for a in &asked {
            assert!(known.contains(a) || a == "name", "the code reads [{a}] but config.rs's example test does not know that section; add it to readers() and to deploy/config.example.toml");
        }
    }

    #[test]
    fn secret_names_in_the_template_cover_what_the_code_asks_for() {
        let t = example();
        for name in [
            "ANTHROPIC_API_KEY",
            "ELEVENLABS_API_KEY",
            "ELEVENLABS_VOICE_ID",
            "DEEPGRAM_API_KEY",
            "TELEGRAM_BOT_TOKEN",
            "IMAP_PASSWORD",
            "SMTP_PASSWORD",
            "CALENDAR_PASSWORD",
            "DEXA_LINK_TOKEN",
            "MATRIX_ACCESS_TOKEN",
            "NTFY_TOKEN",
            "MATRIX_CMD_PASSWORD_HASH",
            "MUSIC_SERVER_PASSWORD",
            "DHL_API_KEY",
            "AVIATIONSTACK_API_KEY",
        ] {
            assert!(t.contains(name), "{name} missing from the secrets template");
        }
    }

    // ------------------------------------------------------------------ start-up check

    #[test]
    fn the_example_config_has_no_problems() {
        let cfg = super::Config::from_toml_str_checked(&example());
        assert_eq!(cfg.problems, Vec::<String>::new());
        // ... and the commented defaults, once switched on, have none either.
        let cfg = super::Config::from_toml_str_checked(&uncomment(&example()));
        assert_eq!(cfg.problems, Vec::<String>::new());
    }

    #[test]
    fn several_mistakes_give_exactly_these_messages() {
        let cfg = super::Config::from_toml_str_checked(
            r#"
            [buttons]
            power = 99
            mute = "twenty"
            mode = 22
            pwoer = 4
            [email]
            port = 70000
            host = "imap.example.org"
            [web]
            allowed_networks = ["192.168.1.0/24", "10.0.0.0/33", "banana"]
            [school]
            mon_fri_start = "8am"
            [school.timetable]
            mon = ["08:00-08:45 Math", "lunch"]
            funday = ["09:00-09:45 Art"]
            [calendar]
            url = "ftp://cloud.example.com"
            [leds]
            brightness = 40
            [usb_guard]
            mode = "explode"
            [presence]
            phone_mac = "aa:bb:cc"
            [watchdog]
            enabled = "yes"
            [[watchdog.servers]]
            name = "Web"
            kind = "http"
            target = "not a url"
            [buttns]
            power = 1
            "#,
        );
        let expected = [
            "[buttns]: unknown section, ignored. Did you mean `buttons`?",
            "[buttons] mute: invalid type: string \"twenty\", expected u32. The default is used.",
            "[buttons] power: 99 is not a header pin of the Raspberry Pi (use a GPIO number from 0 to 27). The default is used.",
            "[buttons] pwoer: unknown setting, ignored. Did you mean `power`?",
            "[calendar] url: \"ftp://cloud.example.com\" is not an http:// or https:// address. The default is used.",
            "[email] port: invalid value: integer `70000`, expected u16. The default is used.",
            "[leds] brightness: 40 is out of range, it must be a brightness from 1 to 31. The default is used.",
            "[presence] phone_mac: \"aa:bb:cc\" is not a MAC address like aa:bb:cc:dd:ee:ff. The default is used.",
            "[school] mon_fri_start: \"8am\" is not a time like 08:00 (24-hour HH:MM). The default is used.",
            "[school] timetable: mon: \"lunch\" must look like \"08:00-08:45 Math\".",
            "[school] timetable: day `funday` is not mon, tue, wed, thu, fri, sat or sun.",
            "[usb_guard] mode: \"explode\" is not one of \"cut\", \"warn\". The default is used.",
            "[watchdog] enabled: invalid type: string \"yes\", expected a boolean. The default is used.",
            "[watchdog] servers: server 1 (Web): 'not a url' is not a valid http target; this entry is skipped.",
            "[web] allowed_networks: \"10.0.0.0/33\": the prefix must be 0 to 32. The default is used.",
        ];
        let mut got = cfg.problems.clone();
        got.sort();
        let mut want: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
        want.sort();
        assert_eq!(got, want, "\nactual:\n{}", cfg.problems.join("\n"));
    }

    #[test]
    fn bad_keys_fall_back_to_their_defaults_and_good_keys_stay() {
        let cfg = super::Config::from_toml_str_checked("[buttons]\npower = 99\nmute = 5\n[web]\nallowed_networks = [\"nope\"]\n[calendar]\nurl = \"x\"\n");
        let b: crate::buttons::ButtonsConfig = cfg.section("buttons");
        let d = crate::buttons::ButtonsConfig::default();
        assert_eq!((b.power, b.mute), (d.power, 5));
        let w: crate::services::web_panel::access::WebConfig = cfg.section("web");
        assert!(w.allowed_networks.is_empty());
        let c: crate::services::calendar::CalendarConfig = cfg.section("calendar");
        assert_eq!(c.url, "");
        assert_eq!(cfg.problems.len(), 3);
    }

    #[test]
    fn a_file_that_does_not_parse_still_starts_with_defaults() {
        let dir = std::env::temp_dir().join(format!("homepot-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "[buttons\npower = 1\n").unwrap();
        let _guard = ENV.lock().unwrap();
        std::env::set_var("HOMEPOT_CONFIG", &path);
        let cfg = super::Config::load().unwrap();
        std::env::remove_var("HOMEPOT_CONFIG");
        assert_eq!(cfg.problems.len(), 1);
        assert!(
            cfg.problems[0].contains("config.toml")
                && cfg.problems[0].contains("defaults are used"),
            "{:?}",
            cfg.problems
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());
}
