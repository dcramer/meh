use super::{
    State,
    changing::{is_choosing, owes},
    store,
};
use crate::gateway::{Result, Step, View};
use meh_link::api::{HeldMessage, Index, News, ThreadCommand};
use meh_proto::{
    content::Block,
    id::{DeviceId, EditId, MessageId, ThreadId},
};
use std::collections::BTreeSet;

const HELD_BEHIND: &str = "The one before it wasn't sent.";
const ALONE: &str = "The one before it was removed.";

fn of(index: &Index, thread: ThreadId) -> &[HeldMessage] {
    index.held_messages.get(&thread).map_or(&[], Vec::as_slice)
}

pub fn is_held(view: &View, thread: ThreadId, id: MessageId) -> bool {
    of(view.index(), thread).iter().any(|its| its.id == id)
}

pub fn has_held(view: &View, thread: ThreadId) -> bool {
    !of(view.index(), thread).is_empty()
}

fn is_ready(message: &HeldMessage) -> bool {
    message.edits.is_empty() && message.not_sent.is_none()
}

pub fn has_to_change_first(view: &View, thread: ThreadId) -> bool {
    let state = view.mine::<State>();
    state.listing.wanted.contains_key(&thread) || is_choosing(state, thread)
}

pub fn next_for_worker(view: &View, worker: DeviceId) -> Option<HeldMessage> {
    let index = view.index();
    let is_there = |thread| {
        index
            .threads
            .get(thread)
            .is_some_and(|its| its.worker == worker)
    };
    let held = index.held_messages.iter();
    let held = held.filter(|(thread, _)| is_there(thread) && !has_to_change_first(view, **thread));
    let firsts = held.filter_map(|(_, messages)| messages.first());
    let ready = firsts.filter(|first| is_ready(first));
    ready.min_by_key(|its| (its.at_ms, its.id)).cloned()
}

fn are_now(step: &mut Step, thread: ThreadId, messages: Vec<HeldMessage>) -> Result<()> {
    let before = of(step.index(), thread);
    let is_gone = |was: &&HeldMessage| messages.iter().all(|its| its.id != was.id);
    for gone in before.iter().filter(is_gone) {
        store::forget_held(step.tx(), gone.id)?;
    }
    for its in messages.iter().filter(|its| !before.contains(its)) {
        store::put_held(step.tx(), its)?;
    }
    step.show(News::HeldMessages { thread, messages });
    Ok(())
}

fn changes(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    change: impl FnOnce(&mut Vec<HeldMessage>, usize),
) -> Result<()> {
    let mut messages = of(step.index(), thread).to_vec();
    let Some(at) = messages.iter().position(|its| its.id == id) else {
        return Ok(());
    };
    change(&mut messages, at);
    are_now(step, thread, messages)
}

fn waits_for_the_one_before(message: &HeldMessage) -> bool {
    message.not_sent.as_deref() == Some(HELD_BEHIND)
}

pub fn hold(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    content: Vec<Block>,
    seen: Option<u64>,
    may_be_there: bool,
) -> Result<()> {
    let mut messages = of(step.index(), thread).to_vec();
    if messages.iter().any(|its| its.id == id) {
        return Ok(());
    }
    let blocked = messages.iter().any(|its| its.not_sent.is_some());
    messages.push(HeldMessage {
        id,
        thread,
        at_ms: step.now_ms(),
        content,
        seen,
        edits: BTreeSet::new(),
        not_sent: blocked.then(|| HELD_BEHIND.into()),
        may_be_there,
        is_reworded: false,
    });
    are_now(step, thread, messages)
}

pub fn edit(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    content: Vec<Block>,
    edit: Option<EditId>,
) -> Result<()> {
    changes(step, thread, id, |all, at| {
        let its = &mut all[at];
        its.content = content;
        its.is_reworded |= its.may_be_there;
        if let Some(edit) = edit {
            its.edits.remove(&edit);
        }
        its.not_sent = None;
    })
}

pub fn begin_edit(step: &mut Step, thread: ThreadId, id: MessageId, edit: EditId) -> Result<()> {
    changes(step, thread, id, |all, at| {
        all[at].edits.insert(edit);
    })
}

pub fn leave_edit(step: &mut Step, thread: ThreadId, id: MessageId, edit: EditId) -> Result<()> {
    changes(step, thread, id, |all, at| {
        all[at].edits.remove(&edit);
    })
}

pub fn send_paused(step: &mut Step, thread: ThreadId, id: MessageId) -> Result<()> {
    changes(step, thread, id, |all, at| {
        all[at].edits.clear();
        all[at].not_sent = None;
    })
}

pub fn remove(step: &mut Step, thread: ThreadId, id: MessageId) -> Result<()> {
    let mut held = of(step.index(), thread).iter();
    if held.any(|its| its.id == id && its.may_be_there) {
        owes(step, thread, ThreadCommand::Remove { message: id })?;
    }
    changes(step, thread, id, |all, at| {
        all.remove(at);
        let waiting = all[at..].iter_mut();
        for its in waiting.filter(|its| waits_for_the_one_before(its)) {
            its.not_sent = Some(ALONE.into());
        }
    })
}

pub fn goes(step: &mut Step, thread: ThreadId, id: MessageId) -> Result<()> {
    changes(step, thread, id, |all, at| all[at].may_be_there = true)
}

pub fn delivered(step: &mut Step, thread: ThreadId, id: MessageId) -> Result<()> {
    changes(step, thread, id, |all, at| {
        all.remove(at);
        let waiting = all[at..].iter_mut();
        for its in waiting.take_while(|its| waits_for_the_one_before(its)) {
            its.not_sent = None;
        }
    })
}

pub fn refused(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    why: String,
    may_be_there: bool,
) -> Result<()> {
    changes(step, thread, id, |all, at| {
        all[at].not_sent = Some(why);
        all[at].may_be_there = may_be_there;
        let after = all[at + 1..].iter_mut();
        for its in after.filter(|its| its.not_sent.is_none()) {
            its.not_sent = Some(HELD_BEHIND.into());
        }
    })
}
