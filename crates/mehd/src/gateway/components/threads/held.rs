use super::{State, changing::is_choosing, store};
use crate::gateway::{Result, Step, View, base::Tx};
use meh_link::api::{HeldMessage, News};
use meh_proto::{
    content::Block,
    id::{DeviceId, EditId, MessageId, ThreadId},
};
use std::collections::{BTreeMap, BTreeSet};

const HELD_BEHIND: &str = "The one before it wasn't sent.";
const ALONE: &str = "The one before it was removed.";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Held {
    by_thread: BTreeMap<ThreadId, Vec<HeldMessage>>,
}

impl Held {
    pub fn of(&self, thread: ThreadId) -> &[HeldMessage] {
        self.by_thread.get(&thread).map_or(&[], Vec::as_slice)
    }

    pub fn has(&self, thread: ThreadId) -> bool {
        self.by_thread
            .get(&thread)
            .is_some_and(|list| !list.is_empty())
    }

    pub fn contains(&self, thread: ThreadId, id: MessageId) -> bool {
        self.of(thread).iter().any(|msg| msg.id == id)
    }
}

pub fn load(tx: &Tx) -> Result<Held> {
    let mut by_thread: BTreeMap<ThreadId, Vec<HeldMessage>> = BTreeMap::new();
    for message in store::held_messages(tx)? {
        by_thread.entry(message.thread).or_default().push(message);
    }
    Ok(Held { by_thread })
}

pub fn show(view: &mut View) {
    let all: Vec<_> = view
        .mine::<State>()
        .held
        .by_thread
        .iter()
        .map(|(thread, messages)| (*thread, messages.clone()))
        .collect();
    for (thread, messages) in all {
        view.show(News::HeldMessages { thread, messages });
    }
}

pub fn is_held(view: &View, thread: ThreadId, id: MessageId) -> bool {
    view.mine::<State>().held.contains(thread, id)
}

pub fn has_held(view: &View, thread: ThreadId) -> bool {
    view.mine::<State>().held.has(thread)
}

fn is_ready(message: &HeldMessage) -> bool {
    message.edits.is_empty() && message.not_sent.is_none()
}

fn all_ready<'a>(view: &'a View) -> impl Iterator<Item = (DeviceId, &'a HeldMessage)> {
    let (index, state) = (view.index(), view.mine::<State>());
    let held = state.held.by_thread.iter();
    held.filter_map(|(thread, messages)| {
        let first = messages.first().filter(|first| is_ready(first))?;
        let is_turning = changes_first(state, *thread);
        let on = index.threads.get(thread)?.worker;
        (!is_turning).then_some((on, first))
    })
}

fn changes_first(state: &State, thread: ThreadId) -> bool {
    state.listing.wanted.contains_key(&thread) || is_choosing(state, thread)
}

pub fn has_to_change_first(view: &View, thread: ThreadId) -> bool {
    changes_first(view.mine::<State>(), thread)
}

pub fn next_for_worker(view: &View, worker: DeviceId) -> Option<HeldMessage> {
    let ready = all_ready(view).filter(|(on, _)| *on == worker);
    let next = ready.min_by_key(|(_, msg)| (msg.at_ms, msg.id));
    next.map(|(_, msg)| msg.clone())
}

pub fn workers_waiting(view: &View) -> BTreeSet<DeviceId> {
    all_ready(view).map(|(on, _)| on).collect()
}

fn apply(step: &mut Step, thread: ThreadId, messages: Vec<HeldMessage>) {
    let shown = messages.clone();
    step.change(move |state: &mut State| {
        if messages.is_empty() {
            state.held.by_thread.remove(&thread);
        } else {
            state.held.by_thread.insert(thread, messages);
        }
    });
    step.show(News::HeldMessages {
        thread,
        messages: shown,
    });
}

pub fn hold(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    content: Vec<Block>,
    seen: Option<u64>,
) -> Result<()> {
    let mut messages = step.mine::<State>().held.of(thread).to_vec();
    if messages.iter().any(|msg| msg.id == id) {
        return Ok(());
    }
    let blocked = messages.iter().any(|msg| msg.not_sent.is_some());
    let message = HeldMessage {
        id,
        thread,
        at_ms: step.now_ms(),
        content,
        seen,
        edits: BTreeSet::new(),
        not_sent: blocked.then(|| HELD_BEHIND.into()),
    };
    store::put_held(step.tx(), &message)?;
    messages.push(message);
    apply(step, thread, messages);
    Ok(())
}

