//! The 24-feature pack: events reach the Pack global.

use super::*;
use slint::Model;

use super::fixture::Fixture;

/// One stretch of the wiring test, run in order by `ui_events_and_callbacks_wire_correctly`.
pub(super) fn pack_events(fx: &mut Fixture) {
    let win = &fx.win;
    let state = &fx.state;
    // ---- 24-feature pack: events reach the Pack global ----
    let pk = win.global::<Pack>();
    {
        let mut st = state.borrow_mut();
        st.handle_event(
            win,
            Event::UiPrefs(UiPrefs {
                clock_face: "analog".into(),
                slideshow: true,
                slideshow_interval_s: 9,
                auto_location: true,
                dnd: true,
                sleep_minutes: 45,
                sleep_sound: "ocean".into(),
                bedtime: true,
                carry_profile: "carry".into(),
                action_button: "camera".into(),
            }),
        );
        assert_eq!(
            pk.get_action_button(),
            "camera",
            "the Settings chip follows the prefs"
        );
        assert!(
            pk.get_dnd() && pk.get_bedtime(),
            "the DND pill and the Bedtime tile follow the prefs"
        );
        assert_eq!(
            pk.get_carry_profile(),
            "carry",
            "the Carry switch and the Settings chip follow the prefs"
        );
        assert_eq!(pk.get_sleep_minutes(), 45);
        assert_eq!(pk.get_clock_face(), "analog");
        assert!(pk.get_slideshow() && pk.get_auto_location());
        // An unknown face from a newer service falls back to the default look.
        st.handle_event(
            win,
            Event::UiPrefs(UiPrefs {
                clock_face: "sundial".into(),
                ..UiPrefs::default()
            }),
        );
        assert_eq!(pk.get_clock_face(), "modern");
        // A face that was removed (an old prefs file) also falls back to Modern.
        st.handle_event(
            win,
            Event::UiPrefs(UiPrefs {
                clock_face: "flip".into(),
                ..UiPrefs::default()
            }),
        );
        assert_eq!(pk.get_carry_profile(), "school");
        st.handle_event(
            win,
            Event::UiPrefs(UiPrefs {
                carry_profile: "teleport".into(),
                action_button: "aux".into(),
                ..UiPrefs::default()
            }),
        );
        assert_eq!(
            pk.get_carry_profile(),
            "school",
            "an unknown profile falls back to School"
        );
        assert_eq!(
            pk.get_action_button(),
            "knob_mode",
            "an unknown Action choice falls back"
        );
        assert_eq!(pk.get_clock_face(), "modern");
        assert!(!pk.get_slideshow());

        st.handle_event(win, Event::Power(demo_power()));
        assert!(pk.get_power_available());
        assert_eq!(pk.get_power_percent(), 82);
        assert_eq!(pk.get_power_text(), "7.4 W · 3:12 left");
        assert_eq!(pk.get_stats_battery().row_count(), 3);
        st.handle_event(win, Event::Power(PowerInfo::default()));
        assert!(!pk.get_power_available());
        assert_eq!(pk.get_stats_battery().row_count(), 0);
        st.handle_event(win, Event::SystemStats(demo_stats()));
        assert_eq!(pk.get_stats_system().row_count(), 5);
        assert_eq!(
            pk.get_stats_system().row_data(4).unwrap().value,
            "192.168.1.42"
        );

        let (events, tasks) = demo_agenda();
        st.handle_event(win, Event::Agenda { events, tasks });
        assert_eq!(pk.get_agenda_events().row_count(), 4);
        assert_eq!(pk.get_agenda_events().row_data(0).unwrap().label, "09:30");
        assert_eq!(pk.get_agenda_tasks().row_count(), 3);

        // Wi-Fi card: a missing QR file must not break the card.
        st.handle_event(
            win,
            Event::WifiSetup(WifiSetupInfo {
                qr_path: "/nonexistent/qr.png".into(),
                ..demo_wifi()
            }),
        );
        assert!(pk.get_wifi_active());
        assert!(!pk.get_wifi_has_qr());
        assert_eq!(pk.get_wifi_ssid(), "HomePod-Setup");
        st.handle_event(win, Event::WifiSetup(WifiSetupInfo::default()));
        assert!(!pk.get_wifi_active());

        st.handle_event(win, Event::SleepSound("rain".into()));
        assert_eq!(pk.get_sleep_sound(), "rain");
        st.handle_event(win, Event::HealthNudge("Time to stretch".into()));
        assert_eq!(pk.get_nudge_text(), "Time to stretch");

        // The two-line translator caption.
        st.handle_event(
            win,
            Event::Caption {
                original: "Ahoj".into(),
                translated: "Hello".into(),
            },
        );
        assert!(win.get_caption_visible());
        assert_eq!(win.get_caption_translated(), "Hello");
        st.handle_event(
            win,
            Event::Caption {
                original: String::new(),
                translated: String::new(),
            },
        );
        assert!(!win.get_caption_visible());

        // Mirror with a frame file that does not exist yet: view opens, no frame, no panic.
        st.handle_event(
            win,
            Event::Mirror {
                on: true,
                frame_path: "/nonexistent/mirror.jpg".into(),
            },
        );
        assert!(pk.get_mirror_on() && !pk.get_mirror_has_frame());
        assert!(!win.get_home_clean());
        st.handle_event(
            win,
            Event::Mirror {
                on: false,
                frame_path: String::new(),
            },
        );
        assert!(!pk.get_mirror_on());

        st.handle_event(win, Event::TouchTest(true));
        assert!(pk.get_touch_test());
        assert!(!win.get_home_clean());
        st.handle_event(win, Event::TouchTest(false));
        assert!(!pk.get_touch_test());
        st.handle_event(win, Event::FramePhotos(vec!["/nonexistent/a.jpg".into()]));
    }

    // Photo frame: starts only on the plain home screen with the preference on; anything else stops it.
    // The recipe from above is closed and its timers are done, as a user would before the home screen is plain again.
    {
        let mut st = state.borrow_mut();
        st.handle_event(win, Event::Recipe(None));
        st.handle_event(win, Event::Timers(vec![]));
        assert!(!win.get_recipe_visible() && win.get_timers_count() == 0);
    }
    {
        let st = state.borrow();
        let mut ps = st.pack.borrow_mut();
        ps.set_pref_local(win, "slideshow", "true");
        ps.set_photos(
            win,
            vec!["/nonexistent/a.jpg".into(), "/nonexistent/b.jpg".into()],
        );
        assert!(win.get_home_clean());
        let photo = SharedPixelBuffer::<Rgb8Pixel>::new(8, 8);
        let gen_id = ps.slide_gen();
        ps.slide_loaded(win, gen_id, "/nonexistent/a.jpg", Some(photo.clone()));
        assert!(pk.get_slideshow_active() && !pk.get_slide_front_b());
        ps.slide_loaded(win, gen_id, "/nonexistent/b.jpg", Some(photo));
        assert!(pk.get_slide_front_b());
        ps.tick_slideshow(win, Instant::now());
        assert!(pk.get_slideshow_active());
        win.set_settings_open(true);
        ps.tick_slideshow(win, Instant::now());
        assert!(!pk.get_slideshow_active());
        win.set_settings_open(false);
        ps.set_pref_local(win, "slideshow", "false");
    }
}
