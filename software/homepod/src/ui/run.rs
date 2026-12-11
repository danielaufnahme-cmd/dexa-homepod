//! Starts the UI: builds the window, wires callbacks and runs the Slint event loop.

use super::*;

/// Size a desktop window like the device screen (`logical = physical / scale`; the Pi is fullscreen).
///
/// This runs before the window exists, when Slint still uses scale factor 1.0 (it applies
/// `SLINT_SCALE_FACTOR` only once winit creates the window). The software renderer sizes its buffer
/// from the window every frame, so it recovers; the GPU renderer needs [`resync_gpu_window_size`].
pub(super) fn size_desktop_window(win: &MainWindow, screen: (u32, u32)) {
    if cfg!(feature = "desktop") {
        let (logical_w, logical_h) = pack::logical_window_size(screen, pack::ui_scale());
        win.window()
            .set_size(slint::LogicalSize::new(logical_w, logical_h));
    }
}

/// The `SLINT_BACKEND` a PC window (desktop build: `--simulator` and the dev UI) starts with, or `None` to
/// leave it as it is. The software renderer is the default on a PC: the GPU renderer (FemtoVG) drew the UI
/// about 2x too big and shifted on a scale-1 Wayland monitor (Hyprland, NVIDIA) and could not be fixed
/// without a window to debug. `HOMEPOD_GPU=1` opts in to the GPU renderer; an explicit `SLINT_BACKEND`
/// always wins. The Pi (`pi` feature, linuxkms) is not affected: it keeps the GPU path with its own
/// software fallback.
pub(super) fn desktop_backend(
    slint_backend: Option<&str>,
    homepod_gpu: Option<&str>,
) -> Option<&'static str> {
    if !cfg!(feature = "desktop") || cfg!(feature = "pi") {
        return None;
    }
    if slint_backend.is_some_and(|b| !b.trim().is_empty()) || homepod_gpu == Some("1") {
        return None;
    }
    Some("winit-software")
}

/// Pick the PC renderer (see [`desktop_backend`]). Must run before the first window is created.
pub(super) fn prepare_desktop_renderer() {
    let backend = std::env::var("SLINT_BACKEND").ok();
    let gpu = std::env::var("HOMEPOD_GPU").ok();
    if let Some(b) = desktop_backend(backend.as_deref(), gpu.as_deref()) {
        std::env::set_var("SLINT_BACKEND", b);
    }
}

/// GPU renderer on a PC (only with `HOMEPOD_GPU=1`): once the winit window exists (and Slint's scale factor is the real one), set
/// its size again in physical pixels. Before this, Slint remembers the pre-window size converted at
/// scale 1.0 (711x400 "physical" for a 1280x720 screen): the GL surface was drawn that small and
/// Wayland's viewport stretched it over the whole window, so the UI showed about 1.8x too big with only
/// its top-left part visible. Setting the size now makes the window, the layout and the GL surface agree.
fn resync_gpu_window_size(win: &MainWindow, screen: (u32, u32)) {
    if !cfg!(feature = "desktop") {
        return;
    }
    let weak = win.as_weak();
    slint::Timer::single_shot(Duration::ZERO, move || {
        if let Some(w) = weak.upgrade() {
            w.window()
                .set_size(slint::PhysicalSize::new(screen.0, screen.1));
        }
    });
}

