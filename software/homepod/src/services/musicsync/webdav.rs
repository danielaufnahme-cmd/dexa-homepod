//! WebDAV music sync: PROPFIND listing, change detection and downloads.

use super::*;

/// Largest file taken from a WebDAV server.
pub(super) const DAV_MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;
pub(super) const DAV_MAX_DEPTH: usize = 24;
pub(super) const DAV_MAX_ENTRIES: usize = 200_000;
pub(super) const DAV_MAX_LISTING_BYTES: usize = 32 * 1024 * 1024;
pub(super) const DAV_STATE_FILE: &str = ".webdav_state.json";
pub(super) const PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getcontentlength/><d:getetag/><d:getlastmodified/></d:prop></d:propfind>"#;

/// One item of a PROPFIND answer. `rel` is the decoded, checked path below the base URL.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DavEntry {
    pub(super) rel: Vec<String>,
    pub(super) is_dir: bool,
    pub(super) size: Option<u64>,
    pub(super) etag: String,
    pub(super) modified: String,
}

/// What was recorded about a downloaded file (to skip it next time).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct DavSeen {
    pub(super) size: u64,
    pub(super) etag: String,
    pub(super) modified: String,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct DavReport {
    pub downloaded: usize,
    pub unchanged: usize,
    pub rejected: usize,
    pub too_large: usize,
    pub failed: usize,
}

impl DavReport {
    pub fn summary(&self) -> String {
        let mut s = format!(
            "{} new songs downloaded, {} unchanged",
            self.downloaded, self.unchanged
        );
        for (n, what) in [
            (self.too_large, "too large"),
            (self.rejected, "rejected paths"),
            (self.failed, "failed"),
        ] {
            if n > 0 {
                s.push_str(&format!(", {n} {what}"));
            }
        }
        s
    }
}

pub(super) fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub(super) fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Inner text of every element whose local name (namespace prefix ignored) is `local`.
pub(super) fn xml_elems<'a>(s: &'a str, local: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = s[pos..].find('<') {
        let start = pos + i + 1;
        let Some(end) = s[start..].find('>') else {
            break;
        };
        let tag = &s[start..start + end];
        pos = start + end + 1;
        if tag.starts_with('/') || tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        let name = tag
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        let short = name.rsplit(':').next().unwrap_or(name);
        if !short.eq_ignore_ascii_case(local) {
            continue;
        }
        if tag.ends_with('/') {
            out.push("");
            continue;
        }
        let close = format!("</{name}>");
        match s[pos..].find(&close) {
            Some(c) => {
                out.push(&s[pos..pos + c]);
                pos += c + close.len();
            }
            None => break,
        }
    }
    out
}

pub(super) fn has_elem(s: &str, local: &str) -> bool {
    !xml_elems(s, local).is_empty()
}

/// Turns a server `href` into the checked path below `base`. `None` = not acceptable (`..`, other host,
/// outside the base path, odd characters).
pub(super) fn dav_rel_path(href: &str, base: &url::Url) -> Option<Vec<String>> {
    let href = xml_unescape(href.trim());
    let raw_path = href.split(['?', '#']).next().unwrap_or("");
    // Looked at before the URL parser can quietly resolve `..` away.
    let raw_path = match raw_path.find("://") {
        Some(i) => raw_path[i + 3..]
            .find('/')
            .map(|j| &raw_path[i + 3 + j..])
            .unwrap_or("/"),
        None => raw_path,
    };
    for seg in raw_path.split('/') {
        let d = percent_decode(seg)?;
        if d == ".." || d.contains(['/', '\\', '\0']) {
            return None;
        }
    }
    let full = base.join(&href).ok()?;
    if full.scheme() != base.scheme()
        || full.host_str() != base.host_str()
        || full.port_or_known_default() != base.port_or_known_default()
    {
        return None;
    }
    let seg = |u: &url::Url| -> Option<Vec<String>> {
        u.path()
            .split('/')
            .filter(|s| !s.is_empty())
            .map(percent_decode)
            .collect()
    };
    let (b, f) = (seg(base)?, seg(&full)?);
    if f.len() < b.len() || f[..b.len()] != b[..] {
        return None;
    }
    let rel = f[b.len()..].to_vec();
    if rel
        .iter()
        .any(|s| s == ".." || s == "." || s.is_empty() || s.contains(['/', '\\', '\0']))
    {
        return None;
    }
    Some(rel)
}

