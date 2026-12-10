//! Clipboard history sync: the last 20 text entries from `cliphist`, minus
//! anything that looks like a secret. Triggered by `wl-paste --watch`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use dexa_link::{cap_clipboard, ClipEntry, MAX_CLIPBOARD_ENTRIES, MAX_CLIPBOARD_ENTRY_BYTES};

/// MIME type password managers set to mark a copied secret.
pub const PASSWORD_HINT_MIME: &str = "x-kde-passwordManagerHint";

/// One line of `cliphist list`.
#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    /// cliphist id (digits).
    pub id: String,
    /// Preview text from the list.
    pub preview: String,
}

/// `cliphist list`
pub fn list_argv() -> Vec<String> {
    ["cliphist", "list"].map(String::from).to_vec()
}
/// `cliphist decode <id>`; None unless the id is all digits.
pub fn decode_argv(id: &str) -> Option<Vec<String>> {
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
        .then(|| vec!["cliphist".into(), "decode".into(), id.into()])
}
/// `wl-paste --list-types`
pub fn types_argv() -> Vec<String> {
    ["wl-paste", "--list-types"].map(String::from).to_vec()
}
/// `wl-paste --watch echo changed`: prints a line on every clipboard change.
pub fn watch_argv() -> Vec<String> {
    ["wl-paste", "--watch", "echo", "changed"]
        .map(String::from)
        .to_vec()
}

/// Parse `cliphist list` (`<id>\t<preview>` per line), newest first. Binary
/// entries (`[[ binary data ... ]]`) are dropped.
pub fn parse_list(out: &str) -> Vec<ListItem> {
    out.lines()
        .filter_map(|l| {
            let (id, preview) = l.split_once('\t')?;
            if preview.starts_with("[[ binary data")
                || id.is_empty()
                || !id.chars().all(|c| c.is_ascii_digit())
            {
                return None;
            }
            Some(ListItem {
                id: id.to_string(),
                preview: preview.to_string(),
            })
        })
        .collect()
}

/// True if a MIME list (`wl-paste --list-types`) carries the password-manager hint.
pub fn has_password_hint(types: &str) -> bool {
    types
        .lines()
        .any(|l| l.trim().eq_ignore_ascii_case(PASSWORD_HINT_MIME))
}

/// Heuristic for secrets that were copied without a hint: private key blocks,
/// well-known token prefixes, and long whitespace-free random-looking tokens.
pub fn looks_like_secret(text: &str) -> bool {
    let t = text.trim();
    if t.contains("-----BEGIN ") && t.contains("PRIVATE KEY") {
        return true;
    }
    if t.contains(char::is_whitespace)
        || t.contains("://")
        || t.starts_with('/')
        || t.starts_with("~/")
    {
        return false;
    }
    const PREFIXES: [&str; 9] = [
        "ghp_",
        "gho_",
        "github_pat_",
        "sk-",
        "xoxb-",
        "xoxp-",
        "AKIA",
        "eyJ",
        "glpat-",
    ];
    if t.len() >= 20 && PREFIXES.iter().any(|p| t.starts_with(p)) {
        return true;
    }
    if t.len() < 24 {
        return false;
    }
    let lower = t.chars().any(|c| c.is_ascii_lowercase());
    let upper = t.chars().any(|c| c.is_ascii_uppercase());
    let digit = t.chars().any(|c| c.is_ascii_digit());
    let symbol = t.chars().any(|c| !c.is_ascii_alphanumeric());
    let classes = [lower, upper, digit, symbol].iter().filter(|b| **b).count();
    let hex_only = t.len() >= 32 && t.chars().all(|c| c.is_ascii_hexdigit());
    classes >= 3 || hex_only
}

/// Drop entries that are known secrets (by id) or look like secrets; keep the
/// newest [`MAX_CLIPBOARD_ENTRIES`] within the size cap.
pub fn select_entries(items: &[(String, String)], secret_ids: &HashSet<String>) -> Vec<ClipEntry> {
    cap_clipboard(
        items
            .iter()
            .filter(|(id, text)| !secret_ids.contains(id) && !looks_like_secret(text))
            .map(|(_, text)| ClipEntry { text: text.clone() })
            .collect(),
    )
}

/// Decode (with a cache by id) the newest items and filter them.
async fn current_entries(
    cache: &mut HashMap<String, String>,
    secret_ids: &mut HashSet<String>,
    newest_is_secret: bool,
) -> Result<Vec<ClipEntry>, String> {
    let t = Duration::from_secs(5);
    let out = crate::proc::run(&list_argv(), t, &[]).await?;
    if out.code != 0 {
        return Err(format!("cliphist: {}", crate::proc::short(&out.stderr, 80)));
    }
    let list = parse_list(&String::from_utf8_lossy(&out.stdout));
    if newest_is_secret {
        if let Some(first) = list.first() {
            secret_ids.insert(first.id.clone());
        }
    }
    let mut items = Vec::new();
    for it in list.iter().take(MAX_CLIPBOARD_ENTRIES + 10) {
        if secret_ids.contains(&it.id) {
            continue;
        }
        let text = match cache.get(&it.id) {
            Some(t) => t.clone(),
            None => {
                // Cheap pre-check on the preview: do not even decode secrets.
                if looks_like_secret(&it.preview) {
                    secret_ids.insert(it.id.clone());
                    continue;
                }
                let Some(argv) = decode_argv(&it.id) else {
                    continue;
                };
                let d = crate::proc::run(&argv, t, &[]).await?;
                if d.code != 0 || d.stdout.len() > MAX_CLIPBOARD_ENTRY_BYTES {
                    continue;
                }
                let text = String::from_utf8_lossy(&d.stdout).into_owned();
                cache.insert(it.id.clone(), text.clone());
                text
            }
        };
        items.push((it.id.clone(), text));
    }
    if cache.len() > 200 {
        cache.clear();
    }
    Ok(select_entries(&items, secret_ids))
}

