use super::{
    State,
    answers::{self, waiting_answers},
    changing::{comes_before_messages, owes},
    deleting::forget_start,
    store,
};
use crate::{Result, Step, View, log_error};
use meh_daemon_common::{
    blob_extraction::{ExtractedBlob, blob_ids},
    thread_validation::ThreadValidationError,
};
use meh_link::{
    api::{HeldAnswer, HeldMessage, Index, News, NotSent, ThreadCommand},
    rpc::RpcError,
};
use meh_proto::{
    artifact::ArtifactMessageOrigin,
    content::{Block, reworded, words},
    event::{ReplyTo, Sender},
    id::{BlobId, DeviceId, EditId, MessageId, ThreadId},
};
use std::collections::{BTreeMap, BTreeSet};

const MAX_PER_THREAD: usize = 100;
const MAX_TOTAL: usize = 2000;
const MAX_ATTACHMENT_BYTES: u64 = 1024 * 1024 * 1024;

pub struct NewQueuedMessage {
    pub by: Option<DeviceId>,
    pub from: Option<Sender>,
    pub artifact: Option<ArtifactMessageOrigin>,
    pub asked_by: Option<DeviceId>,
    pub content: Vec<Block>,
    pub files: Vec<ExtractedBlob>,
    pub seen: Option<u64>,
    pub saw_earlier: bool,
    pub reply_to: Option<ReplyTo>,
}

fn messages_for(index: &Index, thread: ThreadId) -> &[HeldMessage] {
    index.held_messages.get(&thread).map_or(&[], Vec::as_slice)
}

pub fn queued_message(view: &View, thread: ThreadId, id: MessageId) -> Option<HeldMessage> {
    let mut messages = messages_for(view.index(), thread).iter();
    messages.find(|message| message.id == id).cloned()
}

#[derive(Clone, Copy, PartialEq)]
pub enum MessageAuthor {
    User,
    Agent,
}

pub fn has_queued_ahead(view: &View, thread: ThreadId, author: MessageAuthor) -> bool {
    let blocks = |message: &HeldMessage| match message.why {
        None => true,
        Some(_) => author == MessageAuthor::User && message.is_in_line(),
    };
    let index = view.index();
    messages_for(index, thread).iter().any(blocks) || !waiting_answers(index, thread).is_empty()
}

pub fn threads_needing_delivery(view: &View) -> BTreeSet<ThreadId> {
    let index = view.index();
    let all = index.held_messages.keys().chain(index.held_answers.keys());
    let as_said = &view.mine::<State>().listing.as_said;
    all.chain(as_said.keys()).copied().collect()
}

pub fn latest_seq(index: &Index, thread: ThreadId) -> u64 {
    let listed = index.threads.get(&thread);
    listed.map_or(0, |listed| listed.summary.seq)
}

pub fn has_blocking_changes(view: &View, thread: ThreadId) -> bool {
    let state = view.mine::<State>();
    state.listing.wanted.contains_key(&thread) || comes_before_messages(state, thread)
}

fn needs_pause_sync(message: &HeldMessage) -> bool {
    !message.edits.is_empty() && message.edits != message.paused_there
}

pub fn next_pause_sync(view: &View, thread: ThreadId) -> Option<HeldMessage> {
    let mut messages = messages_for(view.index(), thread).iter();
    messages.find(|message| needs_pause_sync(message)).cloned()
}

pub(super) fn first_message(view: &View, thread: ThreadId) -> Option<HeldMessage> {
    messages_for(view.index(), thread).first().cloned()
}

pub fn next_ready_message(view: &View, thread: ThreadId) -> Option<HeldMessage> {
    let first = view.index().first_in_line(thread)?;
    (!has_blocking_changes(view, thread)).then(|| first.clone())
}

fn sync_queue_blocks(messages: &mut [HeldMessage]) {
    let mut is_blocked = false;
    for message in messages.iter_mut().filter(|message| message.is_in_line()) {
        match message.why {
            None if is_blocked => message.isnt_sent(NotSent::Held),
            Some(NotSent::Held) if !is_blocked => message.may_go(),
            _ => {}
        }
        is_blocked |= message.why.is_some();
    }
}

