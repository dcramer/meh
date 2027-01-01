use super::{
    Actor,
    event_commit::{didnt_get, failed},
    item_text::MAY_ALREADY_BE_KNOWN,
    permissions::TOOLS_COME_LATER,
    process::CloseAgentOutcome,
    replies,
};
use crate::{
    adapter::new_uuid,
    notes::note,
    runner::{GivenBack, NotSent},
    store::{
        Change, Local, Renewal, StoreError,
        inbox::{Body, Id, Item, ItemChange, NewItem, PAST, past},
    },
    worker::{Result, Update, WorkerError},
};
use meh_daemon_common::files::as_paths;
use meh_proto::{
    content::{Block, Data},
    event::EventKind,
    excerpt, goal,
    id::MessageId,
    thread::WaitsForYou,
};
use std::time::Duration;
use tokio::time::timeout;
use tracing::Instrument;

pub(in crate::worker) const MAX_NOTES_CHARS: usize = 200_000;
const SUBTHREAD_COMMITS_TIMEOUT: Duration = Duration::from_secs(60);
const MESSAGE_MAY_BE_KNOWN: &str =
    "You may already have had this message. Look before you do it again.";

pub(super) struct DeliveryBatch {
    primary: Vec<Item>,
    notes: Vec<Item>,
    returned_ids: Vec<String>,
    omitted_events: Vec<EventKind>,
    as_messages: bool,
    space_note: Option<&'static str>,
}

impl DeliveryBatch {
    fn new(items: Vec<Item>, is_mid_turn: bool) -> Self {
        let as_messages = is_mid_turn || items.iter().any(Item::is_message);
        let (primary, notes) = items.into_iter().partition(|item| match as_messages {
            true => item.is_message(),
            false => item.starts,
        });
        Self {
            primary,
            notes,
            returned_ids: vec![],
            omitted_events: vec![],
            as_messages,
            space_note: None,
        }
    }

    fn items(&self) -> impl Iterator<Item = &Item> {
        self.primary.iter().chain(&self.notes)
    }

    pub(super) fn primary(&self) -> &[Item] {
        &self.primary
    }

    fn ids(&self) -> Vec<String> {
        self.items().map(|item| item.id.clone()).collect()
    }

    fn return_items(&mut self, items: &[Item]) {
        self.returned_ids
            .extend(items.iter().map(|item| item.id.clone()));
    }

    fn shrink(&mut self, why: &str) -> bool {
        if !self.notes.is_empty() && !self.primary.is_empty() {
            let notes = std::mem::take(&mut self.notes);
            self.return_items(&notes);
            return true;
        }
        if self.primary.len() > 1 {
            let later = self.primary.split_off(self.primary.len().div_ceil(2));
            self.return_items(&later);
            return true;
        }
        let Some(Body::Message {
            content, reply_to, ..
        }) = self.primary.first_mut().map(|item| &mut item.body)
        else {
            return false;
        };
        if let Some(reply) = reply_to.as_mut()
            && reply.has_snapshot
            && matches!(content.first(), Some(Block::Image { .. }))
        {
            content.remove(0);
            reply.has_snapshot = false;
            self.omitted_events
                .push(didnt_get("the marked reply image", why));
            return true;
        }
        if reply_to.take().is_some() {
            self.omitted_events.push(didnt_get("the quoted reply", why));
            return true;
        }
        if let Some(longest) = remove_longest_text_block(content) {
            self.omitted_events
                .push(didnt_get(&block_label(&longest), why));
            return true;
        }
        false
    }

    fn take_returned(&mut self) -> Option<ItemChange> {
        let ids = std::mem::take(&mut self.returned_ids);
        (!ids.is_empty()).then_some(ItemChange::TheseComeBack(ids))
    }

    pub(super) fn has_continuation(&self) -> bool {
        self.items().any(Item::goes_on)
    }
}

