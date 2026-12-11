//! Interactive UI simulator with demo data: no audio, microphone or network.
//!
//! `run_simulator` builds the window and the demo state, then each file wires one area of callbacks.

mod apply;
mod knob;
mod pack_callbacks;
mod player;
mod recipe;
mod settings;
mod state;
mod tick;
mod views;

use super::*;

use self::state::{demo_tracks, SimState};

/// Interactive standalone UI simulator with zero APIs, mic, or network dependencies.
pub fn run_simulator() -> Result<()> {
    // Same screen rules as the device: HOMEPOD_SCREEN=WxH (default 1280x720).
    let screen = pack::screen_size(None);
    let sim_scale = pack::prepare_display_env(screen);
    // Software renderer unless HOMEPOD_GPU=1 (see run::desktop_backend).
    run::prepare_desktop_renderer();

    let tracks = demo_tracks()?;

    let win = MainWindow::new().context("create MainWindow for simulator")?;
    // The window is exactly the device screen: same pixels, same aspect ratio, not resizable.
    let (fixed_w, fixed_h) = pack::logical_window_size(screen, sim_scale);
    win.set_fixed_w(fixed_w);
    win.set_fixed_h(fixed_h);
    reset_window_defaults(&win);
    win.set_simulator_mode(true);
    win.set_has_track(true);
    win.set_player_expanded(false);
    size_desktop_window(&win, screen);

    // 24-feature pack with fake data: every card, face and overlay can be opened.
    let pack_state = pack::PackState::new(screen);
    pack::PackState::install(&pack_state, &win);
    {
        let mut ps = pack_state.borrow_mut();
        ps.idle_after = Duration::from_secs(10); // short idle so the photo frame is easy to try
        ps.set_photos(&win, demo_photo_paths());
    }
    apply_demo_home_data(&win);
    // Top-level slides: demo data and simulator stand-ins (kept alive for the whole run).
    let _sim_slides = slides::wire_simulator(&win);

    let dish_bytes = synthetic_dish_photo_bytes();
    let dish_buf = decode_recipe_photo(&dish_bytes).context("decode sim dish photo")?;
    let dish_img = Image::from_rgba8_premultiplied(dish_buf);

    let sim = Rc::new(RefCell::new(SimState::new(tracks)));
    {
        let s = sim.borrow();
        let (t, a, d) = format_clock(Local::now(), s.use_24h);
        win.set_clock_time(t.into());
        win.set_clock_ampm(a.into());
        win.set_clock_date(d.into());
        apply::apply_track(&win, &s);
    }

    let sim_daily = Rc::new(RefCell::new(daily::DailyUi::default()));
    player::wire_player(&win, &sim);
    settings::wire_settings(&win, &sim);
    views::wire_view_switcher(&win, &sim, &dish_img, &pack_state, &sim_daily);
    pack_callbacks::wire_pack_basics(&win, &sim, &pack_state);
    pack_callbacks::wire_meeting_callbacks(&win, &sim, &pack_state);
    pack_callbacks::wire_study_callbacks(&win);
    pack_callbacks::wire_daily_callbacks(&win, &sim, &sim_daily);
    recipe::wire_photo_actions(&win, &sim);
    recipe::wire_recipe(&win, &sim, &dish_img);
    recipe::wire_ringing(&win, &sim);
    let _sim_timer = tick::start_tick(&win, &sim, &pack_state);
    knob::wire_knob(&win, &sim);
    tools::wire(&win, tools_demo::demo_runner(&win));
    school::wire(&win, tools_demo::school_sender());
    tools_demo::school_start(&win);
    run::watch_renderer(&win, screen);
    run::show_and_run(&win).context("run simulator")?;
    pack::PackState::uninstall();
    Ok(())
}