pub fn run(bus: Bus, config: Arc<Config>, rt: tokio::runtime::Handle) -> Result<()> {
    // Screen size: env HOMEPOD_SCREEN=WxH, else config [display], else 1280x720. Sets the scale.
    let screen = pack::screen_size(Some(&config));
    let scale = pack::prepare_display_env(screen);
    prepare_desktop_renderer();
    tracing::info!("screen {}x{} at scale {scale}", screen.0, screen.1);
    // HOMEPOD_OFFSCREEN=1: no window; the offscreen software renderer draws every frame into memory
    // (start-up timing on a machine without a screen; the Pi draws with the same software renderer).
    let offscreen = std::env::var_os("HOMEPOD_OFFSCREEN").is_some();
    if offscreen {
        let window = ensure_offscreen_platform(screen.0, screen.1);
        enable_offscreen_frames(&window);
    }
    let win = MainWindow::new().context("create MainWindow")?;
    startup::mark("window created");
    // The start screen covers the home slide until it has real data (weather answered, or failed).
    win.global::<Pack>().set_booting(true);
    size_desktop_window(&win, screen);
    let initial_settings = load_initial_settings(&config);
    let (settings_tx, settings_rx) = watch::channel(initial_settings.clone());

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent("dexa-homepod/0.1")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    let backlight_ctrl = backlight::BacklightController::new(initial_settings.brightness);

    let state = Rc::new(RefCell::new(UiState {
        bus: bus.clone(),
        rt: rt.clone(),
        http,
        settings: initial_settings,
        settings_tx,
        night_mode: false,
        sunrise_progress: 0.0,
        backlight: backlight_ctrl,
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
        pack: pack::PackState::new(screen),
        slides: slides::SlidesUi::default(),
        daily: daily::DailyUi::default(),
        tools: tools::ToolsUi::default(),
    }));

    UI_STATE_REF.with(|cell| *cell.borrow_mut() = Some(state.clone()));
    pack::PackState::install(&state.borrow().pack, &win);

    {
        let mut st = state.borrow_mut();
        st.apply_settings(&win);
        st.apply_player_palette(&win);
        st.update_clock(&win);
        st.sync_screen_off(&win);
    }

    wire_callbacks(&state, &win);

    // The services sent their saved state before this window listened: read it directly.
    if let Some(svc) = crate::services::state() {
        let mut st = state.borrow_mut();
        st.handle_event(
            &win,
            Event::DisplayMode(svc.settings.snapshot().display_mode),
        );
        st.handle_event(
            &win,
            crate::services::vision::settings_event(&svc.vision.snapshot()),
        );
    }
    // Show the wallpaper chosen in the web panel, if there is one.
    {
        let wallpaper = config::data_dir().join("wallpaper.jpg");
        if wallpaper.is_file() {
            state.borrow().start_wallpaper_load(&win, wallpaper, false);
        }
    }

    // 500ms tick for wall clock, countdown timers, and TouchWake inactivity sleep
    let tick_timer = slint::Timer::default();
    {
        let st = state.clone();
        let weak = win.as_weak();
        tick_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(500),
            move || {
                let Some(w) = weak.upgrade() else { return };
                let mut st = st.borrow_mut();
                st.update_clock(&w);
                st.tools_tick(&w);
                if !st.timers.is_empty() {
                    st.update_timers_ui(&w);
                }
                let now = Instant::now();
                // Full-screen modes the user is looking at keep a TouchWake screen awake.
                let pack_ui = w.global::<Pack>();
                let keep_awake = pack_ui.get_mirror_on()
                || pack_ui.get_wifi_active()
                || pack_ui.get_touch_test()
                // The listen-in badge must always be seen.
                || pack_ui.get_listen_in();
                if keep_awake && st.backlight.wake(now) {
                    st.sync_screen_off(&w);
                }
                // Battery saver: brightness range and the short screen sleep (the refresh rate stays 60 Hz).
                if st.backlight.set_plan(
                    crate::services::power_save::brightness_range(),
                    crate::services::power_save::screen_sleep_secs(),
                    now,
                ) {
                    st.sync_screen_off(&w);
                }
                if st.backlight.tick(now) {
                    st.sync_screen_off(&w);
                }
                // School Carry Mode / standby with the screen off: nothing to draw, nothing to do.
                if crate::services::power_save::render_suspended() && st.backlight.is_screen_off() {
                    return;
                }
                st.pack.borrow_mut().tick_slideshow(&w, now);
                // The PC link reports every few seconds; silence for 30 s means it is gone.
                st.slides.check_stale(&w, Local::now(), 30);
            },
        );
    }

    // Weather poller
    weather::spawn(&rt, settings_rx, win.as_weak());

    // Event bus listener
    {
        let mut rx = bus.subscribe();
        let weak = win.as_weak();
        rt.spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let weak2 = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(w) = weak2.upgrade() else { return };
                            UI_STATE_REF.with(|cell| {
                                if let Some(rc) = cell.borrow().as_ref() {
                                    rc.borrow_mut().handle_event(&w, ev);
                                }
                            });
                        });
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!("UI event bus lagged by {n} events");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    // Command bus listener (handles Command::Quit and external Command::Touched)
    {
        let mut rx = bus.subscribe_commands();
        let weak = win.as_weak();
        rt.spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(Command::Quit) => {
                        let _ = slint::invoke_from_event_loop(|| {
                            let _ = slint::quit_event_loop();
                        });
                        break;
                    }
                    Ok(Command::KnobScroll(steps)) => {
                        let weak2 = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(w) = weak2.upgrade() else { return };
                            let pack = w.global::<Pack>();
                            pack.set_knob_scroll_delta(steps);
                            pack.set_knob_scroll_seq(pack.get_knob_scroll_seq().wrapping_add(1));
                        });
                    }
                    // The knob while the alarm time editor is open (knob.rs routes it here).
                    Ok(cmd @ (Command::TimeDialTurn(_) | Command::TimeDialPress)) => {
                        let weak2 = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(w) = weak2.upgrade() else { return };
                            UI_STATE_REF.with(|cell| {
                                let Some(rc) = cell.borrow().as_ref().cloned() else {
                                    return;
                                };
                                let Ok(mut st) = rc.try_borrow_mut() else {
                                    return;
                                };
                                let out = match cmd {
                                    Command::TimeDialTurn(n) => st.tools.al_dial(&w, n),
                                    _ => st.tools.al_dial_press(&w),
                                };
                                st.finish_tools(&w, out);
                            });
                        });
                    }
                    Ok(Command::KnobWake) => {
                        let weak2 = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(w) = weak2.upgrade() else { return };
                            UI_STATE_REF.with(|cell| {
                                if let Some(rc) = cell.borrow().as_ref() {
                                    rc.borrow_mut().guard_wake(&w);
                                }
                                // School Carry Mode: the knob wakes straight into the Study Hub front page.
                                school::knob_woke(&w);
                            });
                        });
                    }
                    Ok(Command::Touched) => {
                        let weak2 = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(w) = weak2.upgrade() else { return };
                            UI_STATE_REF.with(|cell| {
                                if let Some(rc) = cell.borrow().as_ref() {
                                    let mut st = rc.borrow_mut();
                                    if st.backlight.wake(Instant::now()) {
                                        st.sync_screen_off(&w);
                                    }
                                }
                            });
                        });
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    // Both bus listeners are subscribed: ask the services to send their current state again.
    bus.send(Command::UiReady);

    // The start screen never outlasts startup::BOOT_SCREEN_MAX.
    {
        let weak = win.as_weak();
        slint::Timer::single_shot(startup::BOOT_SCREEN_MAX, move || {
            if let Some(w) = weak.upgrade() {
                startup::lift(&w, "start screen timeout");
            }
        });
    }
    // First frame: the offscreen loop logs it itself; renderers with a rendering notifier log it here.
    if !offscreen && !watch_renderer(&win, screen) {
        slint::Timer::single_shot(Duration::ZERO, || startup::mark("event loop running"));
    }
    show_and_run(&win)?;
    UI_STATE_REF.with(|cell| *cell.borrow_mut() = None);
    pack::PackState::uninstall();
    Ok(())
}