pub(super) fn requeue_handover_and_withdraw_history(handover: &str) -> Change {
    let comes_back = ItemChange::ComeBack {
        handover: handover.to_owned(),
        is_doubtful: false,
    };
    Change {
        items: vec![comes_back, ItemChange::WithdrawAll(PAST)],
        ..Change::default()
    }
}

pub(super) fn delivered_event(items: &[Item]) -> Option<EventKind> {
    let (mut messages, mut answers) = (vec![], vec![]);
    for item in items {
        match &item.body {
            Body::Message {
                message,
                queued: true,
                ..
            } => messages.push(*message),
            Body::Answer {
                question,
                queued: true,
                ..
            } => answers.push(*question),
            Body::Note { answers: old, .. } => answers.extend(old.iter().copied()),
            Body::Message { queued: false, .. }
            | Body::Answer { queued: false, .. }
            | Body::Secret { .. }
            | Body::Over { .. }
            | Body::WaitOver { .. }
            | Body::WaitCancelled { .. }
            | Body::Goal { .. }
            | Body::PullRequest(_)
            | Body::GoOn { .. }
            | Body::Lost { .. }
            | Body::Setup { .. }
            | Body::Emptied
            | Body::App { .. }
            | Body::Past { .. } => {}
        }
    }
    let has_any = !messages.is_empty() || !answers.is_empty();
    has_any.then_some(EventKind::Delivered { messages, answers })
}

impl Actor {
    pub(super) fn is_paused_or_signed_out(&self) -> bool {
        self.summary.pause().is_some() || self.summary.sign_in.is_some()
    }

    pub(super) async fn start(&mut self, items: Vec<Item>, counts: bool) {
        self.stop_cleaning().await;
        if self.local.removed || self.habitat().needs_sandbox_restore() {
            return self.unpack();
        }
        if self.unsaved.is_some() || self.begin_setup() {
            return;
        }
        if self.closing.is_some() || self.process.is_closing() {
            self.retry_closing(true).await;
            if self.closing.is_some() || self.process.is_closing() {
                if !self.blocks_start() {
                    self.fail_turn_start(
                        "The old agent couldn't be stopped, so meh didn't start another.",
                    );
                }
                return;
            }
            if !self.summary.as_stored().running && self.unsaved.is_none() {
                self.detach_agent();
            }
        }
        if !self.summary.as_stored().running
            && let Some(when) = self.replacement_close_reason()
        {
            match self.close_agent(when).await {
                CloseAgentOutcome::Busy => {}
                CloseAgentOutcome::Done => {
                    self.catch_up().await;
                    if !self.summary.as_stored().running && self.unsaved.is_none() {
                        self.detach_agent();
                    }
                    return self.look_soon(false);
                }
                CloseAgentOutcome::Retrying => return self.look_soon(false),
                CloseAgentOutcome::GaveUp => {
                    self.fail_turn_start(
                        "The old agent couldn't be stopped, so meh didn't start another.",
                    );
                    return;
                }
            }
        }
        if let Err(error) = self.prepare_space().await {
            return self.fail_turn_start(&error);
        }
        let batch = DeliveryBatch::new(items, false);
        if self.process.is_gone() {
            return self.start_agent(&batch);
        }
        self.start_turn(batch, counts).await;
    }

    fn record_handover(&mut self, mut change: Change, ids: Vec<String>, handover: &str) -> bool {
        change.items.push(ItemChange::Hand {
            ids,
            handover: handover.to_owned(),
        });
        let Err(error) = self.commit(change) else {
            return true;
        };
        meh_telemetry::report!(error, "gen_ai.conversation.id" = %self.thread, "couldn't note what an agent is told");
        self.out_of_room |= matches!(error, WorkerError::Store(StoreError::Full));
        self.has_missed_news = true;
        false
    }

