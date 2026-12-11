//! Demo content of the school suite: study overview, carry view, trip card, answers and the hub screen.

use super::*;

pub fn study_overview() -> StudyOverview {
    let bundle =
        |uid: &str, subject: &str, title: &str, date: &str, days: i64, lectures: u32, stage: u8| {
            ExamBundle {
                uid: uid.into(),
                title: title.into(),
                subject: subject.into(),
                date: date.into(),
                days_left: days,
                lectures,
                prep_stage: stage,
                label: format!("{subject} Exam in {days} days · {lectures} classes linked"),
            }
        };
    let note = |path: &str, subject: &str, date: &str, topic: &str, hints: u32| NoteBrief {
        path: path.into(),
        subject: subject.into(),
        date: date.into(),
        topic: topic.into(),
        exam_hints: hints,
    };
    StudyOverview {
        bundles: vec![
            bundle(
                "exam-physics-1214",
                "Physics",
                "Circuits test",
                "2026-12-14",
                3,
                4,
                3,
            ),
            bundle(
                "exam-math-1218",
                "Math",
                "Integrals quiz",
                "2026-12-18",
                9,
                2,
                0,
            ),
        ],
        notes: vec![
            note(
                "Physics/2026-12-09_kirchhoff.md",
                "Physics",
                "2026-12-09",
                "Kirchhoff's laws",
                2,
            ),
            note(
                "Math/2026-12-08_substitution.md",
                "Math",
                "2026-12-08",
                "Integration by substitution",
                1,
            ),
            note(
                "German/2026-12-07_konjunktiv.md",
                "German",
                "2026-12-07",
                "Konjunktiv II",
                0,
            ),
        ],
        proposals: vec![CalendarProposal {
            id: "p1".into(),
            title: "RC circuits quiz".into(),
            date: "2026-12-16".into(),
            kind: "quiz".into(),
            subject: "Physics".into(),
        }],
        subjects: vec![
            "Physics".into(),
            "Math".into(),
            "German".into(),
            "CS".into(),
        ],
        balance: vec![
            ("Physics".into(), 185),
            ("Math".into(), 140),
            ("CS".into(), 95),
            ("Languages".into(), 40),
        ],
    }
}

pub fn carry_view(mode: &str) -> CarryView {
    CarryView {
        mode: mode.into(),
        on_battery: true,
        battery_pct: 78.0,
        draw_w: 6.4,
        runtime_min: 320,
        runtime_label: "5 h 20 min (screen on, music)".into(),
        temp_c: 41.0,
        charge_limit_pct: 80,
        usb_on: true,
        usb_watts: 4.2,
        offline_first: mode != "off",
        tethered: true,
        note: if mode == "school" {
            "Knob click wakes the screen".into()
        } else {
            String::new()
        },
        ..Default::default()
    }
}

pub fn trip_card() -> TripCard {
    let p = |en: &str, es: &str, de: &str, cs: &str| Phrase {
        en: en.into(),
        es: es.into(),
        de: de.into(),
        cs: cs.into(),
    };
    TripCard {
        hotel_name: "Hotel Lindenhof".into(),
        hotel_address: "Lindenstraße 14, 10969 Berlin".into(),
        bookings: vec![
            "FR 1234  PRG 07:40 → BER 08:45  ·  ref K7QX2M".into(),
            "ICE 592  Berlin Hbf 18:02 → München Hbf 22:01".into(),
        ],
        emergency: vec![
            ("Emergency (EU)".into(), "112".into()),
            ("Police (DE)".into(), "110".into()),
            ("Hotel desk".into(), "+49 30 5550 142".into()),
        ],
        phrases: vec![
            p(
                "Where is the station?",
                "¿Dónde está la estación?",
                "Wo ist der Bahnhof?",
                "Kde je nádraží?",
            ),
            p(
                "I need a doctor.",
                "Necesito un médico.",
                "Ich brauche einen Arzt.",
                "Potřebuji lékaře.",
            ),
            p(
                "How much is it?",
                "¿Cuánto cuesta?",
                "Wie viel kostet das?",
                "Kolik to stojí?",
            ),
            p(
                "Thank you very much.",
                "Muchas gracias.",
                "Vielen Dank.",
                "Děkuji mnohokrát.",
            ),
            p(
                "I do not understand.",
                "No entiendo.",
                "Ich verstehe nicht.",
                "Nerozumím.",
            ),
        ],
    }
}

/// An answer screen of Ask Dexa.
pub fn ask_answer(question: &str) -> HubScreen {
    HubScreen {
        open: true,
        tool: "ask".into(),
        title: "Ask Dexa".into(),
        subtitle: question.into(),
        blocks: vec![
            HubBlock::new("text", "The sign flips because the loop is walked against the current through $R_2$: a voltage drop taken backwards counts as a rise."),
            HubBlock::new("formula", r"\sum_{k} U_k = 0 \Rightarrow U_0 - I_1 R_1 + I_2 R_2 = 0"),
            HubBlock::new("exam", "Your teacher said: fix the loop direction first, then keep it for every element."),
            HubBlock::new("confused", "Marked at 12:04. In plain words: walking with the current you lose voltage, against it you gain it."),
            HubBlock::new("formula", r"I_2 = \frac{I_1 R_1 - U_0}{R_2}, \quad P = I^2 \cdot R \leq 0.25\,\text{W}"),
        ],
        chips: vec![HubChip::new("example", "Show an example"), HubChip::new("simpler", "Explain it simpler"), HubChip::new("quiz", "Quiz me on this")],
        input: true,
        input_hint: "Ask a follow-up".into(),
        progress: -1.0,
        ..Default::default()
    }
}