pub fn edit(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    content: Vec<Block>,
    edit: Option<EditId>,
) -> Result<bool> {
    let mut messages = step.mine::<State>().held.of(thread).to_vec();
    let Some(pos) = messages.iter().position(|msg| msg.id == id) else {
        return Ok(false);
    };
    messages[pos].content = content;
    if let Some(edit) = edit {
        messages[pos].edits.remove(&edit);
    }
    messages[pos].not_sent = None;
    store::put_held(step.tx(), &messages[pos])?;
    apply(step, thread, messages);
    Ok(true)
}

pub fn begin_edit(step: &mut Step, thread: ThreadId, id: MessageId, edit: EditId) -> Result<bool> {
    let mut messages = step.mine::<State>().held.of(thread).to_vec();
    let Some(pos) = messages.iter().position(|msg| msg.id == id) else {
        return Ok(false);
    };
    messages[pos].edits.insert(edit);
    store::put_held(step.tx(), &messages[pos])?;
    apply(step, thread, messages);
    Ok(true)
}

pub fn leave_edit(step: &mut Step, thread: ThreadId, id: MessageId, edit: EditId) -> Result<bool> {
    let mut messages = step.mine::<State>().held.of(thread).to_vec();
    let Some(pos) = messages.iter().position(|msg| msg.id == id) else {
        return Ok(false);
    };
    messages[pos].edits.remove(&edit);
    store::put_held(step.tx(), &messages[pos])?;
    apply(step, thread, messages);
    Ok(true)
}

pub fn send_paused(step: &mut Step, thread: ThreadId, id: MessageId) -> Result<bool> {
    let mut messages = step.mine::<State>().held.of(thread).to_vec();
    let Some(pos) = messages.iter().position(|msg| msg.id == id) else {
        return Ok(false);
    };
    messages[pos].edits.clear();
    messages[pos].not_sent = None;
    store::put_held(step.tx(), &messages[pos])?;
    apply(step, thread, messages);
    Ok(true)
}

pub fn remove(step: &mut Step, thread: ThreadId, id: MessageId) -> Result<bool> {
    let mut messages = step.mine::<State>().held.of(thread).to_vec();
    let Some(pos) = messages.iter().position(|msg| msg.id == id) else {
        return Ok(false);
    };
    let removed = messages.remove(pos);
    store::forget_held(step.tx(), removed.id)?;
    for following in messages.iter_mut().skip(pos) {
        if following.not_sent.as_deref() == Some(HELD_BEHIND) {
            following.not_sent = Some(ALONE.into());
            store::put_held(step.tx(), following)?;
        }
    }
    apply(step, thread, messages);
    Ok(true)
}

pub fn delivered(step: &mut Step, thread: ThreadId, id: MessageId) -> Result<()> {
    let mut messages = step.mine::<State>().held.of(thread).to_vec();
    let Some(pos) = messages.iter().position(|msg| msg.id == id) else {
        return Ok(());
    };
    messages.remove(pos);
    store::forget_held(step.tx(), id)?;
    for following in messages.iter_mut().skip(pos) {
        if following.not_sent.as_deref() == Some(HELD_BEHIND) {
            following.not_sent = None;
            store::put_held(step.tx(), following)?;
        } else {
            break;
        }
    }
    apply(step, thread, messages);
    Ok(())
}

pub fn refused(step: &mut Step, thread: ThreadId, id: MessageId, why: String) -> Result<()> {
    let mut messages = step.mine::<State>().held.of(thread).to_vec();
    let Some(pos) = messages.iter().position(|msg| msg.id == id) else {
        return Ok(());
    };
    messages[pos].not_sent = Some(why);
    store::put_held(step.tx(), &messages[pos])?;
    for following in messages.iter_mut().skip(pos + 1) {
        if following.not_sent.is_none() {
            following.not_sent = Some(HELD_BEHIND.into());
            store::put_held(step.tx(), following)?;
        }
    }
    apply(step, thread, messages);
    Ok(())
}

pub fn forget_thread(step: &mut Step, thread: ThreadId) {
    step.change(move |state: &mut State| {
        state.held.by_thread.remove(&thread);
    });
}
