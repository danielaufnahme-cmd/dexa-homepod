//! The one interface between the parts of Homepot.
//!
//! * `Event`   – something happened (core/services → everyone, mostly the UI). Broadcast.
//! * `Command` – please do something (UI / buttons / assistant tools → the owner). broadcast; the owner acts on it.
//!
//! OWNERSHIP: this file belongs to the manager. Agents may APPEND new variants at the end of an enum
//! (never rename/remove) and must list them in their report.

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VoiceState {
    #[default]
    Idle,
    Listening,
    Thinking,
    Speaking,
    Error,
}

/// MODE button cycles these: Off → TouchWake → AlwaysOn → Off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DisplayMode {
    Off,
    #[default]
    TouchWake,
    AlwaysOn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Button {
    Power,
    Mute,
    Mode,
    AuxMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Press {
    Short,
    Long,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover_url: String, // http(s) URL or file path; "" = none
    pub duration_s: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LyricLine {
    pub t_s: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timer {
    pub id: u64,
    pub label: String, // "" for an unnamed timer
    pub ends_at: chrono::DateTime<chrono::Local>,
    pub total_s: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Ringing {
    Timer { id: u64, label: String },
    Alarm { id: u64, label: String, music: bool },
    Reminder { id: u64, text: String },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RecipeStep {
    pub text: String,
    pub timer_s: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    pub title: String,
    pub source: String, // site name
    pub image_url: String,
    pub servings: String,
    pub total_time: String,
    pub ingredients: Vec<String>,
    pub steps: Vec<RecipeStep>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiSettings {
    pub use_24h: bool,
    pub fahrenheit: bool,
    pub city: String,
    pub lat: f64,
    pub lon: f64,
    pub brightness: f32,    // 0.05..=1.0
    pub wallpaper_dim: f32, // 0.0..=0.9
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            use_24h: true,
            fahrenheit: false,
            city: "Prague".into(),
            lat: 50.0755,
            lon: 14.4378,
            brightness: 0.85,
            wallpaper_dim: 0.45,
        }
    }
}

/// Wi-Fi setup hotspot shown on screen (#1). `active == false` hides the card.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WifiSetupInfo {
    pub active: bool,
    pub ssid: String,
    pub password: String,
    /// Captive-portal address, e.g. `http://192.168.4.1:8080`.
    pub url: String,
    /// PNG file with the Wi-Fi QR code ("" = none).
    pub qr_path: String,
}

/// Battery / power telemetry from the INA219 (#5). `available == false` = no sensor (desktop).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PowerInfo {
    pub available: bool,
    pub percent: f32,
    pub voltage: f32,
    pub current_a: f32,
    pub watts: f32,
    pub charging: bool,
    /// Smoothed minutes of runtime left (None while charging / unknown).
    pub runtime_min: Option<u32>,
    pub cycles: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SystemStats {
    pub cpu_temp_c: f32,
    pub load_1m: f32,
    pub rss_mb: f32,
    pub wifi_pct: u8,
    pub disk_free_mb: u64,
    pub uptime_s: u64,
    pub ip: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgendaItem {
    /// "09:30" or "All day".
    pub time: String,
    pub title: String,
}

/// Small on-device preferences shared by the Web Panel and the SettingsView.
/// Changed with `Command::SetUiPref { key, value }` (key = field name, value = text form).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    /// "modern" | "analog" (a saved face that no longer exists reads as "modern")
    pub clock_face: String,
    pub slideshow: bool,
    pub slideshow_interval_s: u32,
    pub health_coach: bool,
    pub anti_oversleep: bool,
    pub auto_location: bool,
    /// Do Not Disturb: no banners, nudges, greetings or announcements; alarms and timers still ring.
    pub dnd: bool,
    /// Sleep timer of the sleep sounds in minutes (0 = until stopped).
    pub sleep_minutes: u32,
    /// The sleep sound the bedtime routine starts (the last one picked).
    pub sleep_sound: String,
    /// The bedtime routine is on (it ends when an alarm is dismissed or it is switched off).
    pub bedtime: bool,
    /// The profile the one Carry switch turns on: "school" (School Carry, the default) or "carry" (general Carry).
    pub carry_profile: String,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            clock_face: "modern".into(),
            slideshow: false,
            slideshow_interval_s: 12,
            health_coach: false,
            anti_oversleep: false,
            auto_location: false,
            dnd: false,
            sleep_minutes: 0,
            sleep_sound: "rain".into(),
            bedtime: false,
            carry_profile: "school".into(),
        }
    }
}

/// One saved alarm as the screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlarmView {
    pub id: u64,
    pub hour: u8,
    pub minute: u8,
    pub label: String,
    pub repeat_daily: bool,
    pub enabled: bool,
}