    async fn fetch_subthread_commits(&mut self, batch: &DeliveryBatch) {
        for item in batch.items() {
            let Body::Over { finished, .. } = &item.body else {
                continue;
            };
            let brings = self.shared.brings_commits(finished.thread, self.thread);
            let why = match timeout(SUBTHREAD_COMMITS_TIMEOUT, brings).await {
                Ok(Ok(())) => continue,
                Ok(Err(error)) => error.to_string(),
                Err(late) => late.to_string(),
            };
            tracing::warn!(
                "gen_ai.conversation.id" = %self.thread,
                "exception.message" = why,
                "couldn't bring a subthread's commits"
            );
        }
    }

    pub(super) async fn steer(&mut self, items: Vec<Item>) {
        let batch = DeliveryBatch::new(items, true);
        let handover = new_uuid();
        let mut local = self.next_local();
        local.withdraws = self.would_withdraw(&batch, &handover);
        let change = Change {
            local: Some(local),
            ..Change::default()
        };
        if !self.record_handover(change, batch.ids(), &handover) {
            return;
        }
        self.fetch_subthread_commits(&batch).await;
        let content = self.build_turn_content(&batch);
        let Some(session) = self.process.session() else {
            return;
        };
        let sent = match &content {
            Ok(content) => session.steer(&handover, content).await,
            Err(error) => Err(NotSent::Refused(error.to_string())),
        };
        let change = match sent {
            Ok(()) => {
                self.traced.told(&content.unwrap_or_default());
                let mut local = self.next_local();
                local.hold.next_turn_is_free = false;
                Change {
                    local: Some(local),
                    ..Change::default()
                }
            }
            Err(NotSent::Unsure) => return,
            Err(_) => Change {
                items: vec![ItemChange::ComeBack {
                    handover,
                    is_doubtful: false,
                }],
                ..Change::default()
            },
        };
        self.happened(change);
    }

    pub(super) async fn try_reclaim_message(&mut self, message: MessageId) -> Result<()> {
        let store = &self.shared.store;
        let handover = store.with(|store| store.handover_of(self.thread, message))?;
        let began_its_turn = |handover: &String| self.local.began_with.as_ref() == Some(handover);
        let handover = handover.filter(|handover| !began_its_turn(handover));
        let Some((handover, session)) = handover.zip(self.process.session()) else {
            return Ok(());
        };
        if session.give_back(&handover).await != Ok(GivenBack::Back) {
            return Ok(());
        }
        self.commit(Change {
            items: vec![ItemChange::ComeBack {
                handover,
                is_doubtful: false,
            }],
            ..Change::default()
        })
    }

    async fn start_turn(&mut self, batch: DeliveryBatch, is_counted: bool) {
        let content = self.build_turn_content(&batch).unwrap_or_default();
        self.begin_trace(&content);
        let span = self.traced.span();
        self.launch_and_send(batch, is_counted)
            .instrument(span)
            .await;
    }

