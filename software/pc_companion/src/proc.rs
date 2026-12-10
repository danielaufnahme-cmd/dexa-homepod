//! Running external programs: always an argv, never a shell.

use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

/// Captured result of a finished program.
#[derive(Debug, Clone)]
pub struct Captured {
    /// Exit code (-1 if killed by a signal).
    pub code: i32,
    /// Standard output bytes.
    pub stdout: Vec<u8>,
    /// Standard error text.
    pub stderr: String,
}

/// Run `argv` directly (no shell) with a timeout; extra environment pairs allowed.
pub async fn run(
    argv: &[String],
    timeout: Duration,
    env: &[(&str, &str)],
) -> Result<Captured, String> {
    let (prog, args) = argv.split_first().ok_or("empty command")?;
    let mut cmd = Command::new(prog);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("cannot start {prog}: {e}"))?;
    let out = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| format!("{prog} timed out"))?
        .map_err(|e| format!("{prog}: {e}"))?;
    Ok(Captured {
        code: out.status.code().unwrap_or(-1),
        stdout: out.stdout,
        stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
    })
}

/// Like [`run`], but writes `input` to the program's stdin (then closes it). argv only, no shell.
pub async fn run_with_stdin(
    argv: &[String],
    input: &[u8],
    timeout: Duration,
) -> Result<Captured, String> {
    use tokio::io::AsyncWriteExt;
    let (prog, args) = argv.split_first().ok_or("empty command")?;
    let mut child = Command::new(prog)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("cannot start {prog}: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(input)
            .await
            .map_err(|e| format!("{prog}: {e}"))?;
    }
    let out = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| format!("{prog} timed out"))?
        .map_err(|e| format!("{prog}: {e}"))?;
    Ok(Captured {
        code: out.status.code().unwrap_or(-1),
        stdout: Vec::new(),
        stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
    })
}

/// Start `argv` without waiting for it (a browser launched by `xdg-open` may run for hours). The child
/// is reaped in the background and is not killed when this returns. Err = it could not be started.
pub fn spawn_detached(argv: &[String]) -> Result<(), String> {
    let (prog, args) = argv.split_first().ok_or("empty command")?;
    let mut child = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start {prog}: {e}"))?;
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

/// First `max` characters of `s`, trimmed, for short status messages.
pub fn short(s: &str, max: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= max {
        t.to_string()
    } else {
        let mut o: String = t.chars().take(max).collect();
        o.push('…');
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_truncates() {
        assert_eq!(short("  abc ", 10), "abc");
        assert_eq!(short("abcdef", 3), "abc…");
    }

    #[tokio::test]
    async fn no_shell_interpretation() {
        // `echo` receives the literal text; nothing is expanded or executed.
        let out = run(
            &["echo".into(), "$(id); `id` | cat".into()],
            Duration::from_secs(5),
            &[],
        )
        .await
        .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "$(id); `id` | cat"
        );
    }

    #[tokio::test]
    async fn stdin_reaches_the_program_unchanged() {
        let out = run_with_stdin(
            &[
                "sh".into(),
                "-c".into(),
                "test \"$(cat)\" = 'a $(id) b' && exit 0 || exit 7".into(),
            ],
            b"a $(id) b",
            Duration::from_secs(5),
        )
        .await
        .unwrap();
        assert_eq!(out.code, 0);
    }

    #[tokio::test]
    async fn missing_program_is_an_error() {
        assert!(run(
            &["definitely-not-a-program-xyz".into()],
            Duration::from_secs(2),
            &[]
        )
        .await
        .is_err());
        assert!(run(&[], Duration::from_secs(2), &[]).await.is_err());
    }
}
