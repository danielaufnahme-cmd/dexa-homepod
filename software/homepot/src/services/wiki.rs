//! Offline wiki packs (Tools tab): download once, read without the internet.
//!
//! Catalogue (`catalogue()`): Rust docs, Python docs, Arch Wiki and Simple English Wikipedia as Kiwix ZIM files from
//! `download.kiwix.org` (the newest file is looked up in the mirror's directory listing at the moment of asking, so no
//! date is baked in), and Linux man pages read from this machine's own `man` (nothing to download).
//!
//! * Size: `Command::WikiCheckSize { pack }` sends a `HEAD` request and shows the exact `Content-Length` ("38.3 MB");
//!   until then the built-in estimate shows as "about 3 GB". `WikiDownload` checks it again and checks free space first.
//! * Download: resumable (`.part` file + `Range`), progress as `Event::WikiPacks`, `WikiCancel` keeps the part for later.
//!   Files go to `[wiki] dir` (default `<data_dir>/wiki`). Redirects must stay on https.
//! * Reading: a ZIM is served on 127.0.0.1 by `kiwix-serve` (started on demand, stopped after 2 idle minutes); titles
//!   come from its `/suggest` JSON, an article is fetched and stripped to plain text for the screen. Man pages use
//!   `man -k` / `man -P cat`. No `kiwix-serve` = "not available on this machine".
//! * Article text is untrusted data (anybody can edit a wiki): `wiki_lookup` hands it to Claude inside a data marker.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use serde::Deserialize;

use crate::bus::{Bus, Command, Event};
use crate::services::tooltypes::{WikiHit, WikiPackView};
use crate::services::ServiceState;

const MIRROR: &str = "https://download.kiwix.org/zim";
const MARGIN_BYTES: u64 = 300 * 1000 * 1000;
const MAX_ARTICLE_CHARS: usize = 6000;

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct WikiConfig {
    /// "" = `<data_dir>/wiki`.
    pub dir: String,
}

impl Default for WikiConfig {
    fn default() -> Self {
        Self { dir: String::new() }
    }
}

pub struct PackDef {
    pub id: &'static str,
    pub name: &'static str,
    /// "zim" | "man"
    pub format: &'static str,
    /// Directory listing of the mirror, and the file name prefix up to the date (`..._2026-10.zim`).
    pub listing: &'static str,
    pub prefix: &'static str,
    pub approx: &'static str,
    pub note: &'static str,
}

pub fn catalogue() -> &'static [PackDef] {
    &[
        PackDef {
            id: "rust",
            name: "Rust docs (DevDocs)",
            format: "zim",
            listing: "devdocs",
            prefix: "devdocs_en_rust_",
            approx: "about 6 MB",
            note: "Language reference and std library",
        },
        PackDef {
            id: "python",
            name: "Python docs (DevDocs)",
            format: "zim",
            listing: "devdocs",
            prefix: "devdocs_en_python_",
            approx: "about 5 MB",
            note: "Language, library and tutorial",
        },
        PackDef {
            id: "archwiki",
            name: "Arch Wiki",
            format: "zim",
            listing: "other",
            prefix: "archlinux_en_all_maxi_",
            approx: "about 40 MB",
            note: "English Arch Linux wiki",
        },
        PackDef {
            id: "simplewiki",
            name: "Simple English Wikipedia",
            format: "zim",
            listing: "wikipedia",
            prefix: "wikipedia_en-simple_all_maxi_",
            approx: "about 3 GB",
            note: "Simple English Wikipedia with pictures",
        },
        PackDef {
            id: "man",
            name: "Linux man pages",
            format: "man",
            listing: "",
            prefix: "",
            approx: "",
            note: "From this machine's own man pages (nothing to download)",
        },
    ]
}

pub fn find_pack(id: &str) -> Option<&'static PackDef> {
    catalogue().iter().find(|p| p.id == id)
}

// ---------------------------------------------------------------------------------------------------- pure helpers

/// "38.3 MB", "3.1 GB" (decimal units, like the download page).
pub fn format_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} kB", b / 1e3)
    } else {
        format!("{bytes} B")
    }
}

