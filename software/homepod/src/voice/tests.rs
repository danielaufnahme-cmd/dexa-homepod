use super::config::VoiceConfig;
use super::offline_reply::is_network_error;

#[test]
fn voice_config_defaults_to_sonnet_5_5() {
    let cfg = VoiceConfig::default();
    assert_eq!(VoiceConfig::default_claude_model(), "claude-sonnet-5-5");
    assert_eq!(cfg.claude_model, "claude-sonnet-5-5");
    assert_eq!(cfg.calendar_model, "claude-sonnet-5-5");
}

#[test]
fn network_error_detector_distinguishes_network_from_api_errors() {
    let conn_err = anyhow::Error::new(std::io::Error::new(
        std::io::ErrorKind::ConnectionRefused,
        "connection refused",
    ));
    assert!(is_network_error(&conn_err));

    let api_err = anyhow::anyhow!("Claude API failed (401 Unauthorized): invalid x-api-key");
    assert!(!is_network_error(&api_err));
}
