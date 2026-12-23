use super::{
    State,
    answers::{self, waiting_answers},
    changing::{comes_before_messages, owes},
    deleting::forget_start,
    store,
};
use crate::{
    gateway::{Result, Step, View, shared::access::is_in},
    lifted::{File, blobs},
    log_error,
    worker::WorkerError,
};
use meh_link::{
    answer::Failure,
    api::{HeldAnswer, HeldMessage, Index, News, NotSent, ThreadCommand},
};
use meh_proto::{
    content::{Block, reworded, words},
    event::Sender,
    id::{BlobId, DeviceId, EditId, MessageId, ThreadId},
};
use std::collections::{BTreeMap, BTreeSet};

const MOST_FOR_A_THREAD: usize = 100;
const MOST_IN_ALL: usize = 2000;
const MOST_BYTES_OF_FILES: u64 = 1024 * 1024 * 1024;

pub struct Written {
    pub by: Option<DeviceId>,
    pub from: Option<Sender>,
    pub asked_by: Option<DeviceId>,
    pub content: Vec<Block>,
    pub files: Vec<File>,
    pub seen: Option<u64>,
    pub saw_those_ahead: bool,
}

fn of(index: &Index, thread: ThreadId) -> &[HeldMessage] {
    index.held_messages.get(&thread).map_or(&[], Vec::as_slice)
}

