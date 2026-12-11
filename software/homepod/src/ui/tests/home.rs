//! Home screen: clock, hardware-layer events, timers, recipe and the player callbacks.

use super::*;
use slint::Model;

use super::fixture::Fixture;

/// One stretch of the wiring test, run in order by `ui_events_and_callbacks_wire_correctly`.
pub(super) fn clock_and_player(fx: &mut Fixture) {
    let win = &fx.win;
    let state = &fx.state;
    let cmd_rx = &mut fx.cmd_rx;
    // New clock/home events
    {
        let mut st = state.borrow_mut();
        st.handle_event(win, Event::Offline(true));
        assert!(win.get_offline());
        st.handle_event(win, Event::MorningBadge("Package arrives today".into()));
        assert_eq!(win.get_morning_badge(), "Package arrives today");
        st.handle_event(win, Event::SunriseProgress(0.6));
        assert!((win.get_sunrise_progress() - 0.6).abs() < 1e-4);
    }

    // Pi 5 hardware layer events
    {
        let mut st = state.borrow_mut();
        st.handle_event(
            win,
            Event::KnobHud {
                mode: "Volume".into(),
                text: "Volume 58%".into(),
            },
        );
        let pk = win.global::<Pack>();
        assert!(pk.get_hud_visible());
        assert_eq!(pk.get_hud_text(), "Volume 58%");
        st.handle_event(
            win,
            Event::DistanceUi {
                glance: true,
                touch: false,
            },
        );
        assert!(pk.get_glance_mode() && !pk.get_touch_mode());
        st.handle_event(win, Event::TravelMode(true));
        assert!(pk.get_travel_mode());
        st.handle_event(
            win,
            Event::RadarPresence {
                present: true,
                target: crate::bus::TargetKind::Dog,
                distance_cm: 90,
                moving: None,
                stationary: None,
                confidence: 0.8,
            },
        );
        assert_eq!(pk.get_radar_text(), "dog 90 cm");
    }
    // The Travel Mode switch (Carry panel) sends the command.
    while cmd_rx.try_recv().is_ok() {}
    win.global::<Pack>().invoke_set_travel(true);
    assert_eq!(cmd_rx.try_recv().ok(), Some(Command::SetTravelMode(true)));

    // Multi-timers sorted by ends_at + recipe_active_timer
    let now = Local::now();
    {
        let mut st = state.borrow_mut();
        st.handle_event(
            win,
            Event::Timers(vec![
                Timer {
                    id: 2,
                    label: "Sauce".into(),
                    ends_at: now + chrono::Duration::seconds(600),
                    total_s: 900,
                },
                Timer {
                    id: 1,
                    label: "Pasta".into(),
                    ends_at: now + chrono::Duration::seconds(120),
                    total_s: 300,
                },
            ]),
        );
        assert_eq!(win.get_timers_count(), 2);
        assert_eq!(win.get_timer_label(), "Pasta");
        assert_eq!(win.get_second_timer_label(), "Sauce");
        assert!(!win.get_recipe_active_timer().is_empty());
    }

    // Recipe ingredients & callbacks
    {
        let mut st = state.borrow_mut();
        st.handle_event(
            win,
            Event::Recipe(Some(Recipe {
                title: "Salmon".into(),
                source: "test".into(),
                image_url: String::new(),
                servings: "2 serv".into(),
                total_time: "20 min".into(),
                ingredients: vec!["2 fillets".into(), "1 tbsp butter".into()],
                steps: vec![crate::bus::RecipeStep {
                    text: "Sear".into(),
                    timer_s: Some(240),
                }],
            })),
        );
        assert!(win.get_recipe_visible());
        assert_eq!(win.get_recipe_ingredients().row_count(), 2);
        assert_eq!(win.get_recipe_step_timer(), "04:00 timer");
    }

    // Player & Recipe touch callbacks emit expected Bus Commands
    win.invoke_prev_track();
    win.invoke_toggle_play();
    win.invoke_next_track();
    win.invoke_recipe_start_timer();
    win.invoke_recipe_speak();
    win.invoke_recipe_scale(2.0);
    win.invoke_recipe_toggle_units();
    win.invoke_recipe_save();

    let mut received = Vec::new();
    while let Ok(cmd) = cmd_rx.try_recv() {
        received.push(cmd);
    }
    assert_eq!(
        received,
        vec![
            Command::MusicPrev,
            Command::MusicTogglePlay,
            Command::MusicNext,
            Command::RecipeStartStepTimer,
            Command::RecipeSpeakStep,
            Command::RecipeScale(2.0),
            Command::RecipeToggleUnits,
            Command::RecipeSave,
        ]
    );
}
