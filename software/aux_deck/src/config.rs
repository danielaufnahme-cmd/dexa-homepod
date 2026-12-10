//! `~/.config/homepod-aux/deck.toml`: settings and the Stream Deck tiles.

use crate::keys::{combo_events, parse_combo};
use crate::repeat::RepeatTiming;
use crate::unicode::Method;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub enum TileAction {
    Command(Vec<String>),
    /// Key events (down/up pairs in combo order).
    Keys(Vec<(u16, bool)>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub label: String,
    pub color: (u8, u8, u8),
    pub action: TileAction,
    /// First tap asks for confirmation, a second tap within a few seconds runs it.
    pub confirm: bool,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub pc_url: Option<String>,
    pub pc_token: Option<String>,
    pub unicode_method: Method,
    pub unicode_cmd: Vec<String>,
    pub repeat: RepeatTiming,
    pub tiles: Vec<Tile>,
    /// Problems found while parsing; shown in the app, never fatal.
    pub warnings: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Raw {
    pc_url: Option<String>,
    pc_token: Option<String>,
    qr_cmd: Option<Vec<String>>,
    repo_dir: Option<String>,
    unicode_method: Option<String>,
    unicode_cmd: Option<Vec<String>>,
    repeat_delay_ms: Option<u64>,
    repeat_interval_ms: Option<u64>,
    tile: Vec<RawTile>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawTile {
    label: String,
    color: Option<String>,
    command: Option<Vec<String>>,
    keys: Option<String>,
    confirm: bool,
}

pub fn parse_color(s: &str) -> Option<(u8, u8, u8)> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

pub fn expand_home(p: &str, home: &str) -> String {
    if p == "~" {
        home.to_string()
    } else if let Some(rest) = p.strip_prefix("~/") {
        format!("{home}/{rest}")
    } else {
        p.to_string()
    }
}

/// "No colour set": the tile icon uses the theme accent. A `color` in deck.toml colours only the icon.
pub const NEUTRAL: (u8, u8, u8) = (0x2b, 0x34, 0x40);

fn tile(label: &str, cmd: &[&str], confirm: bool) -> Tile {
    Tile {
        label: label.into(),
        color: NEUTRAL,
        action: TileAction::Command(cmd.iter().map(|s| s.to_string()).collect()),
        confirm,
    }
}

/// Built-in tiles, used when the config has none.
pub fn default_tiles(qr_cmd: &[String], repo_dir: &str) -> Vec<Tile> {
    let qr: Vec<&str> = qr_cmd.iter().map(String::as_str).collect();
    vec![
        tile("Screenshot\nto QR", &qr, false),
        tile(
            "Git pull",
            &["git", "-C", repo_dir, "pull", "--ff-only"],
            false,
        ),
        tile("Git push", &["git", "-C", repo_dir, "push"], true),
        tile("Terminal", &["foot"], false),
        tile("Launcher", &["fuzzel"], false),
        tile("Lock", &["swaylock"], false),
        tile(
            "Volume +",
            &[
                "wpctl",
                "set-volume",
                "-l",
                "1.0",
                "@DEFAULT_AUDIO_SINK@",
                "5%+",
            ],
            false,
        ),
        tile(
            "Volume -",
            &["wpctl", "set-volume", "@DEFAULT_AUDIO_SINK@", "5%-"],
            false,
        ),
        tile(
            "Mute",
            &["wpctl", "set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"],
            false,
        ),
        tile("Play / Pause", &["playerctl", "play-pause"], false),
    ]
}

pub const DEFAULT_QR_CMD: &str = "homepod-screenshot-qr";

impl Config {
    pub fn parse(text: &str, home: &str) -> Result<Config, String> {
        let raw: Raw = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut warnings = Vec::new();
        let repo_dir = expand_home(raw.repo_dir.as_deref().unwrap_or("~"), home);
        let qr_cmd = raw
            .qr_cmd
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| vec![DEFAULT_QR_CMD.to_string()]);
        let mut tiles = Vec::new();
        for (i, t) in raw.tile.iter().enumerate() {
            let name = if t.label.is_empty() {
                format!("#{}", i + 1)
            } else {
                t.label.clone()
            };
            let action = match (&t.command, &t.keys) {
                (Some(c), None) if !c.is_empty() => TileAction::Command(c.clone()),
                (None, Some(k)) => match parse_combo(k) {
                    Ok(codes) => TileAction::Keys(combo_events(&codes)),
                    Err(e) => {
                        warnings.push(format!("tile '{name}': {e}"));
                        continue;
                    }
                },
                _ => {
                    warnings.push(format!(
                        "tile '{name}': needs exactly one of command = [...] or keys = \"...\""
                    ));
                    continue;
                }
            };
            let color = match t.color.as_deref() {
                None => NEUTRAL,
                Some(c) => parse_color(c).unwrap_or_else(|| {
                    warnings.push(format!("tile '{name}': bad color '{c}', use #RRGGBB"));
                    NEUTRAL
                }),
            };
            tiles.push(Tile {
                label: t.label.clone(),
                color,
                action,
                confirm: t.confirm,
            });
        }
        if tiles.is_empty() && raw.tile.is_empty() {
            tiles = default_tiles(&qr_cmd, &repo_dir);
        }
        tiles.truncate(16);
        let method = match raw.unicode_method.as_deref() {
            None | Some("uinput") => Method::Uinput,
            Some("wtype") | Some("external") => Method::External,
            Some(other) => {
                warnings.push(format!("unicode_method '{other}' unknown, using uinput"));
                Method::Uinput
            }
        };
        let d = RepeatTiming::default();
        Ok(Config {
            pc_url: raw.pc_url.filter(|u| !u.is_empty()),
            pc_token: raw.pc_token.filter(|t| !t.is_empty()),
            unicode_method: method,
            unicode_cmd: raw
                .unicode_cmd
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| vec!["wtype".to_string()]),
            repeat: RepeatTiming {
                delay_ms: raw.repeat_delay_ms.unwrap_or(d.delay_ms),
                interval_ms: raw.repeat_interval_ms.unwrap_or(d.interval_ms),
            },
            tiles,
            warnings,
        })
    }

    pub fn defaults(home: &str) -> Config {
        Config::parse("", home).expect("empty config parses")
    }

    /// Missing file = defaults; a broken file = defaults plus a warning.
    pub fn load(path: &Path, home: &str) -> Config {
        match std::fs::read_to_string(path) {
            Ok(text) => Config::parse(&text, home).unwrap_or_else(|e| {
                let mut c = Config::defaults(home);
                c.warnings.push(format!("{}: {e}", path.display()));
                c
            }),
            Err(_) => Config::defaults(home),
        }
    }
}

pub fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("/etc"));
    base.join("homepod-aux").join("deck.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_config_gives_default_tiles() {
        let c = Config::parse("", "/home/u").unwrap();
        assert_eq!(c.tiles.len(), 10);
        assert_eq!(c.tiles[2].label, "Git push");
        assert!(c.tiles[2].confirm);
        assert_eq!(
            c.tiles[1].action,
            TileAction::Command(
                ["git", "-C", "/home/u", "pull", "--ff-only"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
            )
        );
        assert_eq!(c.unicode_method, Method::Uinput);
        assert_eq!(c.unicode_cmd, vec!["wtype"]);
    }

    #[test]
    fn parses_tiles_settings_and_home() {
        let text = r##"
pc_url = "http://192.168.1.20:8787/telemetry"
pc_token = "abc"
repo_dir = "~/code/notes"
qr_cmd = ["my-qr", "--now"]
unicode_method = "wtype"
repeat_delay_ms = 300

[[tile]]
label = "Snip"
color = "#112233"
keys = "SUPER+SHIFT+S"

[[tile]]
label = "Push"
command = ["git", "push"]
confirm = true
"##;
        let c = Config::parse(text, "/home/u").unwrap();
        assert_eq!(c.tiles.len(), 2);
        assert_eq!(c.tiles[0].color, (0x11, 0x22, 0x33));
        assert!(matches!(&c.tiles[0].action, TileAction::Keys(ev) if ev.len() == 6));
        assert!(c.tiles[1].confirm);
        assert_eq!(
            c.pc_url.as_deref(),
            Some("http://192.168.1.20:8787/telemetry")
        );
        assert_eq!(c.unicode_method, Method::External);
        assert_eq!(c.repeat.delay_ms, 300);
        assert_eq!(c.repeat.interval_ms, 40);
    }

    #[test]
    fn default_tiles_use_configured_repo_and_qr() {
        let c = Config::parse("repo_dir = \"~/r\"\nqr_cmd = [\"qr\", \"x\"]", "/h").unwrap();
        assert_eq!(
            c.tiles[0].action,
            TileAction::Command(vec!["qr".into(), "x".into()])
        );
        assert!(
            matches!(&c.tiles[2].action, TileAction::Command(v) if v[..3] == ["git", "-C", "/h/r"])
        );
    }

    #[test]
    fn bad_tiles_are_skipped_with_warnings() {
        let text = "[[tile]]\nlabel='a'\nkeys='SUPER+banana'\n[[tile]]\nlabel='b'\n[[tile]]\nlabel='c'\ncommand=['x']\ncolor='red'";
        let c = Config::parse(text, "/h").unwrap();
        assert_eq!(c.tiles.len(), 1);
        assert_eq!(c.warnings.len(), 3);
        assert!(c.warnings[0].contains("banana"));
    }

    #[test]
    fn broken_toml_is_an_error_and_load_falls_back() {
        assert!(Config::parse("[[tile", "/h").is_err());
        let c = Config::load(Path::new("/nonexistent/deck.toml"), "/h");
        assert_eq!(c.tiles.len(), 10);
        assert!(c.warnings.is_empty());
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#ff0080"), Some((255, 0, 128)));
        assert_eq!(parse_color("ff0080"), None);
        assert_eq!(parse_color("#fff"), None);
    }
}
