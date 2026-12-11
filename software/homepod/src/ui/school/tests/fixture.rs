//! The window and command sink the school wiring test works on.

use super::*;
use slint::platform::software_renderer::MinimalSoftwareWindow;

/// Everything the school wiring sections share.
pub(super) struct Fixture {
    pub(super) window: Rc<MinimalSoftwareWindow>,
    pub(super) win: MainWindow,
    pub(super) sent: Rc<RefCell<Vec<Command>>>,
}

/// Builds the 1280x720 offscreen window and wires the school callbacks to a command list.
pub(super) fn wired() -> Fixture {
    let window = crate::ui::ensure_offscreen_platform(1280, 720);
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    crate::ui::pack::set_ui_scale(crate::ui::pack::scale_for(720));
    let win = MainWindow::new().unwrap();
    win.set_animations_enabled(false);
    win.show().unwrap();
    let sent: Rc<RefCell<Vec<Command>>> = Rc::new(RefCell::new(Vec::new()));
    let sink = sent.clone();
    wire(&win, Rc::new(move |_w, c| sink.borrow_mut().push(c)));
    Fixture { window, win, sent }
}