/// The newest `prefix + YYYY-MM + .zim` named in a directory listing page.
pub fn pick_latest(listing_html: &str, prefix: &str) -> Option<String> {
    let mut best: Option<String> = None;
    let mut rest = listing_html;
    while let Some(i) = rest.find(prefix) {
        let tail = &rest[i + prefix.len()..];
        let date: String = tail.chars().take(7).collect();
        let ok = date.len() == 7
            && date.as_bytes()[4] == b'-'
            && date
                .chars()
                .enumerate()
                .all(|(k, c)| k == 4 || c.is_ascii_digit())
            && tail[7..].starts_with(".zim");
        if ok {
            let name = format!("{prefix}{date}.zim");
            if best.as_ref().map_or(true, |b| name > *b) {
                best = Some(name);
            }
        }
        rest = &rest[i + prefix.len()..];
    }
    best
}

/// Only plain file names (no path, no option-like names).
pub fn safe_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 100
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// Free bytes on the file system that holds `dir` (or its nearest existing parent).
pub fn free_bytes(dir: &Path) -> u64 {
    let mut p = dir;
    while !p.exists() {
        match p.parent() {
            Some(x) => p = x,
            None => return 0,
        }
    }
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_encoded_bytes().to_vec()) else {
        return 0;
    };
    // SAFETY: statvfs with a valid NUL-terminated path and an out struct of the right type.
    unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c.as_ptr(), &mut s) == 0 {
            (s.f_bavail as u64).saturating_mul(s.f_frsize as u64)
        } else {
            0
        }
    }
}

/// Room for the rest of the download plus a safety margin?
pub fn enough_space(free: u64, total: u64, already: u64) -> bool {
    free >= total.saturating_sub(already).saturating_add(MARGIN_BYTES)
}

#[derive(Debug, Deserialize)]
struct Suggestion {
    #[serde(default)]
    label: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    kind: String,
}

/// `(title, path)` pairs out of kiwix-serve's `/suggest` JSON (the full-text "containing…" entry is dropped).
pub fn parse_suggestions(json: &str) -> Vec<(String, String)> {
    serde_json::from_str::<Vec<Suggestion>>(json)
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.kind != "pattern" && !s.path.is_empty())
        .map(|s| {
            (
                strip_tags(if s.value.is_empty() {
                    &s.label
                } else {
                    &s.value
                }),
                s.path,
            )
        })
        .take(30)
        .collect()
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag && !c.is_control() => out.push(c),
            _ => {}
        }
    }
    out.trim().to_owned()
}

/// Percent-encode each path segment of a ZIM article path.
pub fn encode_path(path: &str) -> String {
    path.trim_start_matches('/')
        .split('/')
        .map(|seg| {
            seg.bytes()
                .map(|b| {
                    if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                        (b as char).to_string()
                    } else {
                        format!("%{b:02X}")
                    }
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Remove nroff overstrike (`x\bx`, `_\bx`) and escape sequences from `man` output.
pub fn clean_man(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '\u{8}' {
            out.pop();
        } else if c == '\n' || c == '\t' || !c.is_control() {
            out.push(c);
        }
    }
    out
}

pub fn valid_man_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 60
        && !n.starts_with('-')
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-:".contains(c))
}

/// `man -k` lines like `ls (1)  - list directory contents` -> ("ls(1)", "list directory contents").
pub fn parse_man_k(text: &str) -> Vec<WikiHit> {
    text.lines()
        .filter_map(|l| {
            let (head, desc) = l.split_once(" - ")?;
            let head = head.trim();
            let name = head.split(',').next()?.trim().replace(" (", "(");
            let name = name.split_whitespace().next()?.to_owned();
            (name.contains('(') && valid_man_name(name.split('(').next()?)).then(|| WikiHit {
                title: name,
                snippet: desc.trim().chars().take(100).collect(),
            })
        })
        .take(30)
        .collect()
}

/// A short, screen-sized answer: the start of the article, cut at a sentence or word end.
pub fn short_answer(text: &str, max: usize) -> String {
    let t: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= max {
        return t;
    }
    let cut: String = t.chars().take(max).collect();
    match cut.rfind(". ") {
        Some(i) if i > max / 2 => cut[..=i].to_owned(),
        _ => format!("{}…", cut.rsplit_once(' ').map_or(cut.as_str(), |x| x.0)),
    }
}

/// Best title for a spoken query: exact (case-insensitive) first, then prefix, then the first hit.
pub fn best_hit<'a>(query: &str, hits: &'a [WikiHit]) -> Option<&'a WikiHit> {
    let q = query.trim().to_lowercase();
    hits.iter()
        .find(|h| h.title.to_lowercase() == q)
        .or_else(|| hits.iter().find(|h| h.title.to_lowercase().starts_with(&q)))
        .or_else(|| hits.first())
}

