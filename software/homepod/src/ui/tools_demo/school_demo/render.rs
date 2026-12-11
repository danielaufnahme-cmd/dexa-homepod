//! Screenshot scenes of the School and Learning suite.

use super::*;

use super::content::{ask_answer, carry_view, hub_screen, trip_card};

/// Screens of the School & Learning suite (70..79).
pub fn render_school(window: &MinimalSoftwareWindow, w: &MainWindow, out_dir: &Path) -> Result<()> {
    use crate::ui::school::{apply, show_hub_front};
    let shot = |name: &str| render_to_png(window, &out_dir.join(name));
    let s = w.global::<crate::ui::School>();
    let recording = || {
        Event::Lecture(LectureView {
            recording: true,
            elapsed_s: 754,
            subject: "Physics".into(),
            markers: 2,
            ..Default::default()
        })
    };
    let school_on = || {
        Event::School(SchoolView {
            school_mode: true,
            manual: true,
            audio_muted: true,
            ..Default::default()
        })
    };

    // Home: school chip + Ask Dexa bar (shown only with school mode on); then a class being recorded
    school_reset(w);
    apply(w, school_on());
    shot("70_home_school_row.png")?;
    apply(w, recording());
    s.set_rec_panel(true);
    shot("70b_home_school_recording.png")?;

    // Tools launcher with the suite tiles
    school_reset(w);
    apply(w, Event::Carry(carry_view("carry")));
    let mut t = fresh(w);
    t.show(w);
    shot("71_tools_launcher_school_tiles.png")?;

    // Study Hub front page
    school_reset(w);
    apply(w, school_on());
    show_hub_front(w);
    shot("72_study_hub.png")?;
    apply(w, recording());
    shot("72b_study_hub_recording.png")?;

    // Tool screens
    school_reset(w);
    apply(
        w,
        Event::StudyHub(ask_answer("Why did the sign flip here?")),
    );
    shot("73_hub_ask_answer_formulas.png")?;
    s.set_kb_open(true);
    s.set_entry_text("and for R₃?".into());
    shot("73b_hub_input_keyboard.png")?;
    school_reset(w);
    apply(w, Event::StudyHub(hub_screen("drill")));
    shot("73c_hub_drill_options.png")?;
    apply(w, Event::StudyHub(hub_screen("reference")));
    shot("73d_hub_reference_table.png")?;
    apply(w, Event::StudyHub(hub_screen("rsvp")));
    shot("73e_hub_speed_reader.png")?;
    apply(
        w,
        Event::StudyHub(HubScreen {
            open: true,
            tool: "ask".into(),
            title: "Ask Dexa".into(),
            subtitle: "Why did the sign flip here?".into(),
            busy: true,
            progress: -1.0,
            ..Default::default()
        }),
    );
    shot("73f_hub_busy.png")?;

    // Ask Dexa modal
    school_reset(w);
    s.set_ask_open(true);
    s.set_entry_text("Why is ∫ x² dx = x³/3?".into());
    shot("74_ask_dexa_modal.png")?;

    // Carry panel, Deep Off, School Carry, trip card, monitor picker
    school_reset(w);
    apply(
        w,
        Event::Carry(CarryView {
            captive_url: "http://login.hotel.example/".into(),
            hdmi_connected: true,
            monitor_choice: "cinema".into(),
            ..carry_view("carry")
        }),
    );
    s.set_carry_open(true);
    shot("75_carry_panel.png")?;
    s.set_deep_off_confirm(true);
    shot("75b_carry_deep_off_confirm.png")?;
    s.set_deep_off_confirm(false);
    apply(
        w,
        Event::Carry(CarryView {
            battery_pct: 19.0,
            usb_on: false,
            usb_cut: true,
            thermal_warn: true,
            temp_c: 63.0,
            keep_wifi: true,
            runtime_label: "1 h 05 min (screen off)".into(),
            ..carry_view("school")
        }),
    );
    shot("75c_school_carry_panel_low_hot.png")?;
    w.set_night_mode(true);
    shot("75d_school_carry_panel_night.png")?;
    w.set_night_mode(false);
    // Carry off: the picker marks the default profile (Settings); Travel Mode switched on by itself
    apply(w, Event::Carry(carry_view("off")));
    shot("75e_carry_panel_off_default_school.png")?;
    w.global::<crate::ui::Pack>()
        .set_carry_profile("carry".into());
    w.global::<crate::ui::Pack>().set_travel_mode(true);
    shot("75f_carry_panel_off_default_carry_travel_on.png")?;
    apply(w, Event::Carry(carry_view("carry")));
    w.set_night_mode(true);
    shot("75g_carry_panel_carry_travel_night.png")?;
    w.set_night_mode(false);
    w.global::<crate::ui::Pack>().set_travel_mode(false);
    w.global::<crate::ui::Pack>()
        .set_carry_profile("school".into());
    apply(
        w,
        Event::Carry(CarryView {
            battery_pct: 19.0,
            usb_on: false,
            usb_cut: true,
            thermal_warn: true,
            temp_c: 63.0,
            keep_wifi: true,
            runtime_label: "1 h 05 min (screen off)".into(),
            ..carry_view("school")
        }),
    );
    apply(w, Event::TripCard(trip_card()));
    shot("76_trip_card.png")?;
    s.set_trip_open(false);
    apply(w, Event::Carry(carry_view("carry")));
    apply(w, Event::MonitorPicker(true));
    shot("77_monitor_picker.png")?;

    // POWER countdown
    school_reset(w);
    apply(w, Event::PowerCountdown(Some(3)));
    shot("79_power_countdown_3.png")?;
    apply(w, Event::PowerCountdown(Some(0)));
    shot("79b_power_countdown_0.png")?;
    school_reset(w);
    Ok(())
}
