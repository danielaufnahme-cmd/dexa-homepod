//! Git sync on USB-C plug-in: fetch + status for each configured repository;
//! pull (fast-forward only) / push only where the config allows it.

use std::time::Duration;

use dexa_link::RepoSync;

use crate::config::{expand_tilde, RepoCfg};

/// Parsed first line of `git status -sb` plus the count of changed files.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatusSb {
    /// Branch name (`HEAD` when detached).
    pub branch: String,
    /// Commits ahead of upstream.
    pub ahead: u32,
    /// Commits behind upstream.
    pub behind: u32,
    /// Changed or untracked files.
    pub dirty: u32,
    /// True if the branch tracks an upstream.
    pub has_upstream: bool,
}

/// Parse `git status -sb` output.
pub fn parse_status_sb(out: &str) -> Option<StatusSb> {
    let mut lines = out.lines();
    let head = lines.next()?.strip_prefix("## ")?;
    let mut st = StatusSb {
        dirty: lines.filter(|l| !l.trim().is_empty()).count() as u32,
        ..Default::default()
    };
    let (names, counts) = match head.find(" [") {
        Some(i) => (&head[..i], Some(head[i + 2..].trim_end_matches(']'))),
        None => (head, None),
    };
    if let Some(rest) = names.strip_prefix("No commits yet on ") {
        st.branch = rest.to_string();
        return Some(st);
    }
    if names.starts_with("HEAD (no branch)") {
        st.branch = "HEAD".into();
        return Some(st);
    }
    match names.split_once("...") {
        Some((b, _)) => {
            st.branch = b.to_string();
            st.has_upstream = true;
        }
        None => st.branch = names.to_string(),
    }
    if let Some(c) = counts {
        for part in c.split(',') {
            let part = part.trim();
            if let Some(n) = part.strip_prefix("ahead ") {
                st.ahead = n.trim().parse().unwrap_or(0);
            } else if let Some(n) = part.strip_prefix("behind ") {
                st.behind = n.trim().parse().unwrap_or(0);
            }
        }
    }
    Some(st)
}

/// `git -C <path> fetch --quiet`
pub fn fetch_argv(path: &str) -> Vec<String> {
    ["git", "-C", path, "fetch", "--quiet"]
        .map(String::from)
        .to_vec()
}
/// `git -C <path> status -sb`
pub fn status_argv(path: &str) -> Vec<String> {
    ["git", "-C", path, "status", "-sb"]
        .map(String::from)
        .to_vec()
}
/// `git -C <path> pull --ff-only --quiet`
pub fn pull_argv(path: &str) -> Vec<String> {
    ["git", "-C", path, "pull", "--ff-only", "--quiet"]
        .map(String::from)
        .to_vec()
}
/// `git -C <path> push --quiet` (never forced)
pub fn push_argv(path: &str) -> Vec<String> {
    ["git", "-C", path, "push", "--quiet"]
        .map(String::from)
        .to_vec()
}

/// What to do for one repository: `(pull, push)`.
pub fn decide(repo: &RepoCfg, st: &StatusSb) -> (bool, bool) {
    let pull = repo.auto_pull && st.has_upstream && st.behind > 0 && st.dirty == 0;
    let push = repo.auto_push && st.has_upstream && st.ahead > 0 && st.behind == 0;
    (pull, push)
}

const ENV: [(&str, &str); 2] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    (
        "GIT_SSH_COMMAND",
        "ssh -o BatchMode=yes -o ConnectTimeout=10",
    ),
];
const T: Duration = Duration::from_secs(60);

async fn git(argv: &[String]) -> Result<String, String> {
    let out = crate::proc::run(argv, T, &ENV).await?;
    if out.code == 0 {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(crate::proc::short(&out.stderr, 160))
    }
}

