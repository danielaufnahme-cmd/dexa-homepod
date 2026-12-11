//! What a backup must never contain: denied folders, file names and secret-looking text.

use super::*;

/// Why a folder of this name stays out of every backup (None = it may be copied).
pub fn denied_dir(name: &str) -> Option<&'static str> {
    let n = name.to_lowercase();
    DENIED_DIRS
        .iter()
        .find(|(d, _)| *d == n)
        .map(|(_, why)| *why)
}

/// File names that never go into a backup, whatever is in them. `lock.json` holds the privacy-lock PIN hash,
/// `matrix.json` the Matrix access token and keys, `hotspot.txt` and the two QR pictures the hotspot password.
pub fn is_denied_name(name: &str) -> bool {
    let n = name.to_lowercase();
    n == "secrets.toml"
        || [
            "lock.json",
            "matrix.json",
            "hotspot.txt",
            "hotspot_qr.png",
            "wifi_qr.png",
        ]
        .contains(&n.as_str())
        || n == ".env"
        || n.starts_with(".env.")
        || n.starts_with("id_rsa")
        || n.starts_with("id_ed25519")
        || n.starts_with("id_ecdsa")
        || [".pem", ".key", ".p12", ".pfx", ".keystore", ".netrc"]
            .iter()
            .any(|e| n.ends_with(e))
        || [
            "secret",
            "token",
            "credential",
            "apikey",
            "api_key",
            "password",
            "passwd",
        ]
        .iter()
        .any(|w| n.contains(w))
}

/// Does this text hold an API key, token or password? (A key name with a value, or a known key shape.)
pub fn contains_secret(text: &str) -> bool {
    if [
        "sk-ant-",
        "-----BEGIN",
        "xoxb-",
        "xoxp-",
        "ghp_",
        "github_pat_",
        "AKIA",
    ]
    .iter()
    .any(|m| text.contains(m))
    {
        return true;
    }
    for line in text.lines() {
        let lower = line.to_lowercase();
        let Some(sep) = lower.find(['=', ':']) else {
            continue;
        };
        let key = lower[..sep].trim().trim_matches(|c| c == '"' || c == '\'');
        let named = [
            "api_key",
            "apikey",
            "api-key",
            "token",
            "password",
            "passwd",
            "secret",
            "access_key",
            "private_key",
        ]
        .iter()
        .any(|w| key.ends_with(w) || key.contains(&format!("{w}_")));
        if !named {
            continue;
        }
        let value = line[sep + 1..]
            .trim()
            .trim_end_matches(',')
            .trim()
            .trim_matches(|c| c == '"' || c == '\'');
        if value.len() >= 8 && !matches!(value, "true" | "false" | "null") && !value.contains(' ') {
            return true;
        }
    }
    false
}

/// Why this file must stay out of the backup, if it must.
pub(super) fn denied(path: &Path) -> Option<&'static str> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if is_denied_name(name) {
        return Some("secret file name");
    }
    let small = std::fs::metadata(path)
        .map(|m| m.len() <= SCAN_MAX_BYTES)
        .unwrap_or(false);
    let texty = matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase()
            .as_str(),
        "toml" | "json" | "txt" | "md" | "yaml" | "yml" | "ini" | "conf" | "cfg" | "env" | ""
    );
    if small && texty {
        if let Ok(text) = std::fs::read_to_string(path) {
            if contains_secret(&text) {
                return Some("looks like an API key or token");
            }
        }
    }
    None
}