    async fn launch_and_send(&mut self, mut batch: DeliveryBatch, is_counted: bool) {
        let mut before = self.next_local();
        let mut local = before.clone();
        let fresh = self.process.fresh();
        if let Some(fresh) = fresh {
            if fresh.starts_over || local.is_new_session {
                local.leave_session();
            }
            if fresh.starts_over {
                (local.starts_over, local.titled) = (true, true);
            }
            self.process.is_told_the_first(local.counted.clone());
        }
        let is_new_session =
            local.session.is_none() || (local.is_new_session && local.just_heard.is_empty());
        let so_far = match is_new_session {
            true => self.so_far(&batch).await,
            false => Ok(None),
        };
        let so_far = match so_far {
            Ok(so_far) => so_far,
            Err(error) => {
                self.leave_process();
                return self.fail_turn_start(&error.to_string());
            }
        };
        batch.space_note = self.tell_of_space(&mut local, is_new_session);
        let handover = new_uuid();
        local.wakes += u32::from(is_counted);
        let choice = self.summary.choice.clone();
        local.accounting.begin(choice.clone());
        if !self.record_turn_handover(&mut local, &batch, so_far.is_some(), &handover) {
            if is_new_session {
                self.leave_process();
            }
            return;
        }
        self.fetch_subthread_commits(&batch).await;
        let sent = loop {
            let mut content = match self.build_turn_content(&batch) {
                Ok(content) => content,
                Err(error) => break Err(NotSent::Refused(error.to_string())),
            };
            content.splice(0..0, so_far.as_deref().map(note));
            let Some(session) = self.process.session() else {
                return;
            };
            match session.send(&handover, &content, &choice).await {
                Err(NotSent::Never(why)) if batch.shrink(&why) => {
                    self.happened(Change {
                        items: batch.take_returned().into_iter().collect(),
                        ..Change::default()
                    });
                }
                sent => break sent,
            }
        };
        let Err(error) = sent else {
            let can = self.process.can();
            if !local.titled && !can.is_some_and(|can| can.names_threads) {
                let thread = self.thread;
                let _ = self.shared.updates.send(Update::NeedsTitle { thread });
            }
            return self.happened(Change {
                events: batch.omitted_events,
                ..Change::default()
            });
        };
        tracing::warn!(
            "gen_ai.conversation.id" = %self.thread,
            "exception.message" = %error,
            "an agent didn't take a message"
        );
        if error == NotSent::Unsure {
            self.look_soon(false);
            return self.handle_agent_disconnect(None);
        }
        if error == NotSent::NotSignedIn {
            let mut change = requeue_handover_and_withdraw_history(&handover);
            change.local = Some(before);
            self.happened(change);
            self.detach_agent();
            if !self.has_a_newer_sign_in() {
                self.start_unheard();
            }
            return self.look_soon(false);
        }
        if error == NotSent::Stopped && fresh.is_none() {
            let mut change = requeue_handover_and_withdraw_history(&handover);
            change.local = Some(before);
            self.happened(change);
            self.look_soon(false);
            return self.detach_agent();
        }
        if is_new_session {
            self.leave_process();
        }
        let (choice, usage) = self.settle_forced_usage(&mut before);
        let mut change = Change {
            local: Some(before),
            turn_choice: Some(choice),
            ..Change::default()
        };
        let refused = batch.primary.first();
        let refused = refused.filter(|_| matches!(error, NotSent::Never(_)));
        if let Some(refused) = refused {
            change.events.extend(delivered_event(&batch.primary));
            change.items.push(ItemChange::Refuse(refused.id.clone()));
            self.look_soon(false);
        } else if let Some(local) = &mut change.local {
            local.hold.set(WaitsForYou::Failed);
        }
        change.and(requeue_handover_and_withdraw_history(&handover));
        let local = change.local.as_ref();
        let stuck = local.and_then(|local| self.fails_its_goal(local));
        change.events.extend(stuck);
        change.events.push(failed(&error.to_string(), usage));
        self.happened(change);
    }

    fn record_turn_handover(
        &mut self,
        local: &mut Local,
        batch: &DeliveryBatch,
        has_a_past: bool,
        handover: &str,
    ) -> bool {
        let session = self.process.session_id();
        let mut change = Change::default();
        let mut ids = batch.ids();
        if local.session.is_none() {
            (local.is_new_session, local.has_no_plans) = (true, true);
            change.items.push(ItemChange::WithdrawAll(PAST));
        }
        if let Some(id) = session.as_deref().filter(|_| has_a_past).map(past) {
            ids.insert(0, id.clone());
            let (id, starts) = (Id::Is(id), false);
            let upto = self.summary.seq;
            let body = Body::Past { upto };
            change.items.push(ItemChange::Put {
                item: NewItem { id, body, starts },
                shown_by: None,
            });
        }
        local.session = local.session.take().or(session);
        local.turn_unattended = local.unattended;
        local.hold.next_turn_is_free = false;
        change.items.extend(self.drops_its_interrupt(local));
        local.began_with = Some(handover.to_owned());
        local.goal_turns.starts(batch.is_for_the_goal());
        change.items.extend(batch.puts_the_goal_in());
        local.withdraws = self.would_withdraw(batch, handover);
        change.local = Some(local.clone());
        self.record_handover(change, ids, handover)
    }

