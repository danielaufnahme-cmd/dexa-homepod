//! Tests of the denylist's name and key-shape rules.

use super::*;

#[test]
fn denylist_knows_names_and_key_shapes() {
    for name in [
        "secrets.toml",
        "SECRETS.TOML",
        ".env",
        ".env.local",
        "id_ed25519",
        "server.pem",
        "tls.key",
        "api_token.json",
        "my-credentials.json",
    ] {
        assert!(is_denied_name(name), "{name}");
    }
    for name in [
        "config.toml",
        "packages.json",
        "summary.md",
        "keyboard.json",
        "monkey.jpg",
    ] {
        assert!(!is_denied_name(name), "{name}");
    }
    assert!(contains_secret("TELEGRAM_BOT_TOKEN = \"123456:abcdefgh\""));
    assert!(contains_secret("{\"api_key\": \"abcdefgh12345678\"}"));
    assert!(contains_secret("-----BEGIN OPENSSH PRIVATE KEY-----"));
    assert!(!contains_secret(
        "claude_model = \"claude-sonnet-5-5\"\nvoice_id = \"abc\""
    ));
    assert!(!contains_secret(
        "We talked about the token budget: it is fine."
    ));
    assert!(!contains_secret("password = \"\"\nuse_token = true"));
}
