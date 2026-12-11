//! Demo weather and the simulator stand-ins for the slides.

use chrono::Local;
use slint::ComponentHandle;

use crate::services::slides::{CheatsheetView, QuoteRow};
use crate::ui::{MainWindow, Pack};

use super::demo::{apply_demo, demo_markets, demo_now, demo_sheet_image, demo_sheet_view};
use super::markets::apply_markets;
use super::sheets::{apply_notes, apply_sheet_image, apply_sheet_view};
use super::state::SlidesUi;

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
    let snap = crate::ui::weather::WeatherSnapshot {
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
                // Dark hours get the night icons (moon), as from Open-Meteo's `is_day`.
                let dark = hour.is_some_and(|h| !(7..18).contains(&h)) || (i == 0 && night);
                let kind = match (scene, i) {
                    (5, 0) | (7, 3) => 9,
                    (5, 1..=3) | (7, 0..=2) => scene,
                    (6, 0..=4) => 6,
                    (6, 5) => 10,
                    (_, 5..) if dark => 11,
                    (_, 5..) => 2,
                    (0, _) if dark => 1,
                    (2, _) if dark => 11,
                    _ => scene,
                };
                let base: i32 = temp
                    .trim_end_matches(['°', 'C', 'F'])
                    .trim_end_matches('°')
                    .parse()
                    .unwrap_or(10);
                crate::ui::weather::HourEntry {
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
    crate::ui::weather::apply_slide(w, &snap, true);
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
        ("Fri", 8, 0),
    ];
    let forecast: Vec<crate::ui::weather::ForecastEntry> = days
        .iter()
        .map(|&(day, icon_kind, d)| crate::ui::weather::ForecastEntry {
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
    crate::ui::weather::apply_forecast(w, &forecast);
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