fn update_queue(
    step: &mut Step,
    thread: ThreadId,
    mutate: impl FnOnce(&mut Vec<HeldMessage>) -> Result<()>,
) -> Result<()> {
    let before = messages_for(step.index(), thread);
    let mut after = before.to_vec();
    mutate(&mut after)?;
    sync_queue_blocks(&mut after);
    if after == before {
        return Ok(());
    }
    let is_removed = |prev: &&HeldMessage| after.iter().all(|msg| msg.id != prev.id);
    let is_added = |msg: &&HeldMessage| before.iter().all(|prev| prev.id != msg.id);
    for msg in after.iter().filter(|msg| !before.contains(msg)) {
        store::put_queued_message(step.tx(), msg)?;
    }
    let renamed = before
        .iter()
        .filter(is_removed)
        .zip(after.iter().filter(is_added));
    for (prev, msg) in renamed {
        store::reassign_queued_attachments(step.tx(), msg.id, prev.id)?;
    }
    for removed in before.iter().filter(is_removed) {
        store::delete_queued_message(step.tx(), removed.id)?;
    }
    let messages = after;
    step.show(News::HeldMessages { thread, messages });
    Ok(())
}

fn update_message(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    mutate: impl FnOnce(&mut HeldMessage),
) -> Result<()> {
    update_queue(step, thread, |messages| {
        messages
            .iter_mut()
            .find(|message| message.id == id)
            .map(mutate);
        Ok(())
    })
}

fn requeue_message(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    by: DeviceId,
    content: Option<Vec<Block>>,
) -> Result<()> {
    let (now_ms, seen) = (step.now_ms(), latest_seq(step.index(), thread));
    update_queue(step, thread, |messages| {
        let Some(at) = messages.iter().position(|message| message.id == id) else {
            return Ok(());
        };
        let (ahead, rest) = messages.split_at_mut(at);
        let Some((message, behind)) = rest.split_first_mut() else {
            return Ok(());
        };
        let was_taken = message.why == Some(NotSent::Taken);
        message.may_go();
        if message.from.is_some() || message.artifact.is_some() {
            return Ok(());
        }
        (message.by, message.seen) = (Some(by), Some(seen));
        message.saw.extend(ahead.iter().map(|msg| msg.id));
        message.content = content.unwrap_or_else(|| std::mem::take(&mut message.content));
        message.edits.clear();
        (message.is_reworded, message.was_an_answer) = (true, false);
        if was_taken {
            message.id = MessageId::made_at(now_ms);
            let saw_it = behind.iter_mut().filter(|msg| msg.saw.contains(&id));
            saw_it.for_each(|behind| _ = behind.saw.insert(message.id));
            message.is_reworded = false;
            message.paused_there.clear();
        }
        Ok(())
    })
}

fn push_message(
    messages: &mut Vec<HeldMessage>,
    now_ms: u64,
    (thread, id): (ThreadId, MessageId),
    input: NewQueuedMessage,
) -> &mut HeldMessage {
    let saw = match input.saw_earlier {
        true => messages.iter().map(|msg| msg.id).collect(),
        false => BTreeSet::new(),
    };
    let after_last = messages.last().map_or(0, |last| last.at_ms + 1);
    messages.push_mut(HeldMessage {
        id,
        thread,
        at_ms: now_ms.max(after_last),
        content: input.content,
        by: input.by,
        from: input.from,
        artifact: input.artifact,
        asked_by: input.asked_by,
        seen: input.seen,
        saw,
        edits: BTreeSet::new(),
        paused_there: BTreeSet::new(),
        not_sent: None,
        why: None,
        is_reworded: false,
        was_an_answer: false,
        reply_to: input.reply_to,
    })
}

fn is_queue_full<'a>(
    queued: impl Iterator<Item = &'a HeldMessage> + Clone,
    limit: usize,
    is_agent: bool,
) -> bool {
    let by_agents = queued
        .clone()
        .filter(|msg| msg.from.is_some() || msg.artifact.is_some());
    queued.count() >= limit || (is_agent && by_agents.count() >= limit / 2)
}

