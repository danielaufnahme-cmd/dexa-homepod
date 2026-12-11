//! Demo data for the daily helpers and meetings: QR drop, clipboard, quick card, chat and meeting content.

use super::*;

pub(in crate::ui) const DEMO_QR_LINK: &str =
    "https://example.com/docs/getting-started?ref=homepod&utm=qr";

pub(in crate::ui) fn demo_clipboard() -> Vec<String> {
    [
        "https://github.com/slint-ui/slint/releases/tag/v1.18.0",
        "cargo test -p homepod -- --nocapture",
        "Meeting moved to Thursday 14:30, room B2",
        "192.168.1.42",
        "SELECT id, title FROM meetings ORDER BY date DESC LIMIT 20;",
        "https://doc.rust-lang.org/std/collections/struct.VecDeque.html",
        "Call the dentist about the appointment next week",
        "ssh daniel@homepod.local",
        "Invoice 2026-118, due 15 January",
        "Flight LH1234 Prague - Frankfurt 07:45",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

pub(in crate::ui) fn demo_quick_card_lines() -> Vec<String> {
    [
        "5 miles = 8.05 km",
        "1 km = 0.621 miles",
        "10 km = 6.21 miles",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

pub(in crate::ui) fn demo_chat() -> Vec<(&'static str, bool)> {
    vec![
        ("Are you free for a quick call at 3?", false),
        ("Yes, give me five minutes", true),
        ("Sent the slides to your mail. The second chart is the one the client asked about, check the legend before the meeting.", false),
    ]
}

/// QR drop with the synthetic QR picture (no PNG file in the simulator).
pub(in crate::ui) fn show_demo_qr_drop(w: &MainWindow, d: &mut daily::DailyUi, text: &str) {
    d.show_qr_drop(w, text, "");
    let p = w.global::<Pack>();
    p.set_qr_image(synthetic_qr_image());
    p.set_qr_has_image(true);
}

pub(in crate::ui) fn demo_meetings() -> Vec<MeetingBrief> {
    let brief = |id: &str, title: &str, date: &str, duration_s: u64| MeetingBrief {
        id: id.into(),
        title: title.into(),
        date: date.into(),
        duration_s,
    };
    vec![
        brief(
            "m-0412",
            "Kitchen renovation kickoff with the contractor and the architect",
            "2026-12-08 14:03",
            2532,
        ),
        brief("m-0411", "Weekly planning", "2026-12-07 09:30", 1105),
        brief("m-0410", "Cabin trip budget", "2026-12-04 18:45", 4380),
        brief("m-0409", "Call with Marta", "2026-12-02 11:10", 48),
        brief(
            "m-0408",
            "School board parents evening",
            "2026-11-27 19:00",
            5460,
        ),
    ]
}

/// The simulator's "Ask" answers about the demo kitchen meeting (canned; no Claude call).
pub(in crate::ui) fn demo_meeting_answer(question: &str) -> String {
    let q = question.to_lowercase();
    if q.contains("start") || q.contains("when") || q.contains("date") {
        "Work starts on Monday, January 4. The old cabinets come out that first week and the new ones arrive around the 20th.".into()
    } else if q.contains("cost")
        || q.contains("price")
        || q.contains("quote")
        || q.contains("budget")
    {
        "The quote went up by 8 % because the wall behind the sink needs new plumbing and a moisture barrier. Speaker 3 preferred to pay for it now.".into()
    } else if q.contains("worktop") || q.contains("oak") {
        "Oak instead of laminate, if the sample looks right in daylight. The decision is due by Friday so it can still be ordered.".into()
    } else {
        "You decided to go ahead with the induction hob, keep the existing oven, and start on January 4 with the kitchen usable on weekends.".into()
    }
}

/// A saved summary for the simulator and the screenshots (`id` picks the title from `demo_meetings`).
pub(in crate::ui) fn demo_meeting_detail(id: &str) -> MeetingDetail {
    let brief = demo_meetings()
        .into_iter()
        .find(|m| m.id == id)
        .unwrap_or_else(|| demo_meetings().remove(0));
    let lines = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    MeetingDetail {
        id: brief.id,
        title: brief.title,
        date: brief.date,
        duration_s: brief.duration_s,
        key_points: lines(&[
            "The old cabinets come out in the first week of January; the new ones arrive around the 20th.",
            "The quote went up by 8 % because the wall behind the sink needs new plumbing and a moisture barrier.",
            "Oak worktop instead of laminate, if the sample looks right in daylight.",
        ]),
        decisions: lines(&[
            "Go ahead with the induction hob and keep the existing oven.",
            "Work starts on Monday, January 4, and the kitchen stays usable on weekends.",
        ]),
        action_items: lines(&[
            "Send the signed quote and the deposit to the contractor by Friday.",
            "Pick up the worktop samples.",
            "Ask the architect for the revised lighting plan, including the under-cabinet strips and the two pendant lamps over the island.",
        ]),
        transcript: "Speaker 1: Thanks for coming by. Shall we start with the schedule, since that decides everything else?\n\
                     Speaker 2: Sure. We can take the old cabinets out in the first week of January. The new ones are promised for around the twentieth.\n\
                     Speaker 3: That leaves two weeks for the plumbing and the wall, which is tight but realistic.\n\
                     Speaker 1: About the wall: is the moisture barrier really necessary?\n\
                     Speaker 2: Behind the sink, yes. That is also why the quote went up by eight percent.\n\
                     Speaker 3: I would rather spend it now than open the wall again in three years.\n\
                     Speaker 1: Agreed. And the worktop? We liked the oak, but I want to see the sample in daylight first.\n\
                     Speaker 2: I will leave two samples with you today. Decide by Friday and I can still order in time."
            .into(),
    }
}
