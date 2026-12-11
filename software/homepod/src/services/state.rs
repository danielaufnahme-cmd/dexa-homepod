//! The shared `ServiceState` (one handle to every service) and the process-wide instance used by tools and the UI.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use geonix_player::{NullBackend, PlayerOptions};

use super::*;
use crate::bus::Bus;
use crate::config::Config;
use crate::tools::ToolCtx;

/// One handle to every backend service; shared as `Arc<ServiceState>`.
pub struct ServiceState {
    pub bus: Bus,
    pub config: Arc<Config>,
    pub data_dir: PathBuf,
    pub music: Arc<music::MusicService>,
    pub timers: timers::TimerService,
    pub memory: memory::MemoryService,
    pub lists: lists::ListsService,
    pub modes: modes::ModeService,
    pub recipe: recipe::RecipeService,
    pub settings: settings::SettingsService,
    pub vision: vision::VisionService,
    pub prefs: prefs::PrefsService,
    pub power: Arc<power::PowerService>,
    pub net: Arc<netsetup::NetSetup>,
    pub frame: frame::FrameService,
    pub first_sight: briefing::FirstSight,
    pub notes: notes::NotesService,
    pub routines: routines::RoutineService,
    pub alerts: alerts::AlertLog,
    pub leds: leds::LedService,
    pub diag: diag::DiagService,
    pub meetings: meetings::MeetingService,
    /// #U2 Package & delivery tracker.
    pub packages: packages::PackageService,
    /// #U4 Flight, train & traffic board.
    pub travel: travel::TravelService,
    /// #U9 Nightly backup.
    pub backup: backup::BackupService,
    /// #U10 Flashcard decks and the running quiz.
    pub study: study::StudyService,
    /// Presence radar: state, automation switches, pet and sleep logs.
    pub radar: Arc<radar::RadarService>,
    /// Top-level slides: notification feed, cheat sheets, Stream Deck, markets.
    pub slides: Arc<slides::SlidesService>,
    /// Daily helpers: QR drop, voice notes, receipts, birthdays, call sign, "where is it", news.
    pub daily: daily::Daily,
    /// Tools tab: terminal, SSH servers and tunnels, cinema, USB eject, hotspot, mixer.
    pub tools: toolhub::ToolHub,
    /// Class lecture recorder, Cornell notes and exam bundles.
    pub lectures: Arc<lectures::LectureService>,
    /// Study Hub: the learning tools, Ask Dexa, the note viewer.
    pub hub: Arc<studyhub::StudyHub>,
    /// School mode and the school mute.
    pub school: school::SchoolService,
    /// School Carry Mode / Carry Mode.
    pub carry: Arc<carry::CarryService>,
    /// Battery saver: the plan every part follows.
    pub power_save: power_save::PowerSave,
    pub rt: tokio::runtime::Handle,
}

pub(super) static GLOBAL_STATE: OnceLock<Arc<ServiceState>> = OnceLock::new();

