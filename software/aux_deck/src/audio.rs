//! PipeWire per-app volumes (wpctl), monitor brightness (ddcutil) and warm tint (gammastep): parsers and argv builders.

#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    pub id: u32,
    pub name: String,
}

/// App streams from `wpctl status`: numbered lines under the Audio section's "Streams:" heading.
/// Port lines under each stream (`> `, `< `, `[active]`) are skipped.
pub fn parse_streams(status: &str) -> Vec<Stream> {
    let mut out = Vec::new();
    let mut in_audio = false;
    let mut in_streams = false;
    for line in status.lines() {
        let stripped = line
            .trim_start_matches(|c: char| c == ' ' || c == '│' || c == '├' || c == '└' || c == '─');
        let top_level = !line.starts_with(' ')
            && !line.starts_with('│')
            && !line.starts_with('├')
            && !line.starts_with('└');
        if top_level && !line.trim().is_empty() {
            in_audio = line.starts_with("Audio");
            in_streams = false;
            continue;
        }
        if !in_audio {
            continue;
        }
        let head = stripped.trim_end();
        if head.ends_with(':') && !head.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            in_streams = head == "Streams:";
            continue;
        }
        if !in_streams {
            continue;
        }
        let Some((num, rest)) = head.split_once(". ") else {
            continue;
        };
        let Ok(id) = num.trim().parse::<u32>() else {
            continue;
        };
        if rest.contains(" > ") || rest.contains(" < ") || rest.trim_end().ends_with(']') {
            continue;
        }
        out.push(Stream {
            id,
            name: rest.trim().to_string(),
        });
    }
    out
}

/// `wpctl get-volume` -> (0.0..=1.5, muted). Example: "Volume: 0.45 [MUTED]".
pub fn parse_volume(text: &str) -> Option<(f32, bool)> {
    let rest = text.trim().strip_prefix("Volume:")?.trim();
    let num = rest.split_whitespace().next()?.parse::<f32>().ok()?;
    Some((num, rest.contains("[MUTED]")))
}

pub fn status_argv() -> Vec<String> {
    ["wpctl", "status"].iter().map(|s| s.to_string()).collect()
}

pub fn get_volume_argv(id: u32) -> Vec<String> {
    vec!["wpctl".into(), "get-volume".into(), id.to_string()]
}

/// `fraction` is 0.0..=1.0 of nominal volume.
pub fn set_volume_argv(id: u32, fraction: f32) -> Vec<String> {
    let pct = (fraction.clamp(0.0, 1.5) * 100.0).round() as u32;
    vec![
        "wpctl".into(),
        "set-volume".into(),
        id.to_string(),
        format!("{pct}%"),
    ]
}

pub fn brightness_argv(percent: u32) -> Vec<String> {
    vec![
        "ddcutil".into(),
        "setvcp".into(),
        "10".into(),
        percent.min(100).to_string(),
    ]
}

pub const TINT_MIN_K: u32 = 2500;
pub const TINT_NEUTRAL_K: u32 = 6500;

pub fn tint_argv(kelvin: u32) -> Vec<String> {
    vec![
        "gammastep".into(),
        "-O".into(),
        kelvin.clamp(TINT_MIN_K, TINT_NEUTRAL_K).to_string(),
    ]
}

pub fn tint_reset_argv() -> Vec<String> {
    vec!["gammastep".into(), "-x".into()]
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = "PipeWire 'pipewire-0' [1.4.2, user@host, cookie:1]\n \
└─ Clients:\n        33. WirePlumber                         [1.4.2, user, pid:1]\n\n\
Audio\n ├─ Devices:\n │      50. Built-in Audio                  [alsa]\n │  \n \
├─ Sinks:\n │  *   55. Built-in Audio Stereo           [vol: 0.40]\n │  \n \
├─ Sources:\n │      56. Mic                            [vol: 1.00]\n │  \n \
├─ Filters:\n │  \n \
└─ Streams:\n        91. Firefox\n             103. output_FL > Built-in Audio Stereo:playback_FL\t[active]\n             104. output_FR > Built-in Audio Stereo:playback_FR\t[active]\n        92. spotify\n             105. output_FL > Built-in Audio Stereo:playback_FL\t[active]\n\n\
Video\n ├─ Devices:\n │  \n └─ Streams:\n        77. xdg-desktop-portal-wlr\n";

    #[test]
    fn streams_only_from_audio_and_skip_ports() {
        let s = parse_streams(STATUS);
        assert_eq!(
            s,
            vec![
                Stream {
                    id: 91,
                    name: "Firefox".into()
                },
                Stream {
                    id: 92,
                    name: "spotify".into()
                }
            ]
        );
    }

    #[test]
    fn volume_parse() {
        assert_eq!(parse_volume("Volume: 0.45\n"), Some((0.45, false)));
        assert_eq!(parse_volume("Volume: 0.30 [MUTED]"), Some((0.30, true)));
        assert_eq!(parse_volume("nope"), None);
    }

    #[test]
    fn argv_builders() {
        assert_eq!(
            set_volume_argv(91, 0.456),
            vec!["wpctl", "set-volume", "91", "46%"]
        );
        assert_eq!(
            set_volume_argv(91, 9.0),
            vec!["wpctl", "set-volume", "91", "150%"]
        );
        assert_eq!(get_volume_argv(7), vec!["wpctl", "get-volume", "7"]);
        assert_eq!(brightness_argv(70), vec!["ddcutil", "setvcp", "10", "70"]);
        assert_eq!(brightness_argv(400), vec!["ddcutil", "setvcp", "10", "100"]);
        assert_eq!(tint_argv(4000), vec!["gammastep", "-O", "4000"]);
        assert_eq!(tint_argv(100), vec!["gammastep", "-O", "2500"]);
        assert_eq!(tint_reset_argv(), vec!["gammastep", "-x"]);
    }
}
