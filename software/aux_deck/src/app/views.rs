//! Plain data pushed into the Slint window: key, deck, symbol, stats, mixer, clipboard and workspace models.

use super::icons::tile_icon;
use crate::config::{Config, Tile, NEUTRAL};
use crate::ctl::Controller;
use crate::layout::{self, KeyAction, KeyDef};
use crate::sticky::{Level, Mod};
use crate::sysinfo;
use crate::unicode::{Method, SYMBOLS};
use crate::{KeyView, MainWindow, SymView};
use slint::{ModelRc, VecModel};
use std::rc::Rc;

pub struct Models {
    pub keys: Rc<VecModel<KeyView>>,
    pub deck: Rc<VecModel<crate::DeckTileView>>,
}

fn tint_color(c: (u8, u8, u8)) -> slint::Color {
    slint::Color::from_rgb_u8(c.0, c.1, c.2)
}

pub fn deck_views(tiles: &[Tile], confirming: Option<usize>) -> Vec<crate::DeckTileView> {
    tiles
        .iter()
        .enumerate()
        .map(|(i, t)| crate::DeckTileView {
            label: t.label.as_str().into(),
            tint: tint_color(t.color),
            has_tint: t.color != NEUTRAL,
            icon: tile_icon(t).into(),
            danger: t.confirm,
            confirm: confirming == Some(i),
        })
        .collect()
}

pub fn key_views(defs: &[KeyDef], ctl: &Controller) -> Vec<KeyView> {
    let shift = ctl.sticky.active(Mod::Shift);
    defs.iter()
        .map(|k| {
            let (label, _) = layout::resolve(k, shift, ctl.fn_on);
            let (level, kind) = match k.action {
                KeyAction::Code(_) => (0, 0),
                KeyAction::Mod(m) => (
                    match ctl.mod_level(m) {
                        Level::Off => 0,
                        Level::Latched => 1,
                        Level::Locked => 2,
                    },
                    1,
                ),
                KeyAction::Fn => (ctl.fn_on as i32, 1),
                KeyAction::Symbols => (0, 1),
            };
            KeyView {
                label: label.as_str().into(),
                x: k.x,
                y: k.y,
                w: k.w,
                h: k.h,
                level,
                kind,
            }
        })
        .collect()
}

pub fn symbol_views() -> Vec<SymView> {
    SYMBOLS
        .iter()
        .map(|c| SymView {
            label: c.to_string().into(),
        })
        .collect()
}

/// Creates the models and pushes the static content into the window.
pub fn init_models(ui: &MainWindow, defs: &[KeyDef], ctl: &Controller, cfg: &Config) -> Models {
    let keys = Rc::new(VecModel::from(key_views(defs, ctl)));
    let deck = Rc::new(VecModel::from(deck_views(&cfg.tiles, None)));
    ui.set_keys(ModelRc::from(keys.clone()));
    ui.set_sym_keys(ModelRc::from(Rc::new(VecModel::from(symbol_views()))));
    ui.set_deck_tiles(ModelRc::from(deck.clone()));
    ui.set_input_ok(ctl.input_available());
    set_workspaces(ui, None);
    ui.set_unicode_note(
        match cfg.unicode_method {
            Method::Uinput => "Ctrl+Shift+U".to_string(),
            Method::External => cfg.unicode_cmd.join(" "),
        }
        .into(),
    );
    Models { keys, deck }
}

pub fn set_pi_stats(ui: &MainWindow, s: &sysinfo::PiStats) {
    let (t, tv) = sysinfo::fmt_temp(s.temp_c);
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let (l, lv) = sysinfo::fmt_load(s.load1, cores);
    let (r, rv) = sysinfo::fmt_ram(s.ram);
    ui.set_pi_temp(t.into());
    ui.set_pi_temp_v(tv);
    ui.set_pi_load(l.into());
    ui.set_pi_load_v(lv);
    ui.set_pi_ram(r.into());
    ui.set_pi_ram_v(rv);
}

pub fn set_pc(ui: &MainWindow, status: &str, ok: bool, t: &sysinfo::PcTelemetry) {
    let (c, cv) = sysinfo::fmt_temp(t.cpu_temp);
    let (g, gv) = sysinfo::fmt_temp(t.gpu_temp);
    ui.set_pc_status(status.into());
    ui.set_pc_ok(ok);
    ui.set_pc_cpu(c.into());
    ui.set_pc_cpu_v(cv);
    ui.set_pc_gpu(g.into());
    ui.set_pc_gpu_v(gv);
    ui.set_pc_build(t.build.clone().unwrap_or_else(|| "--".into()).into());
}

pub(super) fn mix_rows_model(rows: Vec<(String, f32, bool)>) -> ModelRc<crate::MixRow> {
    ModelRc::from(Rc::new(VecModel::from(
        rows.into_iter()
            .map(|(name, volume, muted)| crate::MixRow {
                name: name.into(),
                volume: volume.min(1.0),
                muted,
            })
            .collect::<Vec<_>>(),
    )))
}

pub fn set_mix_demo_rows(ui: &MainWindow, rows: Vec<(String, f32, bool)>) {
    ui.set_mix_rows(mix_rows_model(rows));
}

pub fn set_clip_rows(ui: &MainWindow, rows: Vec<String>) {
    let v: Vec<crate::ClipRow> = rows
        .into_iter()
        .map(|t| crate::ClipRow { text: t.into() })
        .collect();
    ui.set_clip_rows(ModelRc::from(Rc::new(VecModel::from(v))));
}

/// Workspace tiles: `None` = no data from the compositor (plain numbered tiles).
pub fn set_workspaces(ui: &MainWindow, ws: Option<&sysinfo::Workspaces>) {
    ui.set_ws_known(ws.is_some());
    let w = ws.cloned().unwrap_or_default();
    ui.set_ws_active(w.active);
    ui.set_ws_windows(ModelRc::from(Rc::new(VecModel::from(w.windows.to_vec()))));
}
