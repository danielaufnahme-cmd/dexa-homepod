//! Maps every bus `Event` onto the Slint window.

use super::*;

impl UiState {
    pub(super) fn handle_event(&mut self, w: &MainWindow, ev: Event) {
        let now = Instant::now();
        match ev {
            Event::Voice(vs) => {
                let code = match vs {
                    VoiceState::Idle => 0,
                    VoiceState::Listening => 1,
                    VoiceState::Thinking => 2,
                    VoiceState::Speaking => 3,
                    VoiceState::Error => 4,
                };
                w.set_voice_state(code);
                if vs == VoiceState::Listening {
                    w.set_voice_heard_text("".into());
                    w.set_voice_answer_text("".into());
                    if self.backlight.wake(now) {
                        self.sync_screen_off(w);
                    }
                } else if vs == VoiceState::Idle {
                    w.set_voice_heard_text("".into());
                    w.set_voice_answer_text("".into());
                }
            }
            Event::Heard { text, .. } => {
                w.set_voice_heard_text(text.into());
            }
            Event::Answer { text } => {
                self.tools.answer_seen(w, &text);
                w.set_voice_answer_text(text.into());
            }
            Event::Muted(m) => {
                w.set_muted(m);
            }
            Event::DisplayMode(mode) => {
                self.backlight.set_mode(mode, now);
                self.sync_screen_off(w);
                // Keep the Settings chip in step with changes made elsewhere (web panel, MODE button).
                w.set_setting_display_mode(format!("{mode:?}").into());
            }
            Event::NightMode(on) => {
                self.night_mode = on;
                w.set_night_mode(on);
                self.backlight.set_night_mode(on);
                self.apply_player_palette(w);
            }
            Event::WakeScreen => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
            }
            // The radar's "desk is empty": sleep only in TouchWake, never over an alarm, call sign or listen-in.
            Event::ScreenSleep => {
                let p = w.global::<Pack>();
                let busy = w.get_ringing_active() || p.get_in_call() || p.get_listen_in();
                if !busy && self.backlight.sleep_now() {
                    self.sync_screen_off(w);
                }
            }
            Event::NowPlaying(opt_track) => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                match opt_track {
                    Some(track) => {
                        let new_id = self.track.as_ref().map(|t| t.id.as_str()) != Some(&track.id);
                        w.set_has_track(true);
                        w.set_track_title(track.title.clone().into());
                        w.set_track_artist(track.artist.clone().into());
                        w.set_track_album(track.album.clone().into());
                        if new_id {
                            self.pos_s = 0.0;
                            self.dur_s = track.duration_s.max(0.0);
                            w.set_track_progress(0.0);
                            w.set_track_pos_text("0:00".into());
                            w.set_track_rem_text(format_remaining(0.0, self.dur_s).into());
                            w.set_track_dur_text(format_duration(self.dur_s).into());
                            w.set_player_expanded(true);
                        }
                        let cover_url = track.cover_url.clone();
                        self.track = Some(track);
                        self.start_cover_fetch(w, cover_url);
                    }
                    None => {
                        self.track = None;
                        self.cover_url.clear();
                        self.cover_gen = self.cover_gen.wrapping_add(1);
                        self.cover_palette = None;
                        w.set_has_track(false);
                        w.set_player_expanded(false);
                        w.set_playing(false);
                        w.set_has_cover_image(false);
                        w.set_cover_image(Image::default());
                        w.set_mini_cover_image(Image::default());
                        self.apply_player_palette(w);
                    }
                }
            }
            Event::Playing(p) => {
                w.set_playing(p);
            }
            Event::Position { pos_s, dur_s } => {
                self.pos_s = pos_s.max(0.0);
                if dur_s > 0.0 {
                    self.dur_s = dur_s;
                }
                let frac = if self.dur_s > 0.0 {
                    (self.pos_s / self.dur_s).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                w.set_track_progress(frac);
                w.set_track_pos_text(format_duration(self.pos_s).into());
                w.set_track_rem_text(format_remaining(self.pos_s, self.dur_s).into());
                w.set_track_dur_text(format_duration(self.dur_s).into());
            }
            Event::Volume(_v) => {}
            Event::Timers(timers) => {
                self.timers = timers;
                self.update_timers_ui(w);
            }
            Event::Ringing(opt) => match opt {
                Some(r) => {
                    self.backlight.set_ringing(true, now);
                    self.sync_screen_off(w);
                    match r {
                        Ringing::Timer { label, .. } => {
                            w.set_ringing_kind("TIMER".into());
                            w.set_ringing_label(
                                (if label.is_empty() {
                                    "Timer finished".to_string()
                                } else {
                                    label
                                })
                                .into(),
                            );
                        }
                        Ringing::Alarm { label, .. } => {
                            w.set_ringing_kind("ALARM".into());
                            w.set_ringing_label(
                                (if label.is_empty() {
                                    "Alarm".to_string()
                                } else {
                                    label
                                })
                                .into(),
                            );
                        }
                        Ringing::Reminder { text, .. } => {
                            w.set_ringing_kind("REMINDER".into());
                            w.set_ringing_label(text.into());
                        }
                    }
                    w.set_ringing_active(true);
                }
                None => {
                    self.backlight.set_ringing(false, now);
                    w.set_ringing_active(false);
                }
            },
            Event::Recipe(opt_recipe) => {
                let same_recipe = match (&self.recipe, &opt_recipe) {
                    (Some(prev), Some(next)) => prev.title == next.title,
                    _ => false,
                };
                let photo_url = opt_recipe
                    .as_ref()
                    .map(|r| r.image_url.clone())
                    .unwrap_or_default();
                if !same_recipe {
                    self.recipe_step = 0;
                    w.set_recipe_ingredients_open(false);
                    w.set_recipe_photo_open(false);
                    w.set_recipe_scale_factor(1.0);
                    w.set_recipe_saved(false);
                } else if let Some(r) = &opt_recipe {
                    if !r.steps.is_empty() {
                        self.recipe_step = self.recipe_step.min(r.steps.len() - 1);
                    }
                }
                self.recipe = opt_recipe;
                self.update_recipe_ui(w);
                self.start_recipe_photo_fetch(w, photo_url);
            }
            Event::RecipeStep(idx) => {
                self.recipe_step = idx;
                self.update_recipe_ui(w);
            }
            Event::Toast(msg) => {
                // A wrong PIN is shown on the PIN pad itself, never as a toast.
                if !self.tools.pin_feedback(w, &msg, daily::now_ms()) {
                    self.show_toast(w, msg);
                }
            }
            Event::Caption {
                original,
                translated,
            } => {
                let visible = !original.is_empty() || !translated.is_empty();
                w.set_caption_original(original.into());
                w.set_caption_translated(translated.into());
                w.set_caption_visible(visible);
            }
            Event::Bluetooth { connected } => {
                w.set_bt_device(connected.unwrap_or_default().into());
            }
            Event::UiSettings(new_settings) => {
                let weather_changed = (new_settings.lat - self.settings.lat).abs() > 1e-4
                    || (new_settings.lon - self.settings.lon).abs() > 1e-4
                    || new_settings.fahrenheit != self.settings.fahrenheit
                    || new_settings.city != self.settings.city;
                self.settings = new_settings.clone();
                self.backlight.set_brightness(self.settings.brightness);
                self.apply_settings(w);
                self.update_clock(w);
                if weather_changed {
                    let _ = self.settings_tx.send(new_settings);
                }
            }
            Event::SoundAlert { kind, .. } => {
                self.show_toast(w, format!("Sound alert: {kind}"));
            }
            Event::Offline(off) => {
                w.set_offline(off);
            }
            Event::SunriseProgress(p) => self.set_sunrise(w, p, now),
            Event::MorningBadge(text) => {
                w.set_morning_badge(text.into());
            }
            Event::WallpaperChanged(path) => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.start_wallpaper_load(w, path.into(), true);
            }
            Event::VisionSettings {
                enabled,
                wake_owner_only,
                greet_on_face,
                ambient_dimming,
                away_mode,
                users_count,
            } => {
                w.set_vision_enabled(enabled);
                w.set_vision_owner_only(wake_owner_only);
                w.set_vision_greet(greet_on_face);
                w.set_vision_auto_dim(ambient_dimming);
                w.set_vision_away(away_mode);
                w.set_vision_users_count(users_count as i32);
            }
            Event::PhotoPreview { path } => {
                if let Ok(bytes) = std::fs::read(&path) {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let resized = img
                            .resize(pack::px(440), pack::px(210), FilterType::Triangle)
                            .to_rgba8();
                        let (rw, rh) = resized.dimensions();
                        let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                            resized.as_raw(),
                            rw,
                            rh,
                        );
                        w.set_photo_preview_image(Image::from_rgba8(buf));
                        w.set_photo_preview_has_image(true);
                    }
                }
                LAST_PHOTO_PATH.with(|p| *p.borrow_mut() = path);
                w.set_photo_preview_open(true);
            }
            Event::PhotoPreviewClose => {
                w.set_photo_preview_open(false);
            }
            Event::UpdateRequested { version, summary } => {
                w.set_update_version(version.into());
                w.set_update_summary(summary.into());
                w.set_update_modal_open(true);
            }
            Event::UpdateStatus(msg) => {
                self.show_toast(w, msg);
            }
            Event::FaceRecognized { name, known } => {
                if known && !name.is_empty() {
                    self.show_toast(w, format!("Hello, {name}"));
                }
            }
            // ---- 24-feature pack ----
            Event::WifiSetup(info) => {
                if info.active && self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                pack::apply_wifi(w, &info);
            }
            Event::SleepSound(kind) => {
                w.global::<Pack>().set_sleep_sound(kind.into());
            }
            Event::Power(info) => {
                pack::apply_power(w, &info);
            }
            Event::SystemStats(stats) => {
                pack::apply_system_stats(w, &stats);
            }
            Event::UiPrefs(prefs) => {
                self.pack.borrow_mut().set_prefs(w, prefs);
            }
            Event::FramePhotos(paths) => {
                self.pack.borrow_mut().set_photos(w, paths);
            }
            Event::Agenda { events, tasks } => {
                pack::apply_agenda(w, &events, &tasks);
            }
            Event::Mirror { on, frame_path } => {
                if on && self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.pack.borrow_mut().set_mirror(w, on, frame_path);
            }
            Event::HealthNudge(text) => {
                // Gentle by design: no sound, and it does not wake a sleeping screen.
                w.global::<Pack>().set_nudge_text(text.trim().into());
            }
            Event::TouchTest(on) => {
                if on && self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.pack.borrow_mut().set_touch_test(w, on);
            }
            Event::MeetingState {
                recording,
                summarizing,
                elapsed_s,
            } => {
                pack::apply_meeting_state(w, recording, summarizing, elapsed_s);
            }
            Event::MeetingSummaryReady {
                id,
                title,
                duration_s: _,
            } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.pack.borrow_mut().show_meeting_banner(w, id, &title);
            }
            // Bare signal: the list itself follows as `MeetingList`.
            Event::MeetingsUpdated => {}
            Event::MeetingList(meetings) => {
                pack::apply_meeting_list(w, &meetings);
            }
            Event::MeetingQa {
                id,
                question,
                answer,
                state,
                spoken,
            } => {
                self.pack
                    .borrow_mut()
                    .apply_meeting_qa(w, &id, &question, &answer, &state, spoken);
            }
            Event::MeetingDetail(detail) => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.pack.borrow_mut().open_meeting(w, &detail);
            }
            Event::PackagesUpdated(items) => pack::apply_packages(w, &items),
            Event::TravelUpdated(trips) => pack::apply_trips(w, &trips, Local::now()),
            Event::StudyCard(card) => {
                if card.is_some() && self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                pack::apply_study(w, card.as_ref());
            }
            Event::KnobHud { mode: _, text } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.show_hud(w, text);
            }
            // For the future PC link; nothing to show.
            Event::RadarPresence {
                present,
                target,
                distance_cm,
                ..
            } => {
                w.global::<Pack>()
                    .set_radar_text(pack::radar_text(present, target, distance_cm).into());
            }
            Event::DistanceUi { glance, touch } => {
                let pack = w.global::<Pack>();
                pack.set_glance_mode(glance);
                pack.set_touch_mode(touch);
            }
            Event::UrgentAlert { title, body } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.show_toast(w, format!("{title}: {body}"));
            }
            Event::TravelMode(on) => w.global::<Pack>().set_travel_mode(on),
            // PC link, listen-in badge and notification feed: the UI agent shows these.
            // Do Not Disturb: the PC chat is still kept, but nothing lights the screen or pops up.
            Event::PcChat { text } => {
                self.daily
                    .add_chat(w, &text, false, &Local::now().format("%H:%M").to_string());
                if !w.global::<Pack>().get_dnd() {
                    if self.backlight.wake(now) {
                        self.sync_screen_off(w);
                    }
                    self.show_toast(w, format!("PC: {}", daily::one_line(&text, 80)));
                }
            }
            Event::PcDrop { .. } | Event::PcScreenshot { .. } if w.global::<Pack>().get_dnd() => {}
            Event::PcDrop { kind, content } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.show_toast(
                    w,
                    format!("From PC ({kind}): {}", daily::one_line(&content, 70)),
                );
            }
            Event::PcScreenshot { .. } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.show_toast(w, "Screenshot from the PC saved".to_string());
            }
            Event::ListenIn(on) => {
                if on && self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.daily.set_listen_in(w, on);
            }
            // Feed items reach the screen through the slides service (Event::NotificationsUpdated).
            Event::Notification { .. } => {}
            // ---- Top-level slides ----
            Event::PcTelemetry {
                cpu_temp_c,
                gpu_temp_c,
                ram_used_mb,
                ram_total_mb,
                vram_used_mb,
                vram_total_mb,
                online,
            } => {
                self.slides.on_telemetry(
                    w,
                    cpu_temp_c,
                    gpu_temp_c,
                    ram_used_mb,
                    ram_total_mb,
                    vram_used_mb,
                    vram_total_mb,
                    online,
                    Local::now(),
                );
            }
            Event::PcJobDone {
                command,
                exit_code,
                duration_ms,
            } => {
                self.slides
                    .on_job_done(w, &command, exit_code, duration_ms, Local::now());
            }
            Event::NotificationsUpdated(items) => slides::apply_notes(w, &items, Local::now()),
            Event::CheatsheetsUpdated(list) => {
                slides::apply_sheets(w, &list);
                let open = self.slides.open_sheet.clone();
                if !open.is_empty() && !list.iter().any(|c| c.name == open) {
                    self.slides.open_sheet.clear();
                    slides::clear_sheet(w);
                }
                // Open the first sheet so the viewer is never empty.
                if self.slides.open_sheet.is_empty() {
                    if let Some(first) = list.first() {
                        self.slides.open_sheet = first.name.clone();
                        self.bus.send(Command::OpenCheatsheet(first.name.clone()));
                    }
                }
            }
            Event::CheatsheetOpened(view) => self.show_sheet(w, view),
            Event::DeckUpdated(tiles) => slides::apply_deck(w, &tiles),
            Event::MarketsUpdated(snap) => slides::apply_markets(w, &snap, Local::now()),
            // ---- Daily helpers (ui/daily.slint) ----
            // Tools tab events (services/tooltypes.rs): drawn by ui/tools/.
            ev @ (Event::TermOutput(_)
            | Event::Tunnels(_)
            | Event::SshQuick(_)
            | Event::SshDocker { .. }
            | Event::CinemaLibrary(_)
            | Event::CinemaPlayback(_)
            | Event::DisplayHandover { .. }
            | Event::UsbDrives(_)
            | Event::UsbEjectResult { .. }
            | Event::UsbVideosFound { .. }
            | Event::UsbImportList(_)
            | Event::UsbImportProgress(_)
            | Event::HotspotState(_)
            | Event::Mixer(_)
            | Event::Alarms(_)
            | Event::SelfTest(_)
            | Event::HealthReport(_)) => self.tools_event(w, ev),
            // The bedtime routine listens for it in the services.
            Event::AlarmDismissed => {}
            // School & Learning suite (drawn by `ui/school.rs`).
            ev @ (Event::School(_)
            | Event::Carry(_)
            | Event::PowerCountdown(_)
            | Event::Standby(_)
            | Event::MonitorPicker(_)
            | Event::TripCard(_)
            | Event::Lecture(_)
            | Event::StudyOverview(_)
            | Event::StudyHub(_)) => {
                match &ev {
                    Event::Standby(_) | Event::Carry(_) | Event::Lecture(_) => {
                        self.apply_screen_guard(w)
                    }
                    // The countdown must be seen: POWER held lights a guarded screen.
                    Event::PowerCountdown(Some(_)) => self.guard_wake(w),
                    _ => {}
                }
                self.school_event(w, ev);
            }
            Event::QrDrop {
                id: _,
                text,
                qr_png_path,
            } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.daily.show_qr_drop(w, &text, &qr_png_path);
            }
            Event::ClipboardHistory(entries) => self.daily.apply_clipboard(w, &entries),
            Event::GuestWifi {
                ssid,
                password,
                qr_png_path,
            } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.daily
                    .show_guest_wifi(w, &ssid, &password, &qr_png_path);
            }
            Event::InCall(on) => {
                if on && self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.daily.set_in_call(w, on);
            }
            Event::QuickCard { title, lines } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.daily.show_quick_card(w, &title, &lines);
            }
            // The progress itself arrives as SunriseProgress too (same value); this adds colour and brightness.
            Event::Sunrise {
                progress,
                brightness,
                rgb,
            } => {
                self.daily.apply_sunrise(w, brightness, rgb);
                self.set_sunrise(w, progress, now);
            }
            // Music library, audio options, offline AI and the privacy lock: ui/tools/.
            ev @ (Event::LibraryState(_)
            | Event::SummaryLanguage { .. }
            | Event::OfflineAi(_)
            | Event::OfflineAnswer { .. }
            | Event::LockState { .. }) => self.tools_event(w, ev),
        }
    }
}
