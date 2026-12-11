//! Demo data for the simulator and the screenshots: feed, sheets and markets.

use chrono::TimeZone;
use chrono::{DateTime, Local};
use slint::{Rgba8Pixel, SharedPixelBuffer};

use crate::services::slides::{CheatsheetInfo, CheatsheetView, FeedItem, MarketSnapshot, QuoteRow};
use crate::ui::MainWindow;

use super::deck::apply_deck;
use super::markets::apply_markets;
use super::sheets::{apply_notes, apply_sheet_view, apply_sheets};
use super::state::SlidesUi;

pub(super) fn demo_now() -> DateTime<Local> {
    Local
        .with_ymd_and_hms(2026, 12, 7, 9, 42, 0)
        .single()
        .unwrap_or_else(Local::now)
}

pub fn demo_feed(now: DateTime<Local>) -> Vec<FeedItem> {
    let item = |id: u64, kind: &str, title: &str, text: &str, mins: i64| FeedItem {
        id,
        kind: kind.into(),
        title: title.into(),
        text: text.into(),
        at: now - chrono::Duration::minutes(mins),
    };
    vec![
        item(
            9,
            "urgent",
            "Power outage",
            "Running on the power bank: 78 % left, about 3 h 40 min.",
            2,
        ),
        item(
            8,
            "reminder",
            "Reminder",
            "Call the dentist to move Thursday's appointment.",
            14,
        ),
        item(
            7,
            "matrix",
            "Jana in #home",
            "Leaving work now, should be home around six. Need anything from the shop?",
            38,
        ),
        item(
            6,
            "package",
            "Raspberry Pi 5",
            "Out for Delivery Today · DHL",
            75,
        ),
        item(
            5,
            "pc",
            "Build finished",
            "cargo build --release finished in 4m 12s",
            130,
        ),
        item(4, "price", "NVDA", "up 5.4% today at 181.50 USD", 60 * 20),
        item(3, "call", "Missed call", "Mum, 2 rings at 18:12", 60 * 26),
        item(
            2,
            "watchdog",
            "NAS back online",
            "nas.local answered again after 6 minutes.",
            60 * 50,
        ),
    ]
}

pub fn demo_sheets() -> Vec<CheatsheetInfo> {
    let s = |name: &str, title: &str, kind: &str| CheatsheetInfo {
        name: name.into(),
        title: title.into(),
        kind: kind.into(),
        size: 0,
    };
    vec![
        s("desktop-mode-keys.md", "Desktop Mode keys", "markdown"),
        s("pi5-gpio-pinout.md", "Pi 5 GPIO pinout", "markdown"),
        s("soldering-temps.md", "Soldering temps", "markdown"),
        s("breadboard-wiring.png", "breadboard wiring", "image"),
    ]
}

pub fn demo_sheet_view(name: &str) -> CheatsheetView {
    let text = match name {
        "desktop-mode-keys.md" => include_str!("../../../assets/cheatsheets/desktop-mode-keys.md"),
        _ => include_str!("../../../assets/cheatsheets/pi5-gpio-pinout.md"),
    };
    let blocks = crate::services::slides::parse_markdown(text);
    let title = blocks.first().map(|b| b.text.clone()).unwrap_or_default();
    CheatsheetView {
        name: name.into(),
        title,
        kind: "markdown".into(),
        blocks,
        ..Default::default()
    }
}

/// A synthetic "photo" of a breadboard for the image viewer screenshot.
pub fn demo_sheet_image() -> SharedPixelBuffer<Rgba8Pixel> {
    let (w, h) = (900u32, 600u32);
    let mut img = image::RgbaImage::from_pixel(w, h, image::Rgba([236, 232, 220, 255]));
    for y in 0..h {
        for x in 0..w {
            let hole = (x % 30 < 8) && (y % 30 < 8) && y > 80 && y < 520 && x > 40 && x < 860;
            let rail = (y > 40 && y < 52) || (y > 548 && y < 560);
            let wire_a = (x as i32 - 300).abs() < 4 && y > 120 && y < 400;
            let wire_b = (y as i32 - 240).abs() < 4 && x > 300 && x < 700;
            let p = img.get_pixel_mut(x, y);
            if wire_a {
                *p = image::Rgba([200, 60, 50, 255]);
            } else if wire_b {
                *p = image::Rgba([50, 110, 200, 255]);
            } else if rail {
                *p = if y < 300 {
                    image::Rgba([210, 80, 70, 255])
                } else {
                    image::Rgba([60, 90, 190, 255])
                };
            } else if hole {
                *p = image::Rgba([150, 145, 135, 255]);
            }
        }
    }
    SharedPixelBuffer::clone_from_slice(img.as_raw(), w, h)
}

