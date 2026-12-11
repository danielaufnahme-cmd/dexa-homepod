//! Subsonic API sync (token auth, album parsing) and rsync sync.

use super::*;

pub fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32)
        .collect();
    let (mut a0, mut b0, mut c0, mut d0) =
        (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64).wrapping_mul(8)).to_le_bytes());
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f2 = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f2.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    [a0, b0, c0, d0]
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The auth query of a Subsonic call: `u`, `t = md5(password + salt)`, `s`, API version, client, JSON.
pub fn subsonic_auth(user: &str, password: &str, salt: &str) -> Vec<(String, String)> {
    vec![
        ("u".into(), user.into()),
        ("t".into(), md5_hex(format!("{password}{salt}").as_bytes())),
        ("s".into(), salt.into()),
        ("v".into(), "1.16.1".into()),
        ("c".into(), "homepod".into()),
        ("f".into(), "json".into()),
    ]
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServerSong {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_s: f64,
    pub bytes: u64,
    pub suffix: String,
}

pub(super) fn subsonic_ok(v: &Value) -> Result<&Value> {
    let r = &v["subsonic-response"];
    if r["status"] == "ok" {
        Ok(r)
    } else {
        anyhow::bail!(
            "{}",
            r["error"]["message"]
                .as_str()
                .unwrap_or("the server refused the request")
        )
    }
}

/// `getAlbumList2` answer -> album ids.
pub fn parse_album_list(v: &Value) -> Result<Vec<String>> {
    let r = subsonic_ok(v)?;
    Ok(r["albumList2"]["album"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default())
}

/// `getAlbum` answer -> songs.
pub fn parse_album(v: &Value) -> Result<Vec<ServerSong>> {
    let r = subsonic_ok(v)?;
    let s = |x: &Value, k: &str| x[k].as_str().unwrap_or("").to_owned();
    Ok(r["album"]["song"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|x| !x["isDir"].as_bool().unwrap_or(false) && x["id"].as_str().is_some())
                .map(|x| ServerSong {
                    id: s(x, "id"),
                    title: s(x, "title"),
                    artist: s(x, "artist"),
                    album: s(x, "album"),
                    duration_s: x["duration"].as_f64().unwrap_or(0.0),
                    bytes: x["size"].as_u64().unwrap_or(0),
                    suffix: s(x, "suffix"),
                })
                .collect()
        })
        .unwrap_or_default())
}

/// rsync over ssh, no shell, no password prompt. `None` when the remote is not `[user@]host:path`.
pub fn rsync_argv(remote: &str, dest: &Path) -> Option<Vec<String>> {
    let r = remote.trim();
    let (host, path) = r.split_once(':')?;
    let ok_host = !host.is_empty()
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '-' | '_'));
    if !ok_host || path.is_empty() || r.contains('\n') {
        return None;
    }
    let src = if r.ends_with('/') {
        r.to_owned()
    } else {
        format!("{r}/")
    };
    let mut dest_s = dest.to_string_lossy().into_owned();
    if !dest_s.ends_with('/') {
        dest_s.push('/');
    }
    let mut v: Vec<String> = [
        "rsync",
        "-rt",
        "--partial",
        "--partial-dir=.rsync-partial",
        "--timeout=60",
        "--safe-links",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for ext in AUDIO_EXT {
        v.push(format!("--include=*.{ext}"));
    }
    v.extend(
        ["--include=*/", "--exclude=*"]
            .iter()
            .map(|s| s.to_string()),
    );
    v.push("-e".into());
    v.push("ssh -o BatchMode=yes -o ConnectTimeout=15".into());
    v.push("--".into());
    v.push(src);
    v.push(dest_s);
    Some(v)
}

pub(super) async fn subsonic_get(
    lib: &Library,
    st: &Arc<ServiceState>,
    method: &str,
    extra: &[(&str, String)],
) -> Result<Value> {
    let password = st
        .config
        .secret("MUSIC_SERVER_PASSWORD")
        .context("MUSIC_SERVER_PASSWORD is not set")?;
    let mut params = subsonic_auth(&lib.server.user, &password, &random_salt());
    for (k, v) in extra {
        params.push(((*k).to_owned(), v.clone()));
    }
    let url = format!(
        "{}/rest/{method}.view",
        lib.server.url.trim_end_matches('/')
    );
    let resp = lib
        .http
        .get(url)
        .query(&params)
        .send()
        .await
        .context("music server unreachable")?;
    anyhow::ensure!(
        resp.status().is_success(),
        "music server answered {}",
        resp.status()
    );
    resp.json()
        .await
        .context("the music server did not answer with JSON")
}

/// Queue every song of the Subsonic server that is not in the library, while the budget has room.
pub async fn sync_subsonic(lib: &Library, st: &Arc<ServiceState>) -> Result<usize> {
    let ping = subsonic_get(lib, st, "ping", &[]).await?;
    subsonic_ok(&ping)?;
    let mut queued = 0usize;
    let mut planned: u64 = 0;
    let mut offset = 0usize;
    let pin = lib.server.pin_synced;
    let room = |planned: u64, lib: &Library| -> bool {
        let used: u64 = lib
            .store
            .lock()
            .unwrap()
            .entries
            .iter()
            .map(|e| e.bytes)
            .sum();
        lib.budget == 0 || used + planned <= lib.budget
    };
    loop {
        let list = subsonic_get(
            lib,
            st,
            "getAlbumList2",
            &[
                ("type", "alphabeticalByName".into()),
                ("size", "100".into()),
                ("offset", offset.to_string()),
            ],
        )
        .await?;
        let albums = parse_album_list(&list)?;
        if albums.is_empty() {
            break;
        }
        offset += albums.len();
        for album in albums {
            let a = subsonic_get(lib, st, "getAlbum", &[("id", album)]).await?;
            for song in parse_album(&a)? {
                let id = format!("srv:{}", song.id);
                if lib.find(&id).is_some() {
                    continue;
                }
                if !room(planned + song.bytes, lib) {
                    lib.set_server("budget full: raise library_budget_gb to sync more");
                    return Ok(queued);
                }
                planned += song.bytes;
                let t = Track {
                    id,
                    title: song.title,
                    artist: song.artist,
                    album: song.album,
                    cover_url: String::new(),
                    duration_s: song.duration_s,
                };
                if lib.enqueue(t, pin, "subsonic", &song.id, song.bytes) {
                    queued += 1;
                }
            }
        }
        if offset > 20_000 {
            break;
        }
    }
    Ok(queued)
}

pub async fn sync_rsync(lib: &Library) -> Result<usize> {
    let dest = lib.dir.join("server");
    std::fs::create_dir_all(&dest)?;
    let argv = rsync_argv(&lib.server.url, &dest)
        .context("[music_server] url must look like user@host:/path/to/music/")?;
    let out = tokio::time::timeout(
        Duration::from_secs(6 * 3600),
        tokio::process::Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("rsync took too long")?
    .context("rsync is not installed")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!(
            "rsync failed: {}",
            err.lines().last().unwrap_or("unknown error")
        );
    }
    Ok(lib.scan_folder("server", lib.server.pin_synced))
}
