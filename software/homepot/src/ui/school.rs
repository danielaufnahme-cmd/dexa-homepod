//! UI side of the School & Learning suite (school mode, carry modes, POWER countdown, class recorder, Study Hub).
//! Events fill the `School` global ([`apply`]); its callbacks become bus commands ([`wire`]). Everything on screen lives
//! in that global, so the device, the simulator and the tests share the same two functions.

use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{
    BalanceUi, BundleUi, HubBlockUi, HubChipUi, HubTileUi, MainWindow, NoteUi, PairUi, PhraseUi,
    ProposalUi, School, UiState,
};
use crate::bus::{Command, Event};
use crate::services::schooltypes::{
    CarryView, HubScreen, HubTile, LectureView, SchoolView, StudyOverview, TripCard,
};

/// Where a command of the suite goes: the bus on the device, the pretend backend in the simulator.
pub type Sender = Rc<dyn Fn(&MainWindow, Command)>;

/// Longest text the Ask Dexa / tool field takes.
const MAX_ENTRY: usize = 400;

impl UiState {
    /// One suite event for the window.
    pub(super) fn school_event(&mut self, w: &MainWindow, ev: Event) {
        apply(w, ev);
    }
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

// ---------------------------------------------------------------------------------------------------------------------
// Readable formulas
// ---------------------------------------------------------------------------------------------------------------------

/// LaTeX command (without the backslash) → what is shown. Unknown commands keep their name (`\sin` → `sin`).
fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" | "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" | "vartheta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" | "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "int" => "∫",
        "sum" => "∑",
        "prod" => "∏",
        "cdot" => "·",
        "times" => "×",
        "div" => "÷",
        "leq" | "le" => "≤",
        "geq" | "ge" => "≥",
        "neq" | "ne" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "propto" => "∝",
        "pm" => "±",
        "mp" => "∓",
        "infty" => "∞",
        "rightarrow" | "to" => "→",
        "leftarrow" => "←",
        "Rightarrow" => "⇒",
        "leftrightarrow" => "↔",
        "partial" => "∂",
        "nabla" => "∇",
        "circ" | "degree" => "°",
        "in" => "∈",
        "hbar" => "ħ",
        "ldots" | "cdots" | "dots" => "…",
        "quad" | "qquad" => "  ",
        "left" | "right" | "displaystyle" | "limits" | "big" | "Big" => "",
        _ => return None,
    })
}

/// Superscript and subscript glyphs. Only the ones the bundled mono font draws; anything else stays `^(…)` / `_(…)`.
fn raised(c: char) -> Option<char> {
    Some(match c {
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4' => '⁴',
        '5' => '⁵',
        '6' => '⁶',
        '7' => '⁷',
        '8' => '⁸',
        '9' => '⁹',
        _ => return None,
    })
}

fn lowered(c: char) -> Option<char> {
    Some(match c {
        '0'..='9' => char::from_u32('₀' as u32 + (c as u32 - '0' as u32))?,
        'x' => 'ₓ',
        _ => return None,
    })
}

