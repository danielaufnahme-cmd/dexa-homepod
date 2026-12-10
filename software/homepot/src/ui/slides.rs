//! UI side of the top-level slides: fills the `Pack` slide properties from bus events and keeps the
//! small UI-only state (finished PC jobs, the load history, the ticker being typed).
//! No bus or tokio here, so the real UI, the simulator, the screenshots and the tests share it.

use std::collections::VecDeque;
use std::path::Path;

use chrono::{DateTime, Datelike, Local, TimeZone};
use image::imageops::FilterType;
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};

use crate::services::slides::{
    normalize_ticker, CheatsheetInfo, CheatsheetView, DeckTile, FeedItem, MarketSnapshot, MdBlock,
    MdKind, QuoteRow, TileAction,
};

use super::{DeckTileRow, MainWindow, MdRow, NoteRow, Pack, PcJobRow, QuoteRowUi, SheetRow};

/// Slide indices (see `Pack.slide`).
pub const SLIDE_HOME: i32 = 0;
pub const SLIDE_NOTIFICATIONS: i32 = 1;
pub const SLIDE_WEATHER: i32 = 2;
pub const SLIDE_PC: i32 = 3;
pub const SLIDE_DECK: i32 = 4;
/// The Tools / Info launcher; cheat sheets and markets are tools opened from it.
pub const SLIDE_TOOLS: i32 = 5;

/// Finished PC jobs kept for the PC slide.
pub const MAX_JOBS: usize = 12;
/// Longest side of a cheat-sheet picture in memory.
const SHEET_IMAGE_MAX: u32 = 1800;

#[derive(Debug, Default)]
pub struct SlidesUi {
    jobs: VecDeque<PcJobRow>,
    last_seen: Option<DateTime<Local>>,
    online: bool,
    draft: String,
    /// The sheet the viewer shows (so a list refresh can tell whether it is gone).
    pub open_sheet: String,
    pub sheet_gen: u64,
}

/// "850 ms", "42 s", "4m 12s", "1h 03m".
pub fn format_job_duration(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0 => format!("{ms} ms"),
        1..=59 => format!("{s} s"),
        60..=3599 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, (s % 3600) / 60),
    }
}

/// "14:02" today, "Yesterday", "Mon" within a week, else "Dec 3".
pub fn format_when(at: DateTime<Local>, now: DateTime<Local>) -> String {
    let days = (now.date_naive() - at.date_naive()).num_days();
    match days {
        ..=0 => at.format("%H:%M").to_string(),
        1 => format!("Yesterday {}", at.format("%H:%M")),
        2..=6 => at.format("%a %H:%M").to_string(),
        _ if at.year() == now.year() => at.format("%b %-d").to_string(),
        _ => at.format("%b %-d, %Y").to_string(),
    }
}

/// Path commands of a sparkline in a 100x30 viewbox (2 units of margin). Flat data = a middle line.
pub fn spark_path(values: &[f32]) -> String {
    let v: Vec<f32> = values.iter().copied().filter(|x| x.is_finite()).collect();
    if v.len() < 2 {
        return String::new();
    }
    let (lo, hi) = v
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &x| (lo.min(x), hi.max(x)));
    let span = hi - lo;
    let step = 100.0 / (v.len() - 1) as f32;
    let mut out = String::new();
    for (i, x) in v.iter().enumerate() {
        let y = if span <= f32::EPSILON * hi.abs().max(1.0) {
            15.0
        } else {
            28.0 - (x - lo) / span * 26.0
        };
        out.push_str(if i == 0 { "M " } else { " L " });
        out.push_str(&format!("{:.1} {:.1}", i as f32 * step, y));
    }
    out
}

