//! Backend services coordinator: shared `ServiceState` and background loops.

pub mod agenda;
pub mod alerts;
pub mod backup;
pub mod bedtime;
pub mod birthdays;
pub mod bluetooth;
pub mod briefing;
pub mod calendar;
pub mod callsign;
pub mod clipdrop;
pub mod coach;
pub mod codes;
pub mod daily;
pub mod desktop;
pub mod dexa_link;
pub mod diag;
pub mod email;
pub mod frame;
pub mod geo;
pub mod guards;
pub mod health;
pub mod leds;
pub mod link;
pub mod lists;
pub mod matrix;
#[cfg(feature = "calls")]
pub mod matrix_call;
pub mod meetings;
pub mod memory;
pub mod modes;
pub mod music;
pub mod music_cache;
pub mod netfetch;
pub mod netsetup;
pub mod news;
pub mod notes;
pub mod ntfy;
pub mod oversleep;
pub mod packages;
pub mod power;
pub mod prefs;
pub mod presence;
pub mod pricewatch;
pub mod quickcard;
pub mod radar;
pub mod receipts;
pub mod recipe;
pub mod routines;
pub mod scans;
pub mod selftest;
pub mod settings;
pub mod slides;
pub mod spectrum;
pub mod study;
pub mod telegram;
pub mod timers;
pub mod travel;
pub mod vision;
pub mod voicenotes;
pub mod watchdog;
pub mod web_api;
pub mod web_cam;
pub mod web_daily;
pub mod web_health;
pub mod web_meet;
pub mod web_net;
pub mod web_panel;
pub mod web_radar;
pub mod web_slides;
pub mod web_sys;
pub mod web_util;
pub mod web_voice;
pub mod whereis;
// Tools tab
pub mod chars;
pub mod cinema;
pub mod dbmeter;
pub mod mixer;
pub mod nettest;
pub mod qrscan;
pub mod term;
pub mod toolhub;
pub mod tooltypes;
pub mod tunnels;
pub mod usbdrives;
pub mod web_tools;
pub mod wiki;
// Music library, voice and local AI.
pub mod alarmsong;
pub mod audio_route;
pub mod lock;
pub mod musicsync;
pub mod offline_ai;
pub mod pcscreen;
pub mod playspeed;
pub mod stretch;
pub mod web_media;
// School & Learning suite, carry modes, battery saver.
pub mod carry;
pub mod lectures;
pub mod lectures_exams;
pub mod lectures_notes;
pub mod power_save;
pub mod school;
pub mod schooltypes;
pub mod studyhub;
pub mod studyhub_engine;
pub mod studyhub_ref;
pub mod studyhub_tools;
pub mod web_school;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use geonix_player::{NullBackend, PlayerOptions};

use crate::bus::{Bus, Command};
use crate::config::Config;
use crate::tools::ToolCtx;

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
    pub coach: coach::CoachService,
    pub first_sight: briefing::FirstSight,
    pub oversleep: oversleep::Oversleep,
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
    /// #U7 Inbox triage: pending action and its spoken confirmation.
    pub triage: email::TriageState,
    /// #U9 Nightly backup.
    pub backup: backup::BackupService,
    /// #U10 Flashcard decks and the running quiz.
    pub study: study::StudyService,
    /// Presence radar: state, automation switches, pet and sleep logs.
    pub radar: Arc<radar::RadarService>,
    /// Top-level slides: notification feed, cheat sheets, Stream Deck, markets.
    pub slides: Arc<slides::SlidesService>,
    /// Daily helpers: login codes, QR drop, voice notes, price watch, receipts, birthdays, call sign, "where is it", news.
    pub daily: daily::Daily,
    /// Tools tab: terminal, SSH tunnels, QR scan, cinema, wiki packs, characters, USB eject, network test, dB meter, mixer.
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

static GLOBAL_STATE: OnceLock<Arc<ServiceState>> = OnceLock::new();