/// Anti-oversleep alarm challenge (#22): solve the sum or look at the camera for 2 s.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AlarmChallenge {
    /// e.g. "17 + 26 = ?"
    pub question: String,
    /// Four answer buttons.
    pub choices: Vec<String>,
    /// 0.0..=1.0 Face ID "awake" hold progress.
    pub face_progress: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Event {
    Voice(VoiceState),
    /// What was heard (partial = still speaking) and what Dexa answers (streamed).
    Heard {
        text: String,
        partial: bool,
    },
    Answer {
        text: String,
    },
    Muted(bool),
    DisplayMode(DisplayMode),
    NightMode(bool),
    /// Screen should light up now (touch, wake word, alarm, music start…) even in TouchWake.
    WakeScreen,
    /// Put the screen to sleep now, as the idle timeout does (the saved display mode stays as it is; any touch or
    /// `WakeScreen` brings it back). Sent by the radar when the desk has been empty for two minutes. The UI
    /// should ignore it unless the mode is TouchWake and nothing rings.
    ScreenSleep,
    NowPlaying(Option<Track>),
    Playing(bool),
    Position {
        pos_s: f64,
        dur_s: f64,
    },
    Lyrics(Vec<LyricLine>),
    Volume(f32),
    Timers(Vec<Timer>),
    Ringing(Option<Ringing>),
    Recipe(Option<Recipe>),
    /// Recipe step shown big (index into Recipe.steps).
    RecipeStep(usize),
    /// Short message on screen ("Connected to AirPods", "Screen: always on").
    Toast(String),
    /// Live translator / language tutor captions.
    Caption {
        original: String,
        translated: String,
    },
    Bluetooth {
        connected: Option<String>,
    },
    UiSettings(UiSettings),
    SoundAlert {
        kind: String,
        confidence: f32,
    },
    Offline(bool),
    SunriseProgress(f32),
    MorningBadge(String),
    /// Newly uploaded wallpaper path on disk so UI reloads live.
    WallpaperChanged(String),
    /// Peace-sign snapped photo preview shown on touchscreen with action buttons.
    PhotoPreview {
        path: String,
    },
    PhotoPreviewClose,
    /// 2-step OTA update confirmation modal triggered from the local web panel.
    UpdateRequested {
        version: String,
        summary: String,
    },
    UpdateStatus(String),
    /// Camera recognized a face (or an unknown person).
    FaceRecognized {
        name: String,
        known: bool,
    },
    /// Synced camera / Face ID settings for on-device SettingsView.
    VisionSettings {
        enabled: bool,
        wake_owner_only: bool,
        greet_on_face: bool,
        ambient_dimming: bool,
        away_mode: bool,
        users_count: u32,
    },
    // ---- 24-feature pack (appended) ----
    /// #1 Wi-Fi setup hotspot card.
    WifiSetup(WifiSetupInfo),
    /// #4 Sleep sound now looping ("" = none): rain | brown_noise | white_noise | ocean | forest.
    SleepSound(String),
    /// #5 Battery / power readout (about every 5 s).
    Power(PowerInfo),
    /// #9 Stats card (about every 10 s).
    SystemStats(SystemStats),
    /// #7/#8/#13/#22 on-device preferences.
    UiPrefs(UiPrefs),
    /// #8 Absolute paths of the photo-frame pictures.
    FramePhotos(Vec<String>),
    /// #9 Today's calendar events and top tasks.
    Agenda {
        events: Vec<AgendaItem>,
        tasks: Vec<String>,
    },
    /// #12 Smart mirror: while `on`, reload `frame_path` (JPEG) about 10x a second.
    Mirror {
        on: bool,
        frame_path: String,
    },
    /// #13 Gentle health banner ("" = hide).
    HealthNudge(String),
    /// #17 Language tutor mode state.
    Tutor {
        on: bool,
        lang: String,
    },
    /// #17 Tutor captions: what was said, the gentle correction, and the translation.
    TutorCaption {
        heard: String,
        correction: String,
        translation: String,
    },
    /// #18 Dictation notepad: live text while `active`.
    Dictation {
        active: bool,
        text: String,
    },
    /// #22 Anti-oversleep challenge on the ringing screen (None = normal dismiss).
    AlarmChallenge(Option<AlarmChallenge>),
    /// #25 Touchscreen tap calibration overlay.
    TouchTest(bool),
    // ---- Meeting recorder ----
    /// Recorder state for the `● REC 04:12` / "Summarizing…" pill. Sent every second while recording.
    MeetingState {
        recording: bool,
        summarizing: bool,
        elapsed_s: u64,
    },
    /// A summary was just finished: show the "Summary Ready" banner.
    MeetingSummaryReady {
        id: String,
        title: String,
        duration_s: u64,
    },
    /// The set of saved meetings changed. Always followed by `MeetingList`.
    MeetingsUpdated,
    /// All saved meetings, newest first (for the on-device "Summarized" list).
    MeetingList(Vec<MeetingBrief>),
    /// Answer to `Command::OpenMeetingSummary`: show this meeting in the summary overlay.
    MeetingDetail(MeetingDetail),
    // ---- Everyday utilities (#U2 #U4 #U10) ----
    /// #U2 All tracked parcels (active first), after any change.
    PackagesUpdated(Vec<PackageItem>),
    /// #U4 All tracked trips, soonest first, after any change.
    TravelUpdated(Vec<TripItem>),
    /// #U10 Flashcard on screen (None = close the quiz overlay).
    StudyCard(Option<StudyCardView>),
    // ---- Pi 5 hardware layer ----
    /// Knob HUD pill: `mode` is the knob mode name, `text` what to show ("Volume 52%", "Knob: Scroll").
    KnobHud {
        mode: String,
        text: String,
    },
    /// Knob in PC Wheel mode: `delta` detents (+ clockwise). No transport yet; the PC link will pick it up.
    PcWheel {
        delta: i32,
    },
    /// The radar's verdict about who is in the room (sent when it changes, and about every 2 s while present).
    RadarPresence {
        present: bool,
        target: TargetKind,
        distance_cm: u32,
        moving: Option<RadarTarget>,
        stationary: Option<RadarTarget>,
        confidence: f32,
    },
    /// Distance-aware UI: `glance` = someone far away (big clock), `touch` = someone at arm's length.
    DistanceUi {
        glance: bool,
        touch: bool,
    },
    /// Something that must not be missed (power outage, power bank cut-off). Ntfy/Matrix senders come later.
    UrgentAlert {
        title: String,
        body: String,
    },
    /// Travel / Flight battery saver on or off.
    TravelMode(bool),
    // ---- Messaging & network services (PC link, ntfy, watchdog, Matrix) ----
    /// PC telemetry from the link (about every 5 s). `online == false`: the PC link closed.
    PcTelemetry {
        cpu_temp_c: Option<f32>,
        gpu_temp_c: Option<f32>,
        ram_used_mb: u64,
        ram_total_mb: u64,
        vram_used_mb: u64,
        vram_total_mb: u64,
        online: bool,
    },
    /// A command the PC ran with `dexa-companion notify -- <cmd>` finished.
    PcJobDone {
        command: String,
        exit_code: i32,
        duration_ms: u64,
    },
    /// A message typed on the PC.
    PcChat {
        text: String,
    },
    /// Drop box item from the PC: `kind` = "link" | "text" | "file".
    PcDrop {
        kind: String,
        content: String,
    },
    /// A screenshot the PC sent was saved at `path`.
    PcScreenshot {
        path: String,
    },
    /// Silent listen-in during a call: the LED and the screen badge MUST show it. Never optional.
    ListenIn(bool),
    /// Something for the notification feed (kind: "pc" | "watchdog" | "matrix" | "net" | "alert").
    Notification {
        kind: String,
        title: String,
        text: String,
    },
    // ---- Top-level slides (PC, notifications, cheat sheets, deck, markets) ----
    /// The whole notification feed, newest first, after any change.
    NotificationsUpdated(Vec<crate::services::slides::FeedItem>),
    /// Files in `<data_dir>/cheatsheets/`, sorted by name, after any change.
    CheatsheetsUpdated(Vec<crate::services::slides::CheatsheetInfo>),
    /// Answer to `Command::OpenCheatsheet`: parsed Markdown / text, or the image path.
    CheatsheetOpened(crate::services::slides::CheatsheetView),
    /// Stream Deck tiles, after any change.
    DeckUpdated(Vec<crate::services::slides::DeckTile>),
    /// FX rates and the watchlist with their last known quotes.
    MarketsUpdated(crate::services::slides::MarketSnapshot),
    // ---- Daily helpers (login codes, QR drop, call sign, guest Wi-Fi, quick card, sunrise) ----
    /// A login / 2FA code was found in an unread mail. Show it big until `expires_at_ms` (Unix ms);
    /// `Command::LoginCodeExtend` re-sends this event with the later time. Never logged, never stored.
    LoginCode {
        code: String,
        sender: String,
        service: String,
        expires_at_ms: u64,
    },
    /// The login code ran out (or was cleared): remove the card.
    LoginCodeCleared,
    /// Link or text received from the PC or the web panel: show `qr_png_path` (PNG, black on white) big and scannable.
    QrDrop {
        id: u64,
        text: String,
        qr_png_path: String,
    },
    /// The PC's last (up to 20) clipboard entries, newest first; sent when they change and on `UiReady`.
    ClipboardHistory(Vec<String>),
    /// Guest Wi-Fi card: name, password and the PNG of the join QR code ("" = no QR / not set up).
    GuestWifi {
        ssid: String,
        password: String,
        qr_png_path: String,
    },
    /// "On a call" sign on (true) or off.
    InCall(bool),
    /// Instant answer card for a spoken calculation, unit or time-zone question.
    QuickCard {
        title: String,
        lines: Vec<String>,
    },
    /// Sunrise wake-up phase: `progress` 0..=1, the screen brightness 0..=1 and warm colour to show.
    Sunrise {
        progress: f32,
        brightness: f32,
        rgb: [u8; 3],
    },
    // ---- Music library, voice and local AI (musicsync, offline_ai, lock, audio_route, playspeed) ----
    /// NVMe music library: counts, size budget, download progress, server sync status. Sent on every change and on `UiReady`.
    /// Fields: tracks, pinned, bytes, budget_bytes (0 = no limit), free_bytes, queued, downloading (title or ""), failed,
    /// progress 0..=1 of the running download, server ("off"|"idle"|"syncing"|"error: .."|"not implemented"), server_kind, last_sync, dir.
    LibraryState(crate::services::musicsync::LibraryInfo),
    /// Dual-audio split routing: switch state, connected Bluetooth headphone name ("" = none) and the built-in speaker name.
    AudioRoute {
        split: bool,
        headphone: String,
        speaker: String,
    },
    /// Speed of spoken audio 0.75..=2.0 (steps of 0.05).
    PlaybackSpeed(f32),
    /// Default language of meeting summaries: "EN" | "DE" | "CS" | "ES".
    SummaryLanguage {
        default: String,
    },
    /// Offline AI: mode ("off"|"2b"|"3b"), model name, downloaded, size_bytes + size_exact (false = "about"), size_text, downloading,
    /// progress 0..=1, error, loaded (llama-server running), ram_mb estimate, free_bytes, llama_server_found.
    OfflineAi(crate::services::offline_ai::OfflineAiInfo),
    /// A reply that came from the local model because the cloud was unreachable. Always shown with an "offline answer" mark.
    /// (An `Answer` with the same text, prefixed "Offline answer: ", follows for screens that only know `Answer`.)
    OfflineAnswer {
        text: String,
        model: String,
    },
    /// Privacy lock. `locked` = protected areas are closed; `areas` = names of the protected areas
    /// (meetings, receipts, emails, desktop, tunnels, macros, terminal, pc_screenshots); `lockout_until` = Unix ms until the PIN pad
    /// is blocked after too many wrong tries (0 = not blocked). Never carries the PIN.
    LockState {
        locked: bool,
        areas: Vec<String>,
        lockout_until: u64,
        guest: bool,
    },
    // ---- Tools tab (services/toolhub.rs, payload types in services/tooltypes.rs) ----
    /// Terminal screen (also sent when the session ends: `open == false`, `note` says why).
    TermOutput(crate::services::tooltypes::TermScreen),
    /// Saved SSH tunnels with their live state.
    Tunnels(Vec<crate::services::tooltypes::TunnelView>),
    /// QR scan progress: state = scanning | done | timeout | cancelled | busy.
    QrScanStatus {
        state: String,
        message: String,
    },
    /// A scanned code: text (untrusted), kind (url | recipe | tracking | wifi | text) and the actions to offer.
    QrScanResult {
        text: String,
        kind: String,
        actions: Vec<crate::services::tooltypes::QrAction>,
    },
    CinemaLibrary(crate::services::tooltypes::CinemaLibrary),
    CinemaPlayback(crate::services::tooltypes::CinemaPlayback),
    /// The player wants the screen (`to_player: true`) or gives it back (`false`): see services/cinema.rs.
    DisplayHandover {
        to_player: bool,
    },
    /// Wiki pack catalogue with sizes, state and download progress.
    WikiPacks(Vec<crate::services::tooltypes::WikiPackView>),
    WikiResults {
        pack: String,
        query: String,
        hits: Vec<crate::services::tooltypes::WikiHit>,
    },
    /// Plain text of an article (`title` = the key that was opened).
    WikiArticle {
        pack: String,
        title: String,
        text: String,
    },
    /// Special characters table (data) and the compose buffer.
    SpecialChars(Vec<crate::services::tooltypes::CharGroup>),
    CharBuffer(String),
    /// Mounted USB partitions that may be ejected, and the result of an eject.
    UsbDrives(Vec<crate::services::tooltypes::UsbDriveView>),
    UsbEjectResult {
        device: String,
        ok: bool,
        message: String,
    },
    HotspotState(crate::services::tooltypes::HotspotView),
    NetTest(crate::services::tooltypes::NetTestView),
    /// Room noise reading (about 10 per second, only while the dB meter is open).
    DbLevel(crate::services::tooltypes::DbReading),
    Mixer(crate::services::tooltypes::MixerView),
    // ---- School & Learning suite ----
    /// School mode and the school mute.
    School(crate::services::schooltypes::SchoolView),
    /// School Carry Mode / Carry Mode state (tiles, battery countdown, power-bank widget).
    Carry(crate::services::schooltypes::CarryView),
    /// POWER is held: the big 3 → 2 → 1 → 0 number (`None` = released early or done).
    PowerCountdown(Option<u8>),
    /// Standby from one POWER click: the screen is off until POWER or the knob is clicked.
    Standby(bool),
    /// Show or hide the Car Dashboard (only ever sent after its button in Tools was pressed).
    CarDashboard(bool),
    /// An external screen was plugged in while in Carry Mode: ask "Cinema TV Remote" or "Desktop Mode".
    MonitorPicker(bool),
    /// The offline trip & emergency card (sent when it is opened or changed).
    TripCard(crate::services::schooltypes::TripCard),
    /// Class lecture recorder.
    Lecture(crate::services::schooltypes::LectureView),
    /// Study Hub front page: exam bundles, notes, calendar proposals, subject balance.
    StudyOverview(crate::services::schooltypes::StudyOverview),
    /// The Study Hub tool screen (also Ask Dexa and an opened Cornell note).
    StudyHub(crate::services::schooltypes::HubScreen),
    // ---- Alarms on screen, Do Not Disturb, bedtime ----
    /// Every saved alarm (sent at start-up and after any change: add, edit, on / off, delete, a one-shot alarm firing).
    Alarms(Vec<AlarmView>),
    /// A ringing alarm (not a timer or reminder) was dismissed: the bedtime routine ends here.
    AlarmDismissed,
    // ---- Hardware self-test and Health page ----
    /// The self-test list: every part with OK / failed / not tested and a one-line reason (live while the screen is open).
    SelfTest(crate::services::selftest::SelfTestView),
    /// The Health page: the last problems and temperature, memory, disk and uptime.
    HealthReport(crate::services::health::HealthView),
}

