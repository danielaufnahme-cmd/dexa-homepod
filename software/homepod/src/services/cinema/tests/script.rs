//! Test of the shell half of the hand-over (`deploy/desktop/homepod-desktop` movie functions).

use super::support::tmp;

use super::*;

// ------------------------------------------------------------------------------------ the shell half

/// Runs the movie functions of `deploy/desktop/homepod-desktop` with stub `systemctl`, `runuser`, `pkill`, `pgrep` and a
/// fake mpv. Returns (result file text, log of the stubs). The UI must come back in every case.
#[cfg(unix)]
pub(super) fn run_movie_script(
    tag: &str,
    mpv_body: &str,
    request: Option<&str>,
    with_socket: bool,
    issued_offset: i64,
) -> (String, String) {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    let t = tmp(tag);
    let bin = t.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let stub = |name: &str, body: &str| {
        let p = bin.join(name);
        std::fs::write(&p, format!("#!/bin/bash\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let log = t.join("log");
    stub(
        "systemctl",
        &format!("echo \"systemctl $*\" >>{}", log.display()),
    );
    stub("pkill", &format!("echo \"pkill $*\" >>{}", log.display()));
    stub("pgrep", "exit 1");
    stub("runuser", "shift 3; exec \"$@\"");
    stub("mpv", mpv_body);
    let run = t.join("run");
    std::fs::create_dir_all(&run).unwrap();
    let _listener = with_socket.then(|| UnixListener::bind(run.join("wayland-0")).unwrap());
    let movie = t.join("film.mkv");
    std::fs::write(&movie, b"x").unwrap();
    let reqf = t.join("request");
    if let Some(r) = request {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
            + issued_offset;
        std::fs::write(
            &reqf,
            r.replace("@FILE@", &movie.to_string_lossy())
                .replace("@NOW@", &now.to_string()),
        )
        .unwrap();
    }
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../deploy/desktop/homepod-desktop"
    );
    let out = std::process::Command::new("bash")
        .arg("-c")
        .arg(format!("set -euo pipefail; export HOMEPOD_DESKTOP_SOURCE_ONLY=1; source {script}; USER_NAME=tester; movie_session_main"))
        .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()))
        .env("XDG_RUNTIME_DIR", &run)
        .env("HOMEPOD_MOVIE_REQUEST", &reqf)
        .env("HOMEPOD_MOVIE_RESULT_DIR", t.join("res"))
        .env("HOMEPOD_MOVIE_SOCKET_WAIT", "1")
        .env("HOMEPOD_MOVIE_MIN_SECS", "1")
        .env("HOMEPOD_MPV", bin.join("mpv"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "script failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let result = std::fs::read_to_string(t.join("res/result")).unwrap_or_default();
    let logt = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(!reqf.exists(), "the request is consumed");
    let _ = std::fs::remove_dir_all(&t);
    (result, logt)
}

pub(super) const REQ: &str = "token=abc1\nissued=@NOW@\nfile=@FILE@\nstart=5.0\nmax_seconds=30\naudio_device=\nalang=de\nslang=\n";

#[cfg(unix)]
#[test]
fn the_helper_always_brings_the_speaker_ui_back() {
    let back =
        |log: &str| log.contains("systemctl start homepod") && log.contains("pkill -TERM -x mango");
    // Normal end.
    let (r, log) = run_movie_script("sh-ok", "exit 0", Some(REQ), true, 0);
    assert!(
        r.contains("token=abc1") && r.contains("status=ok") && r.contains("exit=0"),
        "{r}"
    );
    assert!(back(&log), "{log}");
    // mpv crashes.
    let (r, log) = run_movie_script("sh-crash", "exit 139", Some(REQ), true, 0);
    assert!(
        r.contains("status=crashed") && r.contains("exit=139"),
        "{r}"
    );
    assert!(back(&log), "{log}");
    // mpv hangs: the script's `timeout` ends it (1 s limit here; the real minimum is 30 s).
    let t0 = std::time::Instant::now();
    let (r, log) = run_movie_script(
        "sh-hang",
        "exec sleep 600",
        Some(&REQ.replace("max_seconds=30", "max_seconds=1")),
        true,
        0,
    );
    assert!(r.contains("status=timeout"), "{r}");
    assert!(back(&log), "{log}");
    assert!(t0.elapsed() < Duration::from_secs(60));
    // No compositor socket appears.
    let (r, log) = run_movie_script("sh-nosock", "exit 0", Some(REQ), false, 0);
    assert!(r.contains("status=failed"), "{r}");
    assert!(back(&log), "{log}");
    // An invalid request (path outside video files, stale) still ends with the UI back and a failed result.
    let (r, log) = run_movie_script(
        "sh-badfile",
        "exit 0",
        Some(&REQ.replace("file=@FILE@", "file=/etc/passwd")),
        true,
        0,
    );
    assert!(r.contains("status=failed"), "{r}");
    assert!(back(&log), "{log}");
    let (r, log) = run_movie_script("sh-stale", "exit 0", Some(REQ), true, -3600);
    assert!(r.contains("status=failed"), "{r}");
    assert!(back(&log), "{log}");
    // No request at all: plain Desktop Mode, nothing is touched.
    let (r, log) = run_movie_script("sh-none", "exit 0", None, true, 0);
    assert!(r.is_empty() && log.is_empty(), "{r} {log}");
}