/// Parse a 207 Multi-Status body. Items with a bad path are counted in the second value.
pub(super) fn parse_propfind(body: &str, base: &url::Url) -> (Vec<DavEntry>, usize) {
    let mut out = Vec::new();
    let mut rejected = 0;
    for resp in xml_elems(body, "response") {
        let Some(href) = xml_elems(resp, "href").first().copied() else {
            continue;
        };
        let Some(rel) = dav_rel_path(href, base) else {
            rejected += 1;
            continue;
        };
        // Use the propstat that carries the properties (status 200); ignore 404 ones.
        let props = xml_elems(resp, "propstat")
            .into_iter()
            .find(|p| {
                xml_elems(p, "status")
                    .first()
                    .is_none_or(|s| s.contains(" 200"))
            })
            .unwrap_or(resp);
        let text = |name: &str| {
            xml_elems(props, name)
                .first()
                .map(|t| xml_unescape(t.trim()))
                .unwrap_or_default()
        };
        let rtype = xml_elems(props, "resourcetype")
            .first()
            .copied()
            .unwrap_or("");
        out.push(DavEntry {
            rel,
            is_dir: has_elem(rtype, "collection"),
            size: text("getcontentlength").parse().ok(),
            etag: text("getetag"),
            modified: text("getlastmodified"),
        });
    }
    (out, rejected)
}

pub(super) fn dav_unchanged(local_len: Option<u64>, seen: Option<&DavSeen>, e: &DavEntry) -> bool {
    let (Some(len), Some(seen)) = (local_len, seen) else {
        return false;
    };
    if len != seen.size || e.size.is_some_and(|s| s != seen.size) {
        return false;
    }
    if !e.etag.is_empty() {
        seen.etag == e.etag
    } else {
        !e.modified.is_empty() && seen.modified == e.modified
    }
}

pub(super) async fn dav_request(
    http: &reqwest::Client,
    method: reqwest::Method,
    url: &url::Url,
    user: &str,
    password: &str,
) -> Result<reqwest::Response> {
    let mut req = http.request(method, url.clone());
    if !user.is_empty() {
        req = req.basic_auth(user, Some(password));
    }
    req.send()
        .await
        .map_err(|e| anyhow::anyhow!("music server request failed: {}", e.without_url()))
}

pub(super) async fn dav_list(
    http: &reqwest::Client,
    base: &url::Url,
    url: &url::Url,
    user: &str,
    password: &str,
) -> Result<(Vec<DavEntry>, usize)> {
    let method = reqwest::Method::from_bytes(b"PROPFIND")?;
    let mut req = http
        .request(method, url.clone())
        .header("Depth", "1")
        .header("Content-Type", "application/xml")
        .body(PROPFIND_BODY);
    if !user.is_empty() {
        req = req.basic_auth(user, Some(password));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("music server request failed: {}", e.without_url()))?;
    let status = resp.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        anyhow::bail!("music server refused the login (HTTP {})", status.as_u16());
    }
    anyhow::ensure!(
        status.as_u16() == 207,
        "music server answered HTTP {} to the file listing",
        status.as_u16()
    );
    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        body.extend_from_slice(
            &chunk.map_err(|e| anyhow::anyhow!("listing interrupted: {}", e.without_url()))?,
        );
        anyhow::ensure!(
            body.len() <= DAV_MAX_LISTING_BYTES,
            "the server's file listing is too big"
        );
    }
    Ok(parse_propfind(&String::from_utf8_lossy(&body), base))
}

/// Download `url` to `target` through a temp file in the same folder, then rename. `Ok(false)` = over the cap.
pub(super) async fn dav_download(
    http: &reqwest::Client,
    url: &url::Url,
    user: &str,
    password: &str,
    target: &Path,
    max: u64,
) -> Result<bool> {
    let resp = dav_request(http, reqwest::Method::GET, url, user, password).await?;
    anyhow::ensure!(
        resp.status().is_success(),
        "HTTP {}",
        resp.status().as_u16()
    );
    if resp.content_length().is_some_and(|l| l > max) {
        return Ok(false);
    }
    let parent = target.parent().context("no parent folder")?;
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .context("bad file name")?;
    let tmp = parent.join(format!(".{name}.part"));
    let result: Result<bool> = async {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        let mut got = 0u64;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk =
                chunk.map_err(|e| anyhow::anyhow!("download interrupted: {}", e.without_url()))?;
            got += chunk.len() as u64;
            if got > max {
                return Ok(false);
            }
            f.write_all(&chunk)?;
        }
        f.sync_all()?;
        Ok(true)
    }
    .await;
    match result {
        Ok(true) => {
            std::fs::rename(&tmp, target)?;
            Ok(true)
        }
        other => {
            let _ = std::fs::remove_file(&tmp); // our own half-written temp file
            other
        }
    }
}

