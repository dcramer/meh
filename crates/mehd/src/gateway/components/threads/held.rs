use super::{
    State,
    answers::{self, waiting_answers},
    changing::{comes_before_messages, owes},
    store,
};
use crate::{
    gateway::{Result, Step, View, shared::access::is_in},
    worker::WorkerError,
};
use meh_link::{
    answer::Failure,
    api::{HeldAnswer, HeldMessage, Index, News, NotSent, ThreadCommand},
};
use meh_proto::{
    content::Block,
    id::{DeviceId, EditId, MessageId, ThreadId},
};
use std::collections::BTreeSet;

pub struct Written {
    pub by: DeviceId,
    pub content: Vec<Block>,
    pub seen: u64,
    pub saw_those_ahead: bool,
}

fn of(index: &Index, thread: ThreadId) -> &[HeldMessage] {
    index.held_messages.get(&thread).map_or(&[], Vec::as_slice)
}

pub fn held(view: &View, thread: ThreadId, id: MessageId) -> Option<HeldMessage> {
    let mut its = of(view.index(), thread).iter();
    its.find(|its| its.id == id).cloned()
}

pub fn has_held(view: &View, thread: ThreadId) -> bool {
    let waits = |its: &HeldMessage| !its.was_an_answer;
    of(view.index(), thread).iter().any(waits) || !waiting_answers(view.index(), thread).is_empty()
}

pub fn with_held(view: &View) -> BTreeSet<ThreadId> {
    let index = view.index();
    let all = index.held_messages.keys().chain(index.held_answers.keys());
    let as_said = &view.mine::<State>().listing.as_said;
    all.chain(as_said.keys()).copied().collect()
}

pub fn seen_by_now(index: &Index, thread: ThreadId) -> u64 {
    let its = index.threads.get(&thread);
    its.map_or(0, |its| its.summary.seq)
}

pub fn has_to_change_first(view: &View, thread: ThreadId) -> bool {
    let state = view.mine::<State>();
    state.listing.wanted.contains_key(&thread) || comes_before_messages(state, thread)
}

fn has_news_of_pauses(its: &HeldMessage) -> bool {
    !its.edits.is_empty() && its.edits != its.paused_there
}

pub fn next_to_pause(view: &View, thread: ThreadId) -> Option<HeldMessage> {
    let mut all = of(view.index(), thread).iter();
    all.find(|its| has_news_of_pauses(its)).cloned()
}

pub fn next_to_go(view: &View, thread: ThreadId) -> Option<HeldMessage> {
    let is_out = |by| !is_in(&view.index().state, by);
    let mut all = of(view.index(), thread).iter();
    let first = all.find(|its| !its.was_an_answer && !its.by.is_some_and(is_out))?;
    let is_ready = first.edits.is_empty() && first.why.is_none();
    (is_ready && !has_to_change_first(view, thread)).then(|| first.clone())
}

fn those_behind_wait_for_what_wasnt_sent(all: &mut [HeldMessage]) {
    let mut is_blocked = false;
    for its in all.iter_mut().filter(|its| !its.was_an_answer) {
        match its.why {
            None if is_blocked => its.isnt_sent(NotSent::Held),
            Some(NotSent::Held) if !is_blocked => its.may_go(),
            _ => {}
        }
        is_blocked |= its.why.is_some();
    }
}

fn changes(
    step: &mut Step,
    thread: ThreadId,
    change: impl FnOnce(&mut Vec<HeldMessage>) -> Result<()>,
) -> Result<()> {
    let before = of(step.index(), thread);
    let mut now = before.to_vec();
    change(&mut now)?;
    those_behind_wait_for_what_wasnt_sent(&mut now);
    if now == before {
        return Ok(());
    }
    let is_gone = |was: &&HeldMessage| now.iter().all(|its| its.id != was.id);
    for gone in before.iter().filter(is_gone) {
        store::forget_held(step.tx(), gone.id)?;
    }
    for its in now.iter().filter(|its| !before.contains(its)) {
        store::put_held(step.tx(), its)?;
    }
    let messages = now;
    step.show(News::HeldMessages { thread, messages });
    Ok(())
}

fn changes_one(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    change: impl FnOnce(&mut HeldMessage),
) -> Result<()> {
    changes(step, thread, |all| {
        all.iter_mut().find(|its| its.id == id).map(change);
        Ok(())
    })
}

fn is_sent_anew(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    by: DeviceId,
    content: Option<Vec<Block>>,
) -> Result<()> {
    let (now_ms, seen) = (step.now_ms(), seen_by_now(step.index(), thread));
    changes(step, thread, |all| {
        let Some(at) = all.iter().position(|its| its.id == id) else {
            return Ok(());
        };
        let (ahead, rest) = all.split_at_mut(at);
        let Some((its, behind)) = rest.split_first_mut() else {
            return Ok(());
        };
        (its.by, its.seen) = (Some(by), Some(seen));
        its.saw.extend(ahead.iter().map(|its| its.id));
        its.content = content.unwrap_or_else(|| std::mem::take(&mut its.content));
        its.edits.clear();
        (its.is_reworded, its.was_an_answer) = (true, false);
        if its.why == Some(NotSent::Taken) {
            its.id = MessageId::made_at(now_ms);
            let saw_it = behind.iter_mut().filter(|its| its.saw.contains(&id));
            saw_it.for_each(|behind| _ = behind.saw.insert(its.id));
            its.is_reworded = false;
            its.paused_there.clear();
        }
        its.may_go();
        Ok(())
    })
}

