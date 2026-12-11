//! The protected areas and the tables that map web paths and assistant tools to them.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Area {
    Meetings,
    Receipts,
    Emails,
    Desktop,
    Tunnels,
    Macros,
    Terminal,
    PcScreenshots,
    // Appended later: stored lock settings that predate them do not list them (the owner can add them in the lock card).
    Mixer,
    Hotspot,
    Usb,
    Packages,
}

impl Area {
    pub const ALL: [Area; 12] = [
        Area::Meetings,
        Area::Receipts,
        Area::Emails,
        Area::Desktop,
        Area::Tunnels,
        Area::Macros,
        Area::Terminal,
        Area::PcScreenshots,
        Area::Mixer,
        Area::Hotspot,
        Area::Usb,
        Area::Packages,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Area::Meetings => "meetings",
            Area::Receipts => "receipts",
            Area::Emails => "emails",
            Area::Desktop => "desktop",
            Area::Tunnels => "tunnels",
            Area::Macros => "macros",
            Area::Terminal => "terminal",
            Area::PcScreenshots => "pc_screenshots",
            Area::Mixer => "mixer",
            Area::Hotspot => "hotspot",
            Area::Usb => "usb",
            Area::Packages => "packages",
        }
    }

    pub fn parse(raw: &str) -> Option<Area> {
        Area::ALL.into_iter().find(|a| a.name() == raw.trim())
    }
}

/// Which protected area a web request touches (None = open). `/api/lock*` is never protected.
pub fn path_area(path: &str) -> Option<Area> {
    let p = path.trim_end_matches('/');
    let starts = |prefix: &str| p == prefix || p.starts_with(&format!("{prefix}/"));
    if starts("/api/meetings") || starts("/api/meeting") {
        Some(Area::Meetings)
    } else if starts("/api/receipts") {
        Some(Area::Receipts)
    } else if starts("/api/email") || starts("/api/emails") || starts("/api/inbox") {
        Some(Area::Emails)
    } else if starts("/api/desktop") {
        Some(Area::Desktop)
    } else if starts("/api/tunnels") || starts("/api/tunnel") || starts("/api/ssh") {
        Some(Area::Tunnels)
    } else if starts("/api/macros") || starts("/api/pc/macro") || starts("/api/pc/macros") {
        Some(Area::Macros)
    } else if starts("/api/term") || starts("/api/terminal") {
        Some(Area::Terminal)
    } else if starts("/api/pc/screenshot") || starts("/api/pcscreen") || starts("/api/screenshots")
    {
        Some(Area::PcScreenshots)
    } else if starts("/api/mixer") || starts("/api/pc/brightness") || starts("/api/pc/nightlight") {
        Some(Area::Mixer)
    } else if starts("/api/hotspot") || starts("/api/net") {
        // `/api/net` (not `/api/nettest`) carries the hotspot name, password and Wi-Fi QR, and its on/off switch.
        Some(Area::Hotspot)
    } else if starts("/api/usb") {
        Some(Area::Usb)
    } else if starts("/api/packages") || starts("/api/notifications") {
        Some(Area::Packages)
    } else {
        None
    }
}

/// Assistant tools that sit entirely inside one protected area. Every name must be a tool the registry really
/// has (`tools::all()`); the test `tool_table_names_are_registered_tools` checks that.
pub const TOOL_AREAS: &[(&str, Area)] = &[
    ("meetings_search", Area::Meetings),
    ("meetings_latest", Area::Meetings),
    ("receipts", Area::Receipts),
    ("look_at_pc_screen", Area::PcScreenshots),
    ("ssh_tunnels", Area::Tunnels),
    ("cinema", Area::Desktop),
    ("mixer", Area::Mixer),
    ("hotspot", Area::Hotspot),
    ("usb_drives", Area::Usb),
    ("package_track", Area::Packages),
    ("package_list", Area::Packages),
];

/// Which protected area an assistant tool call touches (None = open).
pub fn tool_area(name: &str, input: &Value) -> Option<Area> {
    if let Some((_, area)) = TOOL_AREAS.iter().find(|(n, _)| *n == name) {
        return Some(*area);
    }
    // `dexa_pc_link` is open for playing music; the actions that reach mail, macros or the PC screen are not.
    if name == "dexa_pc_link" {
        let action = input.get("action").and_then(Value::as_str).unwrap_or("");
        return if action.contains("email") {
            Some(Area::Emails)
        } else if action.contains("macro") {
            Some(Area::Macros)
        } else if action.contains("screenshot") {
            Some(Area::PcScreenshots)
        } else {
            None
        };
    }
    None
}
