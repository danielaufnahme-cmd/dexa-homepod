//! Pure carry rules: thermal state, away tracking, activity and USB power estimate.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thermal {
    Ok,
    /// 62 °C: tell the user.
    Warn,
    /// 68 °C: `sync && poweroff`.
    Shutdown,
}

/// Enclosed-bag and hot-car guard.
pub fn thermal_action(temp_c: Option<f32>, warn_c: f32, off_c: f32) -> Thermal {
    match temp_c {
        Some(t) if t >= off_c => Thermal::Shutdown,
        Some(t) if t >= warn_c => Thermal::Warn,
        _ => Thermal::Ok,
    }
}

/// School carry auto power-off: `hours` after the mode was switched on (0 = never).
pub fn auto_off_due(since_unix: i64, now_unix: i64, hours: u32) -> bool {
    hours > 0 && since_unix > 0 && now_unix - since_unix >= hours as i64 * 3600
}

/// Phone charging is allowed: always on wall power, on battery only above the cut level.
pub fn usb_allowed(on_battery: bool, percent: f32, cut_percent: f32) -> bool {
    !on_battery || percent > cut_percent
}

/// What says "home" right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HomeSignals {
    pub wall_power: bool,
    pub home_wifi: bool,
    pub home_ethernet: bool,
}

impl HomeSignals {
    pub fn any(&self) -> bool {
        self.wall_power || self.home_wifi || self.home_ethernet
    }
}

/// "Welcome Home": the mode ends when a home signal shows up AFTER the device has been away. Without that memory the
/// mode would end the second it is switched on at the desk, still plugged in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AwayTracker {
    pub been_away: bool,
}

impl AwayTracker {
    /// Feed the signals; true = leave the mode now.
    pub fn update(
        &mut self,
        mode: CarryKind,
        home: HomeSignals,
        school_exit_on_wall: bool,
    ) -> bool {
        let at_home = match mode {
            CarryKind::Off => return false,
            // The school bag: radios are blocked, so only wall power can say "home".
            CarryKind::School => school_exit_on_wall && home.wall_power,
            CarryKind::General => home.any(),
        };
        if !at_home {
            // "Away" for the school bag = off wall power; for travel = no home signal at all.
            self.been_away = true;
            return false;
        }
        self.been_away
    }
}

/// Minutes left at the present draw: what is in the pack divided by what is going out.
pub fn runtime_minutes(percent: f32, capacity_wh: f32, draw_w: f32) -> u32 {
    if draw_w < 0.2 || percent <= 0.0 {
        return 0;
    }
    ((percent.clamp(0.0, 100.0) / 100.0 * capacity_wh) / draw_w * 60.0).round() as u32
}

/// What the device is doing, for the countdown label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Movie,
    ScreenOffAudio,
    Music,
    Idle,
}

pub fn activity(cinema_playing: bool, music_playing: bool, screen_off: bool) -> Activity {
    match (cinema_playing, music_playing, screen_off) {
        (true, _, _) => Activity::Movie,
        (false, true, true) => Activity::ScreenOffAudio,
        (false, true, false) => Activity::Music,
        _ => Activity::Idle,
    }
}

/// "5 h 20 min (screen-off audio)".
pub fn runtime_label(minutes: u32, what: Activity) -> String {
    if minutes == 0 {
        return String::new();
    }
    let what = match what {
        Activity::Movie => "movie",
        Activity::ScreenOffAudio => "screen-off audio",
        Activity::Music => "music",
        Activity::Idle => "idle",
    };
    let (h, m) = (minutes / 60, minutes % 60);
    if h == 0 {
        format!("{m} min ({what})")
    } else {
        format!("{h} h {m:02} min ({what})")
    }
}

/// Watts going out of the USB-A ports. There is one current sensor for the whole pack, so this is the draw now minus
/// the draw remembered with the ports off: an estimate, and shown as one.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct UsbEstimator {
    baseline_w: Option<f32>,
}

impl UsbEstimator {
    pub fn update(&mut self, usb_on: bool, draw_w: f32) -> f32 {
        if !usb_on {
            // Slow average of the draw without the ports.
            self.baseline_w = Some(self.baseline_w.map_or(draw_w, |b| b * 0.8 + draw_w * 0.2));
            return 0.0;
        }
        match self.baseline_w {
            Some(b) => (draw_w - b).max(0.0),
            None => 0.0,
        }
    }
}

/// The captive-portal probe: `http://connectivitycheck.gstatic.com/generate_204` answers 204 on an open network.
/// A redirect or a page instead means a sign-in page: its address is returned.
pub fn captive_from_response(
    status: u16,
    location: Option<&str>,
    probe_url: &str,
) -> Option<String> {
    match status {
        204 => None,
        300..=399 => Some(
            location
                .filter(|l| l.starts_with("http"))
                .unwrap_or(probe_url)
                .to_owned(),
        ),
        // A 200 with a page: the portal rewrote the answer. Opening the probe address shows it.
        200 => Some(probe_url.to_owned()),
        _ => None,
    }
}

/// Is this network driver an iPhone sharing its connection over USB?
pub fn is_iphone_tether(driver: &str) -> bool {
    driver.trim() == "ipheth"
}

