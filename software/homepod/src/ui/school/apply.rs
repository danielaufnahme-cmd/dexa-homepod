//! Events to screen: fills the `School` global from every school event.

use slint::ComponentHandle;
use slint::SharedString;

use crate::bus::Event;
use crate::services::schooltypes::{
    CarryView, HubScreen, LectureView, SchoolView, StudyOverview, TripCard,
};
use crate::ui::{
    BalanceUi, BundleUi, HubBlockUi, HubChipUi, MainWindow, NoteUi, PairUi, PhraseUi, ProposalUi,
    School,
};

use super::format::{capitalized, fmt_elapsed, fmt_minutes, joined, model, ss};
use super::formula::{pretty_formula, pretty_inline};
use super::tiles::set_tiles;

/// One suite event for the window.
pub fn apply(w: &MainWindow, ev: Event) {
    let s = w.global::<School>();
    match ev {
        Event::School(v) => apply_school(&s, &v),
        Event::Carry(v) => apply_carry(&s, &v),
        Event::PowerCountdown(n) => s.set_countdown(n.map(i32::from).unwrap_or(-1)),
        Event::Standby(on) => s.set_standby(on),
        // The only place that opens the Car Dashboard.
        Event::MonitorPicker(on) => s.set_monitor_picker(on),
        Event::TripCard(t) => apply_trip(&s, &t),
        Event::Lecture(v) => apply_lecture(&s, &v),
        Event::StudyOverview(v) => {
            apply_overview(&s, &v);
            set_tiles(w);
        }
        Event::StudyHub(v) => apply_screen(&s, &v),
        _ => {}
    }
}

fn apply_school(s: &School, v: &SchoolView) {
    s.set_school_mode(v.school_mode);
    s.set_scheduled(v.scheduled);
    s.set_allow_sound(v.allow_sound);
    s.set_audio_muted(v.audio_muted);
}

fn apply_carry(s: &School, v: &CarryView) {
    s.set_carry_mode(ss(if v.mode.is_empty() {
        "off"
    } else {
        v.mode.as_str()
    }));
    s.set_on_battery(v.on_battery);
    s.set_battery_pct(v.battery_pct.round().clamp(0.0, 100.0) as i32);
    s.set_draw_text(ss(format!("{:.1} W", v.draw_w)));
    s.set_runtime_label(ss(&v.runtime_label));
    s.set_temp_text(ss(format!("{:.0} °C", v.temp_c)));
    s.set_thermal_warn(v.thermal_warn);
    s.set_pretrip(v.pretrip_charge);
    s.set_charge_limit(v.charge_limit_pct as i32);
    s.set_usb_on(v.usb_on);
    s.set_usb_text(ss(format!("≈ {:.1} W", v.usb_watts)));
    s.set_usb_cut(v.usb_cut);
    s.set_sun_boost(v.sun_boost);
    s.set_offline_first(v.offline_first);
    s.set_screen_off_audio(v.screen_off_audio);
    s.set_tethered(v.tethered);
    s.set_hotel_router(v.hotel_router);
    s.set_captive_url(ss(&v.captive_url));
    s.set_privacy_lock(v.privacy_lock);
    s.set_hdmi(v.hdmi_connected);
    s.set_monitor_choice(ss(&v.monitor_choice));
    s.set_keep_wifi(v.keep_wifi);
    s.set_carry_note(ss(&v.note));
    if v.mode != "carry" && v.mode != "school" {
        s.set_deep_off_confirm(false);
    }
}

fn apply_trip(s: &School, t: &TripCard) {
    s.set_trip_hotel(ss(&t.hotel_name));
    s.set_trip_address(ss(&t.hotel_address));
    s.set_trip_bookings(model(t.bookings.iter().map(ss).collect()));
    s.set_trip_emergency(model(
        t.emergency
            .iter()
            .map(|(l, n)| PairUi {
                label: ss(l),
                value: ss(n),
            })
            .collect(),
    ));
    s.set_trip_phrases(model(
        t.phrases
            .iter()
            .map(|p| PhraseUi {
                en: ss(&p.en),
                es: ss(&p.es),
                de: ss(&p.de),
                cs: ss(&p.cs),
            })
            .collect(),
    ));
    s.set_trip_open(true);
}

fn apply_lecture(s: &School, v: &LectureView) {
    s.set_rec(v.recording);
    s.set_rec_processing(v.processing && !v.recording);
    s.set_rec_time(ss(fmt_elapsed(v.elapsed_s)));
    s.set_rec_subject(ss(&v.subject));
    s.set_rec_markers(v.markers as i32);
    s.set_rec_progress(ss(if v.chunks_total > 0 {
        format!("{} / {}", v.chunks_done, v.chunks_total)
    } else {
        String::new()
    }));
    if !v.recording {
        s.set_rec_panel(false);
    }
}

