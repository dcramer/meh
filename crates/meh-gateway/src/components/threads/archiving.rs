use super::{
    State,
    listing::{owed_by, put},
};
use crate::{
    GatewayError, Result, Step, View,
    base::stored_values::{ValueKind, set},
    now_ms,
    shared::threads::Turned,
};
use meh_link::api::{GatewayRequest, Listed, ThreadCommand, gateway_rpc};
use meh_proto::{
    event::{Archived, EventKind},
    id::{DeviceId, ThreadId},
    thread::Summary,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const ARCHIVES_WITHIN: Duration = Duration::from_secs(15 * 60);
const RESTORES_WITHIN: Duration = Duration::from_secs(2 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wanted {
    pub archived: Option<Archived>,
    pub at_ms: u64,
}

impl Wanted {
    pub fn since_now(archived: Option<Archived>, known: Option<Self>) -> Self {
        let at_ms = now_ms().max(known.map_or(0, |known| known.at_ms + 1));
        Self { archived, at_ms }
    }

    pub fn is_due(&self, summary: &Summary) -> bool {
        let is_open = summary.archived.is_none();
        match self.archived {
            Some(Archived::WithParent) => is_open && summary.last_active_ms <= self.at_ms,
            Some(_) => is_open,
            None => !is_open,
        }
    }

    pub fn is_settled_by(&self, summary: &Summary) -> bool {
        self.archived.is_some() && !self.is_due(summary)
    }

    pub fn shows(&self, listed: &mut Listed) {
        let events = match self.archived {
            Some(why) => listed.once_archived(why),
            None => vec![EventKind::Restored],
        };
        listed.happens(events, self.at_ms);
    }

    pub fn order(&self, thread: ThreadId) -> (GatewayRequest, Duration) {
        let (command, within) = match self.archived {
            Some(Archived::WithParent) => {
                return (
                    gateway_rpc::ArchiveWithParent { thread }.into(),
                    ARCHIVES_WITHIN,
                );
            }
            Some(_) => (ThreadCommand::Archive, ARCHIVES_WITHIN),
            None => (ThreadCommand::Restore, RESTORES_WITHIN),
        };
        (gateway_rpc::Thread::new(thread, command).into(), within)
    }
}

pub fn is_wanted(view: &View, thread: ThreadId) -> Option<Wanted> {
    view.mine::<State>().listing.wanted.get(&thread).copied()
}

fn keeps(step: &mut Step, thread: ThreadId, wanted: Option<Wanted>) -> Result<()> {
    set(step.tx(), ValueKind::Wanted, &thread, wanted.as_ref())?;
    step.change(move |state: &mut State| {
        let all = &mut state.listing.wanted;
        match wanted {
            Some(wanted) => drop(all.insert(thread, wanted)),
            None => drop(all.remove(&thread)),
        }
    });
    Ok(())
}

pub fn is_settled(step: &mut Step, thread: ThreadId) -> Result<()> {
    keeps(step, thread, None)
}

pub fn wants(step: &mut Step, thread: ThreadId, wanted: Wanted) -> Result<Option<Turned>> {
    let known = step.mine::<State>().listing.wanted.get(&thread);
    let before = step.index().threads.get(&thread);
    let before = before.ok_or(GatewayError::NoThread)?.clone();
    let is_known = match known {
        Some(known) => known.archived == wanted.archived || known.at_ms > wanted.at_ms,
        None => !wanted.is_due(&before.summary),
    };
    if is_known {
        return Ok(None);
    }
    keeps(step, thread, Some(wanted))?;
    if !wanted.is_due(&before.summary) {
        return Ok(None);
    }
    let mut now = before.clone();
    wanted.shows(&mut now);
    put(step, thread, now.clone())?;
    Ok(Some(Turned {
        thread,
        before: Some(before),
        now,
    }))
}

pub fn wants_now(
    step: &mut Step,
    thread: ThreadId,
    archived: Option<Archived>,
) -> Result<Option<Turned>> {
    let known = step.mine::<State>().listing.wanted.get(&thread).copied();
    wants(step, thread, Wanted::since_now(archived, known))
}

pub fn has_done(step: &mut Step, thread: ThreadId, wanted: Wanted) -> Result<()> {
    if step.mine::<State>().listing.wanted.get(&thread) != Some(&wanted) {
        return Ok(());
    }
    is_settled(step, thread)
}

pub fn wanted_on(view: &View, on: DeviceId) -> Vec<(ThreadId, Wanted)> {
    let owed = &view.mine::<State>().listing.wanted;
    let mut owed = owed_by(view.index(), on, owed);
    owed.sort_by_key(|(_, wanted)| wanted.at_ms);
    owed
}