/// Digits with thousands separators: 68412.3 -> "68,412".
fn group(int_part: u64) -> String {
    let s = int_part.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Price text: big numbers without cents ("68,412"), normal ones with two decimals ("181.50"),
/// small ones and FX rates with four ("1.0612").
pub fn format_price(p: f64, fx: bool) -> String {
    if !p.is_finite() {
        return "--".into();
    }
    let decimals = if fx || p < 1.0 {
        4
    } else if p >= 10_000.0 {
        0
    } else {
        2
    };
    let text = format!("{:.*}", decimals, p.abs());
    let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
    let int = group(int.parse().unwrap_or(0));
    let sign = if p < 0.0 { "-" } else { "" };
    if frac.is_empty() {
        format!("{sign}{int}")
    } else {
        format!("{sign}{int}.{frac}")
    }
}

/// "+1.24%", "-0.53%", "0.00%".
pub fn format_change(pct: f64) -> String {
    if pct.abs() < 0.005 {
        "0.00%".into()
    } else {
        format!("{:+.2}%", pct)
    }
}

/// `#rrggbb` -> colour (fallback: the accent).
pub fn hex_color(s: &str) -> slint::Color {
    let h = s.trim().trim_start_matches('#');
    if h.len() == 6 {
        if let Ok(v) = u32::from_str_radix(h, 16) {
            return slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8);
        }
    }
    slint::Color::from_rgb_u8(0xd9, 0x9b, 0x5e)
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

impl SlidesUi {
    /// `Event::PcTelemetry`.
    #[allow(clippy::too_many_arguments)]
    pub fn on_telemetry(
        &mut self,
        w: &MainWindow,
        cpu: Option<f32>,
        gpu: Option<f32>,
        ram_used_mb: u64,
        ram_total_mb: u64,
        vram_used_mb: u64,
        vram_total_mb: u64,
        online: bool,
        now: DateTime<Local>,
    ) {
        let pack = w.global::<Pack>();
        if online {
            self.last_seen = Some(now);
            pack.set_pc_cpu_temp(cpu.unwrap_or(-1.0));
            pack.set_pc_gpu_temp(gpu.unwrap_or(-1.0));
            let frac = if ram_total_mb > 0 {
                ram_used_mb as f32 / ram_total_mb as f32
            } else {
                0.0
            };
            pack.set_pc_ram_frac(frac.clamp(0.0, 1.0));
            pack.set_pc_ram_text(if ram_total_mb > 0 {
                format!(
                    "{:.1} / {:.0} GB",
                    ram_used_mb as f64 / 1024.0,
                    ram_total_mb as f64 / 1024.0
                )
                .into()
            } else {
                "".into()
            });
            let vfrac = if vram_total_mb > 0 {
                vram_used_mb as f32 / vram_total_mb as f32
            } else {
                0.0
            };
            pack.set_pc_vram_frac(vfrac.clamp(0.0, 1.0));
            pack.set_pc_vram_text(if vram_total_mb > 0 {
                format!(
                    "{:.1} / {:.0} GB",
                    vram_used_mb as f64 / 1024.0,
                    vram_total_mb as f64 / 1024.0
                )
                .into()
            } else {
                "".into()
            });
        }
        self.online = online;
        pack.set_pc_online(online);
        pack.set_pc_seen(self.seen_text(now).into());
    }

    /// No telemetry for a while: treat the PC as offline (the link may have died silently).
    pub fn check_stale(&mut self, w: &MainWindow, now: DateTime<Local>, after_s: i64) {
        if self.online
            && self
                .last_seen
                .is_some_and(|t| (now - t).num_seconds() > after_s)
        {
            self.on_telemetry(w, None, None, 0, 0, 0, 0, false, now);
        }
    }

    fn seen_text(&self, now: DateTime<Local>) -> String {
        match self.last_seen {
            Some(t) => format!("Last seen {}", format_when(t, now)),
            None => String::new(),
        }
    }

    /// `Event::PcJobDone`: newest first, at most `MAX_JOBS`.
    pub fn on_job_done(
        &mut self,
        w: &MainWindow,
        command: &str,
        exit_code: i32,
        duration_ms: u64,
        now: DateTime<Local>,
    ) {
        let command = command.split_whitespace().collect::<Vec<_>>().join(" ");
        self.jobs.push_front(PcJobRow {
            command: if command.is_empty() {
                "(command)".into()
            } else {
                command.into()
            },
            ok: exit_code == 0,
            code: exit_code,
            duration: format_job_duration(duration_ms).into(),
            time: now.format("%H:%M").to_string().into(),
        });
        self.jobs.truncate(MAX_JOBS);
        w.global::<Pack>()
            .set_pc_jobs(model(self.jobs.iter().cloned().collect()));
    }

    /// Mini keyboard on the markets slide: a character, "back" or "clear".
    pub fn ticker_key(&mut self, w: &MainWindow, key: &str) {
        match key {
            "back" => {
                self.draft.pop();
            }
            "clear" => self.draft.clear(),
            k => {
                for c in k.chars() {
                    let c = c.to_ascii_uppercase();
                    if self.draft.len() < 12
                        && (c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '^' | '='))
                    {
                        self.draft.push(c);
                    }
                }
            }
        }
        w.global::<Pack>()
            .set_ticker_draft(self.draft.clone().into());
    }

    /// The typed ticker if it is valid (the field is cleared either way).
    pub fn take_draft(&mut self, w: &MainWindow) -> Option<String> {
        let t = normalize_ticker(&self.draft);
        self.draft.clear();
        w.global::<Pack>().set_ticker_draft("".into());
        t
    }
}

