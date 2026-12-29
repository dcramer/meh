use crate::{local_device::LocalDevice, now_ms, worker::WorkerError};
use meh_link::storage_usage::{CLEAN_UPS_KEPT_MS, CleanUp, CleanupReason};
use meh_proto::id::ThreadId;
use std::collections::BTreeSet;

const CLEANUP_LOG_KEY: &str = "cleaned";
const MAX_CLEANUP_ENTRIES: usize = 500;

fn prune_old_entries(entries: &mut Vec<CleanUp>, now_ms: u64) {
    entries.retain(|it| now_ms.saturating_sub(it.at_ms) < CLEAN_UPS_KEPT_MS);
    let too_many = entries.len().saturating_sub(MAX_CLEANUP_ENTRIES);
    entries.drain(..too_many);
}

impl LocalDevice {
    pub(super) fn record_cleanup(
        &self,
        thread: ThreadId,
        why: CleanupReason,
        at_ms: u64,
    ) -> Result<(), WorkerError> {
        let sizes = self.folder_sizes().unwrap_or_default();
        let taken = sizes.get(&thread).cloned().unwrap_or_default();
        let extensions = taken.extensions.iter();
        let extensions = extensions.filter(|(_, its)| its.goes_bytes > 0);
        self.update_cleanup_log(at_ms, |entries| {
            let before = entries.iter_mut().filter(|it| it.thread == thread);
            before.for_each(|it| it.came_back = true);
            entries.push(CleanUp {
                thread,
                at_ms,
                why,
                bytes: taken.goes_bytes(),
                extensions: extensions.map(|(id, _)| id.clone()).collect(),
                came_back: false,
            });
        })
    }

    pub fn mark_restored_cleanups(&self) -> Result<(), WorkerError> {
        let entries: Vec<CleanUp> = self.worker().setting(CLEANUP_LOG_KEY)?;
        let gone = entries.iter().filter(|it| !it.came_back);
        let gone = gone.map(|it| it.thread).collect();
        let there = self.worker().look_up(|reads| reads.these(&gone))?;
        let there = there.into_iter().filter(|(_, _, local)| !local.removed);
        let back: BTreeSet<_> = there.map(|(thread, ..)| thread).collect();
        self.update_cleanup_log(now_ms(), |entries| {
            let back = entries.iter_mut().filter(|it| back.contains(&it.thread));
            back.for_each(|it| it.came_back = true);
        })
    }

    fn update_cleanup_log(
        &self,
        now_ms: u64,
        change: impl FnOnce(&mut Vec<CleanUp>),
    ) -> Result<(), WorkerError> {
        let had: Vec<CleanUp> = self.worker().setting(CLEANUP_LOG_KEY)?;
        let mut entries = had.clone();
        change(&mut entries);
        prune_old_entries(&mut entries, now_ms);
        if entries != had {
            self.worker().set_setting(CLEANUP_LOG_KEY, &entries)?;
        }
        self.set_cleanup_log(entries);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_log_retains_entries_within_window_and_cap() {
        let thread = ThreadId::made_at(1);
        let clean_up = |at_ms| CleanUp {
            thread,
            at_ms,
            why: CleanupReason::Unused,
            bytes: 1,
            extensions: vec![],
            came_back: false,
        };
        let mut few = vec![clean_up(0), clean_up(1)];
        prune_old_entries(&mut few, CLEAN_UPS_KEPT_MS);
        assert_eq!(few, [clean_up(1)]);
        let mut many: Vec<_> = (0..MAX_CLEANUP_ENTRIES as u64 + 2).map(clean_up).collect();
        prune_old_entries(&mut many, 10);
        assert_eq!((many.len(), many[0].at_ms), (MAX_CLEANUP_ENTRIES, 2));
    }
}