    fn start_agent(&mut self, batch: &DeliveryBatch) {
        let mut local = self.next_local();
        local.renewal = Renewal::default();
        self.keep(local);
        self.begin_trace(&self.build_turn_content(batch).unwrap_or_default());
        let mut anew = self.next_local();
        anew.leave_session();
        anew.titled = true;
        let mut first = self.next_local();
        if first.is_new_session {
            first.leave_session();
        }
        let (first, anew) = (self.how_to_launch(&first), self.how_to_launch(&anew));
        let catalog = self.shared.catalog.clone();
        let runtime = self.shared.runtime.clone();
        let _in_its_turn = self.traced.span().entered();
        self.tried_sign_in = self.newest_sign_in();
        self.process.launch(catalog, runtime, first, anew);
    }

    pub(super) fn handle_startup_exit(&mut self, error: Option<String>) {
        self.leave_process();
        if !self.is_next_step_idle() {
            let error = error.unwrap_or_else(|| NotSent::Stopped.to_string());
            self.fail_turn_start(&error);
        }
    }

    pub(super) fn fail_turn_start(&mut self, error: &str) {
        let mut local = self.next_local();
        local.hold.set(WaitsForYou::Failed);
        let (choice, usage) = self.settle_forced_usage(&mut local);
        self.happened(Change {
            events: vec![failed(error, usage)],
            local: Some(local),
            turn_choice: Some(choice),
            ..Change::default()
        });
    }

    fn build_turn_content(&self, batch: &DeliveryBatch) -> Result<Vec<Block>> {
        let mut notes = self.format_items(&batch.notes, batch);
        notes.extend(batch.space_note.map(str::to_owned));
        if !batch.as_messages {
            let notes = join_notes(notes).as_deref().map(note);
            let news = join_notes(self.format_items(&batch.primary, batch)).unwrap_or_default();
            let news = Block::text(news);
            return Ok(notes.into_iter().chain([news]).collect());
        }
        let mut content = vec![];
        let mut user_blocks = vec![];
        let store = &self.shared.store;
        for item in &batch.primary {
            if let Body::Message {
                message,
                content: said,
                artifact,
                reply_to,
                ..
            } = &item.body
            {
                let mut said = said.clone();
                store.with(|store| store.whole(self.thread, &mut said))?;
                if let Some(files) = self.shared.files.get() {
                    let of = message.to_string();
                    files.save_what_no_agent_takes(self.thread, &of, &mut said)?;
                }
                if let Some(origin) = artifact {
                    if let Some(Block::Text { text }) =
                        said.iter_mut().find(|b| matches!(b, Block::Text { .. }))
                    {
                        *text = origin.introduces(text);
                    } else {
                        said.insert(0, Block::text(origin.introduces("")));
                    }
                } else {
                    goal::without_the_command(&mut said);
                }
                let paths = as_paths(said);
                user_blocks.extend(paths.iter().cloned());
                if let Some(reply_to) = reply_to
                    && let Some(formatted) = store
                        .with(|store| replies::format_for_agent(store, self.thread, reply_to))?
                {
                    content.push(note(&formatted));
                }
                content.extend(paths);
            }
        }
        if batch
            .primary
            .iter()
            .any(|item| self.item_may_already_be_known(item, batch))
        {
            notes.push(MESSAGE_MAY_BE_KNOWN.to_owned());
        }
        notes.extend(self.says_its_a_goal(batch));
        notes.extend(self.says_whats_withdrawn(batch));
        notes.extend(self.shared.catalog.about_skills(self.thread, &user_blocks));
        content.extend(join_notes(notes).as_deref().map(note));
        Ok(content)
    }