// ---------------------------------------------------------------------------------------------------- service

#[derive(Clone, Default)]
struct Remote {
    file: String,
    url: String,
    size: Option<u64>,
}

struct Zim {
    pack: String,
    port: u16,
    name: String,
    last_used: Instant,
    _child: tokio::process::Child,
}

pub struct WikiService {
    bus: Bus,
    dir: PathBuf,
    remote: Mutex<std::collections::HashMap<String, Remote>>,
    active: Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>,
    progress: Mutex<std::collections::HashMap<String, (u64, String)>>,
    zim: tokio::sync::Mutex<Option<Zim>>,
    http: reqwest::Client,
}

fn client() -> reqwest::Client {
    let policy = reqwest::redirect::Policy::custom(|a| {
        if a.url().scheme() == "https" && a.previous().len() < 6 {
            a.follow()
        } else {
            a.stop()
        }
    });
    reqwest::Client::builder()
        .user_agent("homepot-wiki")
        .redirect(policy)
        .connect_timeout(Duration::from_secs(15))
        .build()
        .unwrap_or_default()
}

impl WikiService {
    pub fn new_in(bus: Bus, config: &crate::config::Config, data_dir: &Path) -> Self {
        let cfg: WikiConfig = config.section("wiki");
        let dir = if cfg.dir.trim().is_empty() {
            data_dir.join("wiki")
        } else {
            PathBuf::from(cfg.dir.trim())
        };
        Self {
            bus,
            dir,
            remote: Default::default(),
            active: Default::default(),
            progress: Default::default(),
            zim: tokio::sync::Mutex::new(None),
            http: client(),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn local_file(&self, def: &PackDef) -> Option<(PathBuf, bool)> {
        let mut best: Option<(String, bool)> = None;
        for e in std::fs::read_dir(&self.dir).ok()?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let (complete, stem) = match n.strip_suffix(".part") {
                Some(s) => (false, s.to_owned()),
                None => (true, n.clone()),
            };
            if stem.starts_with(def.prefix)
                && stem.ends_with(".zim")
                && safe_file_name(&n)
                && best
                    .as_ref()
                    .map_or(true, |(b, bc)| (complete, &n) > (*bc, b))
            {
                best = Some((n, complete));
            }
        }
        best.map(|(n, c)| (self.dir.join(n), c))
    }

    pub fn views(&self) -> Vec<WikiPackView> {
        let remote = self.remote.lock().unwrap();
        let active = self.active.lock().unwrap();
        let progress = self.progress.lock().unwrap();
        catalogue()
            .iter()
            .map(|d| {
                let mut v = WikiPackView {
                    id: d.id.into(),
                    name: d.name.into(),
                    format: d.format.into(),
                    note: d.note.into(),
                    ..Default::default()
                };
                if d.format == "man" {
                    let ok = crate::services::toolhub::binary_exists("man");
                    v.state = if ok { "system".into() } else { "error".into() };
                    v.note = if ok {
                        d.note.into()
                    } else {
                        "man is not available on this machine".into()
                    };
                    v.size_text = "on this machine".into();
                    return v;
                }
                let r = remote.get(d.id);
                v.source_url =
                    r.map_or_else(|| format!("{MIRROR}/{}/", d.listing), |r| r.url.clone());
                match r.and_then(|r| r.size) {
                    Some(s) => {
                        (v.size_bytes, v.size_text, v.size_exact) = (Some(s), format_size(s), true)
                    }
                    None => v.size_text = d.approx.into(),
                }
                let local = self.local_file(d);
                let on_disk = local
                    .as_ref()
                    .and_then(|(p, _)| std::fs::metadata(p).ok())
                    .map_or(0, |m| m.len());
                v.downloaded_bytes = progress.get(d.id).map_or(on_disk, |p| p.0.max(on_disk));
                let total = v.size_bytes.unwrap_or(0);
                if total > 0 {
                    v.progress = (v.downloaded_bytes as f32 / total as f32).clamp(0.0, 1.0);
                }
                v.state = match (&local, active.contains_key(d.id)) {
                    (_, true) => "downloading",
                    (Some((_, true)), _) => "ready",
                    (Some((_, false)), _) => "partial",
                    (None, _) => "remote",
                }
                .into();
                if let Some((_, err)) = progress.get(d.id) {
                    if !err.is_empty() {
                        v.note = err.clone();
                        if v.state == "remote" || v.state == "partial" {
                            v.state = if v.state == "partial" {
                                "partial".into()
                            } else {
                                "error".into()
                            };
                        }
                    }
                }
                if v.state == "ready" {
                    v.progress = 1.0;
                }
                v
            })
            .collect()
    }

    pub fn emit(&self) {
        self.bus.emit(Event::WikiPacks(self.views()));
    }

    fn set_note(&self, id: &str, bytes: u64, err: &str) {
        self.progress
            .lock()
            .unwrap()
            .insert(id.to_owned(), (bytes, err.to_owned()));
    }

    /// Look up the newest file and its exact size (one listing request, one HEAD request).
    pub async fn check_size(&self, id: &str) -> Result<Remote2> {
        let def = find_pack(id)
            .filter(|d| d.format == "zim")
            .ok_or_else(|| anyhow!("That pack has nothing to download"))?;
        let listing = self
            .http
            .get(format!("{MIRROR}/{}/", def.listing))
            .timeout(Duration::from_secs(20))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        let file = pick_latest(&listing, def.prefix)
            .ok_or_else(|| anyhow!("The download site has no {} file right now", def.name))?;
        let url = format!("{MIRROR}/{}/{file}", def.listing);
        let resp = self
            .http
            .head(&url)
            .timeout(Duration::from_secs(20))
            .send()
            .await?
            .error_for_status()?;
        let size = resp
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|s| *s > 0);
        let r = Remote {
            file: file.clone(),
            url: url.clone(),
            size,
        };
        self.remote.lock().unwrap().insert(id.to_owned(), r);
        self.emit();
        Ok(Remote2 { file, url, size })
    }

