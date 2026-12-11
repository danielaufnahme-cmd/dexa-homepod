//! The deck slide: tile rows.

use crate::services::slides::{DeckTile, TileAction};
use crate::ui::{DeckTileRow, MainWindow, Pack};
use slint::ComponentHandle;

use super::format::{hex_color, model};

pub fn deck_rows(tiles: &[DeckTile]) -> Vec<DeckTileRow> {
    tiles
        .iter()
        .map(|t| DeckTileRow {
            id: t.id.clone().into(),
            label: t.label.clone().into(),
            icon: t.icon.clone().into(),
            tint: hex_color(&t.color),
            confirm: t.action == TileAction::RestartPc,
        })
        .collect()
}

pub fn apply_deck(w: &MainWindow, tiles: &[DeckTile]) {
    let pack = w.global::<Pack>();
    pack.set_deck(model(deck_rows(tiles)));
    // The PC slide's "PC offline" card offers the same Wake PC action.
    let wake = tiles
        .iter()
        .find(|t| t.action == TileAction::Wol)
        .map(|t| t.id.clone())
        .unwrap_or_default();
    pack.set_wake_tile(wake.into());
}
