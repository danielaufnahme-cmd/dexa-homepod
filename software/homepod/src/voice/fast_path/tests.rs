#[test]
fn feature_pack_phrases() {
    use super::{parse_pack_intent as p, PackIntent::*};
    assert_eq!(p("scan this receipt"), Some(Scan));
    assert_eq!(p("scan the document"), Some(Scan));
    assert_eq!(p("smart mirror"), Some(Mirror(true)));
    assert_eq!(p("mirror off"), Some(Mirror(false)));
    assert_eq!(p("start a timelapse"), None, "the timelapse was removed");
    assert_eq!(
        p("why does a mirror flip left and right but not up and down"),
        None
    );
    assert_eq!(p("what is the weather"), None);
    // Dictation and the language tutor were removed: their phrases go to the assistant.
    assert_eq!(p("take a voice note"), None);
    assert_eq!(p("brainstorm mode"), None);
    assert_eq!(p("start language tutor in german"), None);
    assert_eq!(p("practice czech"), None);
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