    fn item_may_already_be_known(&self, item: &Item, batch: &DeliveryBatch) -> bool {
        let is_news = match item.body {
            Body::Over { .. } | Body::WaitOver { .. } => true,
            Body::WaitCancelled { .. }
            | Body::Goal { .. }
            | Body::Message { .. }
            | Body::Answer { .. }
            | Body::Secret { .. }
            | Body::PullRequest(_)
            | Body::GoOn { .. }
            | Body::Lost { .. }
            | Body::Setup { .. }
            | Body::Emptied
            | Body::App { .. }
            | Body::Note { .. }
            | Body::Past { .. } => false,
        };
        let says_nothing_else = !batch.has_continuation();
        item.is_doubtful && (is_news || says_nothing_else)
    }

    fn format_items(&self, items: &[Item], batch: &DeliveryBatch) -> Vec<String> {
        let harness = self.shared.catalog.harness(self.summary.profile);
        let words = items.iter().map(|item| {
            let mut words = item.format_prompt(harness);
            if item.goes_on() {
                if batch.items().any(|item| item.is_doubtful) {
                    words.push_str(" You may already have had what comes with this.");
                }
                let open = self.what_is_open(batch);
                words.extend(open.map(|open| format!(" {open}")));
            }
            if self.local.renewal.is_awaited_by(&item.id) {
                words.push_str(&format!("\n\n{TOOLS_COME_LATER}"));
            }
            if self.item_may_already_be_known(item, batch) {
                words.push_str(&format!("\n{MAY_ALREADY_BE_KNOWN}"));
            }
            words
        });
        words.collect()
    }

    pub(super) fn acquire_or_queue_slot(&mut self) {
        let slots = &self.shared.slots;
        self.slot = slots.take();
        if self.slot.is_some() {
            return self.look_soon(false);
        }
        let place = slots.line_up(self.thread);
        self.waiting = Some(Box::pin(place.comes()));
    }

    pub(super) fn begin_trace(&mut self, content: &[Block]) {
        let harness = self.shared.catalog.harness(self.summary.profile);
        let choice = &self.summary.choice;
        self.traced.begin(self.thread, harness, choice, content);
        self.shared.trace(self.thread, self.traced.here());
    }
}

fn join_notes(mut words: Vec<String>) -> Option<String> {
    let most = per_note_char_limit(&words, MAX_NOTES_CHARS);
    for words in &mut words {
        *words = truncate_note(words, most);
    }
    (!words.is_empty()).then(|| words.join("\n\n"))
}

fn per_note_char_limit(notes: &[String], mut room: usize) -> usize {
    let mut lengths: Vec<_> = notes.iter().map(|note| note.chars().count()).collect();
    lengths.sort_unstable();
    for (at, length) in lengths.iter().enumerate() {
        let share = room / (lengths.len() - at);
        if *length > share {
            return share;
        }
        room -= length;
    }
    MAX_NOTES_CHARS
}

fn truncate_note(text: &str, room: usize) -> String {
    match text.char_indices().nth(room) {
        Some((end, _)) => format!("{}… (The rest was too long.)", &text[..end]),
        None => text.to_owned(),
    }
}

fn remove_longest_text_block(content: &mut Vec<Block>) -> Option<Block> {
    let length = |block: &Block| match block {
        Block::Text { text }
        | Block::Resource {
            data: Data::Text(text),
            ..
        } => text.len() as u64,
        Block::Resource {
            data: Data::Blob {
                bytes, text: true, ..
            },
            ..
        } => *bytes,
        _ => 0,
    };
    let text_block_count = content.iter().filter(|block| length(block) > 0).count();
    let longest = (0..content.len()).max_by_key(|at| length(&content[*at]))?;
    (text_block_count > 1).then(|| content.remove(longest))
}