/// What the radar (and the camera, when it was asked) thinks is in the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TargetKind {
    #[default]
    Empty,
    Person,
    Dog,
    Cat,
    Other,
    /// Something is there but the room is too dark for the camera to say what.
    UnknownDark,
}

/// One radar target: distance and signal energy (LD2410C gate energy, 0..=100).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadarTarget {
    pub distance_cm: u16,
    pub energy: u8,
}

/// #U2 Where a parcel is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PackageStatus {
    #[default]
    Unknown,
    Ordered,
    Shipped,
    InTransit,
    OutForDelivery,
    Delivered,
    Exception,
}

impl PackageStatus {
    /// Text for the screen and the panel.
    pub fn text(self) -> &'static str {
        match self {
            Self::Unknown => "Tracking",
            Self::Ordered => "Ordered",
            Self::Shipped => "Shipped",
            Self::InTransit => "In Transit",
            Self::OutForDelivery => "Out for Delivery Today",
            Self::Delivered => "Delivered",
            Self::Exception => "Delivery Problem",
        }
    }
}

/// #U2 One tracked parcel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageItem {
    pub id: u64,
    /// "AliExpress" | "Amazon" | "Correos" | "DHL" | "UPS" | "NKON" | "GLS" | anything typed by hand.
    pub carrier: String,
    pub tracking: String,
    /// What is inside, e.g. "Raspberry Pi 5".
    pub label: String,
    pub status: PackageStatus,
    /// "email" | "manual"
    pub source: String,
    pub updated: chrono::DateTime<chrono::Local>,
    /// Last tracking remark ("Live tracking unavailable", …); "" = none.
    #[serde(default)]
    pub note: String,
}

