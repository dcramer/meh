use super::State;
use crate::gateway::View;
use meh_proto::id::{DeviceId, ThreadId};
use meh_thread::AsArchived;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Expires {
    pub on: DeviceId,
    pub seen: AsArchived,
}

pub fn is_due_for_long(
    view: &mut View,
    due: Vec<(ThreadId, Expires)>,
    at: Instant,
) -> Vec<(ThreadId, Expires)> {
    view.mine_mut::<State>().due.for_long(due, at)
}

pub fn expires_later(view: &mut View, thread: ThreadId) {
    view.mine_mut::<State>().due.starts_over(thread);
}
