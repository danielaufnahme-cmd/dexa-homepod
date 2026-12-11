//! Git repository sync: runs `sync_all` and reports the result to the HomePod.

use dexa_link::ToHomepod;

use super::shared::Shared;

pub(super) async fn git_sync(shared: &Shared, request_id: u64) {
    let cfg = shared.cfg();
    if cfg.repos.is_empty() {
        if request_id != 0 {
            let _ = shared
                .post(ToHomepod::GitSyncResult {
                    request_id,
                    repos: vec![],
                })
                .await;
        }
        return;
    }
    let repos = crate::gitsync::sync_all(&cfg.repos).await;
    for r in &repos {
        shared.log(format!(
            "git {}: {} ahead {}, behind {}{}",
            r.path,
            r.branch,
            r.ahead,
            r.behind,
            r.error
                .as_deref()
                .map(|e| format!(" ({e})"))
                .unwrap_or_default()
        ));
    }
    let _ = shared
        .post(ToHomepod::GitSyncResult { request_id, repos })
        .await;
}
