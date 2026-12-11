//! Work tied to time and page changes: page-entry refreshes, the 1 s housekeeping tick and the PC telemetry poller.

use super::clipboard::refresh_clip;
use super::mixer::refresh_mixer;
use super::views::{deck_views, set_pc, set_pi_stats};
use super::workspaces::refresh_workspaces;
use crate::config::{Config, Tile};
use crate::ctl::Controller;
use crate::exec;
use crate::sysinfo;
use crate::{DeckTileView, MainWindow};
use slint::{ComponentHandle, Model, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Refreshes the data of a page right when the user switches to it.
pub(super) fn wire_page_changes(
    ui: &MainWindow,
    own_output: &Option<String>,
    ws_busy: &Arc<Mutex<bool>>,
    mix_ids: &Arc<Mutex<Vec<u32>>>,
    clip_ids: &Arc<Mutex<Vec<String>>>,
) {
    let weak = ui.as_weak();
    let (mids, cids) = (mix_ids.clone(), clip_ids.clone());
    let (out, busy) = (own_output.clone(), ws_busy.clone());
    ui.on_page_changed(move |p| match p {
        2 => refresh_workspaces(weak.clone(), out.clone(), busy.clone()),
        3 => {
            if let Some(ui) = weak.upgrade() {
                set_pi_stats(&ui, &sysinfo::read_pi_stats());
            }
        }
        4 => refresh_mixer(weak.clone(), mids.clone()),
        5 => refresh_clip(weak.clone(), cids.clone()),
        _ => {}
    });
}

/// Starts the 1 s tick: workspace state and Pi stats while on their page, confirm flag expiry on the deck page.
pub(super) fn start_housekeeping(
    ui: &MainWindow,
    ctl: &Rc<RefCell<Controller>>,
    tiles: &Rc<Vec<Tile>>,
    deck: &Rc<VecModel<DeckTileView>>,
    own_output: &Option<String>,
    ws_busy: &Arc<Mutex<bool>>,
    now: impl Fn() -> u64 + Copy + 'static,
) -> Rc<Timer> {
    let tick = Rc::new(Timer::default());
    let (weak, ctl, tiles, deck) = (ui.as_weak(), ctl.clone(), tiles.clone(), deck.clone());
    let (out, busy) = (own_output.clone(), ws_busy.clone());
    tick.start(
        TimerMode::Repeated,
        Duration::from_millis(1000),
        move || {
            let Some(ui) = weak.upgrade() else { return };
            if ui.get_page() == 2 {
                refresh_workspaces(weak.clone(), out.clone(), busy.clone());
            }
            if ui.get_page() == 3 {
                set_pi_stats(&ui, &sysinfo::read_pi_stats());
            }
            if ui.get_page() == 1 {
                let confirming = ctl.borrow().confirming(now());
                for (n, v) in deck_views(&tiles, confirming).into_iter().enumerate() {
                    if deck
                        .row_data(n)
                        .map(|o| o.confirm != v.confirm)
                        .unwrap_or(true)
                    {
                        deck.set_row_data(n, v);
                    }
                }
            }
        },
    );
    tick
}

/// Shows "not configured" without a `pc_url`, otherwise polls the PC companion every 5 s in a worker thread.
pub(super) fn start_pc_link(ui: &MainWindow, cfg: &Config) {
    match cfg.pc_url.clone() {
        None => set_pc(
            ui,
            "not configured",
            false,
            &sysinfo::PcTelemetry::default(),
        ),
        Some(url) => {
            set_pc(ui, "connecting", false, &sysinfo::PcTelemetry::default());
            let token = cfg.pc_token.clone();
            let weak = ui.as_weak();
            std::thread::spawn(move || loop {
                let argv = sysinfo::pc_fetch_argv(&url, token.as_deref());
                let res = exec::run_capture(&argv)
                    .ok()
                    .and_then(|b| sysinfo::parse_pc_telemetry(&b));
                let sent = weak.upgrade_in_event_loop(move |ui| match res {
                    Some(t) => set_pc(&ui, "linked", true, &t),
                    None => set_pc(&ui, "offline", false, &sysinfo::PcTelemetry::default()),
                });
                if sent.is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_secs(5));
            });
        }
    }
}
