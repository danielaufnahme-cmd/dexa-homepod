//! Stream Deck: tiles, validation and Wake-on-LAN for the desktop PC.

use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TileAction {
    /// A macro defined in the PC companion's config (the HomePod only names the id).
    Macro {
        id: String,
    },
    /// Wake-on-LAN magic packet to `[desktop] pc_mac`.
    Wol,
    RestartPc,
    ScreenshotQr,
    AudioSwitch,
    LockPc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeckTile {
    pub id: String,
    pub label: String,
    /// Icon name (see `DECK_ICONS`) or a short text / emoji.
    pub icon: String,
    /// "#rrggbb"
    pub color: String,
    pub action: TileAction,
}

pub const DECK_MAX_TILES: usize = 12;
/// Icon names the screen draws as vector icons.
pub const DECK_ICONS: [&str; 12] = [
    "screenshot",
    "power",
    "restart",
    "audio",
    "lock",
    "play",
    "terminal",
    "bolt",
    "moon",
    "star",
    "globe",
    "mic",
];

pub(super) fn tile(id: &str, label: &str, icon: &str, color: &str, action: TileAction) -> DeckTile {
    DeckTile {
        id: id.into(),
        label: label.into(),
        icon: icon.into(),
        color: color.into(),
        action,
    }
}

/// The deck before anything was saved.
pub fn default_deck() -> Vec<DeckTile> {
    vec![
        tile(
            "screenshot",
            "Screenshot → QR",
            "screenshot",
            "#5e8fd9",
            TileAction::ScreenshotQr,
        ),
        tile("wake", "Wake PC", "power", "#6aa86a", TileAction::Wol),
        tile(
            "restart",
            "Restart PC",
            "restart",
            "#d9725e",
            TileAction::RestartPc,
        ),
        tile(
            "audio",
            "Audio Output",
            "audio",
            "#d99b5e",
            TileAction::AudioSwitch,
        ),
        tile("lock", "Lock PC", "lock", "#8f8fa8", TileAction::LockPc),
        tile(
            "media",
            "Pause Media",
            "play",
            "#4fa3a3",
            TileAction::Macro {
                id: "media_pause".into(),
            },
        ),
        tile(
            "focus",
            "Focus Mode",
            "moon",
            "#a8845e",
            TileAction::Macro {
                id: "focus_mode".into(),
            },
        ),
        // The PC's microphone on / off (a `[[macro]] id = "mic_mute"` in the companion config, e.g.
        // `wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle`). Eight tiles fill the deck's 4x2 grid.
        tile(
            "mic",
            "Mute Mic",
            "mic",
            "#6f9a8d",
            TileAction::Macro {
                id: "mic_mute".into(),
            },
        ),
    ]
}

pub(super) fn valid_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

pub(super) fn valid_macro_id(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub(super) fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out
        .trim_end_matches('-')
        .chars()
        .take(24)
        .collect::<String>();
    if out.is_empty() {
        "tile".into()
    } else {
        out
    }
}

/// Check and tidy a deck sent by the web panel: labels 1..=24 characters, unique ids (made from the
/// label when missing), `#rrggbb` colours, macro ids `a-z 0-9 _ -`, at most 12 tiles.
pub fn validate_deck(tiles: Vec<DeckTile>) -> Result<Vec<DeckTile>> {
    if tiles.len() > DECK_MAX_TILES {
        bail!("At most {DECK_MAX_TILES} tiles");
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(tiles.len());
    for mut t in tiles {
        t.label = t.label.trim().to_owned();
        if t.label.is_empty() || t.label.chars().count() > 24 {
            bail!("Each tile needs a label of 1 to 24 characters");
        }
        if let TileAction::Macro { id } = &mut t.action {
            *id = id.trim().to_owned();
            if !valid_macro_id(id) {
                bail!(
                    "Macro ids use only letters, digits, _ and - (tile \"{}\")",
                    t.label
                );
            }
        }
        t.icon = t.icon.trim().chars().take(16).collect();
        if !valid_hex_color(&t.color) {
            t.color = "#d99b5e".into();
        }
        let mut id = if t.id.trim().is_empty() {
            slug(&t.label)
        } else {
            slug(&t.id)
        };
        let base = id.clone();
        let mut n = 2;
        while !seen.insert(id.clone()) {
            id = format!("{base}-{n}");
            n += 1;
        }
        t.id = id;
        out.push(t);
    }
    Ok(out)
}

/// `aa:bb:cc:dd:ee:ff`, `aa-bb-…` or `aabbccddeeff`.
pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let hex: String = s
        .trim()
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | '.'))
        .collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut mac = [0u8; 6];
    for (i, b) in mac.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(mac)
}

/// Wake-on-LAN magic packet: six 0xFF bytes, then the MAC sixteen times.
pub fn magic_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut p = [0xFFu8; 102];
    for rep in 0..16 {
        p[6 + rep * 6..12 + rep * 6].copy_from_slice(&mac);
    }
    p
}

/// `[desktop]` keys this module reads (the section also has Desktop Mode settings).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct DesktopConfig {
    pub pc_mac: String,
    /// Where the magic packet goes (a directed broadcast like "192.168.1.255" also works).
    pub wol_broadcast: String,
    pub wol_port: u16,
}

impl Default for DesktopConfig {
    fn default() -> Self {
        Self {
            pc_mac: String::new(),
            wol_broadcast: "255.255.255.255".into(),
            wol_port: 9,
        }
    }
}

pub(super) fn send_wol(cfg: &DesktopConfig) -> Result<()> {
    let Some(mac) = parse_mac(&cfg.pc_mac) else {
        bail!("Set [desktop] pc_mac in config.toml for Wake-on-LAN");
    };
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").context("open UDP socket")?;
    sock.set_broadcast(true)?;
    let packet = magic_packet(mac);
    // Two copies: a single UDP datagram on Wi-Fi is easily lost.
    for _ in 0..2 {
        sock.send_to(&packet, (cfg.wol_broadcast.as_str(), cfg.wol_port))
            .context("send magic packet")?;
    }
    Ok(())
}