// ---------------------------------------------------------------------------------------------
// Notifications, cheat sheets, deck, markets
// ---------------------------------------------------------------------------------------------

pub fn apply_notes(w: &MainWindow, items: &[FeedItem], now: DateTime<Local>) {
    let rows: Vec<NoteRow> = items
        .iter()
        .map(|n| NoteRow {
            id: n.id.min(i32::MAX as u64) as i32,
            kind: n.kind.clone().into(),
            title: n.title.clone().into(),
            body: n.text.clone().into(),
            time: format_when(n.at, now).into(),
        })
        .collect();
    w.global::<Pack>().set_notes(model(rows));
}

pub fn apply_sheets(w: &MainWindow, list: &[CheatsheetInfo]) {
    let rows: Vec<SheetRow> = list
        .iter()
        .map(|c| SheetRow {
            name: c.name.clone().into(),
            title: c.title.clone().into(),
            kind: c.kind.clone().into(),
        })
        .collect();
    w.global::<Pack>().set_sheets(model(rows));
}

pub fn md_rows(blocks: &[MdBlock]) -> Vec<MdRow> {
    blocks
        .iter()
        .map(|b| MdRow {
            kind: match b.kind {
                MdKind::Paragraph => 0,
                MdKind::Heading => 1,
                MdKind::Bullet => 2,
                MdKind::Numbered => 3,
                MdKind::Code => 4,
                MdKind::Table => 5,
                MdKind::Rule => 6,
                MdKind::Quote => 7,
            },
            text: b.text.clone().into(),
            level: b.level as i32,
            marker: b.marker.clone().into(),
            cols: b.text.lines().map(|l| l.chars().count()).max().unwrap_or(0) as i32,
        })
        .collect()
}

/// Show an opened sheet (text blocks now; a picture comes separately via `apply_sheet_image`).
pub fn apply_sheet_view(w: &MainWindow, view: &CheatsheetView) {
    let pack = w.global::<Pack>();
    pack.set_sheet_name(view.name.clone().into());
    pack.set_sheet_title(view.title.clone().into());
    pack.set_sheet_kind(view.kind.clone().into());
    pack.set_sheet_error(view.error.clone().into());
    pack.set_sheet_blocks(model(md_rows(&view.blocks)));
    pack.set_sheet_has_image(false);
    pack.set_sheet_image(Image::default());
    pack.set_sheet_rev(pack.get_sheet_rev().wrapping_add(1));
}

pub fn apply_sheet_image(w: &MainWindow, buf: Option<SharedPixelBuffer<Rgba8Pixel>>) {
    let pack = w.global::<Pack>();
    match buf {
        Some(b) => {
            pack.set_sheet_image(Image::from_rgba8(b));
            pack.set_sheet_has_image(true);
        }
        None => pack.set_sheet_error("This picture cannot be opened".into()),
    }
}

