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
        let project = index.state.projects.get(&its.project);
        let project = project.map_or("", |project| &project.name);
        its.worker == asked.device
            && has_expired == (asked.which == PutAwayAs::Expired)
            && score(&asked.words, &its.summary.title, project).is_some()
    };
    let its = index.threads.iter().filter_map(|(thread, its)| {
        let archived_at_ms = its.summary.archived.and(its.summary.archived_at_ms)?;
        let expired_at_ms = its.summary.expired_at_ms;
        let taken = sizes.get(thread).filter(|_| expired_at_ms.is_none());
        is_asked_for(its).then(|| ArchivedThread {
            thread: *thread,
            title: its.summary.title.clone(),
            project: its.project,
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