/// #U4 One tracked flight, train or other trip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TripItem {
    pub id: u64,
    /// "flight" | "train" | "trip"
    pub kind: String,
    /// "FR1234", "ICE 592"; "" for a plain trip.
    pub code: String,
    pub title: String,
    pub origin: String,
    pub destination: String,
    /// Scheduled departure (without the delay).
    pub depart: chrono::DateTime<chrono::Local>,
    pub terminal: String,
    pub gate: String,
    pub platform: String,
    pub delay_min: i32,
    /// "On time" | "Delayed 25 min" | "Cancelled" | "Departed"
    pub status: String,
    /// When to leave home: departure + delay - check-in buffer - the way there (with traffic).
    pub leave_by: chrono::DateTime<chrono::Local>,
    /// "calendar" | "manual"
    pub source: String,
}

/// #U10 The flashcard shown by the quiz overlay.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StudyCardView {
    pub deck: String,
    pub question: String,
    pub answer: String,
    /// The card is flipped: answer and feedback are visible.
    pub revealed: bool,
    pub feedback: String,
    /// "" (not answered) | "correct" | "partial" | "wrong"
    pub grade: String,
    /// 1-based position in this quiz round, and its length.
    pub position: u32,
    pub total: u32,
}

/// One row of the "Summarized" list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MeetingBrief {
    pub id: String,
    pub title: String,
    /// "2026-12-08 14:03"
    pub date: String,
    pub duration_s: u64,
}

