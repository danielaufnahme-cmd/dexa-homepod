//! Local fast-path command interceptor (#11).
//!
//! Catches simple everyday commands (pause, stop, next, previous, volume, favorite, mute, time)
//! in English, German, and Czech *before* calling Claude — giving instant (<5 ms) execution
//! and saving API credits.

use chrono::Local;

use crate::bus::{Bus, Command, Event};

/// Result of attempting to handle a transcript locally without an LLM round-trip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastPathOutcome {
    /// Handled silently (e.g. playback/volume/mute control with a short toast).
    HandledSilent,
    /// Handled and should speak a short local reply (e.g. current time).
    HandledSpeak(String),
    /// Not a simple local command — forward to Claude Sonnet.
    PassToClaude,
}

/// Try to execute a simple command locally.
pub fn try_handle(transcript: &str, bus: &Bus) -> FastPathOutcome {
    let raw = transcript.trim();
    if raw.is_empty() {
        return FastPathOutcome::PassToClaude;
    }
    let clean: String = raw
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() || c == '%' {
                c
            } else {
                ' '
            }
        })
        .collect();
    let s = clean.split_whitespace().collect::<Vec<_>>().join(" ");

    // 0. Feature-pack phrases (scanner, mirror, alarm sum …) come before everything else.
    if let Some(outcome) = pack_phrase(&s, bus) {
        return outcome;
    }

    // 1. Play / Pause / Stop / Resume (EN / DE / CS)
    if matches!(
        s.as_str(),
        "pause"
            | "pause music"
            | "pause the music"
            | "stop"
            | "stop music"
            | "stop the music"
            | "resume"
            | "resume music"
            | "play"
            | "play music"
            | "pauza"
            | "pozastav hudbu"
            | "zastav hudbu"
            | "zastav"
            | "pust hudbu"
            | "pokracuj"
            | "pokračuj"
            | "musik pausieren"
            | "musik stoppen"
            | "stopp"
            | "weiter"
            | "weiter spielen"
    ) {
        bus.send(Command::MusicTogglePlay);
        bus.emit(Event::Toast("Playback toggled".into()));
        return FastPathOutcome::HandledSilent;
    }

    // 2. Next / Skip track
    if matches!(
        s.as_str(),
        "next"
            | "next song"
            | "next track"
            | "skip"
            | "skip song"
            | "skip track"
            | "dalsi"
            | "další"
            | "dalsi pisnicka"
            | "další písnička"
            | "preskoc"
            | "přeskoč"
            | "nächstes lied"
            | "naechstes lied"
            | "überspringen"
            | "ueberspringen"
    ) {
        bus.send(Command::MusicNext);
        bus.emit(Event::Toast("Next track".into()));
        return FastPathOutcome::HandledSilent;
    }

    // 3. Previous / Back track
    if matches!(
        s.as_str(),
        "previous"
            | "previous song"
            | "previous track"
            | "go back"
            | "back"
            | "predchozi"
            | "předchozí"
            | "zpet"
            | "zpět"
            | "vorheriges lied"
            | "zurück"
            | "zurueck"
    ) {
        bus.send(Command::MusicPrev);
        bus.emit(Event::Toast("Previous track".into()));
        return FastPathOutcome::HandledSilent;
    }

    // 4. Volume Up / Louder
    if matches!(
        s.as_str(),
        "volume up"
            | "louder"
            | "turn it up"
            | "turn up"
            | "turn up the volume"
            | "hlasiteji"
            | "hlasitěji"
            | "pridej hlasitost"
            | "přidej hlasitost"
            | "lauter"
            | "mach lauter"
            | "lautstärke hoch"
    ) {
        bus.send(Command::VolumeDelta(0.12));
        return FastPathOutcome::HandledSilent;
    }

    // 5. Volume Down / Quieter
    if matches!(
        s.as_str(),
        "volume down"
            | "quieter"
            | "softer"
            | "turn it down"
            | "turn down"
            | "turn down the volume"
            | "tiseji"
            | "tišeji"
            | "ztlum"
            | "uber hlasitost"
            | "leiser"
            | "mach leiser"
            | "lautstärke runter"
    ) {
        bus.send(Command::VolumeDelta(-0.12));
        return FastPathOutcome::HandledSilent;
    }

    // 6. Explicit volume percentage ("volume 40", "volume 40%", "lautstärke 50", "hlasitost 30")
    if let Some(pct) = parse_explicit_volume(&s) {
        bus.send(Command::SetVolume((pct as f32) / 100.0));
        bus.emit(Event::Toast(format!("Volume {pct}%")));
        return FastPathOutcome::HandledSilent;
    }

    // 7. Favorite / Like current track
    if matches!(
        s.as_str(),
        "favorite"
            | "favorite this"
            | "favorite this song"
            | "like this song"
            | "like this"
            | "unfavorite"
            | "remove favorite"
            | "oblibene"
            | "oblíbené"
            | "pridat do oblibenych"
            | "přidat do oblíbených"
            | "favorit"
            | "gefällt mir"
    ) {
        bus.send(Command::MusicToggleFavorite);
        return FastPathOutcome::HandledSilent;
    }

    // 8. Mute / Unmute mic
    if matches!(
        s.as_str(),
        "mute" | "mute mic" | "mute microphone" | "ztlum mikrofon" | "mikrofon aus"
    ) {
        bus.send(Command::Mute(true));
        return FastPathOutcome::HandledSilent;
    }
    if matches!(s.as_str(), "unmute" | "unmute mic" | "mikrofon an") {
        bus.send(Command::Mute(false));
        return FastPathOutcome::HandledSilent;
    }

    // 9. Instant local time (EN / DE / CS)
    if matches!(
        s.as_str(),
        "what time is it" | "whats the time" | "what is the time" | "time" | "current time"
    ) {
        let now = Local::now();
        return FastPathOutcome::HandledSpeak(format!("It is {}.", now.format("%H:%M")));
    }
    if matches!(
        s.as_str(),
        "kolik je hodin" | "kolik je" | "jaký je čas" | "jaky je cas"
    ) {
        let now = Local::now();
        return FastPathOutcome::HandledSpeak(format!("Je {}.", now.format("%H:%M")));
    }
    if matches!(
        s.as_str(),
        "wie spät ist es" | "wie spaet ist es" | "wie viel uhr ist es"
    ) {
        let now = Local::now();
        return FastPathOutcome::HandledSpeak(format!("Es ist {} Uhr.", now.format("%H:%M")));
    }

    FastPathOutcome::PassToClaude
}

