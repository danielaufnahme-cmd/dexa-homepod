//! Running external programs without a shell: fire-and-forget, capture, and argv pipelines.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};

/// Start a program detached from the UI; a helper thread reaps it. Errors come back as text.
pub fn spawn_detached(argv: &[String]) -> Result<(), String> {
    let (prog, args) = argv.split_first().ok_or("empty command")?;
    let mut child = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{prog}: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Start a program and keep the handle (for `gammastep -O`, which must stay alive to hold the tint).
pub fn spawn_child(argv: &[String]) -> Result<Child, String> {
    let (prog, args) = argv.split_first().ok_or("empty command")?;
    Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{prog}: {e}"))
}

/// Run to completion and return stdout. Non-zero exit is an error.
pub fn run_capture(argv: &[String]) -> Result<String, String> {
    let (prog, args) = argv.split_first().ok_or("empty command")?;
    let out = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{prog}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{prog} exited with {}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `a | b | c` done with pipes, no shell. Returns the last program's stdout.
pub fn run_pipeline(
    stages: &[Vec<String>],
    input: &[u8],
    capture: bool,
) -> Result<Vec<u8>, String> {
    if stages.is_empty() {
        return Err("empty pipeline".into());
    }
    let mut children: Vec<Child> = Vec::new();
    let mut prev_out: Option<std::process::ChildStdout> = None;
    let mut feeder = None;
    for (i, argv) in stages.iter().enumerate() {
        let (prog, args) = argv.split_first().ok_or("empty command in pipeline")?;
        let mut cmd = Command::new(prog);
        let last = i + 1 == stages.len();
        // wl-copy keeps running in the background: never wait on its stdout.
        cmd.args(args)
            .stdout(if last && !capture {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stderr(Stdio::null());
        match prev_out.take() {
            Some(o) => {
                cmd.stdin(Stdio::from(o));
            }
            None => {
                cmd.stdin(Stdio::piped());
            }
        }
        let mut child = cmd.spawn().map_err(|e| format!("{prog}: {e}"))?;
        if i == 0 {
            if let Some(mut stdin) = child.stdin.take() {
                let data = input.to_vec();
                feeder = Some(std::thread::spawn(move || {
                    let _ = stdin.write_all(&data);
                }));
            }
        }
        prev_out = child.stdout.take();
        children.push(child);
    }
    let mut result = Vec::new();
    if let Some(mut o) = prev_out {
        o.read_to_end(&mut result).map_err(|e| e.to_string())?;
    }
    if let Some(f) = feeder {
        let _ = f.join();
    }
    let mut ok = true;
    for mut c in children {
        ok &= c.wait().map(|s| s.success()).unwrap_or(false);
    }
    if ok {
        Ok(result)
    } else {
        Err("a pipeline stage failed".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn pipeline_connects_stages_without_a_shell() {
        let out = run_pipeline(
            &[a(&["cat"]), a(&["tr", "a-z", "A-Z"])],
            b"hello; echo pwned",
            true,
        )
        .unwrap();
        assert_eq!(out, b"HELLO; ECHO PWNED");
    }

    #[test]
    fn pipeline_without_capture_returns_nothing() {
        assert_eq!(
            run_pipeline(&[a(&["cat"]), a(&["cat"])], b"x", false).unwrap(),
            Vec::<u8>::new()
        );
    }

    #[test]
    fn pipeline_reports_failure_and_missing_program() {
        assert!(run_pipeline(&[a(&["false"])], b"", true).is_err());
        assert!(run_pipeline(&[a(&["definitely-not-a-program-xyz"])], b"", true).is_err());
        assert!(run_pipeline(&[], b"", true).is_err());
    }

    #[test]
    fn capture_and_spawn_errors() {
        assert_eq!(run_capture(&a(&["printf", "hi"])).unwrap(), "hi");
        assert!(run_capture(&a(&["false"])).is_err());
        assert!(spawn_detached(&[]).is_err());
        assert!(spawn_detached(&a(&["definitely-not-a-program-xyz"])).is_err());
    }
}
