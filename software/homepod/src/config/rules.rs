//! Value rules for single config keys (ranges, clock times, URLs, MAC addresses).

/// A value rule on top of the type: what the number, text or list may be.
#[derive(Clone, Copy)]
pub(super) enum Rule {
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

pub(super) const RULES: &[(&str, &str, Rule)] = &[
    ("buttons", "power", Rule::Gpio),
    ("buttons", "mute", Rule::Gpio),
    ("buttons", "mode", Rule::Gpio),
    ("buttons", "action", Rule::Gpio),
    ("knob", "clk_gpio", Rule::Gpio),
    ("knob", "dt_gpio", Rule::Gpio),
    ("knob", "sw_gpio", Rule::Gpio),
    ("radar", "out_gpio", Rule::Gpio),
    ("power", "charge_cutoff_gpio", Rule::Gpio),
    ("power", "amp_mute_gpio", Rule::Gpio),
    ("power", "radar_power_gpio", Rule::Gpio),
    ("email", "port", Rule::Port),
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

pub(super) fn clock_ok(t: &str) -> bool {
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
pub(super) fn rule_problem(rule: Rule, v: &toml::Value) -> Option<String> {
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