/// One argument after `^`, `_` or a command: a `{…}` group or a single character / command. Returns it converted.
fn take_arg(chars: &[char], i: &mut usize) -> String {
    while *i < chars.len() && chars[*i] == ' ' {
        *i += 1;
    }
    if *i >= chars.len() {
        return String::new();
    }
    match chars[*i] {
        '{' => {
            let mut depth = 0usize;
            let start = *i + 1;
            let mut end = chars.len();
            for (k, &c) in chars.iter().enumerate().skip(*i) {
                match c {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = k;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            *i = (end + 1).min(chars.len());
            convert(&chars[start..end.max(start)])
        }
        '\\' => {
            let start = *i;
            *i += 1;
            while *i < chars.len() && chars[*i].is_ascii_alphabetic() {
                *i += 1;
            }
            if *i == start + 1 && *i < chars.len() {
                *i += 1;
            }
            convert(&chars[start..*i])
        }
        c => {
            *i += 1;
            c.to_string()
        }
    }
}

/// `^arg` / `_arg` as small glyphs when every character has one, else in brackets.
fn script(arg: &str, mark: char, map: fn(char) -> Option<char>) -> String {
    if !arg.is_empty() && arg.chars().all(|c| map(c).is_some()) {
        return arg.chars().filter_map(map).collect();
    }
    if arg.chars().count() <= 1 {
        format!("{mark}{arg}")
    } else {
        format!("{mark}({arg})")
    }
}

fn convert(chars: &[char]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '$' => i += 1,
            '{' | '}' => i += 1,
            '^' => {
                i += 1;
                let arg = take_arg(chars, &mut i);
                out.push_str(&script(&arg, '^', raised));
            }
            '_' => {
                i += 1;
                let arg = take_arg(chars, &mut i);
                out.push_str(&script(&arg, '_', lowered));
            }
            '\\' => {
                i += 1;
                let start = i;
                while i < chars.len() && chars[i].is_ascii_alphabetic() {
                    i += 1;
                }
                if i == start {
                    // `\,` `\;` `\!` `\ ` are spacing, `\\` a line break, `\{` `\%` … the character itself.
                    if let Some(&n) = chars.get(i) {
                        i += 1;
                        match n {
                            ',' | ';' | ':' | ' ' | '\\' => out.push(' '),
                            '!' => {}
                            other => out.push(other),
                        }
                    }
                    continue;
                }
                let name: String = chars[start..i].iter().collect();
                match name.as_str() {
                    "frac" | "dfrac" | "tfrac" => {
                        let a = take_arg(chars, &mut i);
                        let b = take_arg(chars, &mut i);
                        out.push_str(&format!("({a})/({b})"));
                    }
                    "sqrt" => {
                        // `\sqrt[3]{x}`: the root index in front.
                        if chars.get(i) == Some(&'[') {
                            let close = chars[i..]
                                .iter()
                                .position(|&c| c == ']')
                                .map(|p| i + p)
                                .unwrap_or(chars.len());
                            let idx: String = chars[i + 1..close].iter().collect();
                            i = (close + 1).min(chars.len());
                            out.push_str(
                                &script(&idx, '^', raised)
                                    .trim_start_matches('^')
                                    .to_string(),
                            );
                        }
                        let a = take_arg(chars, &mut i);
                        out.push_str(&format!("√({a})"));
                    }
                    "text" | "mathrm" | "mathbf" | "mathit" | "textbf" | "vec" | "hat" | "bar"
                    | "overline" | "operatorname" => {
                        let a = take_arg(chars, &mut i);
                        out.push_str(&a);
                    }
                    _ => match symbol(&name) {
                        Some(s) => out.push_str(s),
                        None => out.push_str(&name),
                    },
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Common LaTeX as readable Unicode: `\frac{a}{b}` → `(a)/(b)`, `x^2` → `x²`, `v_1` → `v₁`, `\alpha` → `α`,
/// `\sqrt{x}` → `√(x)`; `$`, `\left` and `\right` are dropped.
pub fn pretty_formula(latex: &str) -> String {
    let chars: Vec<char> = latex.chars().collect();
    let raw = convert(&chars);
    // One space between words, none at the ends or inside brackets.
    let mut out = String::with_capacity(raw.len());
    let mut last_space = true;
    for c in raw.chars() {
        if c == ' ' || c == '\t' {
            if !last_space {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(c);
            last_space = c == '\n';
        }
    }
    out.trim().replace("( ", "(").replace(" )", ")")
}

/// Plain text with inline `$…$` (or `\(…\)`) formulas made readable. A lone `$` (a price) stays.
pub fn pretty_inline(text: &str) -> String {
    let text = text
        .replace("\\(", "$")
        .replace("\\)", "$")
        .replace("$$", "$");
    if !text.contains('$') {
        return text;
    }
    let parts: Vec<&str> = text.split('$').collect();
    // An odd number of `$` means one of them is not a delimiter: leave the text alone.
    if parts.len() % 2 == 0 {
        return text;
    }
    parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i % 2 == 1 {
                pretty_formula(p)
            } else {
                (*p).to_string()
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------------
// Small text helpers
// ---------------------------------------------------------------------------------------------------------------------

/// `mm:ss`, or `h:mm:ss` from one hour on.
pub fn fmt_elapsed(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Study time of a subject: "45 min", "2 h 05 min".
pub fn fmt_minutes(min: u32) -> String {
    if min >= 60 {
        format!("{} h {:02} min", min / 60, min % 60)
    } else {
        format!("{min} min")
    }
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn joined(parts: &[&str]) -> String {
    parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The text field after one key of the on-screen keyboard (a character or "back").
pub fn edit_entry(text: &str, key: &str) -> String {
    let mut t = text.to_string();
    if key == "back" {
        t.pop();
    } else if t.chars().count() + key.chars().count() <= MAX_ENTRY {
        t.push_str(key);
    }
    t
}

/// What a hardware key does in the text field.
#[derive(Debug, PartialEq)]
pub enum PhysKey {
    Insert(String),
    Back,
    Enter,
    Escape,
    /// Arrows, function keys, modifiers: not ours.
    Other,
}

pub fn phys_key(text: &str) -> PhysKey {
    match text {
        "\u{8}" | "\u{7f}" => PhysKey::Back,
        "\n" | "\r" => PhysKey::Enter,
        "\u{1b}" => PhysKey::Escape,
        t if !t.is_empty()
            && t.chars()
                .all(|c| !c.is_control() && !('\u{f700}'..='\u{f8ff}').contains(&c)) =>
        {
            PhysKey::Insert(t.to_string())
        }
        _ => PhysKey::Other,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Study Hub launcher
// ---------------------------------------------------------------------------------------------------------------------

/// The launcher when the service has no list (yet): Ask, Search and the 18 tools.
pub fn fallback_tiles() -> Vec<HubTile> {
    let t = |id: &str, label: &str, hint: &str| HubTile {
        id: id.into(),
        label: label.into(),
        hint: hint.into(),
    };
    vec![
        t("ask", "Ask Dexa", "Type a question about your class"),
        t("search", "Ask My Classes", "Search every note of the year"),
        t(
            "feynman",
            "Teach It Back",
            "Explain a concept, find the gaps",
        ),
        t("mistakes", "Mistake Journal", "Photo of a missed problem"),
        t("mock", "Mock Exam", "Timed exam, easy to hard"),
        t("socratic", "Hints Only", "Homework help without spoilers"),
        t("oral", "Oral Exam", "Timed Q&A with follow-ups"),
        t("planner", "Study Planner", "20-minute daily review blocks"),
        t("recap", "Pre-Sleep Recap", "5 key facts of today"),
        t(
            "notebook",
            "Notebook to Markdown",
            "Handwriting to Markdown + LaTeX",
        ),
        t(
            "diagram",
            "Diagram Step-Through",
            "Circuit or chart, step by step",
        ),
        t("reader", "Reading Companion", "Quick question, no phone"),
        t("essay", "Essay Outliner", "Outline + devil's advocate"),
        t("cite", "Citation Formatter", "ISBN to APA, IEEE, BibTeX"),
        t("balance", "Subject Balance", "Radar-verified study minutes"),
        t("drill", "Formula Drill", "2 minutes of formulas and units"),
        t(
            "reference",
            "STEM Reference",
            "Periodic table, constants, tables",
        ),
        t("algo", "Algorithm Drill", "Approach, edge cases, Big-O"),
        t("vocab", "Words I Looked Up", "Your saved EN/DE/CS/ES words"),
        t("rsvp", "Speed Reader", "200 to 600 WPM on the knob"),
    ]
}

fn launcher_tiles() -> Vec<HubTile> {
    crate::services::state()
        .map(|st| st.hub.tiles())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(fallback_tiles)
}

fn set_tiles(w: &MainWindow) {
    let tiles = launcher_tiles()
        .into_iter()
        .map(|t| HubTileUi {
            id: ss(t.id),
            label: ss(t.label),
            hint: ss(t.hint),
        })
        .collect();
    w.global::<School>().set_tiles(model(tiles));
}

/// Open the Study Hub front page, scrolled to the top (Ask Dexa bar and Record Class in sight).
pub fn show_hub_front(w: &MainWindow) {
    let s = w.global::<School>();
    set_tiles(w);
    s.set_ask_open(false);
    s.set_kb_open(false);
    s.set_hub_open(true);
    s.set_hub_rev(s.get_hub_rev().wrapping_add(1));
}

/// The knob woke the screen: in School Carry Mode the Study Hub front page is what is wanted.
pub fn knob_woke(w: &MainWindow) {
    if crate::services::school::carry_kind() == crate::services::school::CarryKind::School {
        show_hub_front(w);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Events → the `School` global
// ---------------------------------------------------------------------------------------------------------------------

/// One suite event for the window.
pub fn apply(w: &MainWindow, ev: Event) {
    let s = w.global::<School>();
    match ev {
        Event::School(v) => apply_school(&s, &v),
        Event::Carry(v) => apply_carry(&s, &v),
        Event::PowerCountdown(n) => s.set_countdown(n.map(i32::from).unwrap_or(-1)),
        Event::Standby(on) => s.set_standby(on),
        // The only place that opens the Car Dashboard.
        Event::CarDashboard(on) => s.set_car_open(on),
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

fn apply_screen(s: &School, v: &HubScreen) {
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

// ---------------------------------------------------------------------------------------------------------------------
// Callbacks → commands
// ---------------------------------------------------------------------------------------------------------------------

/// Enter / the send button: the question goes to Dexa, or the text to the open tool. Sends nothing for an empty field.
fn submit(w: &MainWindow, send: &Sender) {
    let s = w.global::<School>();
    let text = s.get_entry_text().trim().to_string();
    if text.is_empty() {
        return;
    }
    if s.get_ask_open() {
        s.set_entry_text(SharedString::default());
        s.set_ask_open(false);
        // The answer arrives as `Event::StudyHub` (tool "ask"); until then the question is on screen.
        apply_screen(
            &s,
            &HubScreen {
                open: true,
                tool: "ask".into(),
                title: "Ask Dexa".into(),
                subtitle: text.clone(),
                busy: true,
                progress: -1.0,
                ..Default::default()
            },
        );
        send(w, Command::AskDexa(text));
    } else if s.get_screen_open() && s.get_screen_input() {
        s.set_entry_text(SharedString::default());
        send(w, Command::HubInput(text));
    }
}

fn on_key(w: &MainWindow, send: &Sender, key: &str) {
    let s = w.global::<School>();
    if key == "enter" {
        submit(w, send);
    } else {
        s.set_entry_text(ss(edit_entry(&s.get_entry_text(), key)));
    }
}

/// Connect every `School` callback. `send` gets the commands.
pub fn wire(win: &MainWindow, send: Sender) {
    let s = win.global::<School>();
    set_tiles(win);
    macro_rules! cb {
        ($on:ident ($($a:ident),*) => |$w:ident, $send:ident| $body:expr) => {{
            let $send = send.clone();
            let weak = win.as_weak();
            s.$on(move |$($a),*| {
                if let Some($w) = weak.upgrade() {
                    let $w = &$w;
                    $body
                }
            });
        }};
    }
    cb!(on_set_school_mode(on) => |w, send| send(w, Command::SetSchoolMode(on)));
    cb!(on_set_allow_sound(on) => |w, send| send(w, Command::SetAllowSchoolSound(on)));
    cb!(on_set_carry(mode) => |w, send| send(w, Command::SetCarryMode(mode.to_string())));
    cb!(on_carry_action(action, value) => |w, send| send(w, Command::CarryAction { action: action.to_string(), value: value.to_string() }));
    cb!(on_go_standby() => |w, send| send(w, Command::Standby(true)));
    cb!(on_lecture_toggle() => |w, send| {
        w.global::<School>().set_rec_panel(false);
        send(w, Command::LectureToggle { subject: String::new() })
    });
    cb!(on_lecture_confused() => |w, send| send(w, Command::LectureConfused));
    cb!(on_lecture_calendar(id, add) => |w, send| send(w, Command::LectureCalendar { id: id.to_string(), add }));
    cb!(on_hub_open_tool(tool, arg) => |w, send| send(w, Command::HubOpen { tool: tool.to_string(), arg: arg.to_string() }));
    cb!(on_hub_chip(id) => |w, send| send(w, Command::HubChip(id.to_string())));
    cb!(on_hub_photo() => |w, send| send(w, Command::HubPhoto));
    cb!(on_hub_knob(steps) => |w, send| send(w, Command::HubKnob(steps)));
    cb!(on_hub_close() => |w, send| {
        let s = w.global::<School>();
        s.set_screen_open(false);
        s.set_kb_open(false);
        s.set_entry_text(SharedString::default());
        send(w, Command::HubClose)
    });
    cb!(on_open_ask() => |w, send| {
        let _ = &send;
        let s = w.global::<School>();
        s.set_entry_text(SharedString::default());
        s.set_kb_open(false);
        s.set_ask_open(true);
    });
    cb!(on_key(key) => |w, send| on_key(w, &send, &key));
    {
        let send = send.clone();
        let weak = win.as_weak();
        s.on_phys_key(move |text| {
            let Some(w) = weak.upgrade() else {
                return false;
            };
            let s = w.global::<School>();
            match phys_key(&text) {
                PhysKey::Insert(t) => on_key(&w, &send, &t),
                PhysKey::Back => on_key(&w, &send, "back"),
                PhysKey::Enter => on_key(&w, &send, "enter"),
                PhysKey::Escape if s.get_ask_open() => s.set_ask_open(false),
                PhysKey::Escape if s.get_kb_open() => s.set_kb_open(false),
                PhysKey::Escape | PhysKey::Other => return false,
            }
            true
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::tools::ToolsUi;
    use super::super::tools_demo as demo;
    use super::*;
    use crate::services::schooltypes::{HubBlock, HubChip};
    use slint::platform::WindowEvent;
    use slint::Model;
    use std::cell::RefCell;

    #[test]
    fn formulas_become_readable() {
        assert_eq!(pretty_formula(r"\frac{a}{b}"), "(a)/(b)");
        assert_eq!(pretty_formula(r"x^2 + y^{2}"), "x² + y²");
        assert_eq!(pretty_formula(r"v_1 + v_{12}"), "v₁ + v₁₂");
        assert_eq!(pretty_formula(r"\alpha + \omega"), "α + ω");
        assert_eq!(pretty_formula(r"\Delta x"), "Δ x");
        assert_eq!(pretty_formula(r"\int_0^1 x \, dx"), "∫₀¹ x dx");
        assert_eq!(pretty_formula(r"\sum_{i=1}^{n} i"), "∑_(i=1)^n i");
        assert_eq!(pretty_formula(r"\sqrt{x}"), "√(x)");
        assert_eq!(pretty_formula(r"\sqrt[3]{x+1}"), "³√(x+1)");
        assert_eq!(pretty_formula(r"a \cdot b \times c"), "a · b × c");
        assert_eq!(
            pretty_formula(r"a \leq b \geq c \neq d \approx e \pm f"),
            "a ≤ b ≥ c ≠ d ≈ e ± f"
        );
        assert_eq!(pretty_formula(r"x \rightarrow \infty"), "x → ∞");
        assert_eq!(pretty_formula(r"$E = mc^2$"), "E = mc²");
        assert_eq!(pretty_formula(r"\left( \frac{1}{2} \right)"), "((1)/(2))");
        assert_eq!(
            pretty_formula(r"\frac{\partial f}{\partial x}"),
            "(∂ f)/(∂ x)"
        );
        assert_eq!(
            pretty_formula(r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}"),
            "x = (-b ± √(b² - 4ac))/(2a)"
        );
        assert_eq!(pretty_formula(r"\sin\theta + \text{const}"), "sinθ + const");
        // No glyph for it in the bundled font: brackets instead of a blank box.
        assert_eq!(pretty_formula(r"10^{-19}"), "10^(-19)");
        assert_eq!(pretty_formula(r"e^x"), "e^x");
        assert_eq!(pretty_formula(""), "");
        assert_eq!(pretty_formula(r"x^"), "x^");
        assert_eq!(pretty_formula(r"\frac{a}{"), "(a)/()");
    }

    #[test]
    fn inline_formulas_in_text() {
        assert_eq!(
            pretty_inline(r"Ohm: $U = R \cdot I$, so $R = \frac{U}{I}$."),
            "Ohm: U = R · I, so R = (U)/(I)."
        );
        assert_eq!(pretty_inline(r"Use \(a^2\) here"), "Use a² here");
        assert_eq!(pretty_inline("It costs $5"), "It costs $5");
        assert_eq!(
            pretty_inline("No formula, a_b stays"),
            "No formula, a_b stays"
        );
    }

    #[test]
    fn small_text_helpers() {
        assert_eq!(fmt_elapsed(0), "00:00");
        assert_eq!(fmt_elapsed(754), "12:34");
        assert_eq!(fmt_elapsed(3725), "1:02:05");
        assert_eq!(fmt_minutes(45), "45 min");
        assert_eq!(fmt_minutes(125), "2 h 05 min");
        assert_eq!(edit_entry("ab", "c"), "abc");
        assert_eq!(edit_entry("aň", "back"), "a");
        assert_eq!(edit_entry("", "back"), "");
        assert_eq!(
            edit_entry(&"x".repeat(MAX_ENTRY), "y").chars().count(),
            MAX_ENTRY
        );
        assert_eq!(phys_key("a"), PhysKey::Insert("a".into()));
        assert_eq!(phys_key("ř"), PhysKey::Insert("ř".into()));
        assert_eq!(phys_key("\u{8}"), PhysKey::Back);
        assert_eq!(phys_key("\n"), PhysKey::Enter);
        assert_eq!(phys_key("\u{1b}"), PhysKey::Escape);
        assert_eq!(phys_key("\u{f700}"), PhysKey::Other, "arrow up");
        assert_eq!(phys_key(""), PhysKey::Other);
    }

    #[test]
    fn the_launcher_is_never_empty() {
        let tiles = fallback_tiles();
        assert_eq!(tiles.len(), 20, "ask + search + 18 tools");
        for id in [
            "ask",
            "search",
            "feynman",
            "mistakes",
            "mock",
            "socratic",
            "oral",
            "planner",
            "recap",
            "notebook",
            "diagram",
            "reader",
            "essay",
            "cite",
            "balance",
            "drill",
            "reference",
            "algo",
            "vocab",
            "rsvp",
        ] {
            assert!(tiles.iter().any(|t| t.id == id), "{id}");
        }
    }

    fn every_block_kind() -> HubScreen {
        let kinds = [
            "text", "heading", "formula", "callout", "exam", "confused", "question", "option",
            "option", "good", "bad", "row",
        ];
        HubScreen {
            open: true,
            tool: "mock".into(),
            title: "Mock Exam".into(),
            subtitle: "Physics".into(),
            blocks: kinds
                .iter()
                .map(|k| match *k {
                    "formula" => HubBlock::new(k, r"U = R \cdot I^2"),
                    "row" => HubBlock::new(k, "c\t299 792 458 m/s\t$3 \\cdot 10^8$"),
                    "text" => HubBlock::new(k, "Energy is $E = mc^2$."),
                    _ => HubBlock::new(k, format!("a {k} block")),
                })
                .collect(),
            chips: vec![
                HubChip::new("next", "Next question"),
                HubChip::new("hint", "Give me a hint"),
            ],
            input: true,
            input_hint: "Your answer".into(),
            camera: true,
            busy: false,
            big_text: String::new(),
            progress: 0.4,
            timer_s: 105,
            score: "7 / 10".into(),
            knob: "pick".into(),
        }
    }

    /// One test body on the shared offscreen window. Called from `ui::tests::ui_events_and_callbacks_wire_correctly`:
    /// Slint binds the platform to the thread that installed it, so every window test runs on that one test thread.
    pub(crate) fn school_suite_behaves() {
        let window = super::super::ensure_offscreen_platform(1280, 720);
        window.dispatch_event(WindowEvent::WindowActiveChanged(true));
        super::super::pack::set_ui_scale(super::super::pack::scale_for(720));
        let win = MainWindow::new().unwrap();
        win.set_animations_enabled(false);
        win.show().unwrap();
        let sent: Rc<RefCell<Vec<Command>>> = Rc::new(RefCell::new(Vec::new()));
        let sink = sent.clone();
        wire(&win, Rc::new(move |_w, c| sink.borrow_mut().push(c)));
        let s = win.global::<School>();
        let t = win.global::<super::super::Tools>();
        let drain = || std::mem::take(&mut *sent.borrow_mut());
        let ev = |e: Event| apply(&win, e);
        let tap = |x: f32, y: f32| {
            let pos = slint::LogicalPosition::new(x, y);
            window.dispatch_event(WindowEvent::PointerPressed {
                position: pos,
                button: slint::platform::PointerEventButton::Left,
            });
            window.dispatch_event(WindowEvent::PointerReleased {
                position: pos,
                button: slint::platform::PointerEventButton::Left,
            });
            window.dispatch_event(WindowEvent::PointerExited);
        };
        let key = |text: &str| {
            window.dispatch_event(WindowEvent::KeyPressed { text: text.into() });
            window.dispatch_event(WindowEvent::KeyReleased { text: text.into() });
        };
        let (lw, lh) = (1280.0 / 2.25, 320.0_f32);

        // ---- POWER countdown: 3 → 2 → 1 → 0, gone at once on None
        assert_eq!(s.get_countdown(), -1, "hidden at the start");
        for n in [3u8, 2, 1, 0] {
            ev(Event::PowerCountdown(Some(n)));
            assert_eq!(s.get_countdown(), i32::from(n));
        }
        ev(Event::PowerCountdown(None));
        assert_eq!(s.get_countdown(), -1);
        ev(Event::PowerCountdown(Some(3)));
        ev(Event::PowerCountdown(None));
        assert_eq!(s.get_countdown(), -1, "released early");

        // ---- Car Dashboard: only its own event opens it
        let mut tools = ToolsUi::default();
        ev(Event::Carry(CarryView {
            mode: "carry".into(),
            on_battery: true,
            battery_pct: 77.6,
            draw_w: 6.42,
            runtime_label: "5 h 20 min (screen-off audio)".into(),
            temp_c: 41.2,
            usb_on: true,
            usb_watts: 4.25,
            charge_limit_pct: 80,
            ..Default::default()
        }));
        assert!(
            !s.get_car_open(),
            "Carry Mode alone never shows the dashboard"
        );
        assert_eq!(
            (
                s.get_carry_mode().as_str(),
                s.get_battery_pct(),
                s.get_draw_text().as_str()
            ),
            ("carry", 78, "6.4 W")
        );
        assert_eq!(
            (
                s.get_usb_text().as_str(),
                s.get_temp_text().as_str(),
                s.get_runtime_label().as_str()
            ),
            ("≈ 4.2 W", "41 °C", "5 h 20 min (screen-off audio)")
        );
        for id in [
            "schoolcarry",
            "carry",
            "carry_panel",
            "system",
            "studyhub",
            "record",
            "stemref",
            "terminal",
            "cinema",
            "travel",
        ] {
            t.set_open(true);
            t.set_tool("".into());
            tools.open_tool(&win, id);
            assert!(!s.get_car_open(), "tile {id} must not open the dashboard");
        }
        let out = tools.open_tool(&win, "cardash");
        assert_eq!(
            out.cmds,
            vec![Command::CarryAction {
                action: "car_dashboard".into(),
                value: String::new()
            }]
        );
        assert!(
            !s.get_car_open(),
            "the button only asks; the service answers"
        );
        ev(Event::CarDashboard(true));
        assert!(s.get_car_open());
        // Its Close button (bottom right) asks the service to close it.
        drain();
        tap(lw - 70.0, lh - 30.0);
        assert_eq!(
            drain(),
            vec![Command::CarryAction {
                action: "car_dashboard_close".into(),
                value: String::new()
            }]
        );
        ev(Event::CarDashboard(false));
        assert!(!s.get_car_open());
        s.set_hub_open(false);
        s.set_carry_open(false);
        t.set_open(false);
        t.set_tool("".into());

        // ---- The one Carry switch: the default profile (School unless Settings says Carry), off from any profile
        let pk = win.global::<crate::ui::Pack>();
        ev(Event::Carry(CarryView {
            mode: "off".into(),
            ..Default::default()
        }));
        assert_eq!(
            pk.get_carry_profile(),
            "school",
            "School Carry is the default"
        );
        assert_eq!(
            tools.open_tool(&win, "carry").cmds,
            vec![Command::SetCarryMode("school".into())]
        );
        assert!(!s.get_carry_open(), "the switch only switches");
        ev(Event::Carry(CarryView {
            mode: "school".into(),
            keep_wifi: true,
            ..Default::default()
        }));
        assert!(s.get_keep_wifi());
        assert_eq!(
            tools.open_tool(&win, "carry").cmds,
            vec![Command::SetCarryMode("off".into())]
        );
        ev(Event::Carry(CarryView {
            mode: "off".into(),
            ..Default::default()
        }));
        pk.set_carry_profile("carry".into());
        assert_eq!(
            tools.open_tool(&win, "carry").cmds,
            vec![Command::SetCarryMode("carry".into())],
            "default changed in Settings"
        );
        ev(Event::Carry(CarryView {
            mode: "carry".into(),
            ..Default::default()
        }));
        assert_eq!(
            tools.open_tool(&win, "carry").cmds,
            vec![Command::SetCarryMode("off".into())]
        );
        pk.set_carry_profile("school".into());
        ev(Event::Carry(CarryView {
            mode: "off".into(),
            ..Default::default()
        }));
        // The rest of the tile opens the panel, with Carry on or off, and asks for nothing.
        assert!(tools.open_tool(&win, "carry_panel").cmds.is_empty());
        assert!(s.get_carry_open(), "the Carry tile opens its panel");
        // Every old mode is still reachable: the panel's picker picks a profile for this time ...
        s.invoke_set_carry("carry".into());
        s.invoke_set_carry("school".into());
        assert_eq!(
            drain(),
            vec![
                Command::SetCarryMode("carry".into()),
                Command::SetCarryMode("school".into())
            ]
        );
        s.invoke_set_carry("off".into());
        assert_eq!(
            drain(),
            vec![Command::SetCarryMode("off".into())],
            "the switch in the panel turns it off"
        );
        // ... Travel Mode is its own switch in the panel (Pack.set-travel, wired in ui/mod.rs) ...
        // ... and the former tile ids still work for anything that sends them.
        assert_eq!(
            tools.open_tool(&win, "schoolcarry").cmds,
            vec![Command::SetCarryMode("school".into())]
        );
        assert_eq!(
            tools.open_tool(&win, "travel").cmds,
            vec![Command::SetTravelMode(!pk.get_travel_mode())]
        );
        assert_eq!(
            tools.open_tool(&win, "record").cmds,
            vec![Command::LectureToggle {
                subject: String::new()
            }]
        );
        assert_eq!(
            tools.open_tool(&win, "stemref").cmds,
            vec![Command::HubOpen {
                tool: "reference".into(),
                arg: String::new()
            }]
        );
        assert!(tools.open_tool(&win, "studyhub").cmds.is_empty());
        assert!(s.get_hub_open(), "the Study Hub tile opens the front page");
        assert!(s.get_tiles().row_count() >= 20, "launcher tiles");
        s.set_hub_open(false);

        // ---- Carry panel: actions, Deep Off asks first, monitor picker, trip card
        for (action, value) in [
            ("pretrip", ""),
            ("usb", "off"),
            ("sun_boost", ""),
            ("offline_first", ""),
            ("screen_off_audio", ""),
            ("hotel_router", ""),
            ("captive", ""),
            ("privacy_lock", ""),
            ("trip_card", ""),
            ("keep_wifi", ""),
            ("cinema", ""),
            ("car_dashboard", ""),
        ] {
            s.invoke_carry_action(action.into(), value.into());
            assert_eq!(
                drain(),
                vec![Command::CarryAction {
                    action: action.into(),
                    value: value.into()
                }]
            );
        }
        ev(Event::Carry(CarryView {
            mode: "carry".into(),
            captive_url: "http://login.hotel.example/".into(),
            usb_cut: true,
            thermal_warn: true,
            ..Default::default()
        }));
        assert_eq!(s.get_captive_url(), "http://login.hotel.example/");
        assert!(s.get_usb_cut() && s.get_thermal_warn());
        ev(Event::MonitorPicker(true));
        assert!(s.get_monitor_picker());
        s.invoke_carry_action("monitor".into(), "desktop".into());
        assert_eq!(
            drain(),
            vec![Command::CarryAction {
                action: "monitor".into(),
                value: "desktop".into()
            }]
        );
        ev(Event::MonitorPicker(false));
        assert!(!s.get_monitor_picker());
        ev(Event::TripCard(demo::trip_card()));
        assert!(s.get_trip_open());
        assert!(s.get_trip_phrases().row_count() > 0 && s.get_trip_emergency().row_count() > 0);
        assert!(
            !s.get_trip_phrases().row_data(0).unwrap().cs.is_empty(),
            "EN / ES / DE / CS"
        );
        s.set_trip_open(false);
        s.set_carry_open(false);

        // ---- School mode
        s.invoke_set_school_mode(true);
        s.invoke_set_allow_sound(true);
        assert_eq!(
            drain(),
            vec![
                Command::SetSchoolMode(true),
                Command::SetAllowSchoolSound(true)
            ]
        );
        ev(Event::School(SchoolView {
            school_mode: true,
            manual: true,
            scheduled: false,
            allow_sound: false,
            audio_muted: true,
        }));
        assert!(s.get_school_mode() && s.get_audio_muted() && !s.get_allow_sound());
        // The chip on the Home screen toggles it.
        win.window().request_redraw();
        tap(lw / 2.0 - 150.0, lh - 48.0);
        assert_eq!(drain(), vec![Command::SetSchoolMode(false)], "Home chip");
        ev(Event::School(SchoolView::default()));

        // ---- Class recording: the pill follows the event
        assert!(!s.get_rec());
        ev(Event::Lecture(LectureView {
            recording: true,
            processing: false,
            elapsed_s: 754,
            subject: "Physics".into(),
            markers: 2,
            chunks_done: 3,
            chunks_total: 4,
        }));
        assert!(s.get_rec() && !s.get_rec_processing());
        assert_eq!(
            (
                s.get_rec_time().as_str(),
                s.get_rec_subject().as_str(),
                s.get_rec_markers()
            ),
            ("12:34", "Physics", 2)
        );
        // Pill (bottom left) → its panel → "Confused Here".
        tap(40.0, lh - 20.0);
        assert!(
            s.get_rec_panel(),
            "a tap on the REC pill opens its controls"
        );
        s.invoke_lecture_confused();
        assert_eq!(drain(), vec![Command::LectureConfused]);
        // The panel replaces the pill (one indicator); a tap on its label folds it back.
        win.window().request_redraw();
        tap(40.0, lh - 44.0);
        assert!(
            !s.get_rec_panel(),
            "a tap on the panel label folds it back into the pill"
        );
        assert!(drain().is_empty());
        s.invoke_lecture_toggle();
        assert_eq!(
            drain(),
            vec![Command::LectureToggle {
                subject: String::new()
            }],
            "Stop"
        );
        ev(Event::Lecture(LectureView {
            recording: false,
            processing: true,
            elapsed_s: 760,
            subject: "Physics".into(),
            markers: 2,
            chunks_done: 3,
            chunks_total: 8,
        }));
        assert!(!s.get_rec() && s.get_rec_processing() && !s.get_rec_panel());
        assert_eq!(s.get_rec_progress(), "3 / 8");
        ev(Event::Lecture(LectureView::default()));
        assert!(!s.get_rec() && !s.get_rec_processing());

        // ---- Study Hub front page
        ev(Event::StudyOverview(demo::study_overview()));
        let b0 = s.get_bundles().row_data(0).unwrap();
        assert_eq!((b0.uid.as_str(), b0.stage), ("exam-physics-1214", 3));
        assert_eq!(
            s.get_bundles().row_data(1).unwrap().stage,
            0,
            "only 7 / 3 / 1 are prep stages"
        );
        assert!(s.get_notes().row_count() > 0 && s.get_balance().row_count() > 0);
        assert_eq!(
            s.get_balance().row_data(0).unwrap().frac,
            1.0,
            "the longest bar is full"
        );
        let p0 = s.get_proposals().row_data(0).unwrap();
        s.invoke_hub_open_tool("prep".into(), b0.uid.clone());
        s.invoke_hub_open_tool("note".into(), s.get_notes().row_data(0).unwrap().path);
        s.invoke_hub_open_tool("drill".into(), "".into());
        s.invoke_lecture_calendar(p0.id.clone(), true);
        s.invoke_lecture_calendar(p0.id.clone(), false);
        assert_eq!(
            drain(),
            vec![
                Command::HubOpen {
                    tool: "prep".into(),
                    arg: "exam-physics-1214".into()
                },
                Command::HubOpen {
                    tool: "note".into(),
                    arg: "Physics/2026-12-09_kirchhoff.md".into()
                },
                Command::HubOpen {
                    tool: "drill".into(),
                    arg: String::new()
                },
                Command::LectureCalendar {
                    id: p0.id.to_string(),
                    add: true
                },
                Command::LectureCalendar {
                    id: p0.id.to_string(),
                    add: false
                },
            ]
        );

        // ---- Tool screen: every block kind, chips, close
        ev(Event::StudyHub(every_block_kind()));
        assert!(s.get_screen_open());
        let blocks: Vec<HubBlockUi> = s.get_blocks().iter().collect();
        let kinds: Vec<&str> = blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "text", "heading", "formula", "callout", "exam", "confused", "question", "option",
                "option", "good", "bad", "row"
            ]
        );
        assert_eq!(blocks[0].text, "Energy is E = mc².", "inline formula");
        assert_eq!(blocks[2].text, "U = R · I²");
        assert_eq!(
            (blocks[7].index, blocks[8].index),
            (0, 1),
            "options are numbered"
        );
        let cells: Vec<String> = blocks[11].cells.iter().map(|c| c.to_string()).collect();
        assert_eq!(cells, ["c", "299 792 458 m/s", "3 · 10⁸"]);
        assert_eq!(
            (
                s.get_timer_text().as_str(),
                s.get_score().as_str(),
                s.get_knob().as_str()
            ),
            ("01:45", "7 / 10", "pick")
        );
        assert!(
            (s.get_progress() - 0.4).abs() < 1e-6 && s.get_screen_input() && s.get_screen_camera()
        );
        win.window().request_redraw();
        slint::platform::update_timers_and_animations();
        s.invoke_hub_chip("hint".into());
        s.invoke_hub_chip("opt:1".into());
        s.invoke_hub_photo();
        s.invoke_hub_knob(-1);
        assert_eq!(
            drain(),
            vec![
                Command::HubChip("hint".into()),
                Command::HubChip("opt:1".into()),
                Command::HubPhoto,
                Command::HubKnob(-1)
            ]
        );
        // The first chip sits at the left of the chips row, above the text field.
        tap(40.0, lh - 62.0);
        assert_eq!(
            drain(),
            vec![Command::HubChip("next".into())],
            "a tap on a chip"
        );
        // Typing into the tool's field: a USB keyboard, then Enter.
        for k in ["4", "2", "\n"] {
            key(k);
        }
        assert_eq!(drain(), vec![Command::HubInput("42".into())]);
        assert_eq!(s.get_entry_text(), "");
        // Close button, top left.
        tap(30.0, 29.0);
        assert_eq!(drain(), vec![Command::HubClose]);
        assert!(!s.get_screen_open());
        // An unknown kind still shows; `open: false` closes.
        ev(Event::StudyHub(HubScreen {
            open: true,
            blocks: vec![HubBlock::new("mystery", "x")],
            progress: -1.0,
            ..Default::default()
        }));
        assert_eq!(s.get_blocks().row_data(0).unwrap().kind, "text");
        assert!(s.get_progress() < 0.0 && s.get_timer_text().is_empty());
        ev(Event::StudyHub(HubScreen::default()));
        assert!(!s.get_screen_open());

        // ---- Ask Dexa: on-screen keys (letters, math, diacritics), a USB keyboard, one command on Enter
        s.invoke_open_ask();
        assert!(s.get_ask_open() && s.get_typing());
        for k in [
            "W", "h", "y", " ", "∫", "√", "π", "≤", "Δ", "²", " ", "ř", "ň", "ü", "¿",
        ] {
            s.invoke_key(k.into());
        }
        assert_eq!(s.get_entry_text(), "Why ∫√π≤Δ² řňü¿");
        s.invoke_key("back".into());
        assert_eq!(s.get_entry_text(), "Why ∫√π≤Δ² řňü");
        for k in ["?", "x", "\u{8}"] {
            key(k);
        }
        assert_eq!(
            s.get_entry_text(),
            "Why ∫√π≤Δ² řňü?",
            "USB keyboard types and deletes"
        );
        assert!(drain().is_empty(), "nothing is sent while typing");
        key("\n");
        assert_eq!(
            drain(),
            vec![Command::AskDexa("Why ∫√π≤Δ² řňü?".into())],
            "exactly one AskDexa"
        );
        assert!(!s.get_ask_open());
        assert!(
            s.get_screen_open() && s.get_screen_busy(),
            "the question waits on screen for its answer"
        );
        assert_eq!(
            (
                s.get_screen_tool().as_str(),
                s.get_screen_subtitle().as_str()
            ),
            ("ask", "Why ∫√π≤Δ² řňü?")
        );
        key("\n");
        assert!(drain().is_empty(), "Enter on an empty field sends nothing");
        ev(Event::StudyHub(demo::ask_answer("Why ∫√π≤Δ² řňü?")));
        assert!(!s.get_screen_busy() && s.get_blocks().row_count() > 0);
        // The on-screen keyboard of the modal: its math layer puts "∫" where "a" is.
        s.invoke_hub_close();
        drain();
        s.invoke_open_ask();
        slint::platform::update_timers_and_animations();
        let kb_y0 = lh - 8.0 - (5.0 * 27.0 + 4.0 * 3.0);
        let kw = (lw - 28.0 - 27.0) / 10.0;
        tap(14.0 + 0.5 * kw, kb_y0 + 2.0 * 30.0 + 13.0);
        assert_eq!(s.get_entry_text(), "a", "letter layer");
        tap(14.0 + 2.0 * kw + 3.0, kb_y0 + 4.0 * 30.0 + 13.0); // the math layer key
        tap(14.0 + 0.5 * kw, kb_y0 + 2.0 * 30.0 + 13.0);
        assert_eq!(s.get_entry_text(), "a∫", "math layer");
        tap(14.0 + 3.0 * kw + 6.0, kb_y0 + 4.0 * 30.0 + 13.0); // the diacritics layer key
        tap(14.0 + 0.5 * kw, kb_y0 + 2.0 * 30.0 + 13.0);
        assert_eq!(s.get_entry_text(), "a∫č", "diacritics layer");
        key("\u{1b}");
        assert!(!s.get_ask_open(), "Escape closes the modal");
        assert!(drain().is_empty());

        // ---- School Carry Mode: the knob wakes into the Study Hub front page
        s.set_hub_open(false);
        show_hub_front(&win);
        assert!(s.get_hub_open() && !s.get_ask_open() && !s.get_screen_open());

        s.set_hub_open(false);
        win.hide().unwrap();
    }
}
