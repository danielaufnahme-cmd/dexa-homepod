//! Vector icons for the Stream Deck tiles and the label-to-icon lookup.

use crate::config::{Tile, TileAction};

/// 24x24 vector icons for the Stream Deck tiles (most copied from homepod/ui/icons.slint `IconPaths`).
pub(super) mod icon {
    pub const SCREENSHOT: &str = "M 3 3 H 9 V 5 H 5 V 9 H 3 Z M 15 3 H 21 V 9 H 19 V 5 H 15 Z M 3 15 H 5 V 19 H 9 V 21 H 3 Z M 19 15 H 21 V 21 H 15 V 19 H 19 Z M 8 8 H 11 V 11 H 8 Z M 13 8 H 16 V 11 H 13 Z M 8 13 H 11 V 16 H 8 Z M 13 13 H 16 V 16 H 13 Z";
    pub const PULL: &str = "M 11 3 H 13 V 13.2 L 16.6 9.6 L 18 11 L 12 17 L 6 11 L 7.4 9.6 L 11 13.2 Z M 5 19 H 19 V 21 H 5 Z";
    pub const PUSH: &str = "M 11 17 H 13 V 6.8 L 16.6 10.4 L 18 9 L 12 3 L 6 9 L 7.4 10.4 L 11 6.8 Z M 5 19 H 19 V 21 H 5 Z";
    pub const TERMINAL: &str = "M 2 4 H 22 V 20 H 2 Z M 4 8 V 18 H 20 V 8 Z M 6 10 L 10.5 13 L 6 16 V 14.2 L 8 13 L 6 11.8 Z M 11.5 15 H 16 V 16.5 H 11.5 Z";
    pub const GRID: &str = "M 3 3 H 10.5 V 10.5 H 3 Z M 13.5 3 H 21 V 10.5 H 13.5 Z M 3 13.5 H 10.5 V 21 H 3 Z M 13.5 13.5 H 21 V 21 H 13.5 Z";
    pub const LOCK: &str = "M 5 10 H 19 V 21 H 5 Z M 11 14 V 17.5 H 13 V 14 Z M 7.5 10 V 7 C 7.5 4.5 9.5 2.5 12 2.5 C 14.5 2.5 16.5 4.5 16.5 7 V 10 H 14.5 V 7 C 14.5 5.6 13.4 4.5 12 4.5 C 10.6 4.5 9.5 5.6 9.5 7 V 10 Z";
    pub const VOLUME_UP: &str = "M 3 9 V 15 H 7 L 12 20 V 4 L 7 9 H 3 Z M 16.5 12 C 16.5 10.23 15.48 8.71 14 7.97 V 16.02 C 15.48 15.29 16.5 13.77 16.5 12 Z M 14 3.23 V 5.29 C 16.89 6.15 19 8.83 19 12 C 19 15.17 16.89 17.85 14 18.71 V 20.77 C 18.01 19.86 21 16.28 21 12 C 21 7.72 18.01 4.14 14 3.23 Z";
    pub const VOLUME_DOWN: &str = "M 3 9 V 15 H 7 L 12 20 V 4 L 7 9 H 3 Z M 16.5 12 C 16.5 10.23 15.48 8.71 14 7.97 V 16.02 C 15.48 15.29 16.5 13.77 16.5 12 Z";
    pub const MUTE: &str = "M 3 9 V 15 H 7 L 12 20 V 4 L 7 9 H 3 Z M 14.6 9 L 16.5 10.9 L 18.4 9 L 19.8 10.4 L 17.9 12.3 L 19.8 14.2 L 18.4 15.6 L 16.5 13.7 L 14.6 15.6 L 13.2 14.2 L 15.1 12.3 L 13.2 10.4 Z";
    pub const PLAY_PAUSE: &str =
        "M 3 5 V 19 L 11 12 Z M 13 5 H 16 V 19 H 13 Z M 18 5 H 21 V 19 H 18 Z";
    pub const KEYBOARD: &str = "M 2 6 H 22 V 18 H 2 Z M 4 8 V 16 H 20 V 8 Z M 5 9 H 7 V 11 H 5 Z M 8 9 H 10 V 11 H 8 Z M 11 9 H 13 V 11 H 11 Z M 14 9 H 16 V 11 H 14 Z M 17 9 H 19 V 11 H 17 Z M 7 13 H 17 V 15 H 7 Z";
    pub const BOLT: &str = "M 13 2 L 4 14 H 11 L 10 22 L 20 10 H 13 Z";
}

/// Icon for a tile: by its label (the built-in tiles and common custom ones), else by its kind.
pub fn tile_icon(t: &Tile) -> &'static str {
    let l = t.label.to_lowercase().replace('\n', " ");
    let has = |w: &str| l.contains(w);
    if has("screenshot") || has("qr") || has("snip") {
        icon::SCREENSHOT
    } else if has("pull") {
        icon::PULL
    } else if has("push") {
        icon::PUSH
    } else if has("terminal") {
        icon::TERMINAL
    } else if has("launcher") {
        icon::GRID
    } else if has("lock") {
        icon::LOCK
    } else if has("mute") {
        icon::MUTE
    } else if has("volume") && (has("+") || has("up")) {
        icon::VOLUME_UP
    } else if has("volume") {
        icon::VOLUME_DOWN
    } else if has("play") || has("pause") {
        icon::PLAY_PAUSE
    } else if matches!(t.action, TileAction::Keys(_)) {
        icon::KEYBOARD
    } else {
        icon::BOLT
    }
}
