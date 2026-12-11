//! The window, bus and UI state the wiring test works on, and the helpers for synthetic pointer input.

use super::*;
use slint::platform::{PointerEventButton, WindowEvent};

/// Everything the wiring sections share.
pub(super) struct Fixture {
    pub(super) _window: Rc<MinimalSoftwareWindow>,
    pub(super) win: MainWindow,
    pub(super) _bus: Bus,
    pub(super) cmd_rx: broadcast::Receiver<Command>,
    pub(super) state: Rc<RefCell<UiState>>,
    pub(super) _settings_rx: watch::Receiver<UiSettings>,
}

/// Builds the offscreen window, installs the UI state and wires the callbacks.
pub(super) fn wired() -> Fixture {
    let _window = ensure_offscreen_platform(480, 320);
    let win = MainWindow::new().unwrap();
    let bus = Bus::new();
    let cmd_rx = bus.subscribe_commands();
    let (settings_tx, _settings_rx) = watch::channel(UiSettings::default());

    let state = Rc::new(RefCell::new(UiState {
        bus: bus.clone(),
        rt: tokio::runtime::Handle::current(),
        http: reqwest::Client::new(),
        settings: UiSettings::default(),
        settings_tx,
        night_mode: false,
        sunrise_progress: 0.0,
        backlight: backlight::BacklightController::with_sysfs(0.85, None, Instant::now()),
        track: None,
        cover_url: String::new(),
        cover_gen: 0,
        cover_palette: None,
        pos_s: 0.0,
        dur_s: 0.0,
        timers: Vec::new(),
        recipe: None,
        recipe_step: 0,
        recipe_image_url: String::new(),
        recipe_photo_gen: 0,
        toast_gen: 0,
        last_time_str: String::new(),
        last_ampm_str: String::new(),
        last_date_str: String::new(),
        pack: pack::PackState::new((480, 320)),
        slides: slides::SlidesUi::default(),
        daily: daily::DailyUi::default(),
        tools: tools::ToolsUi::default(),
    }));
    pack::PackState::install(&state.borrow().pack, &win);
    wire_callbacks(&state, &win);
    Fixture {
        _window,
        win,
        _bus: bus,
        cmd_rx,
        state,
        _settings_rx,
    }
}

/// Every command waiting on the receiver.
pub(super) fn drain(rx: &mut broadcast::Receiver<Command>) -> Vec<Command> {
    let mut got = Vec::new();
    while let Ok(cmd) = rx.try_recv() {
        got.push(cmd);
    }
    got
}

/// A finger drag from `from` to `to` in 480x320 coordinates. The 480x320 window is 600x400 logical
/// (the layout is 400 logical px tall at every size), so the coordinates are scaled by 400/320.
pub(super) fn drag(win: &MainWindow, from: (f32, f32), to: (f32, f32)) {
    let k = pack::LOGICAL_HEIGHT / 320.0;
    let at = |t: f32| {
        slint::LogicalPosition::new(
            k * (from.0 + (to.0 - from.0) * t),
            k * (from.1 + (to.1 - from.1) * t),
        )
    };
    let window = win.window();
    window.dispatch_event(WindowEvent::PointerPressed {
        position: at(0.0),
        button: PointerEventButton::Left,
    });
    for i in 1..=8 {
        window.dispatch_event(WindowEvent::PointerMoved {
            position: at(i as f32 / 8.0),
        });
    }
    window.dispatch_event(WindowEvent::PointerReleased {
        position: at(1.0),
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerExited);
}

/// Lets a slide-in animation finish, so the view is where the finger expects it.
pub(super) fn settle() {
    std::thread::sleep(Duration::from_millis(450));
    slint::platform::update_timers_and_animations();
}
