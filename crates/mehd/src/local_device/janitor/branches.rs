use crate::{
    habitat::{ArchivedWorktree, drop_merged},
    local_device::LocalDevice,
    now_ms,
    worker::WorkerError,
};
use meh_proto::event::PrState;
use meh_thread::STAYS_ARCHIVED_MS;
use std::collections::BTreeMap;

impl LocalDevice {
    pub(super) async fn drop_merged_branches(&self) -> Result<(), WorkerError> {
        let by_ms = now_ms().saturating_sub(STAYS_ARCHIVED_MS);
        let mut repos = BTreeMap::<_, Vec<_>>::new();
        for its in self.worker().look_up(|reads| reads.put_away_by(by_ms))? {
            let known = its.has_pr.then(|| self.known_prs(its.thread));
            let mut merged = known.unwrap_or_default();
            merged.retain(|pr| pr.state == PrState::Merged);
            repos.entry(its.repo).or_default().push(ArchivedWorktree {
                tree: its.tree,
                merged_at: merged.into_iter().map(|pr| pr.head).collect(),
            });
        }
        let mut went = Ok(());
        for (repo, put_away) in repos {
            let drop = move || drop_merged(&repo, &put_away);
            let dropped = meh_telemetry::blocking(drop).await?;
            if let Ok(branches @ 1..) = dropped {
                tracing::info!(branches, "deleted local branches of archived threads");
            }
            went = went.and(dropped.map(|_| ()));
        }
        Ok(went?)
    }
}
