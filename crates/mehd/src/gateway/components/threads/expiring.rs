use super::State;
use crate::gateway::View;
use meh_proto::id::{DeviceId, ThreadId};
use meh_thread::{AsArchived, AsExpired};
use std::{collections::BTreeSet, time::Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    Archived(AsArchived),
    Expired(AsExpired),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Goes {
    pub on: DeviceId,
    pub seen: Seen,
}

pub fn is_due_for_long(
    view: &mut View,
    due: Vec<(ThreadId, Goes)>,
    at: Instant,
) -> Vec<(ThreadId, Goes)> {
    view.mine_mut::<State>().due.for_long(due, at)
}

pub fn goes_later(view: &mut View, thread: ThreadId) {
    view.mine_mut::<State>().due.starts_over(thread);
}

pub fn have_some_below(view: &View) -> BTreeSet<ThreadId> {
    let index = view.index();
    let listed = index.threads.values().map(|its| its.summary.parent);
    let starting = index.starting.values().map(|its| its.start.parent);
    let placed = view.mine::<State>().starts.not_deleted();
    let placed = placed.map(|(_, (_, parent))| parent);
    listed.chain(starting).chain(placed).flatten().collect()
}

pub fn has_copies(view: &View, thread: ThreadId) -> bool {
    let copies = &view.mine::<State>().listing.copies;
    copies.of(thread).next().is_some()
}