pub fn demo_markets(now: DateTime<Local>) -> MarketSnapshot {
    let wave = |base: f64, amp: f64, drift: f64| -> Vec<f32> {
        (0..32)
            .map(|i| (base + amp * ((i as f64) * 0.55).sin() + drift * i as f64 / 31.0) as f32)
            .collect()
    };
    let at = now.timestamp() - 3 * 60;
    let q =
        |symbol: &str, name: &str, price: f64, change: f64, cur: &str, spark: Vec<f32>| QuoteRow {
            symbol: symbol.into(),
            name: name.into(),
            price,
            change_pct: change,
            currency: cur.into(),
            spark,
            at,
        };
    MarketSnapshot {
        fx: vec![
            q(
                "EUR/USD",
                "EUR in USD",
                1.0612,
                0.21,
                "USD",
                wave(1.055, 0.003, 0.006),
            ),
            q(
                "EUR/CZK",
                "EUR in CZK",
                25.031,
                -0.18,
                "CZK",
                wave(25.1, 0.04, -0.07),
            ),
        ],
        stocks: vec![
            q(
                "NVDA",
                "NVIDIA Corporation",
                181.5,
                3.12,
                "USD",
                wave(176.0, 1.2, 5.5),
            ),
            q(
                "AAPL",
                "Apple Inc.",
                231.84,
                -0.64,
                "USD",
                wave(233.0, 0.8, -1.5),
            ),
            q(
                "GOOGL",
                "Alphabet Inc.",
                176.27,
                1.08,
                "USD",
                wave(174.4, 0.6, 1.9),
            ),
            q(
                "MSFT",
                "Microsoft Corporation",
                448.9,
                0.0,
                "USD",
                wave(448.9, 0.9, 0.0),
            ),
            q(
                "AMZN",
                "Amazon.com, Inc.",
                207.12,
                -1.37,
                "USD",
                wave(210.0, 1.1, -2.9),
            ),
            q(
                "BTC-USD",
                "Bitcoin USD",
                68412.0,
                2.46,
                "USD",
                wave(66800.0, 400.0, 1600.0),
            ),
        ],
        updated: at,
        stale: false,
    }
}

/// Fill every slide with realistic demo content (simulator and screenshots).
pub fn apply_demo(w: &MainWindow, ui: &mut SlidesUi) {
    let now = demo_now();
    ui.on_telemetry(
        w,
        Some(64.0),
        Some(61.0),
        12_700,
        32_768,
        6_350,
        16_384,
        true,
        now,
    );
    ui.jobs.clear();
    for (cmd, code, ms, mins) in [
        ("rsync -a ~/Photos nas:/backup/photos", 0, 412_000u64, 95i64),
        ("pytest -q tests/", 1, 48_200, 52),
        ("docker compose pull && docker compose up -d", 0, 96_400, 31),
        ("cargo build --release -p homepod", 0, 252_000, 6),
    ] {
        ui.on_job_done(w, cmd, code, ms, now - chrono::Duration::minutes(mins));
    }
    apply_notes(w, &demo_feed(now), now);
    apply_sheets(w, &demo_sheets());
    apply_sheet_view(w, &demo_sheet_view("pi5-gpio-pinout.md"));
    ui.open_sheet = "pi5-gpio-pinout.md".into();
    apply_deck(w, &crate::services::slides::default_deck());
    apply_markets(w, &demo_markets(now), now);
}