/// Mirror the audio files below `base_url` into `dest` (new or changed ones only; nothing local is ever removed).
pub async fn webdav_sync(
    http: &reqwest::Client,
    base_url: &str,
    user: &str,
    password: &str,
    dest: &Path,
    max_file: u64,
) -> Result<DavReport> {
    let mut base =
        url::Url::parse(base_url.trim()).context("[music_server] url is not a valid URL")?;
    anyhow::ensure!(
        matches!(base.scheme(), "http" | "https"),
        "[music_server] url must start with http:// or https://"
    );
    anyhow::ensure!(
        base.username().is_empty() && base.password().is_none(),
        "[music_server] url must not contain a login (use user and MUSIC_SERVER_PASSWORD)"
    );
    if !base.path().ends_with('/') {
        base.set_path(&format!("{}/", base.path()));
    }
    std::fs::create_dir_all(dest)?;
    let root = dest.canonicalize()?;
    let state_path = dest.join(DAV_STATE_FILE);
    let mut seen: std::collections::HashMap<String, DavSeen> = std::fs::read(&state_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut report = DavReport::default();
    let mut stack: Vec<(Vec<String>, usize)> = vec![(Vec::new(), 0)];
    let mut total = 0usize;
    while let Some((dir_rel, depth)) = stack.pop() {
        let mut dir_url = base.clone();
        if !dir_rel.is_empty() {
            let mut segs = dir_url
                .path_segments_mut()
                .map_err(|_| anyhow::anyhow!("bad URL"))?;
            segs.pop_if_empty().extend(dir_rel.iter());
            segs.push("");
        }
        let (entries, rejected) = match dav_list(http, &base, &dir_url, user, password).await {
            Ok(r) => r,
            Err(e) if !dir_rel.is_empty() => {
                tracing::info!("music server folder skipped: {e:#}");
                report.failed += 1;
                continue;
            }
            Err(e) => return Err(e),
        };
        report.rejected += rejected;
        for e in entries {
            if e.rel == dir_rel {
                continue;
            }
            total += 1;
            anyhow::ensure!(total <= DAV_MAX_ENTRIES, "the server has too many files");
            // Depth 1 lists direct children only; anything else is a stray entry.
            if e.rel.len() != dir_rel.len() + 1 || e.rel[..dir_rel.len()] != dir_rel[..] {
                report.rejected += 1;
                continue;
            }
            if e.is_dir {
                if depth < DAV_MAX_DEPTH {
                    stack.push((e.rel, depth + 1));
                }
                continue;
            }
            let name = e.rel.last().map(String::as_str).unwrap_or("");
            if !AUDIO_EXT
                .iter()
                .any(|x| name.to_lowercase().ends_with(&format!(".{x}")))
            {
                continue;
            }
            if e.size.is_some_and(|s| s > max_file) {
                report.too_large += 1;
                continue;
            }
            let key = e.rel.join("/");
            let target = e.rel.iter().fold(dest.to_path_buf(), |p, s| p.join(s));
            let local_len = std::fs::metadata(&target)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| m.len());
            if dav_unchanged(local_len, seen.get(&key), &e) {
                report.unchanged += 1;
                continue;
            }
            let mut file_url = base.clone();
            if let Ok(mut segs) = file_url.path_segments_mut() {
                segs.pop_if_empty().extend(e.rel.iter());
            }
            let parent = target.parent().context("no parent folder")?;
            let one: Result<bool> = async {
                std::fs::create_dir_all(parent)?;
                anyhow::ensure!(
                    parent.canonicalize()?.starts_with(&root),
                    "path leaves the music folder"
                );
                dav_download(http, &file_url, user, password, &target, max_file).await
            }
            .await;
            match one {
                Ok(true) => {
                    let size = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
                    seen.insert(
                        key,
                        DavSeen {
                            size,
                            etag: e.etag,
                            modified: e.modified,
                        },
                    );
                    report.downloaded += 1;
                }
                Ok(false) => report.too_large += 1,
                Err(err) => {
                    tracing::info!("music server file failed: {err:#}");
                    report.failed += 1;
                }
            }
        }
    }
    let tmp = dest.join(format!("{DAV_STATE_FILE}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec(&seen)?)?;
    std::fs::rename(&tmp, &state_path)?;
    Ok(report)
}

pub async fn sync_webdav(lib: &Library, st: &Arc<ServiceState>) -> Result<DavReport> {
    let password = st
        .config
        .secret("MUSIC_SERVER_PASSWORD")
        .unwrap_or_default();
    let dest = lib.dir.join("server");
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(6 * 3600))
        .connect_timeout(Duration::from_secs(20))
        .build()?;
    let report = webdav_sync(
        &http,
        &lib.server.url,
        &lib.server.user,
        &password,
        &dest,
        DAV_MAX_FILE_BYTES,
    )
    .await?;
    lib.scan_folder("server", lib.server.pin_synced);
    Ok(report)
}
