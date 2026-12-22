use crate::{
    desk::Desk,
    habitat::{PutAwayTree, drop_merged},
    now_ms,
    worker::WorkerError,
};
use meh_proto::event::PrState;
use meh_thread::STAYS_ARCHIVED_MS;
use std::collections::BTreeMap;

impl Desk {
    pub(super) async fn drop_merged_branches(&self) -> Result<(), WorkerError> {
        let by_ms = now_ms().saturating_sub(STAYS_ARCHIVED_MS);
        let mut repos = BTreeMap::<_, Vec<_>>::new();
        for its in self.worker().look_up(|reads| reads.put_away_by(by_ms))? {
            let merged = its.has_pr.then(|| self.known_pr(its.thread)).flatten();
            let merged = merged.filter(|pr| pr.state == PrState::Merged);
            repos.entry(its.repo).or_default().push(PutAwayTree {
                tree: its.tree,
                merged_at: merged.map(|pr| pr.head),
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
