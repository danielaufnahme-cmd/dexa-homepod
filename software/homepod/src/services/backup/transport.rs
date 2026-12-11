//! Sending a staged backup to the remote (rsync/scp).

use super::*;

pub(super) async fn run(program: &str, args: &[&str], dir: &Path) -> Result<String> {
    let out = tokio::process::Command::new(program)
        .args(args)
        .current_dir(dir)
        // Never wait for a password prompt: the backup runs with nobody watching.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env(
            "GIT_SSH_COMMAND",
            "ssh -o BatchMode=yes -o ConnectTimeout=20",
        )
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .with_context(|| format!("{program} is not installed"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if !out.status.success() {
        let last = text
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("failed")
            .trim()
            .to_owned();
        anyhow::bail!("{program} {}: {last}", args.first().copied().unwrap_or(""));
    }
    Ok(text)
}

pub(super) async fn push_git(stage: &Path, remote: &str) -> Result<String> {
    if !stage.join(".git").exists() {
        run("git", &["init", "-q", "-b", "main"], stage).await?;
    }
    if run("git", &["remote", "set-url", "origin", remote], stage)
        .await
        .is_err()
    {
        run("git", &["remote", "add", "origin", remote], stage).await?;
    }
    run("git", &["add", "-A"], stage).await?;
    let dirty = !run("git", &["status", "--porcelain"], stage)
        .await?
        .trim()
        .is_empty();
    if dirty {
        let msg = format!("HomePod backup {}", Local::now().format("%Y-%m-%d %H:%M"));
        run(
            "git",
            &[
                "-c",
                "user.name=HomePod",
                "-c",
                "user.email=homepod@localhost",
                "commit",
                "-q",
                "-m",
                &msg,
            ],
            stage,
        )
        .await?;
    }
    run("git", &["push", "-q", "-u", "origin", "HEAD:main"], stage).await?;
    Ok(if dirty {
        "Committed and pushed".into()
    } else {
        "No changes; pushed".into()
    })
}

pub(super) async fn push_rsync(stage: &Path, remote: &str) -> Result<String> {
    let src = format!("{}/", stage.display());
    let ssh = "ssh -o BatchMode=yes -o ConnectTimeout=20";
    match run(
        "rsync",
        &[
            "-az",
            "--delete",
            "--exclude",
            ".git",
            "-e",
            ssh,
            "--",
            &src,
            remote,
        ],
        stage,
    )
    .await
    {
        Ok(_) => Ok("Synced with rsync".into()),
        // No rsync on one side: plain scp still gets the files across.
        Err(e)
            if e.to_string().contains("not installed")
                || e.to_string().contains("command not found") =>
        {
            let dot = format!("{}/.", stage.display());
            run(
                "scp",
                &[
                    "-r",
                    "-q",
                    "-o",
                    "BatchMode=yes",
                    "-o",
                    "ConnectTimeout=20",
                    "--",
                    &dot,
                    remote,
                ],
                stage,
            )
            .await?;
            Ok("Copied with scp".into())
        }
        Err(e) => Err(e),
    }
}
