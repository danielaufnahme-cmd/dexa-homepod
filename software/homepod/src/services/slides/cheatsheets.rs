//! Cheat sheets: files in the cheat sheet folder, names, listing and saving.

use super::*;

pub const CHEAT_EXTS: [&str; 5] = ["md", "txt", "png", "jpg", "jpeg"];
/// Biggest cheat sheet accepted (the web panel body limit is 6 MB; base64 adds a third).
pub const CHEAT_MAX_BYTES: usize = 4 * 1024 * 1024;
pub(super) const CHEAT_MAX_NAME: usize = 80;
pub(super) const STARTER_SHEETS: [(&str, &str); 2] = [
    (
        "pi5-gpio-pinout.md",
        include_str!("../../../assets/cheatsheets/pi5-gpio-pinout.md"),
    ),
    (
        "desktop-mode-keys.md",
        include_str!("../../../assets/cheatsheets/desktop-mode-keys.md"),
    ),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheatsheetInfo {
    /// File name in the folder, e.g. "pi5-gpio-pinout.md".
    pub name: String,
    /// First Markdown heading, else the file name without extension.
    pub title: String,
    /// "markdown" | "text" | "image"
    pub kind: String,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MdKind {
    Heading,
    Paragraph,
    Bullet,
    Numbered,
    Code,
    Table,
    Rule,
    Quote,
}

/// One block of a parsed Markdown file. `level`: heading level 1..=3, or list nesting depth 0..;
/// `marker`: "•" for bullets, "3." for numbered items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MdBlock {
    pub kind: MdKind,
    pub text: String,
    pub level: u8,
    pub marker: String,
}

impl MdBlock {
    pub(super) fn new(kind: MdKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
            level: 0,
            marker: String::new(),
        }
    }
}

/// What the viewer shows for one sheet.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CheatsheetView {
    pub name: String,
    pub title: String,
    pub kind: String,
    pub blocks: Vec<MdBlock>,
    /// Absolute path of an image sheet ("" for text).
    pub image_path: String,
    /// Why it could not be opened ("" = fine).
    pub error: String,
}

pub fn cheat_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("cheatsheets")
}

pub(super) fn ext_of(name: &str) -> Option<String> {
    let (_, ext) = name.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    CHEAT_EXTS.contains(&ext.as_str()).then_some(ext)
}

pub(super) fn kind_of(ext: &str) -> &'static str {
    match ext {
        "md" => "markdown",
        "txt" => "text",
        _ => "image",
    }
}

