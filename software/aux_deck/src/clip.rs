//! Clipboard history from `cliphist list`; selecting an entry = `cliphist decode <id>` piped into `wl-copy`.

#[derive(Debug, Clone, PartialEq)]
pub struct ClipEntry {
    pub id: String,
    pub preview: String,
}

pub const MAX_ENTRIES: usize = 20;

pub fn list_argv() -> Vec<String> {
    vec!["cliphist".into(), "list".into()]
}

pub fn decode_argv(id: &str) -> Vec<String> {
    vec!["cliphist".into(), "decode".into(), id.to_string()]
}

pub fn copy_argv() -> Vec<String> {
    vec!["wl-copy".into()]
}

/// Lines are `ID<TAB>preview`, newest first. Keeps the first 20; previews are one line, at most 90 chars.
pub fn parse_list(text: &str) -> Vec<ClipEntry> {
    text.lines()
        .filter_map(|l| {
            let (id, rest) = l.split_once('\t')?;
            let id = id.trim();
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let one_line: String = rest.split_whitespace().collect::<Vec<_>>().join(" ");
            let preview: String = if one_line.chars().count() > 90 {
                one_line
                    .chars()
                    .take(89)
                    .chain(std::iter::once('…'))
                    .collect()
            } else {
                one_line
            };
            Some(ClipEntry {
                id: id.to_string(),
                preview,
            })
        })
        .take(MAX_ENTRIES)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ids_and_previews() {
        let text = "42\thello   world\n41\t[[ binary data 12 KiB png 100x100 ]]\nbad line\n40\t\tindented\n";
        let e = parse_list(text);
        assert_eq!(e.len(), 3);
        assert_eq!(
            e[0],
            ClipEntry {
                id: "42".into(),
                preview: "hello world".into()
            }
        );
        assert!(e[1].preview.starts_with("[[ binary"));
        assert_eq!(e[2].preview, "indented");
    }

    #[test]
    fn keeps_only_20_and_truncates() {
        let text: String = (0..30)
            .map(|i| format!("{i}\t{}\n", "x".repeat(200)))
            .collect();
        let e = parse_list(&text);
        assert_eq!(e.len(), 20);
        assert_eq!(e[0].preview.chars().count(), 90);
        assert!(e[0].preview.ends_with('…'));
    }

    #[test]
    fn argv() {
        assert_eq!(decode_argv("42"), vec!["cliphist", "decode", "42"]);
        assert_eq!(copy_argv(), vec!["wl-copy"]);
        assert_eq!(list_argv(), vec!["cliphist", "list"]);
    }
}