fn check_queue_capacity(
    step: &Step,
    thread: ThreadId,
    input: &NewQueuedMessage,
    files: &[ExtractedBlob],
) -> Result<()> {
    let is_agent = input.from.is_some() || input.artifact.is_some();
    let divisor = if is_agent { 2 } else { 1 };
    let thread_messages = messages_for(step.index(), thread).iter();
    let all_messages = step.index().held_messages.values().flatten();
    let refused = |why: &str| Err(RpcError::from(why).into());
    if is_queue_full(thread_messages, MAX_PER_THREAD, is_agent) {
        return refused(
            "too many messages are already waiting for this thread. Try again once they're delivered",
        );
    }
    if is_queue_full(all_messages, MAX_TOTAL, is_agent) {
        return refused("too many messages wait for devices already. Try again once some arrived");
    }
    if files.is_empty() {
        return Ok(());
    }
    let added_bytes: u64 = files.iter().map(|file| file.bytes.len() as u64).sum();
    if store::queued_attachment_bytes(step.tx())? + added_bytes
        > MAX_ATTACHMENT_BYTES / divisor as u64
    {
        return refused("too many files wait for devices already. Try again once some arrived");
    }
    Ok(())
}

pub fn enqueue_message(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    input: NewQueuedMessage,
) -> Result<()> {
    let (now_ms, mut input) = (step.now_ms(), input);
    let files = std::mem::take(&mut input.files);
    if messages_for(step.index(), thread)
        .iter()
        .any(|msg| msg.id == id)
    {
        return Ok(());
    }
    check_queue_capacity(step, thread, &input, &files)?;
    update_queue(step, thread, |messages| {
        push_message(messages, now_ms, (thread, id), input);
        Ok(())
    })?;
    Ok(store::put_queued_attachments(step.tx(), id, &files)?)
}

pub fn load_attachments(view: &View, message: &HeldMessage) -> Option<BTreeMap<BlobId, Vec<u8>>> {
    let read_blob = |id| {
        let attachment = read_attachment(view, message.thread, id);
        log_error(
            "couldn't read what's attached to a held message",
            attachment.as_ref().map(drop),
        );
        Some((id, attachment.ok()??.1))
    };
    blob_ids(&message.content)
        .into_iter()
        .map(read_blob)
        .collect()
}

pub fn has_attachment(view: &View, thread: ThreadId, id: BlobId) -> Result<bool> {
    view.read(|db| store::has_queued_attachment(db, thread, id))
}

pub fn read_attachment(
    view: &View,
    thread: ThreadId,
    id: BlobId,
) -> Result<Option<(String, Vec<u8>)>> {
    view.read(|db| store::queued_attachment(db, thread, id))
}

pub(super) fn retain_refused_answer(
    step: &mut Step,
    thread: ThreadId,
    answer: &HeldAnswer,
    reason: NotSent,
) -> Result<()> {
    let input = NewQueuedMessage {
        by: Some(answer.by),
        from: None,
        artifact: None,
        asked_by: None,
        content: vec![Block::text(answer.answer.trim())],
        files: vec![],
        seen: Some(latest_seq(step.index(), thread)),
        saw_earlier: false,
        reply_to: None,
    };
    let now_ms = step.now_ms();
    update_queue(step, thread, |messages| {
        let message = push_message(
            messages,
            now_ms,
            (thread, MessageId::made_at(now_ms)),
            input,
        );
        message.was_an_answer = true;
        message.isnt_sent(reason);
        Ok(())
    })
}

pub fn edit_queued_message(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    content: Vec<Block>,
    by: DeviceId,
) -> Result<()> {
    reject_agent_message(step, thread, id)?;
    let mut messages = messages_for(step.index(), thread).iter();
    let before = messages.find(|msg| msg.id == id);
    let before = before.map_or(&[][..], |msg| &msg.content);
    let content = reworded(before, &words(&content));
    if content.is_empty() {
        return Err(RpcError::from(ThreadValidationError::EmptyMessage).into());
    }
    requeue_message(step, thread, id, by, Some(content))
}

fn reject_agent_message(step: &Step, thread: ThreadId, id: MessageId) -> Result<()> {
    let mut messages = messages_for(step.index(), thread).iter();
    match messages.any(|msg| msg.id == id && msg.from.is_some()) {
        true => Err(RpcError::from("only its own thread can change what it wrote").into()),
        false => Ok(()),
    }
}

pub fn begin_message_edit(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    edit: EditId,
) -> Result<()> {
    reject_agent_message(step, thread, id)?;
    update_message(step, thread, id, |message| {
        message.edits.insert(edit);
    })
}

