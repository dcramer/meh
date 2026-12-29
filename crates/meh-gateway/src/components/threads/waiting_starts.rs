use super::{listing, queued_messages};
use crate::{
    Result, Step, View,
    base::stored_values::{ValueKind, set},
};
use meh_link::{
    answer::Failure,
    api::{HeldMessage, News, Starting},
    shared::Where,
};
use meh_proto::id::{DeviceId, MessageId, ThreadId};

const MOST: usize = 500;

pub fn starting(view: &View, thread: ThreadId) -> Option<Starting> {
    view.index().starting.get(&thread).cloned()
}

pub fn is_starting(view: &View, thread: ThreadId) -> bool {
    view.index().starting.contains_key(&thread)
}

pub fn all_starting(view: &View) -> Vec<ThreadId> {
    view.index().starting.keys().copied().collect()
}

pub(super) fn put(step: &mut Step, thread: ThreadId, starting: Option<Starting>) -> Result<()> {
    set(step.tx(), ValueKind::Starting, &thread, starting.as_ref())?;
    let starting = starting.map(Box::new);
    step.show(News::Starting { thread, starting });
    Ok(())
}

fn changes(step: &mut Step, thread: ThreadId, change: impl FnOnce(&mut Starting)) -> Result<()> {
    let Some(before) = step.index().starting.get(&thread).cloned() else {
        return Ok(());
    };
    let mut now = before.clone();
    change(&mut now);
    match now == before {
        true => Ok(()),
        false => put(step, thread, Some(now)),
    }
}

pub fn holds_start(
    step: &mut Step,
    starting: Starting,
    message: MessageId,
    written: queued_messages::NewQueuedMessage,
) -> Result<()> {
    let thread = starting.start.id;
    if step.index().starting.len() >= MOST {
        let why = "too many new threads wait for a device already";
        return Err(Failure::from(why).into());
    }
    put(step, thread, Some(starting))?;
    queued_messages::enqueue_message(step, thread, message, written)
}

pub fn next_to_start(view: &View, thread: ThreadId) -> Option<HeldMessage> {
    let its = view.index().starting.get(&thread)?;
    let first = queued_messages::first_message(view, thread).filter(|_| !its.has_begun)?;
    let is_ready = first.why.is_none() && first.edits.is_empty();
    (is_ready && !view.index().is_kept_back(&first)).then_some(first)
}

pub fn start_goes(
    step: &mut Step,
    thread: ThreadId,
    on: DeviceId,
    message: Option<MessageId>,
) -> Result<()> {
    changes(step, thread, |its| {
        (its.on, its.sent) = (Some(on), message);
    })
}

pub fn start_never_went(step: &mut Step, thread: ThreadId) -> Result<()> {
    changes(step, thread, |its| (its.on, its.sent) = (None, None))
}

pub fn has_begun(step: &mut Step, thread: ThreadId) -> Result<()> {
    changes(step, thread, |its| its.has_begun = true)
}

pub(super) fn is_listed(step: &mut Step, thread: ThreadId) -> Result<()> {
    let Some(its) = step.index().starting.get(&thread).cloned() else {
        return Ok(());
    };
    put(step, thread, None)?;
    queued_messages::clear_sent_with_start(step, thread, its.sent)
}

pub fn begun_on(view: &View, device: DeviceId) -> Vec<ThreadId> {
    let all = view.index().starting.iter();
    let its = all.filter(|(_, its)| its.has_begun && its.on == Some(device));
    its.map(|(thread, _)| *thread).collect()
}

pub(super) fn forget_device(step: &mut Step, device: DeviceId) -> Result<()> {
    let all = step.index().starting.iter();
    let its = all.filter(|(_, its)| its.on == Some(device));
    let its: Vec<_> = its.map(|(thread, its)| (*thread, its.has_begun)).collect();
    for (thread, has_begun) in its {
        match has_begun {
            true => listing::forget(step, thread)?,
            false => start_never_went(step, thread)?,
        }
    }
    Ok(())
}

pub(super) fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    let all: Vec<_> = step.index().starting.keys().copied().collect();
    for thread in all {
        changes(step, thread, |its| {
            if its.on == Some(old) {
                its.on = Some(new);
            }
            if its.start.on == (Where::Computer { id: old }) {
                its.start.on = Where::Computer { id: new };
            }
        })?;
    }
    Ok(())
}
