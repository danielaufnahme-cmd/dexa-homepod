//! Showcase screens of the meeting recorder: REC pill, banner, summary overlay, Ask tab and the Meetings tool.

use super::ShotCtx;
use super::*;

/// Renders every meeting recorder screen.
pub(super) fn shoot_meeting_screens(ctx: &ShotCtx) -> Result<()> {
    let (window, w, out_dir) = (ctx.window, ctx.w, ctx.out_dir);
    let (pw, ph) = ctx.screen;
    let cover_demo = ctx.cover_demo;
    let cover_pal = ctx.cover_pal;
    let p = w.global::<Pack>();
    let shot = |name: &str| render_to_png(window, &out_dir.join(name));
    // Meeting recorder: REC pill on the clock, on a card with every other pill, over the player
    reset_window_defaults(w);
    pack::apply_meeting_state(w, true, false, 252);
    shot("33_meeting_rec_clock.png")?;
    apply_demo_home_data(w);
    p.set_home_page(1);
    w.set_muted(true);
    w.set_offline(true);
    w.set_bt_device("AirPods Pro".into());
    pack::apply_meeting_state(w, true, false, 3725);
    shot("33b_meeting_rec_card_all_pills.png")?;
    w.set_offline(false);
    shot("33i_meeting_rec_card_three_pills.png")?;
    reset_window_defaults(w);
    show_demo_player(w, cover_demo, cover_pal);
    pack::apply_meeting_state(w, true, false, 252);
    shot("33c_meeting_rec_player.png")?;
    reset_window_defaults(w);
    pack::apply_meeting_state(w, false, true, 0);
    shot("33e_meeting_summarizing.png")?;
    show_demo_player(w, cover_demo, cover_pal);
    shot("33f_meeting_summarizing_player.png")?;
    reset_window_defaults(w);
    w.set_night_mode(true);
    pack::apply_meeting_state(w, true, false, 252);
    shot("33g_meeting_rec_night.png")?;

    // "Summary Ready" banner (short and very long title; over the player)
    reset_window_defaults(w);
    p.set_meeting_banner_title("Weekly planning".into());
    p.set_meeting_banner(true);
    shot("34_meeting_banner.png")?;
    p.set_meeting_banner_title(demo_meetings()[0].title.as_str().into());
    shot("34b_meeting_banner_long_title.png")?;
    show_demo_player(w, cover_demo, cover_pal);
    shot("34c_meeting_banner_player.png")?;

    // Summary overlay: long content, action items (one "Added"), transcript, empty sections
    reset_window_defaults(w);
    let detail = demo_meeting_detail("m-0412");
    let actions = |d: &MeetingDetail, added: usize| {
        ModelRc::new(VecModel::from(pack::meeting_actions(d, |i| i == added)))
    };
    pack::apply_meeting_detail(w, &detail, actions(&detail, usize::MAX));
    shot("35_meeting_summary.png")?;
    let short = MeetingDetail {
        title: "Weekly planning".into(),
        date: "2026-12-07 09:30".into(),
        duration_s: 1105,
        key_points: vec!["The newsletter moves to Thursday.".into()],
        decisions: Vec::new(),
        ..detail.clone()
    };
    pack::apply_meeting_detail(w, &short, actions(&short, 0));
    shot("35b_meeting_summary_actions.png")?;
    pack::apply_meeting_detail(w, &detail, actions(&detail, usize::MAX));
    p.set_meeting_tab(1);
    shot("35c_meeting_transcript.png")?;
    let empty = MeetingDetail {
        id: "m-empty".into(),
        title: "Quick sync".into(),
        date: "2026-12-08 16:20".into(),
        duration_s: 48,
        ..Default::default()
    };
    pack::apply_meeting_detail(w, &empty, actions(&empty, usize::MAX));
    shot("35d_meeting_summary_empty.png")?;
    p.set_meeting_tab(1);
    shot("35e_meeting_transcript_empty.png")?;
    // The Ask tab: empty, a typed and a spoken question answered, listening, typing with the keyboard
    {
        let ps = pack::PackState::new((pw, ph));
        let mut st = ps.borrow_mut();
        st.open_meeting(w, &detail);
        p.set_meeting_tab(2);
        shot("35g_meeting_ask_empty.png")?;
        let q1 = "When does the work start?";
        p.set_meeting_ask_text(q1.into());
        let _ = st.meeting_ask_send(w);
        st.apply_meeting_qa(
            w,
            &detail.id,
            q1,
            &demo_meeting_answer(q1),
            "answered",
            false,
        );
        let q2 = "Why did the quote go up?";
        st.apply_meeting_qa(w, &detail.id, q2, "", "thinking", true);
        st.apply_meeting_qa(
            w,
            &detail.id,
            q2,
            &demo_meeting_answer(q2),
            "answered",
            true,
        );
        shot("35h_meeting_ask_answers.png")?;
        st.apply_meeting_qa(w, &detail.id, "", "", "listening", true);
        shot("35i_meeting_ask_listening.png")?;
        st.apply_meeting_qa(w, &detail.id, "", "", "idle", true);
        p.set_meeting_ask_kb(true);
        p.set_meeting_ask_text("What about the oak worktop".into());
        shot("35j_meeting_ask_typing.png")?;
        p.set_meeting_ask_kb(false);
        p.set_meeting_ask_text("".into());
    }
    w.set_night_mode(true);
    pack::apply_meeting_detail(w, &short, actions(&short, 0));
    shot("35f_meeting_summary_night.png")?;

    // The Meetings tool on the Tools / Info grid (filled, while recording, empty)
    let show_meetings = || {
        let t = w.global::<Tools>();
        t.set_tool("meetings".into());
        t.set_open(true);
    };
    reset_window_defaults(w);
    show_meetings();
    pack::apply_meeting_list(w, &demo_meetings());
    shot("36_meeting_history.png")?;
    pack::apply_meeting_state(w, true, false, 252);
    shot("36b_meeting_history_recording.png")?;
    reset_window_defaults(w);
    show_meetings();
    shot("36c_meeting_history_empty.png")?;
    w.global::<Tools>().set_open(false);
    w.global::<Tools>().set_tool("".into());
    w.set_settings_open(true);
    w.set_simulator_mode(true);
    w.set_settings_tab(SETTINGS_TAB_DEMO);
    shot("36d_settings_demo_tab.png")?;
    w.set_simulator_mode(false);
    Ok(())
}
