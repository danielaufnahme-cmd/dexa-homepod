//! `Event`: something happened (core and services to everyone, mostly the UI).

use serde::{Deserialize, Serialize};

use super::cards::{
    MeetingBrief, MeetingDetail, PackageItem, RadarTarget, StudyCardView, TargetKind, TripItem,
};
use super::items::{AgendaItem, AlarmView, Recipe, Ringing, Timer, Track};
use super::settings::{PowerInfo, SystemStats, UiPrefs, UiSettings, WifiSetupInfo};
use super::state::{DisplayMode, VoiceState};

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
    /// #12 Mirror: while `on`, reload `frame_path` (JPEG) about 10x a second.
    Mirror {
        on: bool,
        frame_path: String,
    },
    /// Gentle banner ("" = hide): the radar's desk break nudge.
    HealthNudge(String),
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
    /// The "Ask" tab of meeting `id`: `state` "listening" (voice question), "thinking" (`question` known),
    /// "answered" (`answer`), "error" (`answer` says why) or "idle" (nothing was heard). `spoken`: asked by
    /// voice, the answer is spoken too.
    MeetingQa {
        id: String,
        question: String,
        answer: String,
        state: String,
        spoken: bool,
    },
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
    // ---- Daily helpers (QR drop, call sign, guest Wi-Fi, quick card, sunrise) ----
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
    // ---- Music library, voice and local AI (musicsync, offline_ai, lock) ----
    /// NVMe music library: counts, size budget, download progress, server sync status. Sent on every change and on `UiReady`.
    /// Fields: tracks, pinned, bytes, budget_bytes (0 = no limit), free_bytes, queued, downloading (title or ""), failed,
    /// progress 0..=1 of the running download, server ("off"|"idle"|"syncing"|"error: .."|"not implemented"), server_kind, last_sync, dir.
    LibraryState(crate::services::musicsync::LibraryInfo),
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
    /// SSH quick command: started (`running`) or finished, with its output.
    SshQuick(crate::services::tooltypes::QuickResult),
    /// Whether `docker ps` works on saved server `id` (its quick command is shown only then).
    SshDocker {
        id: u64,
        ok: bool,
    },
    CinemaLibrary(crate::services::tooltypes::CinemaLibrary),
    CinemaPlayback(crate::services::tooltypes::CinemaPlayback),
    /// The player wants the screen (`to_player: true`) or gives it back (`false`): see services/cinema.rs.
    DisplayHandover {
        to_player: bool,
    },
    /// Mounted USB partitions that may be ejected, and the result of an eject.
    UsbDrives(Vec<crate::services::tooltypes::UsbDriveView>),
    UsbEjectResult {
        device: String,
        ok: bool,
        message: String,
    },
    /// A newly mounted USB drive has video files on it: the "USB drive found" notice (non-critical: Do Not Disturb
    /// drops it). See services/usbimport.rs.
    UsbVideosFound {
        device: String,
        label: String,
        count: u32,
    },
    /// The importable video files of the USB drives, and an import's progress / result.
    UsbImportList(crate::services::tooltypes::UsbImportList),
    UsbImportProgress(crate::services::tooltypes::UsbImportProgress),
    HotspotState(crate::services::tooltypes::HotspotView),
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
