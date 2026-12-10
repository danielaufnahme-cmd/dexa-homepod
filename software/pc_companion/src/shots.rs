//! `dexa-companion --render-screenshots <dir>`: draw the window offscreen (software renderer, no
//! display server, no engine, no network) into `<dir>/<tab>-<WxH>.png`, once per tab and size.

use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::Context;
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, PlatformError, WindowAdapter};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::app::{AppWindow, ChatLine};

const SIZES: [(u32, u32); 2] = [(880, 620), (480, 480)];
const TABS: [&str; 4] = ["status", "chat", "drop", "settings"];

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

fn render_png(window: &MinimalSoftwareWindow, path: &Path) -> anyhow::Result<()> {
    let size = window.size();
    let (w, h) = (size.width as usize, size.height as usize);
    let mut buf = vec![PremultipliedRgbaColor::default(); w * h];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut buf, w);
    });
    let mut rgba = Vec::with_capacity(w * h * 4);
    for p in buf {
        let a = u32::from(p.alpha).max(1);
        let un = |c: u8| ((u32::from(c) * 255 + a / 2) / a).min(255) as u8;
        rgba.extend_from_slice(&[un(p.red), un(p.green), un(p.blue), 255]);
    }
    image::save_buffer(
        path,
        &rgba,
        w as u32,
        h as u32,
        image::ExtendedColorType::Rgba8,
    )
    .with_context(|| format!("save {}", path.display()))
}

/// Fill the window with fake but realistic data (nothing is read from the real config).
fn demo(ui: &AppWindow) {
    ui.set_connected(true);
    ui.set_link_label("LAN".into());
    ui.set_link_detail("http://192.168.1.50:8080".into());
    ui.set_battery_text("82% (charging)".into());
    ui.set_playing_text("Midnight City - M83".into());
    ui.set_knob_text("knob: volume 40".into());
    let chat = vec![
        ChatLine { mine: true, text: "What is on my calendar tomorrow?".into() },
        ChatLine {
            mine: false,
            text: "Tomorrow you have a dentist appointment at 9:30 and a project meeting at 14:00 in room B12.".into(),
        },
        ChatLine { mine: true, text: "Remind me to buy milk".into() },
    ];
    ui.set_chat(ModelRc::new(VecModel::from(chat)));
    let log: Vec<slint::SharedString> = [
        "12:04 connected over LAN",
        "12:03 clipboard synced (3 entries)",
        "12:01 notify: cargo build finished (exit 0, 41 s)",
        "11:58 macro 'lock screen' ran",
    ]
    .iter()
    .map(|s| (*s).into())
    .collect();
    ui.set_log(ModelRc::new(VecModel::from(log)));
    ui.set_token_set(true);
    ui.set_config_path("/home/user/.config/dexa-companion/config.toml".into());
    ui.set_lan_url("http://dexa.local:8080".into());
    ui.set_usb_url("http://10.55.0.1:8080".into());
    ui.set_inbox("/home/user/Notes/voice".into());
    ui.set_clipboard_sync(true);
    ui.set_screenshot_enabled(false);
}

pub fn run(out_dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(out_dir).with_context(|| format!("create {}", out_dir.display()))?;
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(OffscreenPlatform {
        window: window.clone(),
        start: Instant::now(),
    }))
    .map_err(|e| anyhow::anyhow!("set platform: {e}"))?;
    let ui = AppWindow::new()?;
    demo(&ui);
    ui.show()?;
    for (w, h) in SIZES {
        window.set_size(slint::PhysicalSize::new(w, h));
        for (i, name) in TABS.iter().enumerate() {
            ui.set_tab(i as i32);
            // Let the 150-250 ms tab animations finish before drawing.
            std::thread::sleep(Duration::from_millis(350));
            slint::platform::update_timers_and_animations();
            let path = out_dir.join(format!("{name}-{w}x{h}.png"));
            render_png(&window, &path)?;
            println!("{}", path.display());
        }
    }
    Ok(())
}