/// What a feature-pack phrase asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum PackIntent {
    Scan {
        telegram: bool,
    },
    Mirror(bool),
    Tutor {
        on: bool,
        lang: Option<&'static str>,
    },
    Dictation,
}

/// Recognize the feature-pack phrases in a cleaned (lowercase, no punctuation) transcript.
pub fn parse_pack_intent(s: &str) -> Option<PackIntent> {
    let has = |words: &[&str]| words.iter().any(|w| s.contains(w));
    if has(&[
        "scan this",
        "scan the",
        "scan a ",
        "scan my",
        "scan document",
        "scan receipt",
        "dokument scannen",
        "naskenuj",
    ]) || s == "scan"
    {
        return Some(PackIntent::Scan {
            telegram: has(&["telegram", "send it", "send to my phone"]),
        });
    }
    if crate::services::notes::is_start_phrase(s) {
        return Some(PackIntent::Dictation);
    }
    if has(&[
        "language tutor",
        "tutor mode",
        "sprachlehrer",
        "jazykovy lektor",
    ]) || (s.split_whitespace().count() <= 6
        && has(&[
            "practice ",
            "practise ",
            "let s practice",
            "uben",
            "procvic",
        ]))
    {
        let lang = crate::voice::tutor::language_in(s);
        let off = has(&["stop", " off", "end ", "exit", "beenden", "vypni", "ukonci"]);
        if !off || lang.is_none() {
            return Some(PackIntent::Tutor { on: !off, lang });
        }
    }
    // Short commands only: "why does a mirror flip things" is a question for Claude.
    let short = s.split_whitespace().count() <= 6;
    if short && has(&["mirror", "spiegel", "zrcadlo"]) {
        let off = has(&[" off", "stop", "close", "hide", " aus", "vypni", "zavri"]);
        return Some(PackIntent::Mirror(!off));
    }
    None
}