fn joins(
    all: &mut Vec<HeldMessage>,
    now_ms: u64,
    (thread, id): (ThreadId, MessageId),
    written: Written,
) -> &mut HeldMessage {
    let saw = match written.saw_those_ahead {
        true => all.iter().map(|its| its.id).collect(),
        false => BTreeSet::new(),
    };
    let after_the_last = all.last().map_or(0, |last| last.at_ms + 1);
    all.push_mut(HeldMessage {
        id,
        thread,
        at_ms: now_ms.max(after_the_last),
        content: written.content,
        by: Some(written.by),
        seen: Some(written.seen),
        saw,
        edits: BTreeSet::new(),
        paused_there: BTreeSet::new(),
        not_sent: None,
        why: None,
        is_reworded: false,
        was_an_answer: false,
    })
}

pub fn hold(step: &mut Step, thread: ThreadId, id: MessageId, written: Written) -> Result<()> {
    let now_ms = step.now_ms();
    changes(step, thread, |all| {
        if all.iter().all(|its| its.id != id) {
            joins(all, now_ms, (thread, id), written);
        }
        Ok(())
    })
}

pub(super) fn keeps_words(
    step: &mut Step,
    thread: ThreadId,
    answer: &HeldAnswer,
    why: NotSent,
) -> Result<()> {
    let written = Written {
        by: answer.by,
        content: vec![Block::text(answer.answer.trim())],
        seen: seen_by_now(step.index(), thread),
        saw_those_ahead: false,
    };
    let now_ms = step.now_ms();
    changes(step, thread, |all| {
        let its = joins(all, now_ms, (thread, MessageId::made_at(now_ms)), written);
        its.was_an_answer = true;
        its.isnt_sent(why);
        Ok(())
    })
}

pub fn edit(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    content: Vec<Block>,
    by: DeviceId,
) -> Result<()> {
    if content.is_empty() {
        return Err(Failure::from(WorkerError::Empty).into());
    }
    is_sent_anew(step, thread, id, by, Some(content))
}

pub fn begin_edit(step: &mut Step, thread: ThreadId, id: MessageId, edit: EditId) -> Result<()> {
    changes_one(step, thread, id, |its| {
        its.edits.insert(edit);
    })
}

pub fn leave_edit(step: &mut Step, thread: ThreadId, id: MessageId, edit: EditId) -> Result<()> {
    changes_one(step, thread, id, |its| {
        its.edits.remove(&edit);
        its.is_reworded |= its.edits.is_empty();
    })
}

pub fn send_paused(step: &mut Step, thread: ThreadId, id: MessageId, by: DeviceId) -> Result<()> {
    is_sent_anew(step, thread, id, by, None)
}

pub fn remove(step: &mut Step, thread: ThreadId, id: MessageId) -> Result<()> {
    owes(step, thread, ThreadCommand::Remove { message: id })?;
    changes(step, thread, |all| {
        let Some(at) = all.iter().position(|its| its.id == id) else {
            return Ok(());
        };
        let removed = all.remove(at);
        let was_in_the_way =
            !removed.was_an_answer && removed.why.is_some_and(|why| why != NotSent::Held);
        let mut behind = all.iter_mut().skip(at).filter(|its| !its.was_an_answer);
        let next = behind.next().filter(|_| was_in_the_way);
        if let Some(next) = next.filter(|its| its.why == Some(NotSent::Held)) {
            next.isnt_sent(NotSent::Alone);
        }
        Ok(())
    })
}

pub fn is_as_wanted(step: &mut Step, told: &HeldMessage) -> Result<()> {
    changes(step, told.thread, |all| {
        all.retain(|its| its != told);
        let changed = all.iter_mut().find(|its| its.id == told.id);
        if let Some(its) = changed {
            its.paused_there.clone_from(&told.edits);
        }
        Ok(())
    })
}

pub fn is_paused(step: &mut Step, told: &HeldMessage) -> Result<()> {
    changes_one(step, told.thread, told.id, |its| {
        its.paused_there.clone_from(&told.edits);
    })
}

pub fn was_refused(step: &mut Step, sent: &HeldMessage, why: NotSent) -> Result<()> {
    changes(step, sent.thread, |all| {
        if let Some(its) = all.iter_mut().find(|its| *its == sent) {
            its.isnt_sent(why);
        }
        Ok(())
    })
}

pub fn forget_writers(step: &mut Step, devices: &[DeviceId]) -> Result<()> {
    answers::forget_those_by(step, devices)?;
    each_by(step, devices, |its| {
        its.by = None;
        its.isnt_sent(NotSent::WriterRemoved);
    })
}

pub fn replace_writer(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    each_by(step, &[old], |its| its.by = Some(new))
}

fn each_by(step: &mut Step, writers: &[DeviceId], change: impl Fn(&mut HeldMessage)) -> Result<()> {
    let threads: Vec<_> = step.index().held_messages.keys().copied().collect();
    for thread in threads {
        changes(step, thread, |all| {
            let its = all.iter_mut();
            its.filter(|its| its.by.is_some_and(|by| writers.contains(&by)))
                .for_each(&change);
            Ok(())
        })?;
    }
    Ok(())
}
