//! UI side of the daily helper views: login code banner, QR drop / guest Wi-Fi card, clipboard history,
//! "on a call" sign, quick answer card, sunrise colour, listen-in badge and the PC chat panel.
//! Fills the `Pack` properties of `ui/daily.slint`. No bus here, so the real UI, the simulator, the
//! screenshots and the tests share it (the commands are sent by the callbacks wired in `mod.rs`).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::imageops::FilterType;
use slint::{
    Color, ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};

use super::{pack, ChatRow, MainWindow, Pack};

/// How long the quick answer card stays when nobody taps it.
pub const QUICK_CARD_TIME: Duration = Duration::from_secs(12);
/// How long the "+30 s" confirmation stays on the login banner.
pub const LOGIN_FLASH_TIME: Duration = Duration::from_millis(1400);
/// Clipboard entries and chat lines kept.
pub const MAX_CLIPBOARD: usize = 20;
pub const MAX_CHAT: usize = 20;
/// Lines of a quick card (the first one is shown large).
pub const MAX_CARD_LINES: usize = 5;

/// Newest QR picture request; a decoded picture of an older one is dropped.
static QR_GEN: AtomicU64 = AtomicU64::new(0);

/// Milliseconds since 1970 (the clock `LoginCode.expires_at_ms` uses).
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// First line of `text`, cut to `max` characters with an ellipsis.
pub fn one_line(text: &str, max: usize) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if line.chars().count() <= max {
        return line.to_string();
    }
    let cut: String = line.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// "482913" -> "482 913", "48291305" -> "4829 1305"; anything else is shown as it is.
pub fn format_login_code(code: &str) -> String {
    let c: Vec<char> = code.trim().chars().filter(|c| !c.is_whitespace()).collect();
    let group = match c.len() {
        6 => 3,
        8 => 4,
        _ => return c.into_iter().collect(),
    };
    let mut out = String::with_capacity(c.len() + 1);
    for (i, ch) in c.iter().enumerate() {
        if i > 0 && i % group == 0 {
            out.push(' ');
        }
        out.push(*ch);
    }
    out
}

/// Whole seconds left, rounded up ("0 s" only once it is over).
pub fn secs_left(remaining_ms: u64) -> i32 {
    remaining_ms.div_ceil(1000).min(i32::MAX as u64) as i32
}

/// "GitHub · noreply@github.com", just one of them, or a generic line.
pub fn login_service_line(service: &str, sender: &str) -> String {
    match (service.trim(), sender.trim()) {
        ("", "") => "Verification code".to_string(),
        (s, "") => s.to_string(),
        ("", f) => f.to_string(),
        (s, f) => format!("{s} · {f}"),
    }
}

/// Decode a QR PNG off the UI thread: transparent parts become white and the picture is scaled
/// (nearest neighbour, no smoothing) to `target` px so the modules stay sharp.
pub fn decode_qr(path: &str, target: u32) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    if path.is_empty() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mut img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    for p in img.pixels_mut() {
        let a = p[3] as u32;
        for c in 0..3 {
            p[c] = ((p[c] as u32 * a + 255 * (255 - a)) / 255) as u8;
        }
        p[3] = 255;
    }
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    if w.max(h) != target {
        img = image::imageops::resize(
            &img,
            target,
            (target as f32 * h as f32 / w as f32).round().max(1.0) as u32,
            FilterType::Nearest,
        );
    }
    let (w, h) = img.dimensions();
    Some(SharedPixelBuffer::clone_from_slice(img.as_raw(), w, h))
}

#[derive(Debug, Clone)]
struct ChatLine {
    text: String,
    outgoing: bool,
    time: String,
}

pub struct DailyUi {
    login_expires_ms: u64,
    login_total_ms: u64,
    login_flash_timer: slint::Timer,
    qcard_timer: slint::Timer,
    /// How long a quick card stays (shortened by the tests).
    pub qcard_time: Duration,
    chat: VecDeque<ChatLine>,
}