fn pack_phrase(s: &str, bus: &Bus) -> Option<FastPathOutcome> {
    // #22 While the anti-oversleep sum is on screen, a spoken number is the answer.
    if let Some(st) = crate::services::state() {
        if st.oversleep.is_active() && !crate::services::oversleep::numbers_in(s).is_empty() {
            bus.send(Command::AlarmAnswer(s.to_owned()));
            return Some(FastPathOutcome::HandledSilent);
        }
    }
    // #19 Custom routines ("good night", "movie time") run locally, before Claude.
    if let Some(st) = crate::services::state() {
        if let Some(routine) = st.routines.find(s) {
            crate::services::routines::run(&st, &routine);
            return Some(FastPathOutcome::HandledSilent);
        }
    }
    Some(match parse_pack_intent(s)? {
        PackIntent::Scan { telegram } => {
            match crate::services::state() {
                Some(st) => crate::services::scans::spawn_scan(&st, None, telegram),
                None => bus.send(Command::ScanDocument {
                    path: String::new(),
                }),
            }
            FastPathOutcome::HandledSpeak("Scanning. Hold it still.".into())
        }
        PackIntent::Dictation => {
            bus.send(Command::StartDictation);
            FastPathOutcome::HandledSilent
        }
        PackIntent::Tutor { on, lang } => {
            bus.send(Command::SetTutor {
                on,
                lang: lang.unwrap_or("").to_owned(),
            });
            if on {
                FastPathOutcome::HandledSilent
            } else {
                FastPathOutcome::HandledSpeak("Tutor off. Well done.".into())
            }
        }
        PackIntent::Mirror(on) => {
            bus.send(Command::SetMirror(on));
            FastPathOutcome::HandledSilent
        }
    })
}

fn parse_explicit_volume(s: &str) -> Option<u32> {
    let prefixes = [
        "volume ",
        "set volume ",
        "set volume to ",
        "hlasitost ",
        "lautstärke ",
        "lautstaerke ",
    ];
    for p in prefixes {
        if let Some(rest) = s.strip_prefix(p) {
            let num_str = rest
                .trim()
                .trim_end_matches('%')
                .trim_end_matches("percent")
                .trim();
            if let Ok(v) = num_str.parse::<u32>() {
                if v <= 100 {
                    return Some(v);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn feature_pack_phrases() {
        use super::{parse_pack_intent as p, PackIntent::*};
        assert_eq!(p("scan this receipt"), Some(Scan { telegram: false }));
        assert_eq!(
            p("scan the document and send it to telegram"),
            Some(Scan { telegram: true })
        );
        assert_eq!(p("smart mirror"), Some(Mirror(true)));
        assert_eq!(p("mirror off"), Some(Mirror(false)));
        assert_eq!(p("start a timelapse"), None, "the timelapse was removed");
        assert_eq!(
            p("why does a mirror flip left and right but not up and down"),
            None
        );
        assert_eq!(p("what is the weather"), None);
        assert_eq!(p("take a voice note"), Some(Dictation));
        assert_eq!(p("brainstorm mode"), Some(Dictation));
        assert_eq!(
            p("start language tutor in german"),
            Some(Tutor {
                on: true,
                lang: Some("German")
            })
        );
        assert_eq!(
            p("practice czech"),
            Some(Tutor {
                on: true,
                lang: Some("Czech")
            })
        );
        assert_eq!(
            p("stop tutor mode"),
            Some(Tutor {
                on: false,
                lang: None
            })
        );
    }

    use super::*;

    #[test]
    fn fast_path_handles_basic_multilingual_commands() {
        let bus = Bus::new();
        assert_eq!(
            try_handle("Pause music!", &bus),
            FastPathOutcome::HandledSilent
        );
        assert_eq!(
            try_handle("další písnička", &bus),
            FastPathOutcome::HandledSilent
        );
        assert_eq!(try_handle("lauter", &bus), FastPathOutcome::HandledSilent);
        assert_eq!(
            try_handle("volume 45%", &bus),
            FastPathOutcome::HandledSilent
        );
        assert_eq!(
            try_handle("favorite this song", &bus),
            FastPathOutcome::HandledSilent
        );
        assert!(matches!(
            try_handle("What time is it?", &bus),
            FastPathOutcome::HandledSpeak(_)
        ));
        assert!(matches!(
            try_handle("Kolik je hodin?", &bus),
            FastPathOutcome::HandledSpeak(_)
        ));
        assert!(matches!(
            try_handle("Wie spät ist es?", &bus),
            FastPathOutcome::HandledSpeak(_)
        ));
        assert_eq!(
            try_handle("Play some jazz from the 1960s", &bus),
            FastPathOutcome::PassToClaude
        );
    }
}
