//! Test of the git backup against a local remote.

use super::support::{temp, write};

use super::*;

#[tokio::test]
async fn git_backup_commits_and_pushes_to_a_local_remote() {
    if std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_err()
    {
        return;
    }
    let root = temp("git");
    let (data, conf, remote) = (
        root.join("data"),
        root.join("conf"),
        root.join("remote.git"),
    );
    write(&data.join("notes/idea.md"), "first\n");
    write(
        &conf.join("secrets.toml"),
        "IMAP_PASSWORD = \"hunter2hunter2\"\n",
    );
    write(&conf.join("config.toml"), "[voice]\nvoice_id = \"x\"\n");
    assert!(std::process::Command::new("git")
        .args(["init", "-q", "--bare", "-b", "main"])
        .arg(&remote)
        .status()
        .unwrap()
        .success());

    let svc = BackupService::new_in(&data);
    svc.set_config(None, None, Some("git"), Some(remote.to_str().unwrap()))
        .unwrap();
    let status = svc.run_now(&conf).await.unwrap();
    assert!(status.contains("Committed and pushed"), "{status}");
    assert_eq!(
        list_archives(&data.join(ARCHIVE_DIR)).len(),
        1,
        "a compressed local copy was made too"
    );
    assert!(
        !data.join(STAGE_DIR).join("notes").exists(),
        "the uncompressed working copy is removed after the push"
    );
    assert!(svc.config().last_ok);

    let tree = std::process::Command::new("git")
        .arg("--git-dir")
        .arg(&remote)
        .args(["ls-tree", "-r", "--name-only", "main"])
        .output()
        .unwrap();
    let tree = String::from_utf8_lossy(&tree.stdout).to_string();
    assert!(
        tree.contains("notes/idea.md") && tree.contains("config.toml"),
        "{tree}"
    );
    assert!(!tree.contains("secrets"), "{tree}");

    assert!(svc.run_now(&conf).await.unwrap().contains("No changes"));
    let _ = std::fs::remove_dir_all(&root);
}
