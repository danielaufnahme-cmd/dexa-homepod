//! Demo data for the home screen: clock, power, stats, agenda, forecast, parcels, trips and study cards.

use super::*;

thread_local! {
    /// The fixed "now" of screenshots and golden tests (see [`fix_demo_now`]).
    static DEMO_NOW: std::cell::Cell<Option<chrono::DateTime<Local>>> = const { std::cell::Cell::new(None) };
}

/// "Now" for demo data: the real time, or Monday 7 Dec 2026, 09:42 (the demo clock) once [`fix_demo_now`] ran,
/// so trip times and "values from 14:21" notes are the same on every screenshot run.
pub(in crate::ui) fn demo_now() -> chrono::DateTime<Local> {
    DEMO_NOW.with(|n| n.get()).unwrap_or_else(Local::now)
}

/// Freeze (`true`) or release (`false`) [`demo_now`].
pub(in crate::ui) fn fix_demo_now(fixed: bool) {
    use chrono::TimeZone;
    let at = fixed
        .then(|| Local.with_ymd_and_hms(2026, 12, 7, 9, 42, 0).earliest())
        .flatten();
    DEMO_NOW.with(|n| n.set(at));
}

pub(in crate::ui) fn demo_power() -> PowerInfo {
    PowerInfo {
        available: true,
        percent: 82.0,
        voltage: 7.92,
        current_a: 0.93,
        watts: 7.4,
        charging: false,
        runtime_min: Some(192),
        cycles: 41,
    }
}

pub(in crate::ui) fn demo_stats() -> SystemStats {
    SystemStats {
        cpu_temp_c: 48.5,
        load_1m: 0.42,
        rss_mb: 86.0,
        wifi_pct: 72,
        disk_free_mb: 11_469,
        uptime_s: 187_260,
        ip: "192.168.1.42".into(),
    }
}

pub(in crate::ui) fn demo_agenda() -> (Vec<AgendaItem>, Vec<String>) {
    let ev = |time: &str, title: &str| AgendaItem {
        time: time.into(),
        title: title.into(),
    };
    (
        vec![
            ev("09:30", "Stand-up call"),
            ev("12:00", "Lunch with Marta"),
            ev("15:15", "Dentist check-up"),
            ev("All day", "Anna's birthday"),
        ],
        vec![
            "Water the plants".into(),
            "Send the invoice".into(),
            "Book train tickets to Brno".into(),
        ],
    )
}

pub(in crate::ui) fn demo_forecast() -> Vec<weather::ForecastEntry> {
    [
        ("Today", 2, "16°", "8°"),
        ("Tue", 5, "13°", "7°"),
        ("Wed", 3, "12°", "5°"),
        ("Thu", 0, "15°", "4°"),
        ("Fri", 7, "17°", "9°"),
    ]
    .into_iter()
    .map(|(day, icon_kind, hi, lo)| weather::ForecastEntry {
        day: day.into(),
        icon_kind,
        hi_text: hi.into(),
        lo_text: lo.into(),
    })
    .collect()
}

pub(in crate::ui) fn demo_wifi() -> WifiSetupInfo {
    WifiSetupInfo {
        active: true,
        ssid: "HomePod-Setup".into(),
        password: "pine-cabin-42".into(),
        url: "http://192.168.4.1:8080".into(),
        qr_path: String::new(),
    }
}

/// Fake data for the home cards (power, system stats, agenda, forecast).
pub(in crate::ui) fn apply_demo_home_data(w: &MainWindow) {
    pack::apply_power(w, &demo_power());
    pack::apply_system_stats(w, &demo_stats());
    let (events, tasks) = demo_agenda();
    pack::apply_agenda(w, &events, &tasks);
    weather::apply_forecast(w, &demo_forecast());
    pack::apply_packages(w, &demo_packages());
    pack::apply_trips(w, &demo_trips(), demo_now());
}

pub(in crate::ui) fn demo_packages() -> Vec<PackageItem> {
    let item = |id: u64, carrier: &str, label: &str, status: PackageStatus| PackageItem {
        id,
        carrier: carrier.into(),
        tracking: format!("DEMO{id}"),
        label: label.into(),
        status,
        source: "manual".into(),
        updated: demo_now(),
        note: String::new(),
    };
    vec![
        item(1, "DHL", "Raspberry Pi 5", PackageStatus::OutForDelivery),
        item(
            2,
            "Correos",
            "USB-C hub with a very long product name",
            PackageStatus::Exception,
        ),
        item(3, "AliExpress", "LED strip", PackageStatus::InTransit),
        item(4, "Amazon", "Coffee grinder", PackageStatus::Delivered),
        item(5, "NKON", "18650 cells", PackageStatus::Shipped),
    ]
}

pub(in crate::ui) fn demo_trips() -> Vec<TripItem> {
    let now = demo_now();
    let trip = |id: u64,
                kind: &str,
                code: &str,
                title: &str,
                o: &str,
                d: &str,
                in_h: i64,
                term: &str,
                gate: &str,
                plat: &str,
                delay: i32,
                status: &str| TripItem {
        id,
        kind: kind.into(),
        code: code.into(),
        title: title.into(),
        origin: o.into(),
        destination: d.into(),
        depart: now + chrono::Duration::hours(in_h),
        terminal: term.into(),
        gate: gate.into(),
        platform: plat.into(),
        delay_min: delay,
        status: status.into(),
        leave_by: now + chrono::Duration::minutes(in_h * 60 - 95),
        source: "manual".into(),
    };
    vec![
        trip(
            1,
            "flight",
            "FR1234",
            "Ryanair FR1234",
            "Madrid",
            "Dublin",
            3,
            "2",
            "B14",
            "",
            25,
            "Delayed 25 min",
        ),
        trip(
            2, "train", "ICE 592", "ICE 592", "Berlin", "Munich", 30, "", "", "7", 0, "On time",
        ),
        trip(
            3,
            "trip",
            "",
            "Weekend in Lisbon",
            "",
            "Lisbon",
            60,
            "",
            "",
            "",
            0,
            "On time",
        ),
    ]
}

/// Cards of the simulator's flashcard quiz.
pub(in crate::ui) fn demo_study_cards() -> Vec<StudyCardView> {
    let card = |q: &str, a: &str, n: u32| StudyCardView {
        deck: "Biology: Cells".into(),
        question: q.into(),
        answer: a.into(),
        position: n,
        total: 3,
        ..Default::default()
    };
    vec![
        card(
            "Which organelle produces most of the cell's ATP?",
            "The mitochondrion",
            1,
        ),
        card(
            "What does the cell membrane control?",
            "What enters and leaves the cell",
            2,
        ),
        card(
            "Where does photosynthesis take place?",
            "In the chloroplasts",
            3,
        ),
    ]
}

/// Bundled wallpapers double as demo photos for the photo frame and the mirror.
pub(in crate::ui) fn demo_photo_paths() -> Vec<String> {
    pack::list_photos(&Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/wallpapers"))
}
