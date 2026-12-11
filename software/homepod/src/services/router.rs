//! Router for the bus `Command`s that services own (timers, recipes, meetings, preferences ...).

use std::path::PathBuf;
use std::sync::Arc;

use super::*;
use crate::bus::{Bus, Command};

/// Subscribe to the bus and run each service-owned `Command` on its service until the bus closes.
pub(super) fn spawn_command_router(st: Arc<ServiceState>, bus: Bus, rt: &tokio::runtime::Handle) {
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
                    scans::spawn_scan(&st, photo);
                }
                Command::SetMirror(on) => set_mirror(&st, on, &rt_cmd),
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
                // The "Ask" tab of a summary: typed questions (spoken ones run in the voice loop).
                Command::MeetingAsk { ref id, .. } if !lock::allowed(lock::Area::Meetings) => {
                    st.bus.emit(crate::bus::Event::MeetingQa {
                        id: id.clone(),
                        question: String::new(),
                        answer: "Locked: use Face ID or your PIN".into(),
                        state: "error".into(),
                        spoken: false,
                    });
                }
                ref c @ Command::MeetingAsk { .. } => meetings::ask::handle(&st, c),
                // A touch or a button press arms the finger-count timer for a few seconds (#14).
                Command::Button(button, press) => {
                    st.diag
                        .note_button(&format!("{button:?}"), &format!("{press:?}"));
                    st.vision.request("fingers");
                    if (button, press) == (crate::bus::Button::Action, crate::bus::Press::Short) {
                        crate::buttons::run_action(&st, &st.prefs.snapshot().action_button);
                    }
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
                    if let Err(e) = st.timers.add_alarm(hour, minute, "", false, false) {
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