/// Background task: send the clipboard history whenever it changes.
pub async fn run(shared: std::sync::Arc<crate::core::Shared>) {
    let mut cache = HashMap::new();
    let mut secret_ids = HashSet::new();
    let mut last: Option<Vec<ClipEntry>> = None;
    let mut watcher = spawn_watcher();
    let mut interval = tokio::time::interval(Duration::from_secs(5));
    loop {
        // Wake on a clipboard change, or every 5 s as a fallback.
        let changed = match watcher.as_mut() {
            Some(w) => {
                let line = tokio::select! {
                    l = w.next_line() => Some(l),
                    _ = interval.tick() => None,
                };
                match line {
                    Some(None) => {
                        watcher = None; // wl-paste ended; retry on the next tick
                        false
                    }
                    Some(Some(_)) => true,
                    None => false,
                }
            }
            None => {
                interval.tick().await;
                watcher = spawn_watcher();
                false
            }
        };
        if !shared.cfg().clipboard.sync || !shared.is_connected() {
            continue;
        }
        if changed {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let hinted = changed
            && crate::proc::run(&types_argv(), Duration::from_secs(2), &[])
                .await
                .map(|o| has_password_hint(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or(false);
        match current_entries(&mut cache, &mut secret_ids, hinted).await {
            Ok(entries) if last.as_ref() != Some(&entries) => {
                if shared
                    .post(dexa_link::ToHomepod::Clipboard {
                        entries: entries.clone(),
                    })
                    .await
                    .is_ok()
                {
                    last = Some(entries);
                }
            }
            Ok(_) => {}
            Err(e) => tracing::debug!("clipboard: {e}"),
        }
    }
}

struct Watcher {
    lines: tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    _child: tokio::process::Child,
}

impl Watcher {
    async fn next_line(&mut self) -> Option<String> {
        self.lines.next_line().await.ok().flatten()
    }
}

fn spawn_watcher() -> Option<Watcher> {
    use tokio::io::AsyncBufReadExt;
    let argv = watch_argv();
    let mut child = tokio::process::Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let out = child.stdout.take()?;
    Some(Watcher {
        lines: tokio::io::BufReader::new(out).lines(),
        _child: child,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cliphist_list() {
        let out = "12\thello world\n11\t[[ binary data 1 KiB png 10x10 ]]\n10\tsecond\tline\nbad line\nx1\tno\n";
        let l = parse_list(out);
        assert_eq!(l.len(), 2);
        assert_eq!(
            l[0],
            ListItem {
                id: "12".into(),
                preview: "hello world".into()
            }
        );
        assert_eq!(l[1].preview, "second\tline");
    }

    #[test]
    fn decode_argv_only_for_numeric_ids() {
        assert_eq!(decode_argv("42").unwrap(), ["cliphist", "decode", "42"]);
        assert!(decode_argv("42; rm -rf /").is_none());
        assert!(decode_argv("").is_none());
        assert!(decode_argv("-h").is_none());
    }

    #[test]
    fn password_manager_hint() {
        assert!(has_password_hint("text/plain\nx-kde-passwordManagerHint\n"));
        assert!(!has_password_hint("text/plain\nimage/png\n"));
    }

    #[test]
    fn secrets_are_recognised() {
        assert!(looks_like_secret(
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789"
        ));
        assert!(looks_like_secret("Zk3$9fLq0Pw!xT7vBn2#Yd8RmC4eHs1A"));
        assert!(looks_like_secret(
            "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
        ));
        assert!(looks_like_secret(
            "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----"
        ));
        assert!(looks_like_secret("eyJhbGciOiJIUzI1NiJ9.abcdefghijklmnop"));
    }

    #[test]
    fn normal_text_is_not_a_secret() {
        for t in [
            "hello world",
            "https://example.com/some/very/long/path?with=query&and=more_stuff_12345",
            "/home/daniel/Projects/dexa_homepot/software/Cargo.toml",
            "Donaudampfschifffahrtsgesellschaft",
            "short",
            "a sentence with 12345 and symbols !? that is quite long indeed",
            "someone.longname@example.com",
        ] {
            assert!(!looks_like_secret(t), "{t}");
        }
    }

    #[test]
    fn selection_filters_caps_and_keeps_order() {
        let mut secret_ids = HashSet::new();
        secret_ids.insert("2".to_string());
        let items: Vec<(String, String)> = vec![
            ("3".into(), "newest".into()),
            ("2".into(), "from password manager".into()),
            ("1".into(), "Zk3$9fLq0Pw!xT7vBn2#Yd8RmC4eHs1A".into()),
            ("0".into(), "oldest".into()),
        ];
        let sel = select_entries(&items, &secret_ids);
        assert_eq!(
            sel,
            vec![
                ClipEntry {
                    text: "newest".into()
                },
                ClipEntry {
                    text: "oldest".into()
                }
            ]
        );
        let many: Vec<(String, String)> = (0..40)
            .map(|i| (i.to_string(), format!("entry {i}")))
            .collect();
        assert_eq!(select_entries(&many, &HashSet::new()).len(), 20);
        let huge = vec![("1".to_string(), "x ".repeat(MAX_CLIPBOARD_ENTRY_BYTES))];
        assert!(select_entries(&huge, &HashSet::new()).is_empty());
    }

    #[test]
    fn argvs() {
        assert_eq!(list_argv(), ["cliphist", "list"]);
        assert_eq!(watch_argv(), ["wl-paste", "--watch", "echo", "changed"]);
        assert_eq!(types_argv(), ["wl-paste", "--list-types"]);
    }
}
