//! Simulator view switcher (`sim-open-view`): jumps to any card, face or overlay with demo data.

use super::apply::apply_recipe;
use super::state::SharedSim;
use super::*;

/// Registers `on_sim_open_view`.
pub(super) fn wire_view_switcher(
    win: &MainWindow,
    sim: &SharedSim,
    dish_img: &Image,
    pack_state: &Rc<RefCell<pack::PackState>>,
    sim_daily: &Rc<RefCell<daily::DailyUi>>,
) {
    let sim = sim.clone();
    let weak = win.as_weak();
    let dish = dish_img.clone();
    let sim_pack = pack_state.clone();
    let sim_daily = sim_daily.clone();
    win.on_sim_open_view(move |view| {
        let Some(w) = weak.upgrade() else { return };
        open_view(&w, view.as_str(), &sim, &dish, &sim_pack, &sim_daily);
    });
}

/// Resets the transient overlays, then shows view `v`.
fn open_view(
    w: &MainWindow,
    v: &str,
    sim: &SharedSim,
    dish: &Image,
    sim_pack: &Rc<RefCell<pack::PackState>>,
    sim_daily: &Rc<RefCell<daily::DailyUi>>,
) {
    w.set_recipe_visible(false);
    w.set_ringing_active(false);
    w.set_caption_visible(false);
    w.set_player_expanded(false);
    if v == "recipe" {
        let s = sim.borrow();
        apply_recipe(w, &s, dish);
        w.set_recipe_visible(true);
    } else if v == "timers" {
        let mut s = sim.borrow_mut();
        s.timer_secs = Some(272);
        s.timer_total = 440;
        s.second_timer_secs = Some(675);
        w.set_timers_count(2);
        w.set_timer_label("Pasta".into());
        w.set_timer_remaining("04:32".into());
        w.set_timer_progress(0.38);
        w.set_second_timer_label("Sauce".into());
        w.set_second_timer_remaining("11:15".into());
    } else if v == "alarm" {
        w.set_ringing_active(true);
        w.set_ringing_label("Morning Wake-up".into());
    } else if v == "captions" {
        w.set_caption_visible(true);
        w.set_caption_original("Kde je nejbližší vlakové nádraží?".into());
        w.set_caption_translated("Where is the nearest train station?".into());
    } else {
        open_pack_view(w, v, sim, dish, sim_pack, sim_daily);
    }
}

/// Views of the 24-feature pack, the meeting recorder and the daily helpers.
fn open_pack_view(
    w: &MainWindow,
    v: &str,
    sim: &SharedSim,
    dish: &Image,
    sim_pack: &Rc<RefCell<pack::PackState>>,
    sim_daily: &Rc<RefCell<daily::DailyUi>>,
) {
    let p = w.global::<Pack>();
    match v {
        "wifi" => {
            pack::apply_wifi(w, &demo_wifi());
            p.set_wifi_qr(synthetic_qr_image());
            p.set_wifi_has_qr(true);
            // No services here: the card closes by itself after a while.
            let weak = w.as_weak();
            slint::Timer::single_shot(Duration::from_secs(8), move || {
                if let Some(w) = weak.upgrade() {
                    w.global::<Pack>().set_wifi_active(false);
                }
            });
        }
        "slideshow" => {
            let mut ps = sim_pack.borrow_mut();
            ps.set_pref_local(w, "slideshow", "true");
            p.set_home_page(0);
            w.set_timers_count(0);
            sim.borrow_mut().timer_secs = None;
            ps.start_slideshow_now(w);
        }
        "mirror" => {
            let frame = demo_photo_paths().into_iter().next().unwrap_or_default();
            sim_pack.borrow_mut().set_mirror(w, true, frame);
        }
        "nudge" => {
            p.set_nudge_text(
                "You have been sitting for an hour. Time for a short stretch and a glass of water."
                    .into(),
            );
        }
        "touchtest" => sim_pack.borrow_mut().set_touch_test(w, true),
        "scan" => {
            w.set_photo_preview_image(dish.clone());
            w.set_photo_preview_has_image(true);
            w.set_photo_preview_open(true);
        }
        "sunrise" => {
            p.set_home_page(0);
            sim.borrow_mut().sunrise = Some(0.0);
        }
        "battery" => {
            // Flip between a battery and "No battery sensor", and show the System Info tool.
            let next = if p.get_power_available() {
                PowerInfo::default()
            } else {
                demo_power()
            };
            pack::apply_power(w, &next);
            let tl = w.global::<Tools>();
            tl.set_tool("stats".into());
            tl.set_open(true);
        }
        // Meeting recorder: pill (tap it to stop), pill over the player, "Summarizing…"
        "meeting-rec" | "meeting-player" => {
            sim.borrow_mut().meeting_secs = Some(252);
            pack::apply_meeting_state(w, true, false, 252);
            w.set_player_expanded(v == "meeting-player" && w.get_has_track());
        }
        "meeting-summarizing" => {
            sim.borrow_mut().meeting_secs = None;
            pack::apply_meeting_state(w, false, !p.get_meeting_summarizing(), 0);
        }
        "meeting-banner" => {
            pack::apply_meeting_list(w, &demo_meetings());
            let m = demo_meetings().remove(0);
            sim_pack.borrow_mut().show_meeting_banner(w, m.id, &m.title);
        }
        "meeting-summary" | "meeting-transcript" => {
            sim_pack
                .borrow_mut()
                .open_meeting(w, &demo_meeting_detail("m-0412"));
            p.set_meeting_tab(if v == "meeting-transcript" { 1 } else { 0 });
        }
        "study" => {
            let mut c = demo_study_cards().remove(0);
            c.revealed = false;
            pack::apply_study(w, Some(&c));
        }
        "qr-drop" => show_demo_qr_drop(w, &mut sim_daily.borrow_mut(), DEMO_QR_LINK),
        "guest-wifi" => {
            sim_daily
                .borrow_mut()
                .show_guest_wifi(w, "HomePod Guest", "welcome-2026", "");
            p.set_qr_image(synthetic_qr_image());
            p.set_qr_has_image(true);
        }
        "clipboard" => {
            sim_daily.borrow_mut().apply_clipboard(w, &demo_clipboard());
            p.set_clip_open(true);
        }
        "call" => sim_daily.borrow_mut().set_in_call(w, !p.get_in_call()),
        "quick-card" => {
            sim_daily
                .borrow_mut()
                .show_quick_card(w, "Conversion", &demo_quick_card_lines())
        }
        "listen-in" => sim_daily.borrow_mut().set_listen_in(w, !p.get_listen_in()),
        "chat" => {
            let mut d = sim_daily.borrow_mut();
            for (text, out) in demo_chat() {
                d.add_chat(w, text, out, "14:07");
            }
            p.set_chat_open(true);
        }
        "meeting-empty" => {
            let d = MeetingDetail {
                id: "m-empty".into(),
                title: "Quick sync".into(),
                date: "2026-12-08 16:20".into(),
                duration_s: 48,
                ..Default::default()
            };
            sim_pack.borrow_mut().open_meeting(w, &d);
        }
        "meeting-history" | "meeting-history-empty" => {
            let list = if v == "meeting-history" {
                demo_meetings()
            } else {
                Vec::new()
            };
            pack::apply_meeting_list(w, &list);
            let t = w.global::<Tools>();
            t.set_tool("meetings".into());
            t.set_open(true);
        }
        _ => {}
    }
}