impl Default for DailyUi {
    fn default() -> Self {
        Self {
            login_expires_ms: 0,
            login_total_ms: 0,
            login_flash_timer: slint::Timer::default(),
            qcard_timer: slint::Timer::default(),
            qcard_time: QUICK_CARD_TIME,
            chat: VecDeque::new(),
        }
    }
}

impl DailyUi {
    // ---- login code banner ----

    /// Show (or refresh, after an extension) the login code until `expires_at_ms`.
    pub fn show_login(
        &mut self,
        w: &MainWindow,
        code: &str,
        sender: &str,
        service: &str,
        expires_at_ms: u64,
        now_ms: u64,
    ) {
        let remaining = expires_at_ms.saturating_sub(now_ms);
        if remaining == 0 {
            self.clear_login(w);
            return;
        }
        let pk = w.global::<Pack>();
        let grouped = format_login_code(code);
        let same = pk.get_login_active() && pk.get_login_code().as_str() == grouped;
        self.login_total_ms = if same {
            self.login_total_ms.max(remaining)
        } else {
            remaining
        };
        self.login_expires_ms = expires_at_ms;
        pk.set_login_code(grouped.into());
        pk.set_login_service(login_service_line(service, sender).into());
        if !same {
            pk.set_login_extended(false);
        }
        pk.set_login_active(true);
        self.tick(w, now_ms);
    }

    /// Countdown (the 500 ms UI tick): seconds left, bar fill, and removal at the end.
    pub fn tick(&mut self, w: &MainWindow, now_ms: u64) {
        let pk = w.global::<Pack>();
        if !pk.get_login_active() {
            return;
        }
        let remaining = self.login_expires_ms.saturating_sub(now_ms);
        if remaining == 0 {
            self.clear_login(w);
            return;
        }
        pk.set_login_secs(secs_left(remaining));
        pk.set_login_frac((remaining as f32 / self.login_total_ms.max(1) as f32).clamp(0.0, 1.0));
    }

    /// Simulator only: the services would send a fresh `LoginCode`; here the expiry moves by `secs`.
    pub fn extend_local(&mut self, w: &MainWindow, secs: u64, now_ms: u64) {
        self.login_expires_ms = self.login_expires_ms.max(now_ms) + secs * 1000;
        self.login_total_ms = self
            .login_total_ms
            .max(self.login_expires_ms.saturating_sub(now_ms));
        self.tick(w, now_ms);
    }

    pub fn clear_login(&mut self, w: &MainWindow) {
        self.login_flash_timer.stop();
        self.login_expires_ms = 0;
        let pk = w.global::<Pack>();
        pk.set_login_active(false);
        pk.set_login_extended(false);
        pk.set_login_code("".into());
        pk.set_login_secs(0);
        pk.set_login_frac(0.0);
    }

    /// Tap on the banner: show "+30 s" for a moment (the new expiry arrives as a fresh `LoginCode`).
    /// False when no banner is up.
    pub fn flash_extended(&mut self, w: &MainWindow) -> bool {
        let pk = w.global::<Pack>();
        if !pk.get_login_active() {
            return false;
        }
        pk.set_login_extended(true);
        let weak = w.as_weak();
        self.login_flash_timer
            .start(slint::TimerMode::SingleShot, LOGIN_FLASH_TIME, move || {
                if let Some(w) = weak.upgrade() {
                    w.global::<Pack>().set_login_extended(false);
                }
            });
        true
    }

    // ---- QR drop and guest Wi-Fi ----

    pub fn show_qr_drop(&mut self, w: &MainWindow, text: &str, png_path: &str) {
        let pk = w.global::<Pack>();
        pk.set_qr_wifi(false);
        pk.set_qr_text(text.into());
        pk.set_qr_open(true);
        start_qr_load(w, png_path);
    }