/// A safe file name for the cheat-sheet folder: no folders, no leading dots, only `A-Z a-z 0-9 . _ -`
/// (spaces become `-`), an allowed extension, at most 80 characters. None = refuse.
pub fn sanitize_cheat_name(raw: &str) -> Option<String> {
    // Only the last path component counts ("../../etc/passwd.md" -> "passwd.md").
    let base = raw.trim().rsplit(['/', '\\']).next().unwrap_or("").trim();
    let mut out = String::with_capacity(base.len());
    for c in base.chars() {
        let c = if c.is_whitespace() { '-' } else { c };
        if (c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            && !(c == '-' && out.ends_with('-'))
        {
            out.push(c);
        }
    }
    let out = out.trim_start_matches(['.', '-']).to_owned();
    let ext = ext_of(&out)?;
    let stem = &out[..out.len() - ext.len() - 1];
    if stem.trim_matches(['.', '-', '_']).is_empty()
        || out.len() > CHEAT_MAX_NAME
        || out.contains("..")
    {
        return None;
    }
    // Normalise the extension to lower case.
    Some(format!("{stem}.{ext}"))
}

/// Write the starter sheets the first time the folder is created (a user who deletes them keeps it so).
pub fn seed_starter_sheets(dir: &Path) -> Result<bool> {
    if dir.exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(dir)?;
    for (name, text) in STARTER_SHEETS {
        std::fs::write(dir.join(name), text)?;
    }
    Ok(true)
}

pub(super) fn title_from(name: &str, text: Option<&str>) -> String {
    if let Some(text) = text {
        if let Some(h) = text
            .lines()
            .map(str::trim)
            .find_map(|l| l.strip_prefix("# "))
        {
            let h = clean_inline(h);
            if !h.is_empty() {
                return h;
            }
        }
    }
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
    stem.replace(['-', '_'], " ")
}

/// All sheets in the folder, sorted by name (sub-folders and other files are ignored).
pub fn list_cheatsheets(dir: &Path) -> Vec<CheatsheetInfo> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<CheatsheetInfo> = rd
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let ext = ext_of(&name)?;
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            let kind = kind_of(&ext);
            let text = (kind == "markdown" && size <= CHEAT_MAX_BYTES as u64)
                .then(|| std::fs::read_to_string(e.path()).ok())
                .flatten();
            Some(CheatsheetInfo {
                title: title_from(&name, text.as_deref()),
                name,
                kind: kind.into(),
                size,
            })
        })
        .collect();
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// Open one sheet. Unknown names and unreadable files come back with `error` set.
pub fn read_cheatsheet(dir: &Path, name: &str) -> CheatsheetView {
    let mut view = CheatsheetView {
        name: name.to_owned(),
        title: title_from(name, None),
        ..Default::default()
    };
    let Some(safe) = sanitize_cheat_name(name).filter(|s| s == name) else {
        view.error = "Unknown cheat sheet".into();
        return view;
    };
    let path = dir.join(&safe);
    let ext = ext_of(&safe).unwrap_or_default();
    view.kind = kind_of(&ext).into();
    match std::fs::metadata(&path) {
        Ok(m) if m.is_file() && m.len() <= CHEAT_MAX_BYTES as u64 => {}
        Ok(m) if m.is_file() => {
            view.error = "This file is too large to show".into();
            return view;
        }
        _ => {
            view.error = "This cheat sheet is gone".into();
            return view;
        }
    }
    if view.kind == "image" {
        view.image_path = path.to_string_lossy().into_owned();
        return view;
    }
    match std::fs::read_to_string(&path) {
        Ok(text) if view.kind == "markdown" => {
            view.title = title_from(&safe, Some(&text));
            view.blocks = parse_markdown(&text);
        }
        Ok(text) => {
            view.blocks = vec![MdBlock::new(
                MdKind::Code,
                text.trim_end().replace('\t', "    "),
            )]
        }
        Err(_) => view.error = "This file is not readable text".into(),
    }
    view
}

/// Store an uploaded sheet. Returns the stored file name.
pub fn save_cheatsheet(dir: &Path, raw_name: &str, bytes: &[u8]) -> Result<String> {
    let Some(name) = sanitize_cheat_name(raw_name) else {
        bail!("Use a .md, .txt, .png, .jpg or .jpeg file name");
    };
    if bytes.is_empty() {
        bail!("The file is empty");
    }
    if bytes.len() > CHEAT_MAX_BYTES {
        bail!(
            "The file is larger than {} MB",
            CHEAT_MAX_BYTES / (1024 * 1024)
        );
    }
    let ext = ext_of(&name).unwrap_or_default();
    match ext.as_str() {
        "png" if !bytes.starts_with(&[0x89, b'P', b'N', b'G']) => {
            bail!("This is not a PNG picture")
        }
        "jpg" | "jpeg" if !bytes.starts_with(&[0xFF, 0xD8]) => bail!("This is not a JPEG picture"),
        "md" | "txt" if std::str::from_utf8(bytes).is_err() => bail!("Text sheets must be UTF-8"),
        _ => {}
    }
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{name}.tmp"));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, dir.join(&name))?;
    Ok(name)
}

/// Take a sheet off the slide. The file is moved to `cheatsheets/.removed/` (the last copy is kept),
/// never destroyed. False = no such sheet.
pub fn remove_cheatsheet(dir: &Path, name: &str) -> Result<bool> {
    let Some(safe) = sanitize_cheat_name(name).filter(|s| s == name) else {
        return Ok(false);
    };
    let path = dir.join(&safe);
    if !path.is_file() {
        return Ok(false);
    }
    let bin = dir.join(".removed");
    std::fs::create_dir_all(&bin)?;
    std::fs::rename(&path, bin.join(&safe))?;
    Ok(true)
}
