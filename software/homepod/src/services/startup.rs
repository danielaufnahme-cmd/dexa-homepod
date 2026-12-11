//! Start-up wiring: build the shared state, then spawn every background service loop in a fixed order.

use std::sync::Arc;

use geonix_player::{NullBackend, PlayerOptions};

use super::state::GLOBAL_STATE;
use super::*;
use crate::bus::Bus;
use crate::config::Config;
use crate::tools::ToolCtx;

/// Initialize shared `ServiceState` and spawn all backend service loops.
pub fn spawn(bus: Bus, config: Arc<Config>, _tool_ctx: ToolCtx, rt: &tokio::runtime::Handle) {
    // `HOMEPOD_NULL_AUDIO=1`: play into nothing (silent test runs on a development PC).
    let opts = if std::env::var("HOMEPOD_NULL_AUDIO").is_ok_and(|v| v == "1") {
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
    emit::spawn_sleep_sound_watch(bus.clone(), rt);
    // The calendar & tasks card (#9).
    agenda::spawn(st.clone(), rt);

    // Spawn 1s timer/alarm/reminder tick loop (also handles sunrise wake-up & opt-in auto night mode).
    timers::spawn_tick(st.clone(), rt);
    // #U6 Reminders that wait for Face ID.
    timers::spawn_face_listener(st.clone(), rt);

    // Everyday utilities: deliveries (#U2), travel board (#U4), nightly backup (#U9).
    packages::spawn(st.clone(), rt);
    travel::spawn(st.clone(), rt);
    backup::spawn(st.clone(), rt);

    // Spawn connectivity monitor emitting Event::Offline(bool).
    health::spawn(bus.clone(), rt);
    health::spawn_log(bus.clone(), st.data_dir.clone(), rt);
    selftest::spawn(st.clone(), rt);

    // ReSpeaker status LEDs (#21); does nothing without the SPI device.
    leds::spawn(st.clone(), &st.config, rt);

    // Pi 5 hardware layer: presence radar and the power / thermal guards (both idle without hardware).
    radar::spawn(st.clone(), rt);
    guards::spawn(st.clone(), rt);

    // Top-level slides: notification feed, cheat sheets, Stream Deck, markets.
    slides::spawn(st.clone(), rt);

    // Daily helpers: QR drop, voice notes, receipts, birthdays, call sign (all idle without config).
    daily::spawn(st.clone(), rt);

    // Tools tab services (idle without their programs or hardware).
    toolhub::spawn(st.clone(), rt);

    // Meeting recorder: background transcription and summaries.
    meetings::spawn(st.clone(), rt);

    // Music library (NVMe), privacy lock, local AI: all idle without their hardware, files or config.
    lock::spawn(st.clone(), rt);
    desktop::spawn(st.clone(), rt);
    musicsync::spawn(st.clone(), rt);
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

    // Spawn Local Web Control Panel (http://homepod.local:8080).
    web_panel::spawn(bus.clone(), st.clone(), rt);

    // Messaging and network services: PC link, ntfy, Matrix, server watchdog, USB-C link watch (all idle without config).
    link::spawn(st.clone(), rt);
    ntfy::spawn(st.clone(), rt);
    matrix::spawn(st.clone(), rt);
    watchdog::spawn(st.clone(), rt);
    netsetup::spawn_usb_watch(st.clone(), rt);

    router::spawn_command_router(st, bus, rt);
}