/// Set once the window has drawn its first frame with the GPU renderer.
static GPU_FRAME_DRAWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Log which renderer draws `win` and mark its first frame. Returns false for the software renderer
/// (it has no rendering notifier); the GPU renderer (FemtoVG on OpenGL / GLES) returns true and gets
/// its window size set again once the window exists (see [`resync_gpu_window_size`]).
pub(super) fn watch_renderer(win: &MainWindow, screen: (u32, u32)) -> bool {
    let mut first = true;
    let weak = win.as_weak();
    let gpu = win
        .window()
        .set_rendering_notifier(move |state, api| match state {
            slint::RenderingState::RenderingSetup => {
                let kind = match api {
                    slint::GraphicsAPI::NativeOpenGL { .. } => "GPU (FemtoVG, OpenGL)",
                    _ => "GPU",
                };
                tracing::info!("renderer: {kind}");
                if let Some(w) = weak.upgrade() {
                    resync_gpu_window_size(&w, screen);
                }
            }
            slint::RenderingState::AfterRendering if first => {
                first = false;
                GPU_FRAME_DRAWN.store(true, std::sync::atomic::Ordering::Relaxed);
                startup::mark("first frame");
            }
            _ => {}
        })
        .is_ok();
    if !gpu {
        tracing::info!("renderer: software (CPU)");
    }
    gpu
}

/// Show `win` and run the Slint event loop until it quits.
///
/// On a PC (winit) the GPU renderer only finds out that OpenGL is missing once the window opens; then
/// this program starts again, once, with `SLINT_BACKEND=winit-software`. (On the Pi the linuxkms backend
/// already falls back to software by itself when GBM/EGL fail.)
pub(super) fn show_and_run(win: &MainWindow) -> Result<()> {
    let res = win.show().and_then(|()| slint::run_event_loop());
    if let Err(err) = &res {
        restart_with_software_renderer(err);
    }
    res.context("show the window and run the Slint event loop")
}

fn restart_with_software_renderer(err: &slint::PlatformError) {
    let gpu_failed_at_start = !GPU_FRAME_DRAWN.load(std::sync::atomic::Ordering::Relaxed);
    // An explicit SLINT_BACKEND (also the one set below) is never overridden: at most one restart.
    if !cfg!(feature = "desktop")
        || !gpu_failed_at_start
        || std::env::var_os("SLINT_BACKEND").is_some()
    {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    tracing::warn!(
        "GPU renderer failed to start ({err}); starting again with the software renderer"
    );
    use std::os::unix::process::CommandExt;
    let e = std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .env("SLINT_BACKEND", "winit-software")
        .exec();
    tracing::error!("restart with the software renderer failed: {e}");
}
