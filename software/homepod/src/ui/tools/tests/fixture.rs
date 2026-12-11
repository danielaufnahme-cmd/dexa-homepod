//! The window, bus and UI state the Tools wiring test works on.

use slint::platform::software_renderer::MinimalSoftwareWindow;

use super::*;

/// Everything the Tools wiring sections share.
pub(super) struct Fixture {
    pub(super) _window: Rc<MinimalSoftwareWindow>,
    pub(super) win: MainWindow,
    pub(super) _bus: Bus,
    pub(super) rx: Receiver<Command>,
    pub(super) state: Rc<RefCell<UiState>>,
    pub(super) _settings_rx: tokio::sync::watch::Receiver<crate::bus::UiSettings>,
}

/// Builds the offscreen window, installs the UI state and wires the callbacks.
pub(super) fn wired() -> Fixture {
    let _window = crate::ui::ensure_offscreen_platform(480, 320);
    let win = MainWindow::new().unwrap();
    let bus = Bus::new();
    let rx = bus.subscribe_commands();
    let (settings_tx, _settings_rx) =
        tokio::sync::watch::channel(crate::bus::UiSettings::default());
    let state = Rc::new(RefCell::new(UiState {
        bus: bus.clone(),
        rt: tokio::runtime::Handle::current(),
        http: reqwest::Client::new(),
        settings: crate::bus::UiSettings::default(),
        settings_tx,
        night_mode: false,
        sunrise_progress: 0.0,
        backlight: crate::ui::backlight::BacklightController::with_sysfs(
            0.85,
            None,
            Instant::now(),
        ),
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
        slides: crate::ui::slides::SlidesUi::default(),
        daily: daily::DailyUi::default(),
        tools: ToolsUi::default(),
    }));
    pack::PackState::install(&state.borrow().pack, &win);
    crate::ui::wire_callbacks(&state, &win);
    Fixture {
        _window,
        win,
        _bus: bus,
        rx,
        state,
        _settings_rx,
    }
}