    pub async fn download(self: &Arc<Self>, id: &str) -> Result<()> {
        let def = find_pack(id)
            .filter(|d| d.format == "zim")
            .ok_or_else(|| anyhow!("That pack has nothing to download"))?;
        if self.active.lock().unwrap().contains_key(id) {
            bail!("already downloading");
        }
        let known = self
            .remote
            .lock()
            .unwrap()
            .get(id)
            .filter(|r| r.size.is_some())
            .cloned();
        let r = match known {
            Some(r) => Remote2 {
                file: r.file,
                url: r.url,
                size: r.size,
            },
            None => self.check_size(id).await?,
        };
        let Some(total) = r.size else {
            bail!("The server did not tell the file size")
        };
        if !safe_file_name(&r.file) || !r.url.starts_with("https://download.kiwix.org/") {
            bail!("Unexpected download address");
        }
        std::fs::create_dir_all(&self.dir)?;
        let part = self.dir.join(format!("{}.part", r.file));
        let final_path = self.dir.join(&r.file);
        if final_path.is_file() {
            bail!("{} is already downloaded", def.name);
        }
        let have = std::fs::metadata(&part).map_or(0, |m| m.len());
        if !enough_space(free_bytes(&self.dir), total, have) {
            let msg = format!(
                "Not enough free space: {} needed",
                format_size(total.saturating_sub(have) + MARGIN_BYTES)
            );
            self.set_note(id, have, &msg);
            self.emit();
            bail!("{msg}");
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.active
            .lock()
            .unwrap()
            .insert(id.to_owned(), cancel.clone());
        self.set_note(id, have, "");
        self.emit();
        let me = self.clone();
        let id = id.to_owned();
        tokio::spawn(async move {
            let res = me
                .fetch(&id, &r.url, &part, &final_path, total, &cancel)
                .await;
            me.active.lock().unwrap().remove(&id);
            match res {
                Ok(true) => {
                    me.progress.lock().unwrap().remove(&id);
                    me.bus.emit(Event::Toast(format!(
                        "{} is ready offline",
                        find_pack(&id).map_or("Pack", |d| d.name)
                    )));
                }
                Ok(false) => me.set_note(
                    &id,
                    std::fs::metadata(&part).map_or(0, |m| m.len()),
                    "Cancelled (resumes later)",
                ),
                Err(e) => {
                    tracing::warn!("wiki: download {id}: {e:#}");
                    me.set_note(
                        &id,
                        std::fs::metadata(&part).map_or(0, |m| m.len()),
                        &format!("Download failed: {e}"),
                    );
                }
            }
            me.emit();
        });
        Ok(())
    }

    /// Stream into the `.part` file (resuming with `Range`). Ok(true) = finished, Ok(false) = cancelled.
    async fn fetch(
        &self,
        id: &str,
        url: &str,
        part: &Path,
        dest: &Path,
        total: u64,
        cancel: &AtomicBool,
    ) -> Result<bool> {
        use tokio::io::AsyncWriteExt;
        let have = std::fs::metadata(part).map_or(0, |m| m.len());
        let mut req = self.http.get(url);
        if have > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        let mut resp = req.send().await?.error_for_status()?;
        let resumed = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
        let mut file = if resumed {
            tokio::fs::OpenOptions::new()
                .append(true)
                .open(part)
                .await?
        } else {
            tokio::fs::File::create(part).await? // the server ignored Range: start over
        };
        let mut done = if resumed { have } else { 0 };
        let mut last = Instant::now();
        while let Some(chunk) = resp.chunk().await? {
            if cancel.load(Ordering::Relaxed) {
                file.flush().await?;
                return Ok(false);
            }
            file.write_all(&chunk).await?;
            done += chunk.len() as u64;
            if last.elapsed() >= Duration::from_secs(1) {
                last = Instant::now();
                self.set_note(id, done, "");
                self.emit();
            }
        }
        file.flush().await?;
        drop(file);
        if done != total {
            bail!(
                "The download ended early ({} of {})",
                format_size(done),
                format_size(total)
            );
        }
        tokio::fs::rename(part, dest).await?;
        Ok(true)
    }

    pub fn cancel(&self, id: &str) {
        if let Some(f) = self.active.lock().unwrap().get(id) {
            f.store(true, Ordering::Relaxed);
        }
    }

    // ---- reading

    async fn serve(&self, def: &PackDef) -> Result<(u16, String)> {
        let mut g = self.zim.lock().await;
        if let Some(z) = g.as_mut().filter(|z| z.pack == def.id) {
            z.last_used = Instant::now();
            return Ok((z.port, z.name.clone()));
        }
        *g = None; // another pack was open: stop its server
        if !crate::services::toolhub::binary_exists("kiwix-serve") {
            bail!("kiwix-serve is not available on this machine");
        }
        let (path, complete) = self
            .local_file(def)
            .ok_or_else(|| anyhow!("{} is not downloaded", def.name))?;
        if !complete {
            bail!("{} is only partly downloaded", def.name);
        }
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0")?;
            l.local_addr()?.port()
        };
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let child = tokio::process::Command::new("kiwix-serve")
            .args([
                "--address=127.0.0.1".to_owned(),
                format!("--port={port}"),
                "--".to_owned(),
                path.to_string_lossy().into_owned(),
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        for _ in 0..50 {
            if tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_ok()
            {
                *g = Some(Zim {
                    pack: def.id.into(),
                    port,
                    name: name.clone(),
                    last_used: Instant::now(),
                    _child: child,
                });
                return Ok((port, name));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        bail!("kiwix-serve did not start")
    }

    /// Stop the ZIM server when it has been idle for 2 minutes.
    pub async fn reap_idle(&self) {
        let mut g = self.zim.lock().await;
        if g.as_ref()
            .is_some_and(|z| z.last_used.elapsed() > Duration::from_secs(120))
        {
            *g = None;
        }
    }

    pub async fn search(&self, id: &str, query: &str) -> Result<Vec<WikiHit>> {
        let def = find_pack(id).ok_or_else(|| anyhow!("Unknown pack"))?;
        let q: String = query.chars().filter(|c| !c.is_control()).take(80).collect();
        let q = q.trim();
        if q.is_empty() {
            bail!("Nothing to search for");
        }
        if def.format == "man" {
            if !crate::services::toolhub::binary_exists("man") {
                bail!("man is not available on this machine");
            }
            if !valid_man_name(q) {
                bail!("Man page names have letters, digits and . _ + - only");
            }
            let out = tokio::process::Command::new("man")
                .args(["-k", "--", q])
                .stdin(std::process::Stdio::null())
                .output()
                .await?;
            return Ok(parse_man_k(&String::from_utf8_lossy(&out.stdout)));
        }
        let (port, name) = self.serve(def).await?;
        let body = self
            .http
            .get(format!("http://127.0.0.1:{port}/suggest"))
            .query(&[("content", name.as_str()), ("term", q)])
            .timeout(Duration::from_secs(10))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        Ok(parse_suggestions(&body)
            .into_iter()
            .map(|(t, p)| WikiHit {
                title: t,
                snippet: p,
            })
            .collect())
    }

    /// Plain text of an article. `title` is a hit's `title` (man) or its `snippet` = ZIM path (ZIM packs).
    pub async fn article(&self, id: &str, key: &str) -> Result<String> {
        let def = find_pack(id).ok_or_else(|| anyhow!("Unknown pack"))?;
        if def.format == "man" {
            let (name, section) = match key.split_once('(') {
                Some((n, s)) => (n.to_owned(), s.trim_end_matches(')').to_owned()),
                None => (key.to_owned(), String::new()),
            };
            if !valid_man_name(&name)
                || !(section.is_empty()
                    || (section.len() <= 3 && section.chars().all(|c| c.is_ascii_alphanumeric())))
            {
                bail!("Bad man page name");
            }
            let mut args: Vec<String> = vec!["-P".into(), "cat".into()];
            if !section.is_empty() {
                args.push(section);
            }
            args.push("--".into());
            args.push(name);
            let out = tokio::process::Command::new("man")
                .args(&args)
                .env("MANWIDTH", "60")
                .stdin(std::process::Stdio::null())
                .output()
                .await
                .map_err(|_| anyhow!("man is not available on this machine"))?;
            if !out.status.success() {
                bail!("No such man page");
            }
            return Ok(clean_man(&String::from_utf8_lossy(&out.stdout))
                .chars()
                .take(MAX_ARTICLE_CHARS)
                .collect());
        }
        let (port, name) = self.serve(def).await?;
        if key.chars().any(char::is_control) || key.len() > 300 {
            bail!("Bad article path");
        }
        let html = self
            .http
            .get(format!(
                "http://127.0.0.1:{port}/content/{name}/{}",
                encode_path(key)
            ))
            .timeout(Duration::from_secs(15))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        Ok(crate::services::recipe::strip_html(&html)
            .chars()
            .take(MAX_ARTICLE_CHARS)
            .collect())
    }

    /// Ids of the packs that can be read right now.
    pub fn readable(&self) -> Vec<&'static str> {
        catalogue()
            .iter()
            .filter(|d| {
                if d.format == "man" {
                    crate::services::toolhub::binary_exists("man")
                } else {
                    self.local_file(d).is_some_and(|(_, c)| c)
                }
            })
            .map(|d| d.id)
            .collect()
    }
}

/// `check_size` result (kept apart from the private `Remote`).
#[derive(Debug, Clone)]
pub struct Remote2 {
    pub file: String,
    pub url: String,
    pub size: Option<u64>,
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let st2 = st.clone();
    rt.spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            st2.tools.wiki.reap_idle().await;
        }
    });
    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Command::WikiList) => st.tools.wiki.emit(),
                Ok(Command::WikiCheckSize { pack }) => {
                    let st = st.clone();
                    tokio::spawn(async move {
                        if let Err(e) = st.tools.wiki.check_size(&pack).await {
                            st.bus.emit(Event::Toast(format!("Wiki: {e}")));
                        }
                    });
                }
                Ok(Command::WikiDownload { pack }) => {
                    let st = st.clone();
                    tokio::spawn(async move {
                        if let Err(e) = st.tools.wiki.download(&pack).await {
                            st.bus.emit(Event::Toast(format!("Wiki: {e}")));
                        }
                    });
                }
                Ok(Command::WikiCancel { pack }) => st.tools.wiki.cancel(&pack),
                Ok(Command::WikiSearch { pack, query }) => {
                    let st = st.clone();
                    tokio::spawn(async move {
                        match st.tools.wiki.search(&pack, &query).await {
                            Ok(hits) => st.bus.emit(Event::WikiResults { pack, query, hits }),
                            Err(e) => st.bus.emit(Event::Toast(format!("Wiki: {e}"))),
                        }
                    });
                }
                Ok(Command::WikiOpen { pack, key }) => {
                    let st = st.clone();
                    tokio::spawn(async move {
                        match st.tools.wiki.article(&pack, &key).await {
                            Ok(text) => st.bus.emit(Event::WikiArticle {
                                pack,
                                title: key,
                                text,
                            }),
                            Err(e) => st.bus.emit(Event::Toast(format!("Wiki: {e}"))),
                        }
                    });
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_shown_in_mb_and_gb() {
        assert_eq!(format_size(38_311_014), "38.3 MB");
        assert_eq!(format_size(3_121_060_947), "3.1 GB");
        assert_eq!(format_size(900), "900 B");
        assert_eq!(format_size(15_000), "15 kB");
    }

    #[test]
    fn picks_the_newest_dated_file_from_a_listing() {
        let html = r#"<a href="archlinux_en_all_maxi_2026-07.zim">x</a> <a href="archlinux_en_all_maxi_2026-10.zim">y</a>
            <a href="archlinux_en_all_maxi_2026-10.zim.torrent">t</a> <a href="archlinux_en_all_nopic_2026-12.zim">z</a> <a href="archlinux_en_all_maxi_2025-12.zim">o</a>"#;
        assert_eq!(
            pick_latest(html, "archlinux_en_all_maxi_").as_deref(),
            Some("archlinux_en_all_maxi_2026-10.zim")
        );
        assert_eq!(
            pick_latest(html, "archlinux_en_all_nopic_").as_deref(),
            Some("archlinux_en_all_nopic_2026-12.zim")
        );
        assert_eq!(pick_latest(html, "nothing_"), None);
        assert_eq!(
            pick_latest("devdocs_en_rust_20x6-07.zim", "devdocs_en_rust_"),
            None
        );
    }

    #[test]
    fn every_catalogue_entry_is_sane() {
        let ids: Vec<_> = catalogue().iter().map(|p| p.id).collect();
        assert_eq!(ids, ["rust", "python", "archwiki", "simplewiki", "man"]);
        for p in catalogue().iter().filter(|p| p.format == "zim") {
            assert!(
                p.prefix.ends_with('_')
                    && !p.approx.is_empty()
                    && safe_file_name(&format!("{}2026-10.zim", p.prefix))
            );
            assert!(["devdocs", "other", "wikipedia"].contains(&p.listing));
        }
        assert!(find_pack("nope").is_none());
    }

    #[test]
    fn file_names_and_paths_are_safe() {
        assert!(safe_file_name("devdocs_en_rust_2026-10.zim"));
        for bad in [
            "", "../x.zim", "-o.zim", ".hidden", "a b.zim", "a/b.zim", "x;rm.zim",
        ] {
            assert!(!safe_file_name(bad), "{bad}");
        }
        assert_eq!(
            encode_path("A/Hello World?.html"),
            "A/Hello%20World%3F.html"
        );
        assert_eq!(encode_path("/A/ä"), "A/%C3%A4");
        assert!(
            valid_man_name("ls")
                && valid_man_name("pthread_create")
                && !valid_man_name("-k")
                && !valid_man_name("a b")
                && !valid_man_name("a;b")
        );
    }

    #[test]
    fn free_space_check_keeps_a_margin() {
        assert!(enough_space(4_000_000_000, 3_121_060_947, 0));
        assert!(!enough_space(3_200_000_000, 3_121_060_947, 0));
        assert!(enough_space(600_000_000, 3_121_060_947, 2_900_000_000));
        assert!(!enough_space(500_000_000, 3_121_060_947, 2_900_000_000));
        assert!(free_bytes(Path::new("/tmp/does/not/exist/yet")) > 0);
    }

    #[test]
    fn parses_suggestions_man_output_and_answers() {
        let json = r#"[{"value":"Pacman","label":"<b>Pac</b>man","kind":"path","path":"A/Pacman"},{"value":"containing 'pac'","label":"x","kind":"pattern","path":""},{"value":"","label":"Paccache","kind":"path","path":"A/Paccache"}]"#;
        assert_eq!(
            parse_suggestions(json),
            vec![
                ("Pacman".to_string(), "A/Pacman".to_string()),
                ("Paccache".to_string(), "A/Paccache".to_string())
            ]
        );
        assert!(parse_suggestions("not json").is_empty());
        let man = "ls (1)               - list directory contents\nls (1p)              - list directory contents\nlsblk (8)            - list block devices\ngarbage line\n";
        let hits = parse_man_k(man);
        assert_eq!(hits.len(), 3);
        assert_eq!(
            (hits[0].title.as_str(), hits[0].snippet.as_str()),
            ("ls(1)", "list directory contents")
        );
        assert_eq!(
            clean_man("N\u{8}NA\u{8}AM\u{8}ME\u{8}E\n_\u{8}hi\u{1b}[0m"),
            "NAME\nhi[0m"
        );
        assert_eq!(short_answer("One. Two. Three.", 100), "One. Two. Three.");
        let long = format!("{} end", "word ".repeat(100));
        let s = short_answer(&long, 50);
        assert!(s.chars().count() <= 51 && s.ends_with('…'));
        let hits = vec![
            WikiHit {
                title: "Rust (language)".into(),
                snippet: String::new(),
            },
            WikiHit {
                title: "Rust".into(),
                snippet: String::new(),
            },
        ];
        assert_eq!(best_hit("rust", &hits).unwrap().title, "Rust");
        assert_eq!(best_hit("rus", &hits).unwrap().title, "Rust (language)");
        assert_eq!(best_hit("zzz", &hits).unwrap().title, "Rust (language)");
        assert!(best_hit("x", &[]).is_none());
    }

    /// A tiny local HTTP server stands in for the mirror: HEAD gives the size, Range resumes the download.
    async fn mock_server(body: Vec<u8>) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else {
                    break;
                };
                let body = body.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let head = req.starts_with("HEAD");
                    let from = req.lines().find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("range: bytes=")
                            .and_then(|r| r.trim_end_matches('-').parse::<usize>().ok())
                    });
                    let (status, slice) = match from {
                        Some(f) => ("206 Partial Content", &body[f.min(body.len())..]),
                        None => ("200 OK", &body[..]),
                    };
                    let hdr = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n", slice.len());
                    let _ = s.write_all(hdr.as_bytes()).await;
                    if !head {
                        let _ = s.write_all(slice).await;
                    }
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn downloads_resume_and_finish_against_a_local_mock() {
        let body: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let port = mock_server(body.clone()).await;
        let dir = std::env::temp_dir().join(format!("homepot-wiki-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let svc = Arc::new(WikiService::new_in(
            Bus::new(),
            &crate::config::Config::default(),
            &dir,
        ));
        let url = format!("http://127.0.0.1:{port}/f.zim");
        // size by HEAD
        let head = svc.http.head(&url).send().await.unwrap();
        assert_eq!(
            head.headers()
                .get("content-length")
                .unwrap()
                .to_str()
                .unwrap(),
            "100000"
        );
        // a half-finished part is resumed with Range
        let part = svc.dir().join("devdocs_en_rust_2026-10.zim.part");
        let dest = svc.dir().join("devdocs_en_rust_2026-10.zim");
        std::fs::create_dir_all(svc.dir()).unwrap();
        std::fs::write(&part, &body[..40_000]).unwrap();
        let cancel = AtomicBool::new(false);
        assert!(svc
            .fetch("rust", &url, &part, &dest, 100_000, &cancel)
            .await
            .unwrap());
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert!(!part.exists());
        // wrong total = error, part kept
        let part2 = svc.dir().join("b.zim.part");
        assert!(svc
            .fetch("rust", &url, &part2, &svc.dir().join("b.zim"), 99, &cancel)
            .await
            .is_err());
        assert!(part2.exists());
        // cancelled
        let part3 = svc.dir().join("c.zim.part");
        cancel.store(true, Ordering::Relaxed);
        assert!(!svc
            .fetch(
                "rust",
                &url,
                &part3,
                &svc.dir().join("c.zim"),
                100_000,
                &cancel
            )
            .await
            .unwrap());
        // the view sees the finished pack
        let rust = svc.views().into_iter().find(|v| v.id == "rust").unwrap();
        assert_eq!((rust.state.as_str(), rust.progress), ("ready", 1.0));
        assert_eq!(
            svc.views()
                .into_iter()
                .find(|v| v.id == "simplewiki")
                .unwrap()
                .size_text,
            "about 3 GB"
        );
        assert!(svc.readable().contains(&"rust"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