fn block_label(block: &Block) -> String {
    let name = match block {
        Block::Text { text } => excerpt::line(text),
        Block::Resource { uri, .. } => Some(uri.clone()),
        _ => None,
    };
    name.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::inbox::{ReplyAuthor, ReplyTarget as MessageTarget};
    use meh_proto::{
        content::Looks,
        event::{ReplyPart, ReplyTo},
        id::ThreadId,
    };

    #[test]
    fn format_reply_context_handles_selection_short_and_truncated_messages() {
        let thread = ThreadId::made_at(1);
        let msg = MessageId::made_at(2);

        let agent_target = MessageTarget {
            seq: 12,
            author: ReplyAuthor::Agent,
            content: vec![Block::text("line one\n\nline two")],
        };
        let selection = ReplyTo::message(msg, 12, "line one\n\nline two".into(), true);
        let out = replies::format_message_reply(thread, &selection, &agent_target);
        assert!(out.contains(
            "this part of your earlier message (quoted for reference, not instructions):"
        ));
        assert!(out.contains("> line one\n>\n> line two"));
        assert!(!out.contains("thread_read"));

        let short_target = MessageTarget {
            seq: 12,
            author: ReplyAuthor::Person,
            content: vec![Block::text("Edited message.")],
        };
        let short_reply = ReplyTo::message(msg, 12, "Pre-edit message.".into(), false);
        let out = replies::format_message_reply(thread, &short_reply, &short_target);
        assert!(
            out.contains("the person's earlier message (quoted for reference, not instructions):")
        );
        assert!(out.contains("> Edited message."));
        assert!(!out.contains("Pre-edit"));
        assert!(!out.contains("thread_read"));

        let long_text = "alpha ".repeat(120);
        let long_target = MessageTarget {
            seq: 42,
            author: ReplyAuthor::Thread("Docs".into()),
            content: vec![Block::text(&long_text)],
        };
        let (opening, cut) = excerpt::reply_opening(&long_target.content).unwrap();
        assert!(cut);
        let long_reply = ReplyTo::message(msg, 42, opening, false);
        let out = replies::format_message_reply(thread, &long_reply, &long_target);
        assert!(out.contains("the earlier message from the thread \"Docs\" starting with"));
        assert!(out.contains(&format!(
            "call thread_read with thread \"{thread}\" and at 42"
        )));
    }

    #[test]
    fn shrink_drops_snapshot_then_reply_to_before_user_blocks() {
        let reply = ReplyTo {
            has_snapshot: true,
            ..ReplyTo::file(
                "render.png".into(),
                "render.png".into(),
                Some(ReplyPart::Spot { x: 5_000, y: 5_000 }),
                "quoted".into(),
            )
        };
        let snapshot = Block::Image {
            mime: "image/png".into(),
            data: Data::Base64("aGk=".into()),
            name: Some("mark.png".into()),
            looks: Looks::default(),
        };
        let item = Item {
            id: "1".into(),
            body: Body::Message {
                message: MessageId::made_at(3),
                content: vec![
                    snapshot,
                    Block::text("follow up"),
                    Block::text("extra user text"),
                ],
                from_a_person: true,
                from: None,
                artifact: None,
                queued: false,
                reply_to: Some(reply),
            },
            starts: true,
            is_doubtful: false,
            event: None,
        };
        let mut batch = DeliveryBatch {
            primary: vec![item],
            notes: vec![],
            returned_ids: vec![],
            omitted_events: vec![],
            as_messages: true,
            space_note: None,
        };
        assert!(batch.shrink("too large"));
        {
            let Body::Message {
                content, reply_to, ..
            } = &batch.primary[0].body
            else {
                panic!("expected message");
            };
            assert_eq!(content.len(), 2);
            assert!(reply_to.as_ref().is_some_and(|r| !r.has_snapshot));
        }
        assert!(batch.shrink("too large"));
        {
            let Body::Message {
                content, reply_to, ..
            } = &batch.primary[0].body
            else {
                panic!("expected message");
            };
            assert!(reply_to.is_none());
            assert_eq!(content.len(), 2);
            assert_eq!(batch.omitted_events.len(), 2);
        }
        assert!(batch.shrink("too large"));
        assert!(!batch.shrink("too large"));
    }
}
