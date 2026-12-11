//! `Command`: please do something (UI, buttons and assistant tools to the owner of the feature).

use serde::{Deserialize, Serialize};

use super::pin::Pin;
use super::state::{Button, DisplayMode, Press};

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
    /// #12 Mirror on/off.
    SetMirror(bool),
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
    /// A typed question about meeting `id` (its "Ask" tab): answered from its summary and transcript.
    MeetingAsk {
        id: String,
        question: String,
    },
    /// The mic button of the "Ask" tab: listen for one spoken question about meeting `id`, answer and speak.
    MeetingAskVoice {
        id: String,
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
    /// Default meeting summary language: "EN" | "DE" | "CS" | "ES".
    SetSummaryLanguage(String),
    /// Offline AI: "off" | "2b" | "3b"; download or cancel the model of the chosen mode.
    SetOfflineAi(String),
    OfflineAiDownload,
    OfflineAiCancel,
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
    /// SSH: open the terminal running `ssh` to the saved server `id` (key-based login only).
    SshConnect {
        id: u64,
        cols: u16,
        rows: u16,
    },
    /// SSH servers and their port forwards: save (id 0 = new), start, stop, delete, re-send the list.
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
    /// SSH quick commands of saved server `id`: run one ("b:uptime" built-in, "u:3" saved), check whether
    /// docker works there, save (command id 0 = new) or delete a saved command.
    SshQuickRun {
        id: u64,
        cmd: String,
    },
    SshQuickProbe {
        id: u64,
    },
    SshCommandSave {
        id: u64,
        command: crate::services::tooltypes::SavedCommand,
    },
    SshCommandDelete {
        id: u64,
        cmd: u32,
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
    /// Remove a movie / episode (its item id) or a whole series (`show:<name>`) from the device's library folders, and
    /// its resume marks. Never anything outside `[movies] movies_dir` / `series_dir` (a USB drive is never touched).
    CinemaDelete {
        id: String,
    },
    /// USB: re-read the list / eject ONE partition (`/dev/sda1`).
    UsbRefresh,
    UsbEject {
        device: String,
    },
    /// USB movie import: list the video files of the drives, copy the chosen ones (entry ids) into the library, stop.
    UsbImportScan,
    UsbImportStart {
        ids: Vec<String>,
    },
    UsbImportCancel,
    HotspotRefresh,
    HotspotOff,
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
    /// "cinema", "hotel_router", "captive", "monitor" (value "cinema" / "desktop"),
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