impl ServiceState {
    /// Build every service on `data_dir`; nothing is started until [`spawn`](super::spawn).
    pub fn new(
        bus: Bus,
        config: Arc<Config>,
        data_dir: PathBuf,
        player_opts: PlayerOptions,
        rt: tokio::runtime::Handle,
    ) -> Arc<Self> {
        let rt_ref = rt.clone();
        let music = music::MusicService::new(
            bus.clone(),
            config.clone(),
            data_dir.clone(),
            player_opts,
            rt,
        );
        let settings = settings::SettingsService::new_in(bus.clone(), &config, data_dir.clone());
        music.set_night_mode(settings.snapshot().night_mode);
        let config_ref = config.clone();
        // These two push their state into the process-wide School globals; in tests that must not
        // happen while a test that owns those globals (`school::TEST_LOCK`) is running.
        #[cfg(test)]
        let _school_globals = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let school_svc = school::SchoolService::new_in(bus.clone(), &config_ref);
        let carry_svc = Arc::new(carry::CarryService::new_in(
            bus.clone(),
            &config_ref,
            &data_dir,
        ));
        #[cfg(test)]
        drop(_school_globals);

        Arc::new(Self {
            bus: bus.clone(),
            config: config.clone(),
            data_dir: data_dir.clone(),
            music,
            timers: timers::TimerService::new_in(bus.clone(), data_dir.clone()),
            memory: memory::MemoryService::new_in(data_dir.clone()),
            lists: lists::ListsService::new_in(data_dir.clone()),
            modes: modes::ModeService::new_in(bus.clone(), data_dir.clone()),
            recipe: recipe::RecipeService::new_in(bus.clone(), config, data_dir.clone()),
            settings,
            prefs: prefs::PrefsService::new_in(bus.clone(), data_dir.clone()),
            power: Arc::new(power::PowerService::new_in(
                bus.clone(),
                &config_ref,
                data_dir.clone(),
            )),
            net: Arc::new(netsetup::NetSetup::new_in(bus.clone(), data_dir.clone())),
            frame: frame::FrameService::new_in(bus.clone(), &data_dir),
            first_sight: briefing::FirstSight::new_in(&data_dir),
            notes: notes::NotesService::new_in(&data_dir),
            routines: routines::RoutineService::new_in(&data_dir),
            alerts: alerts::AlertLog::new_in(&data_dir),
            leds: leds::LedService::new_in(&data_dir),
            diag: diag::DiagService::default(),
            meetings: meetings::MeetingService::new_in(bus.clone(), &data_dir),
            packages: packages::PackageService::new_in(bus.clone(), &data_dir),
            travel: travel::TravelService::new_in(bus.clone(), &data_dir),
            backup: backup::BackupService::new_in(&data_dir),
            study: study::StudyService::new_in(bus.clone(), &data_dir),
            radar: Arc::new(radar::RadarService::new_in(
                bus.clone(),
                &config_ref,
                &data_dir,
            )),
            slides: Arc::new(slides::SlidesService::new_in(
                bus.clone(),
                &config_ref,
                &data_dir,
            )),
            daily: daily::Daily::new_in(bus.clone(), &data_dir),
            tools: toolhub::ToolHub::new_in(bus.clone(), &config_ref, &data_dir, rt_ref.clone()),
            lectures: Arc::new(lectures::LectureService::new_in(
                bus.clone(),
                &config_ref,
                &data_dir,
            )),
            hub: Arc::new(studyhub::StudyHub::new_in(
                bus.clone(),
                &config_ref,
                &data_dir,
            )),
            school: school_svc,
            carry: carry_svc,
            power_save: power_save::PowerSave::new_in(&config_ref),
            rt: rt_ref,
            vision: vision::VisionService::new_in(bus.clone(), data_dir),
        })
    }

    /// A state with a silent, fast player for tests.
    #[cfg(test)]
    pub fn new_for_test(bus: Bus, config: Arc<Config>, data_dir: PathBuf) -> Arc<Self> {
        let opts = PlayerOptions::null(NullBackend::with_speed(20.0));
        Self::new(
            bus,
            config,
            data_dir,
            opts,
            tokio::runtime::Handle::current(),
        )
    }
}

/// The process-wide state, or `None` before `spawn` has run.
pub fn state() -> Option<Arc<ServiceState>> {
    GLOBAL_STATE.get().cloned()
}

/// Returns the global `ServiceState`, lazily initializing with `NullBackend` in tests if `spawn` wasn't called.
pub fn state_or_init(ctx: &ToolCtx) -> Arc<ServiceState> {
    if let Some(s) = GLOBAL_STATE.get() {
        return s.clone();
    }
    let rt = tokio::runtime::Handle::current();
    let opts = if cfg!(test) {
        PlayerOptions::null(NullBackend::with_speed(20.0))
    } else {
        PlayerOptions {
            media_controls: false,
            display_name: "Dexa HomePod".into(),
            ..Default::default()
        }
    };
    let s = ServiceState::new(
        ctx.bus.clone(),
        ctx.config.clone(),
        crate::config::data_dir(),
        opts,
        rt,
    );
    let _ = GLOBAL_STATE.set(s.clone());
    GLOBAL_STATE.get().cloned().unwrap_or(s)
}