/// Decode a cheat-sheet picture, shrunk to at most `SHEET_IMAGE_MAX` px on its longest side.
pub fn decode_sheet_image(path: &Path) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let img = image::open(path).ok()?;
    let img = if img.width().max(img.height()) > SHEET_IMAGE_MAX {
        img.resize(SHEET_IMAGE_MAX, SHEET_IMAGE_MAX, FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Some(SharedPixelBuffer::clone_from_slice(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
    ))
}

pub fn clear_sheet(w: &MainWindow) {
    apply_sheet_view(w, &CheatsheetView::default());
}

pub fn deck_rows(tiles: &[DeckTile]) -> Vec<DeckTileRow> {
    tiles
        .iter()
        .map(|t| DeckTileRow {
            id: t.id.clone().into(),
            label: t.label.clone().into(),
            icon: t.icon.clone().into(),
            tint: hex_color(&t.color),
            confirm: t.action == TileAction::RestartPc,
        })
        .collect()
}

pub fn apply_deck(w: &MainWindow, tiles: &[DeckTile]) {
    let pack = w.global::<Pack>();
    pack.set_deck(model(deck_rows(tiles)));
    // The PC slide's "PC offline" card offers the same Wake PC action.
    let wake = tiles
        .iter()
        .find(|t| t.action == TileAction::Wol)
        .map(|t| t.id.clone())
        .unwrap_or_default();
    pack.set_wake_tile(wake.into());
}

fn when_unix(at: i64, now: DateTime<Local>) -> String {
    Local
        .timestamp_opt(at, 0)
        .single()
        .map(|t| format_when(t, now))
        .unwrap_or_default()
}

pub fn quote_row(q: &QuoteRow, fx: bool, now: DateTime<Local>) -> QuoteRowUi {
    let has = q.at > 0 && q.price > 0.0;
    QuoteRowUi {
        symbol: q.symbol.clone().into(),
        name: if q.name.is_empty() {
            q.symbol.clone().into()
        } else {
            q.name.clone().into()
        },
        price: if has {
            format_price(q.price, fx).into()
        } else {
            "".into()
        },
        change: format_change(q.change_pct).into(),
        up: q.change_pct > 0.0,
        flat: q.change_pct.abs() < 0.005,
        spark: spark_path(&q.spark).into(),
        time: if has {
            when_unix(q.at, now).into()
        } else {
            "".into()
        },
        has_data: has,
    }
}

/// "Updated 14:05", "Offline · values from 13:40" or "Waiting for quotes".
pub fn markets_note(snap: &MarketSnapshot, now: DateTime<Local>) -> String {
    if snap.updated <= 0 {
        return "Waiting for quotes".into();
    }
    let when = when_unix(snap.updated, now);
    if snap.stale {
        format!("Offline · values from {when}")
    } else {
        format!("Updated {when}")
    }
}

pub fn apply_markets(w: &MainWindow, snap: &MarketSnapshot, now: DateTime<Local>) {
    let pack = w.global::<Pack>();
    pack.set_fx(model(
        snap.fx.iter().map(|q| quote_row(q, true, now)).collect(),
    ));
    pack.set_stocks(model(
        snap.stocks
            .iter()
            .map(|q| quote_row(q, false, now))
            .collect(),
    ));
    pack.set_markets_note(markets_note(snap, now).into());
    pack.set_markets_stale(snap.stale);
}

// ---------------------------------------------------------------------------------------------
// Demo data (simulator and screenshots)
// ---------------------------------------------------------------------------------------------

fn demo_now() -> DateTime<Local> {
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
        "desktop-mode-keys.md" => include_str!("../../assets/cheatsheets/desktop-mode-keys.md"),
        _ => include_str!("../../assets/cheatsheets/pi5-gpio-pinout.md"),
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
        ("cargo build --release -p homepot", 0, 252_000, 6),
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

/// Demo weather slide: scene (0..=7 as `Pack.wx-scene`), day or night, details and an hourly strip.
pub fn apply_demo_weather(w: &MainWindow, scene: i32, night: bool) {
    let (temp, cond, hilo) = match scene {
        0 => ("21°C", "Clear", "H 23° · L 12°"),
        1 => ("9°C", "Clear", "H 17° · L 6°"),
        2 => ("14°C", "Partly cloudy", "H 16° · L 8°"),
        3 => ("11°C", "Overcast", "H 12° · L 7°"),
        4 => ("4°C", "Fog", "H 7° · L 2°"),
        5 => ("8°C", "Rain", "H 10° · L 6°"),
        6 => ("-2°C", "Snow", "H 0° · L -5°"),
        _ => ("17°C", "Thunderstorm", "H 22° · L 14°"),
    };
    w.set_weather_temp(temp.into());
    w.set_weather_cond(cond.into());
    w.set_weather_hilo(hilo.into());
    w.set_weather_icon(scene);
    w.global::<Pack>().set_wx_note("Updated 09:39".into());
    let snap = super::weather::WeatherSnapshot {
        temp_text: temp.into(),
        condition: cond.into(),
        hilo_text: hilo.into(),
        city: "Prague".into(),
        icon_kind: scene,
        forecast: Vec::new(),
        is_day: !night,
        feels_text: match scene {
            6 => "-6°".into(),
            5 => "5°".into(),
            _ => temp.trim_end_matches(['C', 'F']).into(),
        },
        humidity_text: if scene >= 4 {
            "91%".into()
        } else {
            "58%".into()
        },
        wind_text: if scene == 7 {
            "38 km/h".into()
        } else {
            "12 km/h".into()
        },
        hours: (0..8)
            .map(|i| {
                let hour = if i == 0 {
                    None
                } else {
                    Some(((if night { 21 } else { 9 }) + i * 3) % 24)
                };
                let kind = match (scene, i) {
                    (5, 0..=3) | (7, 0..=2) => scene,
                    (6, 0..=4) => 6,
                    (_, 5..) => 2,
                    _ => scene,
                };
                let base: i32 = temp
                    .trim_end_matches(['°', 'C', 'F'])
                    .trim_end_matches('°')
                    .parse()
                    .unwrap_or(10);
                super::weather::HourEntry {
                    hour,
                    icon_kind: kind,
                    temp_text: format!("{}°", base + [0, 1, 2, 1, -1, -2, -3, -2][i as usize]),
                    rain_text: if matches!(scene, 5 | 7) && i < 4 {
                        format!("{}%", 80 - i * 15)
                    } else {
                        String::new()
                    },
                }
            })
            .collect(),
    };
    super::weather::apply_slide(w, &snap, true);
    // A 5-day strip that fits the scene: today matches the current conditions.
    let (hi, lo) = hilo
        .split_once(" · ")
        .map(|(h, l)| {
            (
                h.trim_start_matches("H ").to_string(),
                l.trim_start_matches("L ").to_string(),
            )
        })
        .unwrap_or_default();
    let base: i32 = hi.trim_end_matches('°').parse().unwrap_or(10);
    let days = [
        ("Today", if night && scene == 1 { 0 } else { scene }, 0),
        ("Tue", 3, -2),
        ("Wed", 2, 1),
        ("Thu", 0, 3),
        ("Fri", 5, 0),
    ];
    let forecast: Vec<super::weather::ForecastEntry> = days
        .iter()
        .map(|&(day, icon_kind, d)| super::weather::ForecastEntry {
            day: day.into(),
            icon_kind,
            hi_text: if d == 0 && day == "Today" {
                hi.clone()
            } else {
                format!("{}°", base + d)
            },
            lo_text: if day == "Today" {
                lo.clone()
            } else {
                format!("{}°", base + d - 7)
            },
        })
        .collect();
    super::weather::apply_forecast(w, &forecast);
}

/// Simulator: demo data on every slide and local stand-ins for what the services would do.
pub fn wire_simulator(w: &MainWindow) -> std::rc::Rc<std::cell::RefCell<SlidesUi>> {
    use std::cell::RefCell;
    use std::rc::Rc;
    let ui = Rc::new(RefCell::new(SlidesUi::default()));
    apply_demo(w, &mut ui.borrow_mut());
    apply_demo_weather(w, 5, false);
    let markets = Rc::new(RefCell::new(demo_markets(demo_now())));
    let pack = w.global::<Pack>();

    let weak = w.as_weak();
    pack.on_notes_clear(move || {
        if let Some(w) = weak.upgrade() {
            apply_notes(&w, &[], Local::now());
        }
    });
    let weak = w.as_weak();
    pack.on_open_sheet(move |name| {
        let Some(w) = weak.upgrade() else { return };
        if name.ends_with(".png") {
            apply_sheet_view(&w, &CheatsheetView { name: name.to_string(), title: "breadboard wiring".into(), kind: "image".into(), ..Default::default() });
            apply_sheet_image(&w, Some(demo_sheet_image()));
        } else if name == "soldering-temps.md" {
            let md = "# Soldering temps\n\n| Solder | Tip |\n|---|---|\n| Sn63Pb37 | 315 °C |\n| SAC305 lead-free | 350 °C |\n| Desoldering braid | 380 °C |\n\n- Clean the tip before every joint\n- Tin the tip before switching off";
            let blocks = crate::services::slides::parse_markdown(md);
            apply_sheet_view(&w, &CheatsheetView { name: name.to_string(), title: "Soldering temps".into(), kind: "markdown".into(), blocks, ..Default::default() });
        } else {
            apply_sheet_view(&w, &demo_sheet_view(&name));
        }
    });
    let weak = w.as_weak();
    pack.on_deck_tap(move |id| {
        let Some(w) = weak.upgrade() else { return };
        w.set_toast_text(format!("Simulator: tile \"{id}\" would run now").into());
        w.set_toast_visible(true);
    });
    let (weak, ui2) = (w.as_weak(), ui.clone());
    pack.on_ticker_key(move |key| {
        if let Some(w) = weak.upgrade() {
            ui2.borrow_mut().ticker_key(&w, &key);
        }
    });
    let (weak, ui2, m2) = (w.as_weak(), ui.clone(), markets.clone());
    pack.on_watch_add(move || {
        let Some(w) = weak.upgrade() else { return };
        if let Some(t) = ui2.borrow_mut().take_draft(&w) {
            let mut m = m2.borrow_mut();
            if !m.stocks.iter().any(|q| q.symbol == t) {
                m.stocks.push(QuoteRow {
                    symbol: t,
                    ..Default::default()
                });
            }
            apply_markets(&w, &m, Local::now());
        }
    });
    let (weak, m2) = (w.as_weak(), markets);
    pack.on_watch_remove(move |sym| {
        let Some(w) = weak.upgrade() else { return };
        let mut m = m2.borrow_mut();
        m.stocks.retain(|q| q.symbol != sym.as_str());
        apply_markets(&w, &m, Local::now());
    });
    pack.on_slide_changed(|_| {});
    ui
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_formatters() {
        assert_eq!(format_job_duration(850), "850 ms");
        assert_eq!(format_job_duration(42_300), "42 s");
        assert_eq!(format_job_duration(252_000), "4m 12s");
        assert_eq!(format_job_duration(3_780_000), "1h 03m");
        assert_eq!(format_price(68_412.3, false), "68,412");
        assert_eq!(format_price(181.5, false), "181.50");
        assert_eq!(format_price(1234.5, false), "1,234.50");
        assert_eq!(format_price(0.4321, false), "0.4321");
        assert_eq!(format_price(25.031, true), "25.0310");
        assert_eq!(format_change(1.2449), "+1.24%");
        assert_eq!(format_change(-0.53), "-0.53%");
        assert_eq!(format_change(0.001), "0.00%");
        assert_eq!(hex_color("#ff0080"), slint::Color::from_rgb_u8(255, 0, 128));
        assert_eq!(
            hex_color("nope"),
            slint::Color::from_rgb_u8(0xd9, 0x9b, 0x5e)
        );
    }

    #[test]
    fn when_text_and_sparkline() {
        let now = Local.with_ymd_and_hms(2026, 12, 9, 15, 0, 0).unwrap();
        assert_eq!(
            format_when(now - chrono::Duration::minutes(5), now),
            "14:55"
        );
        assert_eq!(
            format_when(now - chrono::Duration::days(1), now),
            "Yesterday 15:00"
        );
        assert_eq!(
            format_when(now - chrono::Duration::days(3), now),
            "Sun 15:00"
        );
        assert_eq!(format_when(now - chrono::Duration::days(20), now), "Nov 19");
        assert_eq!(spark_path(&[1.0]), "");
        assert_eq!(
            spark_path(&[2.0, 2.0, 2.0]),
            "M 0.0 15.0 L 50.0 15.0 L 100.0 15.0"
        );
        assert_eq!(spark_path(&[0.0, 1.0]), "M 0.0 28.0 L 100.0 2.0");
    }

    #[test]
    fn quote_rows_and_note() {
        let now = Local.with_ymd_and_hms(2026, 12, 9, 15, 0, 0).unwrap();
        let never = QuoteRow {
            symbol: "TSLA".into(),
            ..Default::default()
        };
        let r = quote_row(&never, false, now);
        assert!(!r.has_data);
        assert_eq!((r.name.as_str(), r.price.as_str()), ("TSLA", ""));
        let snap = demo_markets(now);
        let r = quote_row(&snap.stocks[0], false, now);
        assert!(r.has_data && r.up && !r.flat);
        assert_eq!((r.price.as_str(), r.change.as_str()), ("181.50", "+3.12%"));
        assert!(quote_row(&snap.stocks[3], false, now).flat);
        assert_eq!(markets_note(&snap, now), "Updated 14:57");
        assert_eq!(
            markets_note(
                &MarketSnapshot {
                    stale: true,
                    ..snap.clone()
                },
                now
            ),
            "Offline · values from 14:57"
        );
        assert_eq!(
            markets_note(&MarketSnapshot::default(), now),
            "Waiting for quotes"
        );
    }
}
