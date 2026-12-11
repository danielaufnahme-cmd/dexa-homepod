//! Slint callbacks of the main window, forwarded as bus commands.

use super::*;

pub(super) fn wire_cmd(
    st: &Rc<RefCell<UiState>>,
    win: &MainWindow,
    bind: impl FnOnce(&MainWindow, Box<dyn Fn()>),
    cmd: Command,
) {
    let st = st.clone();
    let weak = win.as_weak();
    bind(
        win,
        Box::new(move || {
            if let Some(w) = weak.upgrade() {
                st.borrow_mut().emit_ui_cmd(&w, cmd.clone());
            }
        }),
    );
}

pub(super) fn wire_callbacks(state: &Rc<RefCell<UiState>>, win: &MainWindow) {
    // School & Learning suite (`ui/school.rs`): its callbacks go out as commands through the same touch lock.
    {
        let st = state.clone();
        school::wire(
            win,
            Rc::new(move |w, cmd| {
                if let Ok(mut s) = st.try_borrow_mut() {
                    s.emit_ui_cmd(w, cmd);
                }
            }),
        );
    }
    wire_cmd(state, win, |w, f| w.on_touched(f), Command::Touched);
    wire_cmd(state, win, |w, f| w.on_prev_track(f), Command::MusicPrev);
    wire_cmd(
        state,
        win,
        |w, f| w.on_toggle_play(f),
        Command::MusicTogglePlay,
    );
    wire_cmd(state, win, |w, f| w.on_next_track(f), Command::MusicNext);
    wire_cmd(
        state,
        win,
        |w, f| w.on_recipe_start_timer(f),
        Command::RecipeStartStepTimer,
    );
    wire_cmd(
        state,
        win,
        |w, f| w.on_recipe_speak(f),
        Command::RecipeSpeakStep,
    );
    wire_cmd(
        state,
        win,
        |w, f| w.on_recipe_toggle_units(f),
        Command::RecipeToggleUnits,
    );
    wire_cmd(state, win, |w, f| w.on_recipe_save(f), Command::RecipeSave);
    wire_cmd(
        state,
        win,
        |w, f| w.on_confirm_update(f),
        Command::ConfirmUpdate,
    );
    wire_cmd(
        state,
        win,
        |w, f| w.on_cancel_update(f),
        Command::CancelUpdate,
    );

    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_photo_action(move |act| {
            let Some(w) = weak.upgrade() else { return };
            let path = LAST_PHOTO_PATH.with(|p| p.borrow().clone());
            w.set_photo_preview_open(false);
            let mut st = st.borrow_mut();
            match act.as_str() {
                "ask" if !path.is_empty() => {
                    st.emit_ui_cmd(
                        &w,
                        Command::AskClaudeVision {
                            path,
                            prompt: "Describe what is in this photo concisely in 1-2 spoken sentences.".into(),
                        },
                    );
                }
                "translate" if !path.is_empty() => {
                    st.emit_ui_cmd(
                        &w,
                        Command::AskClaudeVision {
                            path,
                            prompt: "Read any visible text in this photo and translate it naturally into English.".into(),
                        },
                    );
                }
                // #11 Scan Document from the photo just taken
                "scan" if !path.is_empty() => {
                    st.emit_ui_cmd(&w, Command::ScanDocument { path });
                }
                "flashcards" if !path.is_empty() => {
                    st.emit_ui_cmd(&w, Command::MakeFlashcards { path });
                }
                "save" => {
                    st.show_toast(&w, "Photo saved".into());
                }
                _ => {}
            }
        });
    }

    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_toggle_night_mode(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            st.night_mode = !st.night_mode;
            let on = st.night_mode;
            w.set_night_mode(on);
            st.backlight.set_night_mode(on);
            st.apply_player_palette(&w);
            st.emit_ui_cmd(&w, Command::SetNightMode(on));
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_expand_player(move || {
            let Some(w) = weak.upgrade() else { return };
            w.set_player_expanded(true);
            st.borrow_mut().emit_ui_cmd(&w, Command::ExpandPlayer);
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_minimize_player(move || {
            let Some(w) = weak.upgrade() else { return };
            w.set_player_expanded(false);
            st.borrow_mut().emit_ui_cmd(&w, Command::MinimizePlayer);
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_seek_to(move |frac| {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            if st.backlight.wake(Instant::now()) {
                st.sync_screen_off(&w);
            }
            let frac = frac.clamp(0.0, 1.0);
            if st.dur_s > 0.0 {
                let target_s = frac as f64 * st.dur_s;
                st.pos_s = target_s;
                w.set_track_progress(frac);
                w.set_track_pos_text(format_duration(target_s).into());
                w.set_track_rem_text(format_remaining(target_s, st.dur_s).into());
                st.bus.send(Command::Seek(target_s));
            }
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_dismiss_ringing(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            st.backlight.set_ringing(false, Instant::now());
            st.sync_screen_off(&w);
            w.set_ringing_active(false);
            st.bus.send(Command::DismissRinging);
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_snooze_ringing(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            st.backlight.set_ringing(false, Instant::now());
            st.sync_screen_off(&w);
            w.set_ringing_active(false);
            st.bus.send(Command::Snooze);
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_recipe_goto(move |idx| {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            let target = idx.max(0) as usize;
            st.recipe_step = target;
            st.update_recipe_ui(&w);
            st.emit_ui_cmd(&w, Command::RecipeGoto(target));
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_recipe_close(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            st.recipe = None;
            st.recipe_image_url.clear();
            st.recipe_photo_gen = st.recipe_photo_gen.wrapping_add(1);
            w.set_recipe_has_photo(false);
            w.set_recipe_photo(Image::default());
            st.update_recipe_ui(&w);
            st.emit_ui_cmd(&w, Command::RecipeClose);
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_recipe_scale(move |factor| {
            let Some(w) = weak.upgrade() else { return };
            st.borrow_mut()
                .emit_ui_cmd(&w, Command::RecipeScale(factor));
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_toggle_24h(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            st.settings.use_24h = !st.settings.use_24h;
            w.set_setting_24h(st.settings.use_24h);
            let _ = config::save_state("ui", &st.settings);
            st.update_clock(&w);
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_toggle_auto_night(move || {
            let Some(w) = weak.upgrade() else { return };
            let next = !w.get_setting_auto_night();
            w.set_setting_auto_night(next);
            let st = st.borrow_mut();
            st.bus.emit(Event::Toast(format!(
                "Auto night mode: {}",
                if next { "on" } else { "manual" }
            )));
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_toggle_sound_guard(move || {
            let Some(w) = weak.upgrade() else { return };
            let next = !w.get_setting_sound_guard();
            w.set_setting_sound_guard(next);
            st.borrow_mut()
                .emit_ui_cmd(&w, Command::SetSoundGuard(next));
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_set_display_mode(move |mode| {
            let Some(w) = weak.upgrade() else { return };
            // A picked segment: exactly one command with the chosen mode.
            let Some(next_mode) = display_mode_from_label(&mode) else {
                return;
            };
            if w.get_setting_display_mode() == mode {
                return;
            }
            w.set_setting_display_mode(mode);
            st.borrow_mut()
                .emit_ui_cmd(&w, Command::SetDisplayMode(next_mode));
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_toggle_vision(move |key| {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            if key == "users" {
                // Users need a face photo, so they are added in the web panel.
                st.show_toast(&w, "Add users at http://homepod:8080".into());
            } else {
                // The service saves it and answers with Event::VisionSettings, which updates the chips.
                st.emit_ui_cmd(&w, Command::ToggleVisionSetting(key.to_string()));
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_set_eq_preset(move |label| {
            let Some(w) = weak.upgrade() else { return };
            // Applied once, straight to the chosen preset (no audible in-between presets).
            let Some(eq) = eq_preset_from_label(&label) else {
                return;
            };
            crate::voice::tts::set_eq_preset(eq);
            w.set_setting_eq_preset(label);
        });
    }
    wire_pack_callbacks(state, win);
}

/// The display mode behind a Settings segment ("Off", "TouchWake", "AlwaysOn").
pub(crate) fn display_mode_from_label(label: &str) -> Option<crate::bus::DisplayMode> {
    match label {
        "Off" => Some(crate::bus::DisplayMode::Off),
        "TouchWake" => Some(crate::bus::DisplayMode::TouchWake),
        "AlwaysOn" => Some(crate::bus::DisplayMode::AlwaysOn),
        _ => None,
    }
}

/// The sound preset behind a Settings segment ("Normal", "Bass", "Voice", "LateNight").
pub(crate) fn eq_preset_from_label(label: &str) -> Option<crate::voice::tts::EqPreset> {
    use crate::voice::tts::EqPreset;
    match label {
        "Normal" => Some(EqPreset::Normal),
        "Bass" => Some(EqPreset::Bass),
        "Voice" => Some(EqPreset::Voice),
        "LateNight" => Some(EqPreset::LateNight),
        _ => None,
    }
}
