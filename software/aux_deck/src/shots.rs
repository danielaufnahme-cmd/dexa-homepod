//! `--render-screenshots <dir>`: draws every page with the software renderer, no window, no input.

use crate::app;
use crate::config::Config;
use crate::ctl::Controller;
use crate::layout;
use crate::repeat::RepeatTiming;
use crate::sink::NullSink;
use crate::sticky::Mod;
use crate::sysinfo::{PcTelemetry, PiStats, Workspaces};
use crate::unicode::Method;
use crate::{MainWindow, Theme};
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, Model, PhysicalSize, PlatformError};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

struct OffscreenPlatform {
    window: Rc<MinimalSoftwareWindow>,
    start: Instant,
}

impl Platform for OffscreenPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
}

fn render_png(window: &MinimalSoftwareWindow, path: &Path) -> Result<(), String> {
    let size = window.size();
    let (w, h) = (size.width as usize, size.height as usize);
    let mut buf = vec![PremultipliedRgbaColor::default(); w * h];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut buf, w);
    });
    let mut rgba = Vec::with_capacity(w * h * 4);
    for p in buf {
        let a = p.alpha.max(1) as u32;
        let un = |c: u8| ((c as u32 * 255 + a / 2) / a).min(255) as u8;
        rgba.extend_from_slice(&[un(p.red), un(p.green), un(p.blue), 255]);
    }
    image::save_buffer(
        path,
        &rgba,
        w as u32,
        h as u32,
        image::ExtendedColorType::Rgba8,
    )
    .map_err(|e| format!("{}: {e}", path.display()))
}

/// Let animations run to their end.
fn settle() {
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(10));
        slint::platform::update_timers_and_animations();
    }
}

pub fn render_screenshots(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    window.set_size(PhysicalSize::new(1280, 720));
    slint::platform::set_platform(Box::new(OffscreenPlatform {
        window: window.clone(),
        start: Instant::now(),
    }))
    .map_err(|e| e.to_string())?;
    let ui = MainWindow::new().map_err(|e| e.to_string())?;
    ui.show().map_err(|e| e.to_string())?;

    let cfg = Config::defaults("/home/user");
    let mut ctl = Controller::new(
        Box::new(NullSink),
        Box::new(|_| Ok(())),
        RepeatTiming::default(),
        Method::Uinput,
        vec![],
    );
    ctl.sticky.tap(Mod::Shift, 0);
    ctl.sticky.tap(Mod::Ctrl, 0);
    ctl.sticky.tap(Mod::Ctrl, 100);
    let defs = layout::keyboard();
    let models = app::init_models(&ui, &defs, &ctl, &cfg);
    ui.set_input_ok(true);

    // demo data for the data pages
    app::set_pi_stats(
        &ui,
        &PiStats {
            temp_c: Some(58.4),
            load1: Some(1.12),
            ram: Some((402 * 1024, 948 * 1024)),
        },
    );
    app::set_pc(
        &ui,
        "linked",
        true,
        &PcTelemetry {
            cpu_temp: Some(64.0),
            gpu_temp: Some(71.0),
            build: Some("cargo build ok".into()),
        },
    );
    app::set_mix_demo_rows(
        &ui,
        vec![
            ("Firefox".into(), 0.72, false),
            ("Spotify".into(), 0.45, false),
            ("mpv".into(), 0.9, true),
            ("Discord".into(), 0.3, false),
        ],
    );
    ui.set_brightness(0.7);
    ui.set_tint(0.6);
    app::set_clip_rows(
        &ui,
        (0..20)
            .map(|i| {
                format!(
                    "{}  cargo test -p aux_deck -- --nocapture sample entry number {i}",
                    i + 1
                )
            })
            .collect(),
    );

    let shot = |name: &str| -> Result<(), String> {
        settle();
        render_png(&window, &dir.join(name))
    };
    ui.set_page(0);
    shot("01_keyboard.png")?;
    ui.set_pad_mode(true);
    shot("02_keyboard_faded.png")?;
    ui.set_pad_mode(false);
    ui.set_sym_open(true);
    shot("03_symbols.png")?;
    ui.set_sym_open(false);
    ui.set_page(1);
    shot("04_deck.png")?;
    // "Git push" (a confirm tile) waiting for its second tap
    for (n, v) in app::deck_views(&cfg.tiles, Some(2)).into_iter().enumerate() {
        models.deck.set_row_data(n, v);
    }
    shot("04b_deck_confirm.png")?;
    for (n, v) in app::deck_views(&cfg.tiles, None).into_iter().enumerate() {
        models.deck.set_row_data(n, v);
    }
    ui.set_page(2);
    shot("05_workspaces_no_data.png")?;
    app::set_workspaces(
        &ui,
        Some(&Workspaces {
            active: 3,
            windows: [2, 0, 1, 0, 1, 0, 0, 0, 4],
        }),
    );
    shot("05_workspaces.png")?;
    ui.set_page(3);
    shot("06_temps.png")?;
    ui.set_page(4);
    shot("07_mixer.png")?;
    ui.set_page(5);
    shot("08_clipboard.png")?;
    ui.set_page(0);
    ui.set_input_ok(false);
    shot("09_keyboard_no_input.png")?;
    ui.set_page(2);
    shot("10_workspaces_no_input.png")?;
    ui.set_input_ok(true);
    ui.global::<Theme>().set_night_mode(true);
    ui.set_page(0);
    shot("11_night_keyboard.png")?;
    ui.set_page(1);
    shot("12_night_deck.png")?;
    ui.global::<Theme>().set_night_mode(false);
    Ok(())
}
