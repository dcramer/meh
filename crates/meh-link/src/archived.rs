use crate::{
    api::{
        Families, Index, Listed,
        threads::{ArchivedThread, ArchivedThreads, First, ListArchived, PutAwayAs},
    },
    storage_usage::ThreadStorage,
    thread_search::score,
};
use meh_proto::id::ThreadId;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

pub const MOST_LISTED: usize = 500;

pub fn archived(
    index: &Index,
    sizes: &BTreeMap<ThreadId, ThreadStorage>,
    asked: &ListArchived,
) -> ArchivedThreads {
    let is_asked_for = |its: &Listed| {
        let has_expired = its.summary.has_expired();
        let project = index.state.target_name(its.target).unwrap_or_default();
        its.worker == asked.device
            && its.target.space().is_none()
            && has_expired == (asked.which == PutAwayAs::Expired)
            && score(&asked.words, &its.summary.title, &project).is_some()
    };
    let its = index.threads.iter().filter_map(|(thread, its)| {
        let archived_at_ms = its.summary.archived.and(its.summary.archived_at_ms)?;
        let expired_at_ms = its.summary.expired_at_ms;
        let taken = sizes.get(thread).filter(|_| expired_at_ms.is_none());
        is_asked_for(its).then(|| ArchivedThread {
            thread: *thread,
            title: its.summary.title.clone(),
            target: its.target,
            archived_at_ms,
            expired_at_ms,
            bytes: taken.map(ThreadStorage::all_bytes),
            has_a_sandbox: its.summary.is_sandboxed,
            below: BTreeSet::new(),
        })
    });
    let mut threads: Vec<_> = its.collect();
    threads.sort_by_key(|its| {
        let bytes = its.bytes.filter(|_| asked.first == First::Biggest);
        let since = its.expired_at_ms.unwrap_or(its.archived_at_ms);
        (Reverse(bytes), since)
    });
    let left_out = threads.len().saturating_sub(MOST_LISTED);
    threads.truncate(MOST_LISTED);
    let families = Families::of(&index.threads);
    for its in &mut threads {
        let below = families.below(its.thread).into_iter();
        let archived = below.filter_map(|id| {
            let summary = &index.threads.get(&id)?.summary;
            its.has_a_sandbox |= summary.is_sandboxed;
            summary.archived.map(|_| id)
        });
        its.below = archived.collect();
    }
    ArchivedThreads { threads, left_out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        event::Archived,
        id::{DeviceId, ProfileId, ProjectId, SpaceId},
        thread::ThreadTarget,
    };

    #[test]
    fn space_threads_are_left_out_of_archived_cleanup() {
        let device = DeviceId::made_at(1);
        let project = ProjectId::made_at(2);
        let space = SpaceId::made_at(3);
        let mut index = Index::default();
        let archived_summary = |title: &str| {
            let mut summary = meh_testing::thread_summary(title, ProfileId::made_at(4), 1);
            summary.archived = Some(Archived::ByHand);
            summary.archived_at_ms = Some(1_000);
            summary
        };
        let project_thread = ThreadId::made_at(10);
        let space_thread = ThreadId::made_at(11);
        index.threads.insert(
            project_thread,
            Listed::new(
                device,
                ThreadTarget::Project(project),
                archived_summary("Regular"),
            ),
        );
        index.threads.insert(
            space_thread,
            Listed::new(device, ThreadTarget::Space(space), archived_summary("Home")),
        );
        let asked = ListArchived {
            device,
            which: PutAwayAs::Archived,
            first: First::default(),
            words: String::new(),
            knows_spaces: true,
            knows_chats: true,
        };
        let found = archived(&index, &BTreeMap::new(), &asked);
        let ids: Vec<_> = found.threads.iter().map(|its| its.thread).collect();
        assert_eq!(ids, [project_thread]);
        assert_eq!(found.left_out, 0);
    }
}