    pub fn show_guest_wifi(&mut self, w: &MainWindow, ssid: &str, password: &str, png_path: &str) {
        let pk = w.global::<Pack>();
        pk.set_qr_wifi(true);
        pk.set_qr_ssid(ssid.into());
        pk.set_qr_password(password.into());
        pk.set_qr_open(true);
        start_qr_load(w, png_path);
    }

    pub fn close_qr(&mut self, w: &MainWindow) {
        QR_GEN.fetch_add(1, Ordering::SeqCst);
        let pk = w.global::<Pack>();
        pk.set_qr_open(false);
        pk.set_qr_loading(false);
        pk.set_qr_has_image(false);
    }

    // ---- clipboard history ----

    pub fn apply_clipboard(&mut self, w: &MainWindow, entries: &[String]) {
        let items: Vec<SharedString> = entries
            .iter()
            .take(MAX_CLIPBOARD)
            .map(|e| SharedString::from(e.as_str()))
            .collect();
        w.global::<Pack>()
            .set_clip_items(ModelRc::new(VecModel::from(items)));
    }

    // ---- call sign ----

    pub fn set_in_call(&mut self, w: &MainWindow, on: bool) {
        let pk = w.global::<Pack>();
        if on {
            // The sign sits over the home slide (where the mini player bar is); the carousel is locked meanwhile.
            pk.set_slide(0);
        }
        pk.set_in_call(on);
    }

    // ---- quick card ----

    pub fn show_quick_card(&mut self, w: &MainWindow, title: &str, lines: &[String]) {
        let pk = w.global::<Pack>();
        let lines: Vec<SharedString> = lines
            .iter()
            .filter(|l| !l.trim().is_empty())
            .take(MAX_CARD_LINES)
            .map(|l| SharedString::from(l.as_str()))
            .collect();
        pk.set_qcard_title(title.into());
        pk.set_qcard_lines(ModelRc::new(VecModel::from(lines)));
        pk.set_qcard_open(true);
        let weak = w.as_weak();
        self.qcard_timer
            .start(slint::TimerMode::SingleShot, self.qcard_time, move || {
                if let Some(w) = weak.upgrade() {
                    w.global::<Pack>().set_qcard_open(false);
                }
            });
    }

    pub fn close_quick_card(&mut self, w: &MainWindow) {
        self.qcard_timer.stop();
        w.global::<Pack>().set_qcard_open(false);
    }

    // ---- sunrise, listen-in, chat ----

    /// Warm colour and brightness of the sunrise gradient (the progress itself goes through
    /// `Event::SunriseProgress`, shared with the backlight).
    pub fn apply_sunrise(&mut self, w: &MainWindow, brightness: f32, rgb: [u8; 3]) {
        let pk = w.global::<Pack>();
        pk.set_sunrise_color(Color::from_rgb_u8(rgb[0], rgb[1], rgb[2]));
        pk.set_sunrise_brightness(brightness.clamp(0.0, 1.0));
    }

    pub fn set_listen_in(&mut self, w: &MainWindow, on: bool) {
        w.global::<Pack>().set_listen_in(on);
    }

    /// A chat line, newest first, at most `MAX_CHAT`.
    pub fn add_chat(&mut self, w: &MainWindow, text: &str, outgoing: bool, time: &str) {
        self.chat.push_front(ChatLine {
            text: text.to_string(),
            outgoing,
            time: time.to_string(),
        });
        self.chat.truncate(MAX_CHAT);
        let rows: Vec<ChatRow> = self
            .chat
            .iter()
            .map(|c| ChatRow {
                text: c.text.as_str().into(),
                outgoing: c.outgoing,
                time: c.time.as_str().into(),
            })
            .collect();
        w.global::<Pack>()
            .set_chat(ModelRc::new(VecModel::from(rows)));
    }
}

