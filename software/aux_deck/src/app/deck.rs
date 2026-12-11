//! Stream deck page: tile taps, confirm state and the result toast.

use super::toast;
use super::views::deck_views;
use crate::config::Tile;
use crate::ctl::{Controller, TileResult};
use crate::{DeckTileView, MainWindow};
use slint::{ComponentHandle, Model, Timer, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

/// A tapped tile runs its action; the tile models are refreshed to show a pending confirm.
pub(super) fn wire_deck(
    ui: &MainWindow,
    ctl: &Rc<RefCell<Controller>>,
    tiles: &Rc<Vec<Tile>>,
    deck: &Rc<VecModel<DeckTileView>>,
    toast_timer: &Rc<Timer>,
    now: impl Fn() -> u64 + Copy + 'static,
) {
    let (ctl, tiles, deck, weak, tt) = (
        ctl.clone(),
        tiles.clone(),
        deck.clone(),
        ui.as_weak(),
        toast_timer.clone(),
    );
    ui.on_deck_tap(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let mut c = ctl.borrow_mut();
        let res = c.tile_tap(i as usize, &tiles, now());
        let confirming = c.confirming(now());
        for (n, v) in deck_views(&tiles, confirming).into_iter().enumerate() {
            deck.set_row_data(n, v);
        }
        let name = tiles
            .get(i as usize)
            .map(|t| t.label.replace('\n', " "))
            .unwrap_or_default();
        match res {
            TileResult::Ran => toast(&ui, &tt, &name),
            TileResult::Failed(e) => toast(&ui, &tt, &e),
            TileResult::AskConfirm | TileResult::None => {}
        }
    });
}