impl ServiceState {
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
            coach: coach::CoachService::new(bus.clone()),
            first_sight: briefing::FirstSight::new_in(&data_dir),
            oversleep: oversleep::Oversleep::new(bus.clone()),
            notes: notes::NotesService::new_in(bus.clone(), &data_dir),
            routines: routines::RoutineService::new_in(&data_dir),
            alerts: alerts::AlertLog::new_in(&data_dir),
            leds: leds::LedService::new_in(&data_dir),
            diag: diag::DiagService::default(),
            meetings: meetings::MeetingService::new_in(bus.clone(), &data_dir),
            packages: packages::PackageService::new_in(bus.clone(), &data_dir),
            travel: travel::TravelService::new_in(bus.clone(), &data_dir),
            triage: email::TriageState::new_in(&data_dir),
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

/// Initialize shared `ServiceState` and spawn all backend service loops.
pub fn spawn(bus: Bus, config: Arc<Config>, _tool_ctx: ToolCtx, rt: &tokio::runtime::Handle) {
    // `HOMEPOT_NULL_AUDIO=1`: play into nothing (silent test runs on a development PC).
    let opts = if std::env::var("HOMEPOT_NULL_AUDIO").is_ok_and(|v| v == "1") {
        PlayerOptions::null(NullBackend::with_speed(1.0))
    } else {
        PlayerOptions {
            media_controls: false,
            display_name: "Dexa HomePod".into(),
            ..Default::default()
        }
    };
    let st = ServiceState::new(
        bus.clone(),
        config.clone(),
        crate::config::data_dir(),
        opts,
        rt.clone(),
    );
    let _ = GLOBAL_STATE.set(st.clone());
    let st = GLOBAL_STATE.get().cloned().unwrap_or(st);

    // A desktop dev window with the screen saved as "Off" is just a black window that
    // nothing can wake: start it in TouchWake instead. The device keeps its saved mode.
    if cfg!(feature = "desktop")
        && st.settings.snapshot().display_mode == crate::bus::DisplayMode::Off
    {
        tracing::info!("saved screen mode was Off; using TouchWake on desktop");
        let _ = st.settings.reset_display_mode_off();
    }

    // Emit initial persisted state for UI & voice/listener.
    emit_state(&st);
    st.timers.update_morning_badge(chrono::Local::now());

    // Feature pack: battery analytics (#5), Wi-Fi setup hotspot (#1), auto location (#3), stats card (#9).
    power::spawn(st.power.clone(), rt);
    netsetup::spawn(st.net.clone(), rt);
    geo::spawn(bus.clone(), st.clone(), rt);
    health::spawn_stats(bus.clone(), st.data_dir.clone(), rt);
    spawn_sleep_sound_watch(bus.clone(), rt);
    // The calendar & tasks card (#9).
    agenda::spawn(st.clone(), rt);

    // Spawn 1s timer/alarm/reminder tick loop (also handles sunrise wake-up & opt-in auto night mode).
    timers::spawn_tick(st.clone(), rt);
    // #U6 Reminders that wait for Face ID.
    timers::spawn_face_listener(st.clone(), rt);

    // Everyday utilities: deliveries (#U2), travel board (#U4), triage confirmations (#U7), nightly backup (#U9).
    packages::spawn(st.clone(), rt);
    travel::spawn(st.clone(), rt);
    email::spawn_heard_listener(st.clone(), rt);
    backup::spawn(st.clone(), rt);

    // Spawn connectivity monitor emitting Event::Offline(bool).
    health::spawn(bus.clone(), rt);
    health::spawn_log(bus.clone(), st.data_dir.clone(), rt);
    selftest::spawn(st.clone(), rt);

    // Spawn Telegram bot & SoundAlert forwarder.
    telegram::spawn(bus.clone(), config.clone(), st.clone(), rt);

    // ReSpeaker status LEDs (#21); does nothing without the SPI device.
    leds::spawn(st.clone(), &st.config, rt);

    // Pi 5 hardware layer: presence radar and the power / thermal guards (both idle without hardware).
    radar::spawn(st.clone(), rt);
    guards::spawn(st.clone(), rt);

    // Top-level slides: notification feed, cheat sheets, Stream Deck, markets.
    slides::spawn(st.clone(), rt);

    // Daily helpers: login codes, QR drop, voice notes, price watch, receipts, birthdays, call sign (all idle without config).
    daily::spawn(st.clone(), rt);

    // Tools tab services (idle without their programs or hardware).
    toolhub::spawn(st.clone(), rt);

    // Meeting recorder: background transcription and summaries.
    meetings::spawn(st.clone(), rt);

    // Music library (NVMe), privacy lock, split audio, speed, local AI: all idle without their hardware, files or config.
    lock::spawn(st.clone(), rt);
    desktop::spawn(st.clone(), rt);
    musicsync::spawn(st.clone(), rt);
    audio_route::spawn(st.clone(), rt);
    playspeed::spawn(st.clone(), rt);
    offline_ai::spawn(st.clone(), rt);

    // School & Learning suite: class recorder and the Study Hub (both idle without keys or hardware).
    lectures::spawn(st.clone(), rt);
    studyhub::spawn(st.clone(), rt);
    web_school::spawn(st.clone(), rt);
    // School mode, the carry modes, and the battery saver with the POWER button.
    school::spawn(st.clone(), rt);
    carry::spawn(st.clone(), rt);
    power_save::spawn(st.clone(), rt);

    // Away Mode sound alerts with a camera picture (#20).
    alerts::spawn(st.clone(), rt);
    // The bedtime routine ends when the morning alarm is dismissed.
    bedtime::spawn(st.clone(), rt);

    // Spawn Wi-Fi Welcome Home presence monitor.
    presence::spawn(bus.clone(), config, st.clone(), rt);

    // Spawn Camera Vision, Face Recognition & Custom Gesture sidecar.
    vision::spawn(bus.clone(), st.clone(), rt);

    // Spawn Local Web Control Panel (http://homepot.local:8080).
    web_panel::spawn(bus.clone(), st.clone(), rt);

    // Messaging and network services: PC link, ntfy, Matrix, server watchdog, USB-C link watch (all idle without config).
    link::spawn(st.clone(), rt);
    ntfy::spawn(st.clone(), rt);
    matrix::spawn(st.clone(), rt);
    watchdog::spawn(st.clone(), rt);
    netsetup::spawn_usb_watch(st.clone(), rt);

    // Command router for bus Commands owned by services.
    let mut cmd_rx = bus.subscribe_commands();
    let rt_cmd = rt.clone();
    rt.spawn(async move {
        while let Ok(cmd) = cmd_rx.recv().await {
            match cmd {
                Command::Duck(d) => st.music.duck(d),
                Command::DismissRinging => st.timers.dismiss_ringing(),
                Command::Snooze => {
                    let _ = st.timers.snooze();
                }
                Command::RecipeClose => st.recipe.close(),
                Command::RecipeGoto(idx) => {
                    let _ = recipe::goto_step(&st, idx);
                }
                Command::RecipeStartStepTimer => {
                    let _ = recipe::start_current_step_timer(&st);
                }
                Command::RecipeSpeakStep => {
                    let _ = recipe::speak_current_step(&st);
                }
                Command::RecipeScale(factor) => {
                    let _ = recipe::scale_current_recipe(&st, factor);
                }
                Command::RecipeToggleUnits => {
                    let _ = recipe::toggle_recipe_units(&st);
                }
                Command::RecipeSave => {
                    let _ = st.recipe.save_current_recipe();
                }
                Command::SetNightMode(on) => {
                    st.music.set_night_mode(on);
                    let _ = st.settings.set_night_mode(on);
                }
                Command::SetDisplayMode(mode) => {
                    let _ = st.settings.set_display_mode(mode);
                }
                Command::Seek(pos_s) => st.music.seek(pos_s),
                Command::MusicTogglePlay => {
                    st.music.toggle_play();
                }
                Command::MusicNext => {
                    let st2 = st.clone();
                    rt_cmd.spawn(async move {
                        let _ = st2.music.next_track().await;
                    });
                }
                Command::MusicPrev => {
                    let st2 = st.clone();
                    rt_cmd.spawn(async move {
                        let _ = st2.music.prev_track().await;
                    });
                }
                Command::MusicToggleFavorite => {
                    st.music.toggle_favorite();
                }
                Command::VolumeDelta(delta) => {
                    let v = st.music.adjust_volume(delta);
                    st.bus.emit(crate::bus::Event::Toast(format!(
                        "Volume {}%",
                        (v * 100.0).round() as u32
                    )));
                }
                Command::SetVolume(vol) => {
                    st.music.set_volume(vol);
                }
                Command::SetBrightness(b) => {
                    let st2 = st.clone();
                    rt_cmd.spawn(async move {
                        let _ = st2
                            .settings
                            .update_ui(None, None, None, Some(b), None)
                            .await;
                    });
                }
                Command::RequestUpdate { version, summary } => {
                    st.bus
                        .emit(crate::bus::Event::UpdateRequested { version, summary });
                }
                Command::ConfirmUpdate => {
                    web_panel::spawn_confirmed_ota_update(st.bus.clone(), &rt_cmd);
                }
                Command::CancelUpdate => {
                    st.bus
                        .emit(crate::bus::Event::Toast("Update cancelled".into()));
                }
                Command::ToggleVisionSetting(key) => {
                    if let Err(e) = st.vision.toggle(&key) {
                        tracing::warn!("vision setting toggle failed: {e}");
                    }
                }
                Command::UiReady => {
                    emit_state(&st);
                    let st2 = st.clone();
                    rt_cmd.spawn(async move { agenda::refresh(&st2).await });
                }
                Command::SleepSound { kind, minutes } => {
                    web_api::handle_sleep_command(&st, &kind, minutes)
                }
                Command::ScanDocument { path } => {
                    let photo = (!path.trim().is_empty()).then(|| PathBuf::from(path.trim()));
                    scans::spawn_scan(&st, photo, false);
                }
                Command::SetMirror(on) => set_mirror(&st, on, &rt_cmd),
                Command::DismissNudge => st.coach.dismiss(),
                Command::ToggleMeetingRecording => {
                    // Silent on purpose: the REC pill and one red LED are the feedback.
                    if let Err(e) = meetings::toggle(&st) {
                        st.bus.emit(crate::bus::Event::Toast(e.to_string()));
                    }
                }
                Command::OpenMeetingSummary(_) if !lock::allowed(lock::Area::Meetings) => {
                    st.bus.emit(crate::bus::Event::Toast(
                        "Locked: use Face ID or your PIN".into(),
                    ));
                }
                Command::OpenMeetingSummary(id) => match st.meetings.detail(&id) {
                    Some(detail) => {
                        st.bus.emit(crate::bus::Event::WakeScreen);
                        st.bus.emit(crate::bus::Event::MeetingDetail(detail));
                    }
                    None => st
                        .bus
                        .emit(crate::bus::Event::Toast("That summary is gone".into())),
                },
                Command::MeetingAddReminder { id, index } => add_meeting_reminder(&st, &id, index),
                Command::SetTutor { on, lang } => {
                    let lang = crate::voice::tutor::language_name(&lang);
                    match st.modes.set_tutor(on, lang) {
                        // Start talking right away: the tutor opens the conversation turn.
                        Ok(_) if on => st.bus.send(Command::StartListeningSilent),
                        Ok(_) => {}
                        Err(e) => tracing::warn!("tutor: {e:#}"),
                    }
                }
                Command::StartDictation => {
                    st.notes.start();
                    st.bus.send(Command::StartListeningSilent);
                }
                Command::DictationSave => finish_note(&st, false),
                Command::DictationCancel => st.notes.cancel(),
                Command::AlarmAnswer(text) => {
                    oversleep::answer(&st, &text);
                }
                // A touch or a button press arms the finger-count timer for a few seconds (#14).
                Command::Button(button, press) => {
                    st.diag
                        .note_button(&format!("{button:?}"), &format!("{press:?}"));
                    st.vision.request("fingers");
                }
                Command::Touched => st.vision.request("fingers"),
                Command::TouchTestTap { x, y } => st.diag.touch_tap(x, y),
                Command::TouchTestDone => diag::touch_test(&st, false),
                Command::StartListening => st.vision.request("fingers"),
                Command::MakeFlashcards { path } => {
                    let photo = (!path.trim().is_empty()).then(|| PathBuf::from(path.trim()));
                    study::spawn_make_deck(&st, photo);
                }
                Command::StudyReveal => study::reveal(&st),
                Command::StudyNext => study::next_spoken(&st),
                Command::StudyClose => st.study.close(),
                Command::StartTimer { seconds, label } => {
                    match st.timers.add_timer(seconds, &label) {
                        Ok(_) => st.bus.emit(crate::bus::Event::Toast(format!(
                            "Timer {} min started",
                            seconds.div_ceil(60)
                        ))),
                        Err(e) => st.bus.emit(crate::bus::Event::Toast(e.to_string())),
                    }
                }
                Command::AlarmAdd { hour, minute } => {
                    if let Err(e) = st.timers.add_alarm(hour, minute, "", None, false, false) {
                        st.bus.emit(crate::bus::Event::Toast(e.to_string()));
                    }
                }
                Command::AlarmSetTime { id, hour, minute } => {
                    if let Err(e) = st.timers.set_alarm_time(id, hour, minute) {
                        st.bus.emit(crate::bus::Event::Toast(e.to_string()));
                    }
                }
                Command::AlarmEnable { id, on } => {
                    let _ = st.timers.set_alarm_enabled(id, on);
                }
                Command::AlarmDelete(id) => {
                    let _ = st.timers.cancel_alarm(id);
                }
                Command::Bedtime(true) => bedtime::start(&st),
                Command::Bedtime(false) => bedtime::end(&st),
                Command::AdjustTimer { delta_s } => {
                    if let Err(e) = st.timers.adjust_active(delta_s) {
                        st.bus.emit(crate::bus::Event::Toast(e.to_string()));
                    }
                }
                Command::MeetingBookmark => match st.meetings.add_moment() {
                    Some(s) => st.bus.emit(crate::bus::Event::Toast(format!(
                        "★ Important Moment at {}",
                        meetings::format_duration(s)
                    ))),
                    None => st
                        .bus
                        .emit(crate::bus::Event::Toast("No meeting is recording".into())),
                },
                Command::SetUiPref { key, value } => {
                    if let Err(e) = st.prefs.set(&key, &value) {
                        tracing::warn!("preference {key}={value} refused: {e}");
                    }
                }
                Command::SetSoundGuard(_)
                | Command::MinimizePlayer
                | Command::ExpandPlayer
                | Command::StartListeningSilent
                | Command::AskClaudeVision { .. }
                | Command::ReloadWallpaper(_)
                | Command::Mute(_)
                | Command::Quit
                | Command::Speak(_)
                | Command::PlayChime => {}
                _ => {}
            }
        }
    });
}

/// Send the current state of every service to whoever is listening (start-up and `Command::UiReady`).
pub fn emit_state(st: &ServiceState) {
    use crate::bus::Event;
    st.settings.emit_all();
    st.vision.emit_settings();
    st.timers.emit_timers();
    st.timers.emit_alarms();
    st.bus.emit(Event::Volume(st.music.current_volume()));
    st.prefs.emit();
    st.power.emit();
    st.net.emit();
    st.bus
        .emit(Event::SleepSound(web_api::current_sleep_sound(st)));
    st.frame.emit();
    st.oversleep.emit();
    st.meetings.emit_state();
    st.bus.emit(Event::MeetingList(st.meetings.list("")));
    st.notes.emit();
    st.packages.emit();
    st.travel.emit();
    st.study.emit();
    st.radar.emit();
    st.slides.emit();
    st.daily.emit_state();
    toolhub::emit_state(st);
    st.bus.emit(Event::TravelMode(guards::travel_mode()));
    {
        let m = st.modes.snapshot();
        st.bus.emit(Event::Tutor {
            on: m.tutor_on,
            lang: m.tutor_lang,
        });
    }
    st.bus.emit(Event::Mirror {
        on: MIRROR_ON.load(std::sync::atomic::Ordering::Relaxed),
        frame_path: st.vision.live_frame_path().to_string_lossy().into_owned(),
    });
}

/// `Event::SleepSound` follows what is playing: a sleep loop or anything else (#4).
fn spawn_sleep_sound_watch(bus: Bus, rt: &tokio::runtime::Handle) {
    let mut rx = bus.subscribe();
    rt.spawn(async move {
        let mut last = String::new();
        loop {
            match rx.recv().await {
                Ok(crate::bus::Event::NowPlaying(track)) => {
                    let kind = track
                        .and_then(|t| t.id.strip_prefix("sleep:").map(str::to_owned))
                        .unwrap_or_default();
                    if kind != last {
                        last = kind.clone();
                        bus.emit(crate::bus::Event::SleepSound(kind));
                    }
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

static MIRROR_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn mirror_on() -> bool {
    MIRROR_ON.load(std::sync::atomic::Ordering::Relaxed)
}

/// #12 Smart mirror: ask the camera for 10 fps frames while it is on and tell the UI where they are.
pub fn set_mirror(st: &Arc<ServiceState>, on: bool, rt: &tokio::runtime::Handle) {
    use std::sync::atomic::Ordering;
    let was = MIRROR_ON.swap(on, Ordering::Relaxed);
    st.bus.emit(crate::bus::Event::Mirror {
        on,
        frame_path: st.vision.live_frame_path().to_string_lossy().into_owned(),
    });
    if on {
        st.bus.emit(crate::bus::Event::WakeScreen);
    }
    if on && !was {
        // The request file only counts while it is fresh: keep touching it.
        let st = st.clone();
        rt.spawn(async move {
            while MIRROR_ON.load(Ordering::Relaxed) {
                st.vision.request("live");
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
        });
    }
}

/// #18 End dictation: save the note, say so, and optionally send it to Telegram.
pub fn finish_note(st: &Arc<ServiceState>, telegram: bool) {
    use crate::bus::Event;
    match st.notes.finish() {
        Ok(Some(note)) => {
            st.bus.emit(Event::Toast("Note saved".into()));
            st.bus.send(Command::Speak("Note saved.".into()));
            if telegram {
                let (st, file) = (st.clone(), note.file);
                st.rt.clone().spawn(async move {
                    let Some(text) = st.notes.read(&file) else {
                        return;
                    };
                    if let Err(e) = telegram::send_to_allowed(&st.config, &text).await {
                        tracing::warn!("note: Telegram failed: {e:#}");
                        st.bus
                            .emit(Event::Toast("Note saved, Telegram failed".into()));
                    }
                });
            }
        }
        Ok(None) => st.bus.emit(Event::Toast("Nothing to save".into())),
        Err(e) => {
            tracing::warn!("note: {e:#}");
            st.bus
                .emit(Event::Toast("The note could not be saved".into()));
        }
    }
}

/// "+ Reminder" on a meeting's action item: a reminder for the next 09:00.
pub fn add_meeting_reminder(st: &Arc<ServiceState>, id: &str, index: usize) {
    use crate::bus::Event;
    let Some(text) = st
        .meetings
        .summary(id)
        .and_then(|s| s.action_items.get(index).cloned())
    else {
        st.bus.emit(Event::Toast("That action item is gone".into()));
        return;
    };
    let at = next_nine_oclock(chrono::Local::now());
    match st.timers.add_reminder(&text, at) {
        Ok(_) => {
            st.bus.emit(Event::Toast(format!(
                "Reminder set for {}",
                at.format("%a %H:%M")
            )));
            let st2 = st.clone();
            st.rt.spawn(async move { agenda::refresh(&st2).await });
        }
        Err(e) => st.bus.emit(Event::Toast(format!("Reminder failed: {e}"))),
    }
}

/// The next time the clock shows 09:00 (today if it is still earlier, else tomorrow).
pub fn next_nine_oclock(now: chrono::DateTime<chrono::Local>) -> chrono::DateTime<chrono::Local> {
    use chrono::TimeZone;
    let nine = |date: chrono::NaiveDate| {
        chrono::Local
            .from_local_datetime(&date.and_hms_opt(9, 0, 0).expect("09:00 exists"))
            .earliest()
    };
    let today = now.date_naive();
    match nine(today) {
        Some(t) if t > now => t,
        _ => nine(today + chrono::Duration::days(1)).unwrap_or(now + chrono::Duration::days(1)),
    }
}