pub fn held(view: &View, thread: ThreadId, id: MessageId) -> Option<HeldMessage> {
    let mut its = of(view.index(), thread).iter();
    its.find(|its| its.id == id).cloned()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Wrote {
    APerson,
    AnAgent,
}

pub fn has_ahead(view: &View, thread: ThreadId, of_what: Wrote) -> bool {
    let is_ahead = |its: &HeldMessage| match its.why {
        None => true,
        Some(_) => of_what == Wrote::APerson && its.is_in_line(),
    };
    let index = view.index();
    of(index, thread).iter().any(is_ahead) || !waiting_answers(index, thread).is_empty()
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

pub(super) fn first(view: &View, thread: ThreadId) -> Option<HeldMessage> {
    of(view.index(), thread).first().cloned()
}

pub(super) fn is_kept_back(index: &Index, its: &HeldMessage) -> bool {
    its.writer().is_some_and(|by| !is_in(&index.state, by))
}

pub fn next_to_go(view: &View, thread: ThreadId) -> Option<HeldMessage> {
    first_in_line(view, thread).filter(|_| !has_to_change_first(view, thread))
}

pub fn first_in_line(view: &View, thread: ThreadId) -> Option<HeldMessage> {
    let index = view.index();
    let mut all = of(index, thread).iter();
    let first = all.find(|its| its.why.is_none() && !is_kept_back(index, its))?;
    first.edits.is_empty().then(|| first.clone())
}

fn those_behind_wait_for_what_wasnt_sent(all: &mut [HeldMessage]) {
    let mut is_blocked = false;
    for its in all.iter_mut().filter(|its| its.is_in_line()) {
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
    let is_new = |its: &&HeldMessage| before.iter().all(|was| was.id != its.id);
    for its in now.iter().filter(|its| !before.contains(its)) {
        store::put_held(step.tx(), its)?;
    }
    let renamed = before.iter().filter(is_gone).zip(now.iter().filter(is_new));
    for (was, its) in renamed {
        store::held_files_go_to(step.tx(), its.id, was.id)?;
    }
    for gone in before.iter().filter(is_gone) {
        store::forget_held(step.tx(), gone.id)?;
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
        let was_taken = its.why == Some(NotSent::Taken);
        its.may_go();
        if its.from.is_some() {
            return Ok(());
        }
        (its.by, its.seen) = (Some(by), Some(seen));
        its.saw.extend(ahead.iter().map(|its| its.id));
        its.content = content.unwrap_or_else(|| std::mem::take(&mut its.content));
        its.edits.clear();
        (its.is_reworded, its.was_an_answer) = (true, false);
        if was_taken {
            its.id = MessageId::made_at(now_ms);
            let saw_it = behind.iter_mut().filter(|its| its.saw.contains(&id));
            saw_it.for_each(|behind| _ = behind.saw.insert(its.id));
            its.is_reworded = false;
            its.paused_there.clear();
        }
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
        by: written.by,
        from: written.from,
        asked_by: written.asked_by,
        seen: written.seen,
        saw,
        edits: BTreeSet::new(),
        paused_there: BTreeSet::new(),
        not_sent: None,
        why: None,
        is_reworded: false,
        was_an_answer: false,
    })
}

fn is_full<'a>(
    waiting: impl Iterator<Item = &'a HeldMessage> + Clone,
    most: usize,
    is_an_agents: bool,
) -> bool {
    let by_agents = waiting.clone().filter(|its| its.from.is_some());
    waiting.count() >= most || (is_an_agents && by_agents.count() >= most / 2)
}

fn has_room(step: &Step, thread: ThreadId, written: &Written, files: &[File]) -> Result<()> {
    let is_an_agents = written.from.is_some();
    let share = if is_an_agents { 2 } else { 1 };
    let its = of(step.index(), thread).iter();
    let all = step.index().held_messages.values().flatten();
    let refused = |why: &str| Err(Failure::from(why).into());
    if is_full(its, MOST_FOR_A_THREAD, is_an_agents) {
        return refused(
            "too many messages wait for this thread already. Try again once it has them",
        );
    }
    if is_full(all, MOST_IN_ALL, is_an_agents) {
        return refused("too many messages wait for devices already. Try again once some arrived");
    }
    if files.is_empty() {
        return Ok(());
    }
    let new: u64 = files.iter().map(|file| file.bytes.len() as u64).sum();
    if store::bytes_of_held_files(step.tx())? + new > MOST_BYTES_OF_FILES / share as u64 {
        return refused("too many files wait for devices already. Try again once some arrived");
    }
    Ok(())
}

pub fn hold(step: &mut Step, thread: ThreadId, id: MessageId, written: Written) -> Result<()> {
    let (now_ms, mut written) = (step.now_ms(), written);
    let files = std::mem::take(&mut written.files);
    if of(step.index(), thread).iter().any(|its| its.id == id) {
        return Ok(());
    }
    has_room(step, thread, &written, &files)?;
    changes(step, thread, |all| {
        joins(all, now_ms, (thread, id), written);
        Ok(())
    })?;
    Ok(store::put_held_files(step.tx(), id, &files)?)
}

pub fn attached(view: &View, its: &HeldMessage) -> Option<BTreeMap<BlobId, Vec<u8>>> {
    let bytes = |id| {
        let file = file(view, its.thread, id);
        log_error(
            "couldn't read what's attached to a held message",
            file.as_ref().map(drop),
        );
        Some((id, file.ok()??.1))
    };
    blobs(&its.content).into_iter().map(bytes).collect()
}

pub fn has_file(view: &View, thread: ThreadId, id: BlobId) -> Result<bool> {
    view.read(|db| store::is_held_file(db, thread, id))
}

pub fn file(view: &View, thread: ThreadId, id: BlobId) -> Result<Option<(String, Vec<u8>)>> {
    view.read(|db| store::held_file(db, thread, id))
}

pub(super) fn keeps_words(
    step: &mut Step,
    thread: ThreadId,
    answer: &HeldAnswer,
    why: NotSent,
) -> Result<()> {
    let written = Written {
        by: Some(answer.by),
        from: None,
        asked_by: None,
        content: vec![Block::text(answer.answer.trim())],
        files: vec![],
        seen: Some(seen_by_now(step.index(), thread)),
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
    is_from_a_person(step, thread, id)?;
    let mut all = of(step.index(), thread).iter();
    let before = all.find(|its| its.id == id);
    let before = before.map_or(&[][..], |its| &its.content);
    let content = reworded(before, &words(&content));
    if content.is_empty() {
        return Err(Failure::from(WorkerError::Empty).into());
    }
    is_sent_anew(step, thread, id, by, Some(content))
}

fn is_from_a_person(step: &Step, thread: ThreadId, id: MessageId) -> Result<()> {
    let mut all = of(step.index(), thread).iter();
    match all.any(|its| its.id == id && its.from.is_some()) {
        true => Err(Failure::from("only its own thread can change what it wrote").into()),
        false => Ok(()),
    }
}

pub fn begin_edit(step: &mut Step, thread: ThreadId, id: MessageId, edit: EditId) -> Result<()> {
    is_from_a_person(step, thread, id)?;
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

pub(super) fn came_with_the_start(
    step: &mut Step,
    thread: ThreadId,
    sent: Option<MessageId>,
) -> Result<()> {
    changes(step, thread, |all| {
        let is_it = |its: &HeldMessage| Some(its.id) == sent;
        let is_as_it_went = |its: &HeldMessage| !its.is_reworded && its.edits.is_empty();
        all.retain(|its| !(is_it(its) && is_as_it_went(its)));
        Ok(())
    })
}

pub fn remove(step: &mut Step, thread: ThreadId, id: MessageId) -> Result<BTreeSet<DeviceId>> {
    let starts = step.index().starting.get(&thread).cloned();
    let is_only_here = starts.as_ref().is_some_and(|its| its.on.is_none());
    if !is_only_here {
        owes(step, thread, ThreadCommand::Remove { message: id })?;
    }
    let is_the_last = of(step.index(), thread).iter().all(|its| its.id == id);
    match starts.filter(|its| is_the_last && !its.has_begun) {
        Some(its) => forget_start(step, thread, its.on),
        None => takes_out(step, thread, id).map(|()| BTreeSet::new()),
    }
}

fn takes_out(step: &mut Step, thread: ThreadId, id: MessageId) -> Result<()> {
    changes(step, thread, |all| {
        let Some(at) = all.iter().position(|its| its.id == id) else {
            return Ok(());
        };
        let removed = all.remove(at);
        let was_in_the_way =
            removed.is_in_line() && removed.why.is_some_and(|why| why != NotSent::Held);
        let mut behind = all.iter_mut().skip(at).filter(|its| its.is_in_line());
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
        (its.by, its.asked_by) = (None, None);
        its.isnt_sent(NotSent::WriterRemoved);
    })
}

pub fn replace_writer(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    each_by(step, &[old], |its| {
        its.by = its.by.and(Some(new));
        its.asked_by = its.asked_by.and(Some(new));
    })
}

fn each_by(step: &mut Step, writers: &[DeviceId], change: impl Fn(&mut HeldMessage)) -> Result<()> {
    let index = step.index();
    let is_theirs = |its: &&HeldMessage| its.writer().is_some_and(|by| writers.contains(&by));
    let theirs = index.held_messages.iter().map(|(thread, all)| {
        let ids = all.iter().filter(is_theirs).map(|its| its.id);
        (*thread, ids.collect())
    });
    let theirs: Vec<(ThreadId, BTreeSet<MessageId>)> = theirs.collect();
    for (thread, ids) in theirs {
        changes(step, thread, |all| {
            let its = all.iter_mut().filter(|its| ids.contains(&its.id));
            its.for_each(&change);
            Ok(())
        })?;
    }
    Ok(())
}
