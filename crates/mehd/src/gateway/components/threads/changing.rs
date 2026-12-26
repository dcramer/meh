use super::{
    State,
    listing::{owed_by, put},
};
use crate::gateway::{
    GatewayError, Result, Step, View,
    base::kept::{KeptKind, keep},
    shared::threads::Turned,
};
use meh_link::{
    answer::Failure,
    api::{Listed, ThreadCommand},
    shared::State as Settings,
};
use meh_proto::{
    id::{DeviceId, MessageId, ThreadId},
    thread::Summary,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::mem::discriminant;

const MOST_FOR_A_THREAD: usize = 100;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Changed {
    pub to: ThreadCommand,
    pub at_ms: u64,
}

impl Changed {
    fn is_instead_of(&self, other: &Self) -> bool {
        match &self.to {
            ThreadCommand::Remove { .. } | ThreadCommand::CancelWait { .. } => self.to == other.to,
            ThreadCommand::Note { by, .. } => {
                matches!(&other.to, ThreadCommand::Note { by: other, .. } if other == by)
            }
            ThreadCommand::EditGoal { goal, .. } => {
                matches!(&other.to, ThreadCommand::EditGoal { goal: other, .. } if other == goal)
            }
            ThreadCommand::ResumeGoal { .. } => self.to == other.to,
            ThreadCommand::ClearGoal { goal } => matches!(
                &other.to,
                ThreadCommand::EditGoal { goal: other, .. }
                    | ThreadCommand::ResumeGoal { goal: other }
                    | ThreadCommand::ClearGoal { goal: other } if other == goal
            ),
            to => discriminant(to) == discriminant(&other.to),
        }
    }

    fn has_to_come_before(&self, other: &Self) -> bool {
        match (&self.to, &other.to) {
            (ThreadCommand::EditGoal { goal, .. }, ThreadCommand::ResumeGoal { goal: resumed }) => {
                goal == resumed
            }
            _ => false,
        }
    }

    pub(super) fn is_too_late(&self, state: &Settings, summary: &Summary) -> bool {
        let is_by_one_removed_since = match &self.to {
            ThreadCommand::Note { by, note } => {
                let gone = state.extensions_gone.get(by);
                !note.is_null() && gone.is_some_and(|gone| gone.ms >= self.at_ms)
            }
            _ => false,
        };
        is_by_one_removed_since || self.to.is_too_late(summary)
    }

    pub fn shows(&self, listed: &mut Listed) -> bool {
        let change = self.to.changes(&listed.summary);
        let is_new = change.is_some();
        let at_ms = self.at_ms.max(listed.summary.last_active_ms);
        listed.happens(change.into_iter().collect(), at_ms);
        is_new
    }
}

pub(super) fn comes_before_messages(state: &State, thread: ThreadId) -> bool {
    let its = state.listing.changed.get(&thread);
    let mut its = its.into_iter().flatten();
    its.any(|its| {
        let to = &its.to;
        matches!(
            to,
            ThreadCommand::Choose { .. }
                | ThreadCommand::DontResume { .. }
                | ThreadCommand::DismissQuestion { .. }
                | ThreadCommand::EditGoal { .. }
                | ThreadCommand::ResumeGoal { .. }
                | ThreadCommand::ClearGoal { .. }
        )
    })
}

fn keeps(step: &mut Step, thread: ThreadId, changed: Vec<Changed>) -> Result<()> {
    let some = Some(&changed).filter(|all| !all.is_empty());
    keep(step.tx(), KeptKind::Changed, &thread, some)?;
    step.change(move |state: &mut State| {
        let all = &mut state.listing.changed;
        match changed.is_empty() {
            true => drop(all.remove(&thread)),
            false => drop(all.insert(thread, changed)),
        }
    });
    Ok(())
}

fn known(step: &Step, thread: ThreadId) -> Vec<Changed> {
    let its = step.mine::<State>().listing.changed.get(&thread);
    its.cloned().unwrap_or_default()
}

pub fn still_changes(view: &View, thread: ThreadId, changed: &Changed) -> bool {
    let its = view.mine::<State>().listing.changed.get(&thread);
    its.is_some_and(|its| its.contains(changed))
}

pub fn is_too_late(view: &View, thread: ThreadId, changed: &Changed) -> bool {
    let index = view.index();
    let listed = index.threads.get(&thread);
    let cant = |on: &DeviceId| {
        let info = index.workers.get(on);
        info.is_some_and(|info| match changed.to {
            ThreadCommand::SetParent { .. } => !info.threads.sets_parents,
            _ => changed.to.is_about_a_goal() && !info.threads.keeps_goals,
        })
    };
    listed.is_some_and(|its| changed.is_too_late(&index.state, &its.summary) || cant(&its.worker))
}

pub fn waits_with(view: &View, thread: ThreadId, change: &Changed) -> bool {
    let its = view.mine::<State>().listing.changed.get(&thread);
    its.is_some_and(|its| its.iter().any(|its| change.is_instead_of(its)))
}

pub fn changes(step: &mut Step, thread: ThreadId, changed: Changed) -> Result<Option<Turned>> {
    changes_after(step, None, thread, changed)
}

pub fn changes_after(
    step: &mut Step,
    earlier: Option<Turned>,
    thread: ThreadId,
    changed: Changed,
) -> Result<Option<Turned>> {
    let listed = step.index().threads.get(&thread);
    let listed = listed.ok_or(GatewayError::NoThread)?;
    let mut now = earlier.as_ref().map_or(listed, |its| &its.now).clone();
    if !changed.shows(&mut now) {
        return Ok(earlier);
    }
    let mut others = known(step, thread);
    others.retain(|its| !changed.is_instead_of(its));
    if others.len() >= MOST_FOR_A_THREAD {
        return Err(Failure::from("too many changes wait for this thread already").into());
    }
    waits(step, thread, changed)?;
    put(step, thread, now.clone())?;
    Ok(Some(Turned {
        thread,
        before: Some(listed.clone()),
        now,
    }))
}

fn waits(step: &mut Step, thread: ThreadId, changed: Changed) -> Result<()> {
    let mut all = known(step, thread);
    queue(&mut all, changed);
    keeps(step, thread, all)
}

fn queue(all: &mut Vec<Changed>, changed: Changed) {
    all.retain(|its| !changed.is_instead_of(its));
    let goes_before = all.iter().position(|its| changed.has_to_come_before(its));
    all.insert(goes_before.unwrap_or(all.len()), changed);
}

pub fn forget_notes(step: &mut Step, removed: &[String]) -> Result<()> {
    let (index, at_ms) = (step.index(), step.now_ms());
    let noted = index.threads.iter().filter(|(_, listed)| {
        let notes = &listed.summary.notes;
        removed.iter().any(|by| notes.contains_key(by)) && !listed.summary.has_expired()
    });
    let noted: Vec<_> = noted
        .map(|(thread, listed)| (*thread, listed.clone()))
        .collect();
    for (thread, mut listed) in noted {
        let mut waiting = known(step, thread);
        for by in removed {
            if !listed.summary.notes.contains_key(by) {
                continue;
            }
            let to = ThreadCommand::Note {
                by: by.clone(),
                note: Value::Null,
            };
            let last_active_ms = listed.summary.last_active_ms;
            let change = to.changes(&listed.summary);
            listed.happens(change.into_iter().collect(), last_active_ms);
            queue(&mut waiting, Changed { to, at_ms });
        }
        keeps(step, thread, waiting)?;
        put(step, thread, listed)?;
    }
    Ok(())
}

pub fn is_taken_back(view: &View, thread: ThreadId, message: MessageId) -> bool {
    let its = view.mine::<State>().listing.changed.get(&thread);
    let mut its = its.into_iter().flatten();
    its.any(|its| its.to == ThreadCommand::Remove { message })
}

pub(super) fn owes(step: &mut Step, thread: ThreadId, to: ThreadCommand) -> Result<()> {
    let at_ms = step.now_ms();
    waits(step, thread, Changed { to, at_ms })
}

pub fn did_change(step: &mut Step, thread: ThreadId, changed: &Changed) -> Result<()> {
    let mut all = known(step, thread);
    let before = all.len();
    all.retain(|its| its != changed);
    match all.len() == before {
        true => Ok(()),
        false => keeps(step, thread, all),
    }
}

pub(super) fn isnt_unread_anymore(step: &mut Step, thread: ThreadId) -> Result<()> {
    let mut all = known(step, thread);
    let before = all.len();
    all.retain(|its| its.to != ThreadCommand::Unread);
    match all.len() == before {
        true => Ok(()),
        false => keeps(step, thread, all),
    }
}

pub(super) fn changes_nothing(step: &mut Step, thread: ThreadId) -> Result<()> {
    keeps(step, thread, vec![])
}

pub fn changes_on(view: &View, on: DeviceId) -> Vec<(ThreadId, Changed)> {
    let owed = owed_by(view.index(), on, &view.mine::<State>().listing.changed);
    let owed = owed.into_iter();
    owed.flat_map(|(thread, all)| all.into_iter().map(move |its| (thread, its)))
        .collect()
}