/// Decode the QR picture on a worker thread; `qr_loaded` shows it. "" = no picture (text only).
fn start_qr_load(w: &MainWindow, png_path: &str) {
    let gen_id = QR_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let pk = w.global::<Pack>();
    pk.set_qr_has_image(false);
    if png_path.is_empty() {
        pk.set_qr_loading(false);
        return;
    }
    pk.set_qr_loading(true);
    let path = png_path.to_string();
    let target = pack::px(272);
    let weak = w.as_weak();
    std::thread::spawn(move || {
        let buf = decode_qr(&path, target);
        if buf.is_none() {
            tracing::warn!("QR picture {path} could not be loaded");
        }
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(win) = weak.upgrade() {
                qr_loaded(&win, gen_id, buf);
            }
        });
    });
}

/// A decoded QR picture arrived (dropped when a newer request or a close came first).
pub fn qr_loaded(w: &MainWindow, gen_id: u64, buf: Option<SharedPixelBuffer<Rgba8Pixel>>) {
    if gen_id != QR_GEN.load(Ordering::SeqCst) {
        return;
    }
    let pk = w.global::<Pack>();
    pk.set_qr_loading(false);
    match buf {
        Some(buf) => {
            pk.set_qr_image(Image::from_rgba8(buf));
            pk.set_qr_has_image(true);
        }
        None => pk.set_qr_has_image(false),
    }
}

/// Current request number (the tests pass it to `qr_loaded`).
#[cfg(test)]
pub fn qr_generation() -> u64 {
    QR_GEN.load(Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_codes_are_grouped() {
        assert_eq!(format_login_code("482913"), "482 913");
        assert_eq!(format_login_code(" 482 913 "), "482 913");
        assert_eq!(format_login_code("48291305"), "4829 1305");
        assert_eq!(format_login_code("4829"), "4829");
        assert_eq!(format_login_code("A1B2C3D"), "A1B2C3D");
    }

    #[test]
    fn countdown_rounds_up() {
        assert_eq!(secs_left(0), 0);
        assert_eq!(secs_left(1), 1);
        assert_eq!(secs_left(999), 1);
        assert_eq!(secs_left(1000), 1);
        assert_eq!(secs_left(1001), 2);
        assert_eq!(secs_left(30_000), 30);
    }

    #[test]
    fn service_line_variants() {
        assert_eq!(
            login_service_line("GitHub", "noreply@github.com"),
            "GitHub · noreply@github.com"
        );
        assert_eq!(login_service_line("GitHub", ""), "GitHub");
        assert_eq!(login_service_line("", "a@b.c"), "a@b.c");
        assert_eq!(login_service_line("", ""), "Verification code");
    }

    #[test]
    fn qr_png_is_flattened_and_scaled_without_smoothing() {
        let dir = std::env::temp_dir().join(format!("dexa-qr-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("q.png");
        // 2x2 modules: black / transparent on the diagonal.
        let mut src = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 0]));
        src.put_pixel(0, 0, image::Rgba([0, 0, 0, 255]));
        src.put_pixel(1, 1, image::Rgba([0, 0, 0, 255]));
        src.save(&path).unwrap();
        let buf = decode_qr(path.to_str().unwrap(), 10).expect("decodes");
        assert_eq!((buf.width(), buf.height()), (10, 10));
        let px = buf.as_slice();
        assert_eq!(
            px[0],
            Rgba8Pixel {
                r: 0,
                g: 0,
                b: 0,
                a: 255
            }
        );
        assert_eq!(
            px[9],
            Rgba8Pixel {
                r: 255,
                g: 255,
                b: 255,
                a: 255
            },
            "transparent becomes white"
        );
        // Only pure black and white: no in-between greys from smoothing.
        assert!(px
            .iter()
            .all(|p| (p.r == 0 || p.r == 255) && p.r == p.g && p.g == p.b));
        assert!(decode_qr("/nonexistent/q.png", 10).is_none());
        assert!(decode_qr("", 10).is_none());
    }
}