/// A full meeting summary for the overlay.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MeetingDetail {
    pub id: String,
    pub title: String,
    pub date: String,
    pub duration_s: u64,
    pub key_points: Vec<String>,
    pub decisions: Vec<String>,
    pub action_items: Vec<String>,
    /// Speaker-tagged transcript, one "Speaker 1: …" paragraph per line.
    pub transcript: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Command {
    Button(Button, Press),
    /// UI touch: any touch on the screen (wakes it in TouchWake).
    Touched,
    SetNightMode(bool),
    SetDisplayMode(DisplayMode),
    /// UI: the one button on the full-screen player.
    MinimizePlayer,
    ExpandPlayer,
    DismissRinging,
    Snooze,
    RecipeClose,
    RecipeGoto(usize),
    /// Start a voice turn without the wake word (from the listener on wake, or a tool).
    StartListening,
    Mute(bool),
    Quit,
    Duck(bool),
    Speak(String),
    SetSoundGuard(bool),
    PlayChime,
    Seek(f64),
    MusicTogglePlay,
    MusicNext,
    MusicPrev,
    RecipeStartStepTimer,
    RecipeSpeakStep,
    RecipeScale(f32),
    RecipeToggleUnits,
    RecipeSave,
    /// Silent wake trigger (e.g. Finger Gun gesture — no chime).
    StartListeningSilent,
    /// Toggle favorite/unfavorite on currently playing track (e.g. thumb-close gesture).
    MusicToggleFavorite,
    /// Relative volume adjustment (e.g. air swipe up/down or voice fast-path).
    VolumeDelta(f32),
    /// Absolute volume set (0.0..=1.0).
    SetVolume(f32),
    /// Screen brightness set (0.05..=1.0, e.g. camera ambient dimming or web panel).
    SetBrightness(f32),
    /// Ask Claude Sonnet Vision about a captured photo path.
    AskClaudeVision {
        path: String,
        prompt: String,
    },
    /// Trigger 2-step OTA confirmation modal on touchscreen.
    RequestUpdate {
        version: String,
        summary: String,
    },
    /// Confirmed on physical touchscreen — run OTA update.
    ConfirmUpdate,
    /// Cancelled on physical touchscreen.
    CancelUpdate,
    /// Reload wallpaper from path on disk.
    ReloadWallpaper(String),
    /// Toggle a vision/Face ID setting from the on-device SettingsView.
    ToggleVisionSetting(String),
    // ---- 24-feature pack (appended) ----
    /// The UI is listening now: services re-emit their current state.
    UiReady,
    /// #4 Start a sleep sound (kind "" = stop). minutes 0 = continuous.
    SleepSound {
        kind: String,
        minutes: u32,
    },
    /// Change one `UiPrefs` field (key = field name).
    SetUiPref {
        key: String,
        value: String,
    },
    /// #11 Scan a document from a photo (path "" = take a fresh camera frame).
    ScanDocument {
        path: String,
    },
    /// #12 Smart mirror on/off.
    SetMirror(bool),
    /// #13 Hide the health banner.
    DismissNudge,
    /// #17 Language tutor on/off; lang = "English" | "German" | "Czech".
    SetTutor {
        on: bool,
        lang: String,
    },
    /// #18 Dictation notepad.
    StartDictation,
    DictationSave,
    DictationCancel,
    /// #22 Answer to the anti-oversleep sum (one of `AlarmChallenge.choices`).
    AlarmAnswer(String),
    /// #25 Touch test: a tap at normalized 0..1 screen coordinates, and closing the overlay.
    TouchTestTap {
        x: f32,
        y: f32,
    },
    TouchTestDone,
    // ---- Meeting recorder ----
    /// Start recording, or stop and summarize (gesture, REC pill tap, web panel).
    ToggleMeetingRecording,
    /// Open a saved summary: services answer with `Event::MeetingDetail`.
    OpenMeetingSummary(String),
    /// "+ Reminder" on action item `index` of meeting `id`.
    MeetingAddReminder {
        id: String,
        index: usize,
    },
    // ---- Everyday utilities (#U10) ----
    /// Make a flashcard deck from a photo (path "" = take a fresh camera frame).
    MakeFlashcards {
        path: String,
    },
    /// Quiz overlay: show the answer without answering (counts as a miss), next card, close.
    StudyReveal,
    StudyNext,
    StudyClose,
    // ---- Pi 5 hardware layer ----
    /// Knob in Scroll mode: detents to scroll the open scrollable view (+ = down).
    KnobScroll(i32),
    /// Knob in Timer Dial mode: add (or remove) seconds on the active timer.
    AdjustTimer {
        delta_s: i64,
    },
    /// Knob switch while a meeting records: add an "Important Moment" bookmark.
    MeetingBookmark,
    /// Travel / Flight battery saver on or off.
    SetTravelMode(bool),
    // ---- PC link ----
    /// Run the macro `id` from the PC companion's own config.
    PcMacro {
        id: String,
    },
    /// Ask the PC companion to restart the PC (it refuses unless `[restart] enabled` there).
    PcRestart,
    // ---- Top-level slides ----
    /// A Stream Deck tile was tapped (Restart PC is confirmed on screen first).
    DeckAction {
        tile_id: String,
    },
    /// Clear the notification feed.
    NotificationsClear,
    /// Open a cheat sheet by file name: answered with `Event::CheatsheetOpened`.
    OpenCheatsheet(String),
    /// Add / remove a watchlist ticker (validated by the slides service).
    WatchlistAdd(String),
    WatchlistRemove(String),
    /// The carousel now shows slide `index` (0 home .. 5 tools / info), or the Markets tool (`slides::SLIDE_MARKETS`): quotes refresh only while it is looked at.
    SlideShown(u32),
    // ---- Daily helpers ----
    /// Login code card: +30 s on the REMAINING time (per tap).
    LoginCodeExtend,
    /// Send the PC clipboard entry `index` (0 = newest) back to the PC through the link.
    ClipboardSendBack {
        index: usize,
    },
    /// Show the PC clipboard entry `index` as a QR code (`Event::QrDrop`).
    QrFromClipboard {
        index: usize,
    },
    /// Show the guest Wi-Fi card (`Event::GuestWifi`).
    ShowGuestWifi,
    /// "On a call" sign on or off (manual; `Event::InCall` follows).
    SetInCall(bool),
    /// On-screen "Record in Meeting" button of the call sign: start the meeting recorder if it is not running.
    RecordMeetingFromCall,
    // ---- Music library, voice and local AI ----
    /// Save the song that plays now for offline use (pinned: never evicted).
    MusicPinCurrent,
    /// Remove the pin of a library song (id); it stays until the budget needs room.
    MusicUnpin(String),
    /// Pin every song of a playlist link.
    MusicPinPlaylist(String),
    /// Sync the personal music server (`[music_server]`) now.
    MusicSync,
    /// Retry the downloads that failed.
    MusicRetryDownloads,
    /// Speed of spoken audio, clamped to 0.75..=2.0 in steps of 0.05; `PlaybackSpeedDelta` = that many 0.05 steps (knob).
    SetPlaybackSpeed(f32),
    PlaybackSpeedDelta(i32),
    /// Default meeting summary language: "EN" | "DE" | "CS" | "ES".
    SetSummaryLanguage(String),
    /// Offline AI: "off" | "2b" | "3b"; download or cancel the model of the chosen mode.
    SetOfflineAi(String),
    OfflineAiDownload,
    OfflineAiCancel,
    /// Music to the Bluetooth headphone, alarms and alerts on the speaker.
    SetSplitRouting(bool),
    /// Privacy lock: lock now; unlock with the 4-digit PIN (never logged or echoed); guest mode locks and blocks Face ID unlock.
    LockNow,
    UnlockPin(Pin),
    SetGuestMode(bool),
    /// Desktop Mode (device only, needs the privacy lock area Desktop): hand the screen over to the MangoWC desktop.
    EnterDesktopMode,
    // ---- Tools tab ----
    /// Terminal (on-device only): open a shell of `cols` x `rows`, keys as bytes, resize, scroll back (+) / forward (-), close.
    TermOpen {
        cols: u16,
        rows: u16,
    },
    TermInput(Vec<u8>),
    TermResize {
        cols: u16,
        rows: u16,
    },
    TermScroll(i32),
    TermClose,
    /// SSH tunnels: save (id 0 = new), start, stop, delete, re-send the list.
    TunnelSave(crate::services::tooltypes::TunnelSpec),
    TunnelStart {
        id: u64,
    },
    TunnelStop {
        id: u64,
    },
    TunnelDelete {
        id: u64,
    },
    TunnelsRefresh,
    /// QR scanner: look for one code now / stop looking / run an action id of the last result.
    QrScanStart,
    QrScanCancel,
    QrScanAction {
        action: String,
    },
    /// Cinema: re-scan the folders, play an item id, control (toggle | pause | play | seek | seek_abs | volume | subtitle |
    /// audio | subtitle_next | audio_next | next | stop), mark watched.
    CinemaScan,
    CinemaPlay {
        id: String,
    },
    CinemaCtl {
        action: String,
        value: f64,
    },
    CinemaWatched {
        id: String,
        watched: bool,
    },
    /// Wiki packs.
    WikiList,
    WikiCheckSize {
        pack: String,
    },
    WikiDownload {
        pack: String,
    },
    WikiCancel {
        pack: String,
    },
    WikiSearch {
        pack: String,
        query: String,
    },
    /// `key` = a search hit's `snippet` for ZIM packs, its `title` for man pages.
    WikiOpen {
        pack: String,
        key: String,
    },
    /// Special characters: add one to the compose buffer; action = backspace | clear | copy | pc.
    InsertChar(char),
    CharsAction {
        action: String,
    },
    /// USB: re-read the list / eject ONE partition (`/dev/sda1`).
    UsbRefresh,
    UsbEject {
        device: String,
    },
    HotspotRefresh,
    HotspotOff,
    NetTestRefresh,
    NetSpeedTest,
    NetLanScan,
    /// dB meter on / off, and "the room is really `reference_db` dB(A) now" (calibration).
    DbMeter {
        on: bool,
    },
    DbCalibrate {
        reference_db: f32,
    },
    /// Mixer: refresh, per-app volume (0..=100) and mute, Pi monitor brightness, Pi night light, PC monitors through the link.
    MixerRefresh,
    MixerStreamVolume {
        id: u32,
        percent: u8,
    },
    MixerStreamMute {
        id: u32,
        muted: bool,
    },
    MixerMonitorBrightness {
        percent: u8,
    },
    MixerNightLight {
        on: bool,
        temperature: u32,
    },
    MixerPcBrightness {
        output: String,
        percent: u8,
    },
    MixerPcNightLight {
        on: bool,
        temperature: u32,
    },
    // ---- Integration pass ----
    /// The PC companion reports that an application captures the microphone (`dexa_link::ToHomepod::MicInUse`):
    /// the call sign follows it (source PC).
    PcMicInUse {
        active: bool,
    },
    /// Send the `#later` / `#desktop` queue to the PC now (links are opened, text goes to the PC chat).
    LaterFlush,
    // ---- School & Learning suite ----
    SetSchoolMode(bool),
    SetAllowSchoolSound(bool),
    /// "off", "school" (School Carry Mode) or "carry" (general Carry Mode).
    SetCarryMode(String),
    /// A Carry Mode control: "pretrip", "usb", "deep_off", "sun_boost", "offline_first", "screen_off_audio",
    /// "car_dashboard", "car_dashboard_close", "cinema", "hotel_router", "captive", "monitor" (value "cinema" / "desktop"),
    /// "privacy_lock", "trip_card", "keep_wifi". `value` is "on" / "off" / "" (toggle) unless said otherwise.
    CarryAction {
        action: String,
        value: String,
    },
    /// Raw POWER button level from the GPIO poller (debounced): true = held down.
    PowerButton(bool),
    /// One POWER click: standby. The same command leaves standby.
    Standby(bool),
    /// The knob switch was clicked while it is not doing its normal job (screen off in a carry mode or a class
    /// recording): wake the screen.
    KnobWake,
    /// Start or stop a class recording ("" = find the subject from the timetable and what is said).
    LectureToggle {
        subject: String,
    },
    /// Drop a "❓ Confused Here" marker into the running class recording.
    LectureConfused,
    /// The 1-tap "Add to Calendar?" of an announced test or homework; `add` false = dismiss it.
    LectureCalendar {
        id: String,
        add: bool,
    },
    /// Open a Study Hub tool. `arg`: a note path, an exam uid, a subject… ("" = none).
    HubOpen {
        tool: String,
        arg: String,
    },
    /// Text typed into the open tool (on-screen or USB keyboard).
    HubInput(String),
    /// A chip of the open tool was tapped.
    HubChip(String),
    /// Take a camera picture for the open tool.
    HubPhoto,
    /// The knob was turned while a tool with its own knob job is open.
    HubKnob(i32),
    HubClose,
    /// Ask Dexa by typing: answered on screen, never aloud at school.
    AskDexa(String),
    // ---- Alarms on screen, knob quick timer, bedtime ----
    /// Start one more timer (the knob quick timer); it runs beside any other timer.
    StartTimer {
        seconds: u64,
        label: String,
    },
    /// A new one-shot alarm from the Alarms screen.
    AlarmAdd {
        hour: u8,
        minute: u8,
    },
    /// Move an alarm to a new time (it is switched on again).
    AlarmSetTime {
        id: u64,
        hour: u8,
        minute: u8,
    },
    /// Switch an alarm on or off without deleting it.
    AlarmEnable {
        id: u64,
        on: bool,
    },
    AlarmDelete(u64),
    /// The knob while the alarm time editor is open: detents (+ = later), one minute each.
    TimeDialTurn(i32),
    /// The knob click while the alarm time editor is open: save.
    TimeDialPress,
    /// Bedtime routine on (night mode, sleep sound with the sleep timer, Do Not Disturb, next alarm) or off.
    Bedtime(bool),
    // ---- Hardware self-test and Health page ----
    /// The self-test screen was opened (also "Run again"): run the checks and listen for button and knob presses.
    SelfTestOpen,
    /// The self-test screen was closed.
    SelfTestClose,
    /// A button of the self-test screen: "touch" (start the touch test) or "speaker" (play the test tone).
    SelfTestAction {
        id: String,
    },
    /// The Health page was opened or refreshed.
    HealthRefresh,
}