pub fn leave_message_edit(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    edit: EditId,
) -> Result<()> {
    update_message(step, thread, id, |message| {
        message.edits.remove(&edit);
        message.is_reworded |= message.edits.is_empty();
    })
}

pub fn requeue_for_delivery(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
    by: DeviceId,
) -> Result<()> {
    requeue_message(step, thread, id, by, None)
}

pub(super) fn clear_sent_with_start(
    step: &mut Step,
    thread: ThreadId,
    sent: Option<MessageId>,
) -> Result<()> {
    update_queue(step, thread, |messages| {
        let is_sent = |msg: &HeldMessage| Some(msg.id) == sent;
        let is_unchanged = |msg: &HeldMessage| !msg.is_reworded && msg.edits.is_empty();
        messages.retain(|msg| !(is_sent(msg) && is_unchanged(msg)));
        Ok(())
    })
}

pub fn remove_queued_message(
    step: &mut Step,
    thread: ThreadId,
    id: MessageId,
) -> Result<BTreeSet<DeviceId>> {
    let starts = step.index().starting.get(&thread).cloned();
    let is_unplaced = starts.as_ref().is_some_and(|start| start.on.is_none());
    if !is_unplaced {
        owes(step, thread, ThreadCommand::Remove { message: id })?;
    }
    let is_only_message = messages_for(step.index(), thread)
        .iter()
        .all(|msg| msg.id == id);
    match starts.filter(|start| is_only_message && !start.has_begun) {
        Some(start) => forget_start(step, thread, start.on),
        None => remove_from_queue(step, thread, id).map(|()| BTreeSet::new()),
    }
}

fn remove_from_queue(step: &mut Step, thread: ThreadId, id: MessageId) -> Result<()> {
    update_queue(step, thread, |messages| {
        let Some(at) = messages.iter().position(|msg| msg.id == id) else {
            return Ok(());
        };
        let removed = messages.remove(at);
        let was_blocking =
            removed.is_in_line() && removed.why.is_some_and(|why| why != NotSent::Held);
        let mut behind = messages.iter_mut().skip(at).filter(|msg| msg.is_in_line());
        let next = behind.next().filter(|_| was_blocking);
        if let Some(next) = next.filter(|msg| msg.why == Some(NotSent::Held)) {
            next.isnt_sent(NotSent::Alone);
        }
        Ok(())
    })
}

pub fn settle_delivery(step: &mut Step, attempted: &HeldMessage) -> Result<()> {
    update_queue(step, attempted.thread, |messages| {
        messages.retain(|msg| msg != attempted);
        let modified = messages.iter_mut().find(|msg| msg.id == attempted.id);
        if let Some(msg) = modified {
            msg.paused_there.clone_from(&attempted.edits);
        }
        Ok(())
    })
}

pub fn record_pause_sync(step: &mut Step, attempted: &HeldMessage) -> Result<()> {
    update_message(step, attempted.thread, attempted.id, |msg| {
        msg.paused_there.clone_from(&attempted.edits);
    })
}

pub fn mark_not_sent(step: &mut Step, attempted: &HeldMessage, reason: NotSent) -> Result<()> {
    update_queue(step, attempted.thread, |messages| {
        if let Some(msg) = messages.iter_mut().find(|msg| *msg == attempted) {
            msg.isnt_sent(reason);
        }
        Ok(())
    })
}

pub fn forget_writers(step: &mut Step, devices: &[DeviceId]) -> Result<()> {
    answers::forget_those_by(step, devices)?;
    update_by_writers(step, devices, |msg| {
        (msg.by, msg.asked_by) = (None, None);
        msg.isnt_sent(NotSent::WriterRemoved);
    })
}

pub fn replace_writer(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    update_by_writers(step, &[old], |msg| {
        msg.by = msg.by.and(Some(new));
        msg.asked_by = msg.asked_by.and(Some(new));
    })
}

fn update_by_writers(
    step: &mut Step,
    writers: &[DeviceId],
    mutate: impl Fn(&mut HeldMessage),
) -> Result<()> {
    let is_theirs = |msg: &&mut HeldMessage| msg.writer().is_some_and(|by| writers.contains(&by));
    let threads: Vec<_> = step.index().held_messages.keys().copied().collect();
    for thread in threads {
        update_queue(step, thread, |messages| {
            messages.iter_mut().filter(is_theirs).for_each(&mutate);
            Ok(())
        })?;
    }
    Ok(())
}