/// Sync one repository.
pub async fn sync_repo(repo: &RepoCfg) -> RepoSync {
    let path = expand_tilde(&repo.path).to_string_lossy().to_string();
    let mut res = RepoSync {
        path: repo.path.clone(),
        branch: String::new(),
        ahead: 0,
        behind: 0,
        dirty: 0,
        action: "none".into(),
        error: None,
    };
    let fetch_err = git(&fetch_argv(&path)).await.err();
    let mut st = match git(&status_argv(&path)).await.map(|o| parse_status_sb(&o)) {
        Ok(Some(s)) => s,
        Ok(None) => {
            res.error = Some("cannot read git status".into());
            return res;
        }
        Err(e) => {
            res.error = Some(e);
            return res;
        }
    };
    let (pull, push) = decide(repo, &st);
    let mut actions = Vec::new();
    if pull {
        match git(&pull_argv(&path)).await {
            Ok(_) => actions.push("pulled"),
            Err(e) => res.error = Some(format!("pull: {e}")),
        }
    }
    if push && res.error.is_none() {
        // Re-read after a pull: only push if still ahead and not behind.
        if let Ok(Some(s)) = git(&status_argv(&path)).await.map(|o| parse_status_sb(&o)) {
            st = s;
        }
        if decide(repo, &st).1 {
            match git(&push_argv(&path)).await {
                Ok(_) => actions.push("pushed"),
                Err(e) => res.error = Some(format!("push: {e}")),
            }
        }
    }
    if !actions.is_empty() {
        if let Ok(Some(s)) = git(&status_argv(&path)).await.map(|o| parse_status_sb(&o)) {
            st = s;
        }
        res.action = actions.join("+");
    }
    if res.error.is_none() {
        res.error = fetch_err.map(|e| format!("fetch: {e}"));
    }
    res.branch = st.branch;
    res.ahead = st.ahead;
    res.behind = st.behind;
    res.dirty = st.dirty;
    res
}

/// Sync every configured repository, one after the other.
pub async fn sync_all(repos: &[RepoCfg]) -> Vec<RepoSync> {
    let mut v = Vec::new();
    for r in repos {
        v.push(sync_repo(r).await);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status_lines() {
        let s = parse_status_sb("## main...origin/main [ahead 2, behind 3]\n M src/a.rs\n?? b\n")
            .unwrap();
        assert_eq!(
            s,
            StatusSb {
                branch: "main".into(),
                ahead: 2,
                behind: 3,
                dirty: 2,
                has_upstream: true
            }
        );
        let s = parse_status_sb("## dev...origin/dev [behind 1]\n").unwrap();
        assert_eq!((s.ahead, s.behind, s.dirty), (0, 1, 0));
        let s = parse_status_sb("## main...origin/main\n").unwrap();
        assert!(s.has_upstream && s.ahead == 0 && s.behind == 0);
        let s = parse_status_sb("## feature\n").unwrap();
        assert!(!s.has_upstream && s.branch == "feature");
        assert_eq!(
            parse_status_sb("## No commits yet on main\n")
                .unwrap()
                .branch,
            "main"
        );
        assert_eq!(
            parse_status_sb("## HEAD (no branch)\n").unwrap().branch,
            "HEAD"
        );
        assert!(parse_status_sb("fatal: not a git repository").is_none());
        assert!(parse_status_sb("").is_none());
        let s = parse_status_sb("## main...origin/main [ahead 1, behind 1 gone]\n").unwrap();
        assert_eq!(s.ahead, 1);
    }

    #[test]
    fn default_never_pulls_or_pushes() {
        let repo = RepoCfg {
            path: "/r".into(),
            auto_pull: false,
            auto_push: false,
        };
        let st = StatusSb {
            branch: "m".into(),
            ahead: 1,
            behind: 1,
            dirty: 0,
            has_upstream: true,
        };
        assert_eq!(decide(&repo, &st), (false, false));
    }

    #[test]
    fn decisions_follow_flags_and_safety() {
        let both = RepoCfg {
            path: "/r".into(),
            auto_pull: true,
            auto_push: true,
        };
        let behind = StatusSb {
            behind: 2,
            has_upstream: true,
            ..Default::default()
        };
        assert_eq!(decide(&both, &behind), (true, false));
        let dirty = StatusSb {
            behind: 2,
            dirty: 1,
            has_upstream: true,
            ..Default::default()
        };
        assert_eq!(decide(&both, &dirty), (false, false));
        let ahead = StatusSb {
            ahead: 1,
            has_upstream: true,
            ..Default::default()
        };
        assert_eq!(decide(&both, &ahead), (false, true));
        let diverged = StatusSb {
            ahead: 1,
            behind: 1,
            has_upstream: true,
            ..Default::default()
        };
        assert_eq!(decide(&both, &diverged), (true, false));
        let no_up = StatusSb {
            ahead: 1,
            ..Default::default()
        };
        assert_eq!(decide(&both, &no_up), (false, false));
    }

    #[test]
    fn argv_is_fast_forward_only_and_never_forced() {
        assert_eq!(
            pull_argv("/r"),
            ["git", "-C", "/r", "pull", "--ff-only", "--quiet"]
        );
        assert!(!push_argv("/r").iter().any(|a| a.contains("force")));
        assert_eq!(status_argv("/r"), ["git", "-C", "/r", "status", "-sb"]);
        assert_eq!(fetch_argv("/r"), ["git", "-C", "/r", "fetch", "--quiet"]);
    }
}