/// Both channels are broadcast: every part subscribes and ignores what isn't its own.
#[derive(Clone)]
pub struct Bus {
    pub events: broadcast::Sender<Event>,
    pub commands: broadcast::Sender<Command>,
    hold: std::sync::Arc<HoldGate>,
}

/// Non-urgent notifications can be held back while nobody is near (radar `hold_notifications`).
/// Held events wait here and go out in order when the gate opens.
#[derive(Default)]
struct HoldGate {
    holding: std::sync::atomic::AtomicBool,
    /// The "on a call" sign is on: also hold plain notifications (never alerts).
    call_hold: std::sync::atomic::AtomicBool,
    /// Do Not Disturb: the interruptions of `is_dnd_blocked` are dropped (not held: a nudge or a banner is stale by morning).
    dnd: std::sync::atomic::AtomicBool,
    queue: std::sync::Mutex<std::collections::VecDeque<Event>>,
}

const MAX_HELD: usize = 20;

/// Which events may be held: gentle nags and "ready" banners, never alarms, alerts or UI feedback.
pub fn is_holdable(e: &Event) -> bool {
    matches!(e, Event::HealthNudge(t) if !t.is_empty())
        || matches!(e, Event::MeetingSummaryReady { .. })
}

/// While "on a call": the holdable events above plus plain feed notifications (alerts, login codes and music still go through).
pub fn is_call_holdable(e: &Event) -> bool {
    is_holdable(e) || matches!(e, Event::Notification { kind, .. } if kind != "alert")
}