/// The driver names of the network interfaces below `root` (`/sys/class/net`).
pub fn net_drivers(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Ok(link) = std::fs::read_link(e.path().join("device/driver")) {
            if let Some(driver) = link.file_name() {
                out.push((name, driver.to_string_lossy().into_owned()));
            }
        }
    }
    out.sort();
    out
}

/// Is an external screen plugged into Micro-HDMI? (`/sys/class/drm/card*-HDMI-A-*/status` says `connected`.)
pub fn hdmi_connected_in(root: &Path) -> bool {
    std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            e.file_name().to_string_lossy().contains("HDMI-A")
                && std::fs::read_to_string(e.path().join("status"))
                    .is_ok_and(|s| s.trim() == "connected")
        })
}

/// The built-in phrasebook (EN / ES / DE / CS), available with no network at all.
pub fn phrasebook() -> Vec<Phrase> {
    const P: &[[&str; 4]] = &[
        ["Hello", "Hola", "Hallo", "Dobrý den"],
        ["Thank you", "Gracias", "Danke", "Děkuji"],
        ["Please", "Por favor", "Bitte", "Prosím"],
        ["Excuse me", "Perdone", "Entschuldigung", "Promiňte"],
        [
            "I need help",
            "Necesito ayuda",
            "Ich brauche Hilfe",
            "Potřebuji pomoc",
        ],
        [
            "Call an ambulance",
            "Llame a una ambulancia",
            "Rufen Sie einen Krankenwagen",
            "Zavolejte sanitku",
        ],
        [
            "Call the police",
            "Llame a la policía",
            "Rufen Sie die Polizei",
            "Zavolejte policii",
        ],
        [
            "Where is the hospital?",
            "¿Dónde está el hospital?",
            "Wo ist das Krankenhaus?",
            "Kde je nemocnice?",
        ],
        [
            "Where is the pharmacy?",
            "¿Dónde está la farmacia?",
            "Wo ist die Apotheke?",
            "Kde je lékárna?",
        ],
        [
            "I am lost",
            "Estoy perdido",
            "Ich habe mich verlaufen",
            "Ztratil jsem se",
        ],
        [
            "Where is the train station?",
            "¿Dónde está la estación de tren?",
            "Wo ist der Bahnhof?",
            "Kde je nádraží?",
        ],
        [
            "Where is the airport?",
            "¿Dónde está el aeropuerto?",
            "Wo ist der Flughafen?",
            "Kde je letiště?",
        ],
        [
            "How much is it?",
            "¿Cuánto cuesta?",
            "Wie viel kostet das?",
            "Kolik to stojí?",
        ],
        [
            "I have a reservation",
            "Tengo una reserva",
            "Ich habe eine Reservierung",
            "Mám rezervaci",
        ],
        [
            "Where is the toilet?",
            "¿Dónde está el baño?",
            "Wo ist die Toilette?",
            "Kde je toaleta?",
        ],
        [
            "I do not understand",
            "No entiendo",
            "Ich verstehe nicht",
            "Nerozumím",
        ],
        [
            "Do you speak English?",
            "¿Habla inglés?",
            "Sprechen Sie Englisch?",
            "Mluvíte anglicky?",
        ],
        [
            "I am allergic to…",
            "Soy alérgico a…",
            "Ich bin allergisch gegen…",
            "Jsem alergický na…",
        ],
        [
            "A ticket to…, please",
            "Un billete a…, por favor",
            "Eine Fahrkarte nach…, bitte",
            "Jízdenku do…, prosím",
        ],
        [
            "The bill, please",
            "La cuenta, por favor",
            "Die Rechnung, bitte",
            "Účet, prosím",
        ],
        [
            "Water, please",
            "Agua, por favor",
            "Wasser, bitte",
            "Vodu, prosím",
        ],
        [
            "My phone was stolen",
            "Me han robado el móvil",
            "Mein Handy wurde gestohlen",
            "Ukradli mi telefon",
        ],
    ];
    P.iter()
        .map(|p| Phrase {
            en: p[0].into(),
            es: p[1].into(),
            de: p[2].into(),
            cs: p[3].into(),
        })
        .collect()
}

/// The offline trip card: config, the built-in numbers and the phrasebook.
pub fn trip_card(cfg: &TripConfig) -> TripCard {
    let mut emergency = vec![
        ("Emergency (EU, any phone)".to_owned(), "112".to_owned()),
        ("Spain: police / medical".to_owned(), "091 / 061".to_owned()),
        (
            "Germany: police / fire & ambulance".to_owned(),
            "110 / 112".to_owned(),
        ),
        (
            "Czechia: police / ambulance / fire".to_owned(),
            "158 / 155 / 150".to_owned(),
        ),
    ];
    for line in &cfg.emergency {
        if let Some((label, number)) = line.split_once(':') {
            emergency.push((label.trim().to_owned(), number.trim().to_owned()));
        }
    }
    TripCard {
        hotel_name: cfg.hotel_name.clone(),
        hotel_address: cfg.hotel_address.clone(),
        bookings: cfg.bookings.clone(),
        emergency,
        phrases: phrasebook(),
    }
}
