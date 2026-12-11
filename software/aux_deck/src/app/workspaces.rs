//! Workspaces page: tap switches workspace, a long press moves the focused window; state is polled from the compositor.

use super::views::set_workspaces;
use crate::ctl::Controller;
use crate::exec;
use crate::sysinfo;
use crate::MainWindow;
use slint::{ComponentHandle, Timer, TimerMode};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a workspace tile must be held before the press moves the focused window.
/// Same value as the long-press timer in `ui/workspaces_page.slint`.
const WORKSPACE_LONG_PRESS_MS: u128 = 600;

/// Press and release on a workspace tile; a long press moves the window, then the state is re-read.
pub(super) fn wire_workspaces(
    ui: &MainWindow,
    ctl: &Rc<RefCell<Controller>>,
    own_output: &Option<String>,
    ws_busy: &Arc<Mutex<bool>>,
    ws_after: &Rc<Timer>,
) {
    let (ctl, pressed) = (ctl.clone(), Rc::new(RefCell::new(None::<(i32, Instant)>)));
    let (weak, out, busy, after) = (
        ui.as_weak(),
        own_output.clone(),
        ws_busy.clone(),
        ws_after.clone(),
    );
    ui.on_ws_event(move |n, down| {
        if down {
            *pressed.borrow_mut() = Some((n, Instant::now()));
        } else if let Some((m, at)) = pressed.borrow_mut().take() {
            if m == n {
                ctl.borrow_mut()
                    .workspace(n as u8, at.elapsed().as_millis() >= WORKSPACE_LONG_PRESS_MS);
                // Show the result of the switch / move without waiting for the next 1 s poll.
                let (weak, out, busy) = (weak.clone(), out.clone(), busy.clone());
                after.start(
                    TimerMode::SingleShot,
                    Duration::from_millis(250),
                    move || refresh_workspaces(weak.clone(), out.clone(), busy.clone()),
                );
            }
        }
    });
}

/// One read-only `mmsg get all-monitors` in a worker thread; `busy` keeps it to one at a time.
pub(super) fn refresh_workspaces(
    weak: slint::Weak<MainWindow>,
    own_output: Option<String>,
    busy: Arc<Mutex<bool>>,
) {
    {
        let mut b = busy.lock().unwrap();
        if *b {
            return;
        }
        *b = true;
    }
    std::thread::spawn(move || {
        let ws = exec::run_capture(&sysinfo::workspaces_argv())
            .ok()
            .and_then(|t| sysinfo::parse_workspaces(&t, own_output.as_deref()));
        *busy.lock().unwrap() = false;
        let _ = weak.upgrade_in_event_loop(move |ui| set_workspaces(&ui, ws.as_ref()));
    });
}