/// What Do Not Disturb keeps off the screen: health nudges and the "Summary Ready" banner. Alarms, timers, reminders,
/// urgent alerts, answers to the user and the notification feed are never blocked. Greetings, parcel announcements and
/// the PC toasts check [`Bus::dnd`] where they are raised.
pub fn is_dnd_blocked(e: &Event) -> bool {
    is_holdable(e)
}

impl Bus {
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(256);
        let (commands, _) = broadcast::channel(64);
        Self {
            events,
            commands,
            hold: std::sync::Arc::new(HoldGate::default()),
        }
    }
    pub fn emit(&self, e: Event) {
        if self.dnd() && is_dnd_blocked(&e) {
            return;
        }
        let call = self
            .hold
            .call_hold
            .load(std::sync::atomic::Ordering::Relaxed);
        if (self.hold.holding.load(std::sync::atomic::Ordering::Relaxed) && is_holdable(&e))
            || (call && is_call_holdable(&e))
        {
            let mut q = self.hold.queue.lock().unwrap();
            if q.len() >= MAX_HELD {
                q.pop_front();
            }
            q.push_back(e);
            return;
        }
        let _ = self.events.send(e);
    }
    /// Start or stop holding non-urgent notifications. Stopping sends what was held. Returns how many were released.
    pub fn hold_notifications(&self, hold: bool) -> usize {
        self.hold
            .holding
            .store(hold, std::sync::atomic::Ordering::Relaxed);
        if hold
            || self
                .hold
                .call_hold
                .load(std::sync::atomic::Ordering::Relaxed)
        {
            return 0;
        }
        let queued: Vec<Event> = self.hold.queue.lock().unwrap().drain(..).collect();
        let n = queued.len();
        for e in queued {
            let _ = self.events.send(e);
        }
        n
    }
    /// The "on a call" sign holds plain notifications while on; turning it off sends them (unless the radar still holds).
    pub fn hold_for_call(&self, on: bool) -> usize {
        self.hold
            .call_hold
            .store(on, std::sync::atomic::Ordering::Relaxed);
        if on || self.hold.holding.load(std::sync::atomic::Ordering::Relaxed) {
            return 0;
        }
        let queued: Vec<Event> = self.hold.queue.lock().unwrap().drain(..).collect();
        let n = queued.len();
        for e in queued {
            let _ = self.events.send(e);
        }
        n
    }
    /// Do Not Disturb on or off (the prefs service owns the saved state).
    pub fn set_dnd(&self, on: bool) {
        self.hold
            .dnd
            .store(on, std::sync::atomic::Ordering::Relaxed);
    }
    pub fn dnd(&self) -> bool {
        self.hold.dnd.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn held_count(&self) -> usize {
        self.hold.queue.lock().unwrap().len()
    }
    pub fn send(&self, c: Command) {
        let _ = self.commands.send(c);
    }
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }
    pub fn subscribe_commands(&self) -> broadcast::Receiver<Command> {
        self.commands.subscribe()
    }
}