fn apply_overview(s: &School, v: &StudyOverview) {
    let bundles = v
        .bundles
        .iter()
        .map(|b| BundleUi {
            uid: ss(&b.uid),
            label: ss(if b.label.is_empty() {
                &b.title
            } else {
                &b.label
            }),
            sub: ss(joined(&[
                if b.label.is_empty() {
                    ""
                } else {
                    b.title.as_str()
                },
                b.date.as_str(),
            ])),
            stage: if matches!(b.prep_stage, 7 | 3 | 1) {
                i32::from(b.prep_stage)
            } else {
                0
            },
        })
        .collect();
    s.set_bundles(model(bundles));
    let notes = v
        .notes
        .iter()
        .map(|n| NoteUi {
            path: ss(&n.path),
            title: ss(if n.topic.is_empty() {
                &n.path
            } else {
                &n.topic
            }),
            sub: ss(joined(&[n.subject.as_str(), n.date.as_str()])),
            hints: n.exam_hints as i32,
        })
        .collect();
    s.set_notes(model(notes));
    let proposals = v
        .proposals
        .iter()
        .map(|p| ProposalUi {
            id: ss(&p.id),
            title: ss(&p.title),
            sub: ss(joined(&[
                capitalized(&p.kind).as_str(),
                p.subject.as_str(),
                if p.date.is_empty() {
                    "no date given"
                } else {
                    p.date.as_str()
                },
            ])),
        })
        .collect();
    s.set_proposals(model(proposals));
    let most = v.balance.iter().map(|(_, m)| *m).max().unwrap_or(0).max(1);
    let balance = v
        .balance
        .iter()
        .map(|(subject, min)| BalanceUi {
            subject: ss(subject),
            minutes: ss(fmt_minutes(*min)),
            frac: *min as f32 / most as f32,
        })
        .collect();
    s.set_balance(model(balance));
}

/// The blocks of a tool screen as the list draws them: formulas readable, table rows split, options numbered.
pub fn block_rows(screen: &HubScreen) -> Vec<HubBlockUi> {
    let mut option = 0;
    screen
        .blocks
        .iter()
        .map(|b| {
            let mut row = HubBlockUi {
                kind: ss(&b.kind),
                text: SharedString::default(),
                cells: model(Vec::new()),
                index: 0,
            };
            match b.kind.as_str() {
                "formula" => row.text = ss(pretty_formula(&b.text)),
                "row" => {
                    row.cells = model(
                        b.text
                            .split('\t')
                            .map(|c| ss(pretty_inline(c.trim())))
                            .collect(),
                    )
                }
                "option" => {
                    row.text = ss(pretty_inline(&b.text));
                    row.index = option;
                    option += 1;
                }
                // An unknown kind is drawn as plain text rather than dropped.
                "text" | "heading" | "callout" | "exam" | "confused" | "question" | "good"
                | "bad" => row.text = ss(pretty_inline(&b.text)),
                _ => {
                    row.kind = ss("text");
                    row.text = ss(pretty_inline(&b.text));
                }
            }
            row
        })
        .collect()
}

pub(super) fn apply_screen(s: &School, v: &HubScreen) {
    if !v.open {
        s.set_screen_open(false);
        s.set_kb_open(false);
        if !s.get_ask_open() {
            s.set_entry_text(SharedString::default());
        }
        return;
    }
    // A different screen starts at the top with an empty field; an update of the same one keeps both.
    let fresh = !s.get_screen_open()
        || s.get_screen_tool() != v.tool.as_str()
        || s.get_screen_title() != v.title.as_str();
    s.set_screen_tool(ss(&v.tool));
    s.set_screen_title(ss(&v.title));
    s.set_screen_subtitle(ss(&v.subtitle));
    s.set_blocks(model(block_rows(v)));
    s.set_chips(model(
        v.chips
            .iter()
            .map(|c| HubChipUi {
                id: ss(&c.id),
                label: ss(&c.label),
            })
            .collect(),
    ));
    s.set_screen_input(v.input);
    s.set_input_hint(ss(&v.input_hint));
    s.set_screen_camera(v.camera);
    s.set_screen_busy(v.busy);
    s.set_big_text(ss(pretty_inline(&v.big_text)));
    s.set_progress(if v.progress < 0.0 {
        -1.0
    } else {
        v.progress.min(1.0)
    });
    s.set_timer_text(ss(if v.timer_s > 0 {
        fmt_elapsed(u64::from(v.timer_s))
    } else {
        String::new()
    }));
    s.set_score(ss(&v.score));
    s.set_knob(ss(&v.knob));
    if !v.input {
        s.set_kb_open(false);
    }
    if fresh {
        s.set_screen_rev(s.get_screen_rev().wrapping_add(1));
        if !s.get_ask_open() {
            s.set_entry_text(SharedString::default());
        }
    }
    s.set_screen_open(true);
}
