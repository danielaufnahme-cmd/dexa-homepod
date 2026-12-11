use tokio::sync::mpsc;

use crate::bus::Bus;
use crate::voice::VoiceConfig;

use super::prompt::select_model;
use super::stream::{pop_complete_sentences, SseState};

#[test]
fn sentence_splitter_keeps_decimals_and_splits_sentences() {
    let mut buf = "It is 22.5 degrees outside. Ready for dinner?".to_owned();
    let sentences = pop_complete_sentences(&mut buf);
    assert_eq!(sentences, vec!["It is 22.5 degrees outside."]);
    assert_eq!(buf, "Ready for dinner?");
}

#[tokio::test]
async fn sse_parses_text_and_tool_use_blocks() {
    let bus = Bus::new();
    let (tx, mut rx) = mpsc::channel(8);
    let mut sse = SseState::default();

    let events = [
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Checking now. "}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
        r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t1","name":"timer_set","input":{}}}"#,
        r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"seconds\":60}"}}"#,
        r#"{"type":"content_block_stop","index":1}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"}}"#,
    ];

    for ev in events {
        sse.handle_event(ev, &tx, &bus).unwrap();
    }
    assert_eq!(rx.recv().await.as_deref(), Some("Checking now."));

    let (_content, calls, stop, text) = sse.into_assistant_blocks();
    assert_eq!(stop, "tool_use");
    assert_eq!(text, "Checking now.");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "t1");
    assert_eq!(calls[0].1, "timer_set");
    assert_eq!(calls[0].2["seconds"], 60);
}

#[test]
fn default_model_is_sonnet_5_5() {
    let cfg = VoiceConfig::default();
    assert_eq!(cfg.claude_model, "claude-sonnet-5-5");
    assert_eq!(cfg.calendar_model, "claude-sonnet-5-5");
    assert_eq!(
        select_model(&cfg, "Set a timer for 5 minutes", false),
        "claude-sonnet-5-5"
    );
}

#[test]
fn calendar_routing_prefers_calendar_model_even_when_claude_model_overridden() {
    let cfg = VoiceConfig {
        claude_model: "claude-haiku-5-5".into(),
        ..VoiceConfig::default()
    };

    assert_eq!(
        select_model(&cfg, "What is the weather in Prague?", false),
        "claude-haiku-5-5"
    );

    for prompt in [
        "What is on my CALENDAR today?",
        "Schedule a call at 3pm",
        "Do I have any meeting tomorrow?",
        "Add an Event for Friday",
        "Book a dentist appointment",
        "Co mám v KALENDÁŘI?",
        "Naplánuj schůzku na zítra",
        "Přidej novou událost",
    ] {
        assert_eq!(
            select_model(&cfg, prompt, false),
            "claude-sonnet-5-5",
            "expected calendar_model for prompt: {prompt}"
        );
    }

    // Tool loop fallback: even for an ambiguous prompt, calling a calendar tool switches to calendar_model.
    assert_eq!(
        select_model(&cfg, "Check that for me", true),
        "claude-sonnet-5-5"
    );

    // Custom calendar_model override is respected as well.
    let custom = VoiceConfig {
        claude_model: "claude-haiku-5-5".into(),
        calendar_model: "claude-opus-4".into(),
        ..VoiceConfig::default()
    };
    assert_eq!(
        select_model(&custom, "My schedule please", false),
        "claude-opus-4"
    );
    assert_eq!(select_model(&custom, "Hello", true), "claude-opus-4");
}