/// A PIN typed on the screen. Its `Debug` never shows the digits, so a logged or asserted `Command` cannot leak it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin(String);

impl Pin {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Pin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("***")
    }
}

impl From<String> for Pin {
    fn from(s: String) -> Self {
        Pin(s)
    }
}

impl From<&str> for Pin {
    fn from(s: &str) -> Self {
        Pin(s.to_owned())
    }
}

#[cfg(test)]
mod pin_tests {
    use super::*;

    #[test]
    fn do_not_disturb_drops_nudges_and_banners_but_never_alarms_or_the_feed() {
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        bus.set_dnd(true);
        bus.emit(Event::HealthNudge("Stand up".into()));
        bus.emit(Event::MeetingSummaryReady {
            id: "m1".into(),
            title: "Plan".into(),
            duration_s: 60,
        });
        bus.emit(Event::Ringing(Some(Ringing::Alarm {
            id: 1,
            label: String::new(),
            music: false,
        })));
        bus.emit(Event::Timers(Vec::new()));
        bus.emit(Event::Notification {
            kind: "pc".into(),
            title: "Job".into(),
            text: "done".into(),
        });
        bus.emit(Event::HealthNudge(String::new()));
        bus.emit(Event::Toast("Volume 40%".into()));
        assert!(matches!(rx.try_recv(), Ok(Event::Ringing(Some(_)))));
        assert!(matches!(rx.try_recv(), Ok(Event::Timers(_))));
        assert!(
            matches!(rx.try_recv(), Ok(Event::Notification { .. })),
            "the feed still collects"
        );
        assert_eq!(
            rx.try_recv().unwrap(),
            Event::HealthNudge(String::new()),
            "hiding a nudge is not an interruption"
        );
        assert!(matches!(rx.try_recv(), Ok(Event::Toast(_))));
        assert!(rx.try_recv().is_err());
        assert_eq!(bus.held_count(), 0, "dropped, not held for later");

        bus.set_dnd(false);
        bus.emit(Event::HealthNudge("Stand up".into()));
        assert_eq!(
            rx.try_recv().unwrap(),
            Event::HealthNudge("Stand up".into())
        );
    }

    #[test]
    fn the_pin_never_shows_in_debug_output() {
        let c = Command::UnlockPin("4821".into());
        let s = format!("{c:?}");
        assert!(!s.contains("4821"), "{s}");
        assert!(s.contains("***"));
        assert_eq!(format!("{:?}", Pin::from("1234")), "***");
    }
}