/// A tool screen for the simulator and the screenshots.
pub fn hub_screen(tool: &str) -> HubScreen {
    let base = HubScreen {
        open: true,
        tool: tool.into(),
        progress: -1.0,
        ..Default::default()
    };
    match tool {
        "ask" => HubScreen { title: "Ask Dexa".into(), subtitle: "Type a question about your class".into(), input: true, input_hint: "Why did the sign flip here?".into(), ..base },
        "rsvp" => HubScreen { title: "Speed Reader".into(), subtitle: "Kirchhoff's laws".into(), big_text: "conservation".into(), score: "320 WPM".into(), knob: "wpm".into(), progress: 0.35, chips: vec![HubChip::new("pause", "Pause"), HubChip::new("restart", "Restart")], ..base },
        "drill" | "mock" => HubScreen {
            title: if tool == "drill" { "Formula Drill".into() } else { "Mock Exam".into() },
            subtitle: "Physics · question 4 of 10".into(),
            blocks: vec![
                HubBlock::new("question", "Which unit does the capacitance $C = \\frac{Q}{U}$ have?"),
                HubBlock::new("option", "Farad (F)"),
                HubBlock::new("option", "Henry (H)"),
                HubBlock::new("option", "Ohm (Ω)"),
                HubBlock::new("good", "Question 3: correct, $P = U \\cdot I$"),
                HubBlock::new("bad", "Question 2: sign error in the loop equation"),
            ],
            score: "2 / 3".into(),
            timer_s: 105,
            progress: 0.3,
            knob: "pick".into(),
            chips: vec![HubChip::new("skip", "Skip"), HubChip::new("stop", "End drill")],
            ..base
        },
        "reference" => HubScreen {
            title: "STEM Reference".into(),
            subtitle: "Offline".into(),
            blocks: vec![
                HubBlock::new("heading", "Physical constants"),
                HubBlock::new("row", "c\tspeed of light\t299 792 458 m/s"),
                HubBlock::new("row", "G\tgravitation\t$6.674 \\cdot 10^{-11}$ N m²/kg²"),
                HubBlock::new("row", "h\tPlanck\t$6.626 \\cdot 10^{-34}$ J s"),
                HubBlock::new("row", "k_B\tBoltzmann\t$1.381 \\cdot 10^{-23}$ J/K"),
                HubBlock::new("heading", "Trig identities"),
                HubBlock::new("formula", r"\sin^2\alpha + \cos^2\alpha = 1"),
                HubBlock::new("formula", r"\sin(\alpha \pm \beta) = \sin\alpha \cos\beta \pm \cos\alpha \sin\beta"),
                HubBlock::new("callout", "Turn the knob to scroll. Everything on this page works without a network."),
            ],
            chips: vec![HubChip::new("periodic", "Periodic table"), HubChip::new("constants", "Constants"), HubChip::new("trig", "Trig"), HubChip::new("units", "SI units")],
            ..base
        },
        "note" | "prep" => HubScreen {
            title: if tool == "note" { "Kirchhoff's laws".into() } else { "Prep pack: Circuits test".into() },
            subtitle: "Physics · 2026-12-09".into(),
            blocks: vec![
                HubBlock::new("heading", "Key ideas"),
                HubBlock::new("text", "The currents into a node add up to zero. Around any closed loop the voltages add up to zero."),
                HubBlock::new("formula", r"\sum_{k} I_k = 0, \quad \sum_{k} U_k = 0"),
                HubBlock::new("exam", "Loop rule with two sources: choose the direction first, then keep the signs."),
                HubBlock::new("confused", "Why the drop across $R_2$ is positive here: the loop runs against the current."),
                HubBlock::new("callout", "Homework: exercises 4 to 7, due Monday."),
            ],
            chips: vec![HubChip::new("quiz", "Quiz me"), HubChip::new("cheatsheet", "Cheat sheet"), HubChip::new("mock", "Mock exam")],
            ..base
        },
        other => HubScreen {
            title: crate::ui::school::fallback_tiles().into_iter().find(|t| t.id == other).map(|t| t.label).unwrap_or_else(|| "Study Hub".into()),
            subtitle: "Simulator".into(),
            blocks: vec![HubBlock::new("text", "This tool is answered by the service on the device. Type something to see the screen react.")],
            input: true,
            input_hint: "Type here".into(),
            camera: matches!(other, "mistakes" | "notebook" | "diagram" | "socratic" | "cite"),
            ..base
        },
    }
}
