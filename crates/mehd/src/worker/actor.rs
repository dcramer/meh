pub(super) mod cut_off;
pub(super) mod folder;
mod inbox;
mod resting;
pub(super) mod starting_over;

use super::{
    Ask, Command, MOST_WAITS, Result, Shared, Update, WorkerError, offers, plans, slots::Slot,
};
use crate::{
    adapter::{Agent, Launch, NotSent, Output, Running},
    notes::{note, noted},
    now_ms,
    panics::{Panics, panicked},
    processes,
    store::{
        Change, Local, Store, StoreError, Written, ends_a_turn,
        inbox::{Item, ItemChange, Told},
    },
    traced::Traced,
    worktree,
};
use cut_off::shows_it_heard;
use folder::{Cleaning, SettingUp, finished};
use inbox::{Along, words_of};
use meh_proto::{
    content::{Block, Data},
    event::{CutOff, Event, EventKind, Offer, StepStatus, TurnEnd, Usage, WaitEnd},
    gist,
    id::{MessageId, QuestionId, ThreadId},
    tally::Tally,
    thread::Summary,
    words,
};
use std::{
    collections::{BTreeSet, VecDeque},
    future::Future,
    pin::Pin,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::Instant,
};
use tracing::Instrument;

pub(super) const MOST_WAKES: u32 = 8;
const CLOSES_WITHIN: Duration = Duration::from_secs(10);
const INTERRUPTS_WITHIN: Duration = Duration::from_secs(5);
pub(super) const WRITE_AGAIN: Duration = Duration::from_secs(5);
pub(super) const NOBODY_ASKED: &str = "The person didn't ask for this turn. If there's nothing in it for them, \
     end with only \"Nothing for you.\"";

struct Queued {
    content: Vec<Block>,
    waiting: Vec<MessageId>,
    last: u64,
    from_a_person: bool,
    senders: Vec<String>,
}

pub(super) fn texts(content: &[Block]) -> impl Iterator<Item = String> {
    content.iter().filter_map(|block| match block {
        Block::Text { text } => Some(text.clone()),
        _ => None,
    })
}

fn answered(asked: &str, offer: Option<&Offer>, answer: &str) -> String {
    if let Some(offer) = offer {
        return offers::answered(offer, answer);
    }
    format!("The person answered your question \"{asked}\": {answer}")
}

fn sentence(error: &str) -> String {
    let mut letters = error.chars();
    let first = letters.next().map(|first| first.to_ascii_uppercase());
    let end = error.ends_with(char::is_alphanumeric).then_some('.');
    first.into_iter().chain(letters).chain(end).collect()
}

impl Shared {
    fn trace(&self, thread: ThreadId, traceparent: Option<String>) {
        let mut traces = self.traces.lock().unwrap();
        match traceparent {
            Some(traceparent) => traces.insert(thread, traceparent),
            None => traces.remove(&thread),
        };
    }

    pub(super) fn actor(self: &Arc<Self>, thread: ThreadId) -> Result<Actor> {
        let (summary, local) = self
            .store
            .with(|store| Ok::<_, StoreError>((store.summary(thread)?, store.local(thread)?)))?;
        let summary = summary.ok_or(StoreError::NoThread)?;
        Ok(Actor {
            outlived: summary.question.is_some() && !summary.as_stored().running,
            shared: self.clone(),
            thread,
            summary,
            local,
            agent: None,
            native: None,
            setup: None,
            cleaning: None,
            slot: None,
            waiting: None,
            starts_anyway: false,
            traced: Traced::default(),
            tries_again: false,
            unwritten: VecDeque::new(),
            is_unsaved: false,
            unsaved_items: vec![],
            handover: None,
            has_missed_news: false,
            may_owe_news: false,
            out_of_room: false,
            is_quitting: false,
            settling: vec![],
            rests_at: None,
            has_new_tools: false,
            writes_at: None,
            counted_at_its_start: None,
        })
    }

    async fn after_a_panic(self: &Arc<Self>, thread: ThreadId, goes_on: bool) -> Result<Actor> {
        processes::stop_soon(thread).await;
        self.trace(thread, None);
        self.store
            .with(|store| store.doubt_whats_handed_to(thread))?;
        let mut actor = self.actor(thread)?;
        if goes_on {
            actor.was_cut_off(CutOff::Meh, None);
        } else {
            actor.give_up(
                CutOff::Meh,
                "Something went wrong in meh while this was running",
            );
            let text = "Something in this thread keeps going wrong in meh, so it's stopped until \
                        meh restarts.";
            actor.record(EventKind::note(text));
        }
        Ok(actor)
    }

    pub(super) async fn run(
        self: Arc<Self>,
        mut actor: Actor,
        commands: mpsc::UnboundedReceiver<Ask>,
    ) {
        let thread = actor.thread;
        let commands = Arc::new(tokio::sync::Mutex::new(commands));
        let mut panics = Panics::default();
        loop {
            let commands = commands.clone();
            let running = tokio::spawn(async move { actor.run(&mut *commands.lock().await).await });
            let has_panicked = panicked(running).await;
            self.steps_done.fetch_add(1, Ordering::SeqCst);
            if !has_panicked || self.store.is_poisoned() {
                return;
            }
            let goes_on = panics.can_go_on();
            tracing::warn!("gen_ai.conversation.id" = %thread, goes_on, "a thread crashed");
            match self.after_a_panic(thread, goes_on).await {
                Ok(again) if goes_on => actor = again,
                Ok(_) => return,
                Err(error) => {
                    meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't start a thread again");
                    return;
                }
            }
        }
    }
}

type WaitingForSlot = Pin<Box<dyn Future<Output = Slot> + Send>>;

pub(super) struct Actor {
    shared: Arc<Shared>,
    thread: ThreadId,
    pub(super) summary: Summary,
    local: Local,
    agent: Option<(Box<dyn Agent>, mpsc::UnboundedReceiver<Output>)>,
    native: Option<QuestionId>,
    outlived: bool,
    setup: Option<SettingUp>,
    cleaning: Option<Cleaning>,
    slot: Option<Slot>,
    waiting: Option<WaitingForSlot>,
    starts_anyway: bool,
    traced: Traced,
    tries_again: bool,
    unwritten: VecDeque<(u64, Change)>,
    is_unsaved: bool,
    unsaved_items: Vec<ItemChange>,
    handover: Option<String>,
    has_missed_news: bool,
    may_owe_news: bool,
    out_of_room: bool,
    is_quitting: bool,
    settling: Vec<oneshot::Sender<Result<()>>>,
    rests_at: Option<Instant>,
    has_new_tools: bool,
    writes_at: Option<Instant>,
    counted_at_its_start: Option<Tally>,
}

impl Actor {
    async fn run(mut self, commands: &mut mpsc::UnboundedReceiver<Ask>) {
        self.deliver().await;
        self.tell_if_its_over();
        self.end_step().await;
        loop {
            let rests_at = self.when_to_rest();
            let writes_at = self.when_to_write_again();
            if commands.is_empty() && !self.has_more_to_do() {
                for reply in self.settling.drain(..) {
                    let _ = reply.send(Ok(()));
                }
            }
            let resume = self.resume_in();
            tokio::select! {
                command = commands.recv() => {
                    let Some((command, reply)) = command else { return };
                    if matches!(command, Command::Settle) {
                        self.settling.push(reply);
                        continue;
                    }
                    if matches!(command, Command::Send { .. } | Command::Restore | Command::Delete | Command::Quit) {
                        self.stop_cleaning().await;
                    }
                    if matches!(command, Command::Delete) {
                        let _ = reply.send(self.delete().await);
                        return;
                    }
                    if matches!(command, Command::Quit) {
                        self.stop_for_now().await;
                        let _ = reply.send(Ok(()));
                        return;
                    }
                    if matches!(command, Command::Ask { .. } | Command::Record(_) | Command::Ready) {
                        self.catch_up().await;
                    }
                    let result = self.command(command).await;
                    let _ = reply.send(result);
                    self.deliver().await;
                }
                output = next_output(&mut self.agent) => {
                    self.rests_at = None;
                    self.output(output).await;
                }
                () = comes(rests_at) => self.rest().await,
                () = sleep(resume), if resume.is_some() => self.resume(self.why_now()).await,
                () = comes(writes_at) => {
                    self.writes_at = None;
                    if self.write_rest().is_ok() {
                        if self.may_owe_news {
                            self.tell_if_its_over();
                        }
                        self.deliver().await;
                    }
                }
                result = finished(self.setup.as_mut()) => {
                    self.set_up(result);
                    self.deliver().await;
                }
                result = finished(self.cleaning.as_mut().map(|it| &mut it.running)) => self.cleaned_up(result).await,
                slot = turn_came(&mut self.waiting) => {
                    (self.slot, self.waiting, self.starts_anyway) = (Some(slot), None, false);
                    self.deliver().await;
                }
            }
            self.end_step().await;
        }
    }

    async fn end_step(&mut self) {
        self.stop_if_full().await;
        self.shared.steps_done.fetch_add(1, Ordering::SeqCst);
    }

    fn has_more_to_do(&self) -> bool {
        let has_output = self
            .agent
            .as_ref()
            .is_some_and(|(_, outputs)| !outputs.is_empty() || outputs.is_closed());
        let may_start = self.waiting.is_some() && self.shared.slots.has_come_to(self.thread);
        let resumes_now = self.resume_in().is_some_and(|left| left.is_zero());
        let is_due = |at: Option<Instant>| at.is_some_and(|at| at <= Instant::now());
        let has_time_come = resumes_now || is_due(self.rests_at) || is_due(self.writes_at);
        has_output || may_start || has_time_come || self.setup.is_some() || self.cleaning.is_some()
    }

    fn log(&mut self, kind: EventKind) -> Result<()> {
        self.log_all(vec![kind])
    }

    fn log_all(&mut self, kinds: Vec<EventKind>) -> Result<()> {
        let change = self.change(kinds);
        self.commit(change)
    }

    fn commit(&mut self, change: Change) -> Result<()> {
        self.write_unwritten()?;
        let change = self.with_what_changed(change);
        let (thread, at_ms) = (self.thread, now_ms());
        let store = &self.shared.store;
        let written = store.with(|store| store.commit(thread, at_ms, &change))?;
        self.all_is_saved();
        self.logged(written);
        Ok(())
    }

    fn save_with_the_next_event(&mut self) {
        self.is_unsaved = true;
    }

    fn all_is_saved(&mut self) {
        self.is_unsaved = false;
        self.unsaved_items.clear();
    }

    fn with_what_changed(&self, mut change: Change) -> Change {
        if self.is_unsaved {
            change.local.get_or_insert_with(|| self.local.clone());
            change.items.splice(0..0, self.unsaved_items.clone());
        }
        change
    }

    fn change(&self, events: Vec<EventKind>) -> Change {
        let ends = events.iter().any(ends_a_turn);
        let local = ends.then(|| Local {
            unheard: None,
            is_stopping: false,
            ..self.local.clone()
        });
        Change {
            events,
            local,
            ..Change::default()
        }
    }

    fn write_rest(&mut self) -> std::result::Result<(), StoreError> {
        self.write_unwritten()?;
        if self.is_unsaved {
            self.save();
        }
        Ok(())
    }

    fn write_unwritten(&mut self) -> std::result::Result<(), StoreError> {
        let thread = self.thread;
        while let Some((at_ms, change)) = self.unwritten.front().cloned() {
            let is_last = self.unwritten.len() == 1;
            let write = |store: &mut Store| store.commit(thread, at_ms, &change);
            let written = if is_last {
                self.at_all_costs(write)
            } else {
                self.shared.store.with(|store| store.at_all_costs(write))
            };
            match written {
                Err(error) if error.may_pass() => return Err(error),
                Err(error) => {
                    self.couldnt_log(&error);
                    self.unsaved_items.splice(0..0, change.items);
                    self.is_unsaved = true;
                }
                Ok(written) => {
                    self.unwritten.pop_front();
                    self.logged(written);
                    continue;
                }
            }
            self.unwritten.pop_front();
        }
        Ok(())
    }

    fn at_all_costs<T>(
        &mut self,
        write: impl Fn(&mut Store) -> std::result::Result<T, StoreError>,
    ) -> std::result::Result<T, StoreError> {
        let store = &self.shared.store;
        match store.with(|store| write(store)) {
            Err(StoreError::Full) => {
                self.out_of_room = true;
                store.with(|store| store.at_all_costs(write))
            }
            written => written,
        }
    }

    async fn stop_if_full(&mut self) {
        let mut unwritten = self.unwritten.iter().flat_map(|(_, change)| &change.events);
        let has_ended = unwritten.any(|kind| {
            matches!(
                kind,
                EventKind::TurnFinished { .. }
                    | EventKind::Paused {
                        cut_off: Some(_),
                        ..
                    }
            )
        });
        if !std::mem::take(&mut self.out_of_room) || has_ended {
            return;
        }
        let queued = self.queued().ok().flatten();
        let was_running = self.summary.as_stored().running;
        let has_item = self.waiting_items().iter().any(|item| self.starts(item));
        if !was_running && queued.is_none() && self.local.nudge.is_none() && !has_item {
            return;
        }
        self.hold(queued.as_ref());
        let name = self.shared.name.lock().unwrap().clone();
        let error = format!(
            "The disk on {name} is full. Make some room there, then send a message to carry on."
        );
        self.stop(TurnEnd::Failed {
            error: error.clone(),
        })
        .await;
        if !was_running {
            self.fail(error);
        }
        self.out_of_room = false;
    }

    fn logged(&mut self, written: Written) {
        let is_news = written.events.is_empty()
            && self.summary.as_stored().due != written.summary.as_stored().due;
        self.summary.clone_from(&written.summary);
        if is_news {
            self.show_summary();
        }
        for event in written.events {
            self.has_logged(event, written.summary.clone());
        }
        self.shared.tell(written.told);
        if matches!(written.told, Some(Told::Here { is_for_you, .. }) if is_for_you) {
            self.record(EventKind::Unread {
                unread: true,
                because: None,
            });
        }
    }

    fn show_summary(&self) {
        let (thread, summary) = (self.thread, Box::new(self.summary.clone()));
        match self.shared.store.with(|store| store.project(thread)) {
            Ok(project) => {
                let _ = self.shared.updates.send(Update::Summary {
                    thread,
                    project,
                    summary,
                });
            }
            Err(error) => self.couldnt_log(&error),
        }
    }

    fn has_logged(&mut self, event: Event, summary: Summary) {
        if event.kind == EventKind::TurnStarted {
            self.begin_trace(&[]);
            if self.slot.is_none() {
                self.slot = self.shared.slots.take(true);
            }
        }
        if matches!(event.kind, EventKind::Asked { .. }) {
            self.outlived = false;
        }
        if ends_a_turn(&event.kind) {
            (self.local.unheard, self.local.is_stopping) = (None, false);
            self.handover = None;
        }
        self.traced.saw(&event.kind);
        self.shared.trace(self.thread, self.traced.here());
        if matches!(
            event.kind,
            EventKind::TurnFinished { .. } | EventKind::Paused { .. }
        ) {
            self.slot = None;
        }
        let summary = Box::new(summary);
        let thread = self.thread;
        match self.shared.store.with(|store| store.project(thread)) {
            Ok(project) => {
                let _ = self.shared.updates.send(Update::Event {
                    thread,
                    project,
                    event,
                    summary,
                });
            }
            Err(error) => self.couldnt_log(&error),
        }
    }

    async fn command(&mut self, command: Command) -> Result<()> {
        match command {
            Command::Send {
                id,
                content,
                device,
                from,
                traceparent,
            } => {
                if content.is_empty() {
                    return Err(WorkerError::Empty);
                }
                let store = &self.shared.store;
                if let Some(id) = id
                    && store.with(|store| store.has_message(self.thread, id))?
                {
                    return Ok(());
                }
                self.traced.asked_by(traceparent);
                let needs_sign_in = self.summary.sign_in.is_some();
                let mut said = vec![];
                if device.is_some() && (needs_sign_in || self.summary.goes_on_when_told()) {
                    self.pick_up();
                    said.push(EventKind::Resumed);
                }
                let id = id.unwrap_or_else(|| MessageId::made_at(now_ms()));
                let has_no_turns_left = device.is_none() && self.local.wakes >= MOST_WAKES;
                let resumes = !said.is_empty();
                let is_busy = self.summary.as_stored().running || self.waiting.is_some();
                let cant_hear_yet = is_busy || (!resumes && self.cant_hear_yet());
                let queued = cant_hear_yet || has_no_turns_left;
                said.push(EventKind::UserMessage {
                    id,
                    content,
                    device,
                    queued,
                    from,
                });
                self.log_all(said)?;
                self.tries_again |= resumes && needs_sign_in;
                if device.is_some() {
                    self.local.wakes = 0;
                    self.local.new_task_is_settled = false;
                }
            }
            Command::Edit { message, content } => {
                if content.is_empty() {
                    return Err(WorkerError::Empty);
                }
                self.still_queued(message)?;
                let id = message;
                self.log(EventKind::MessageEdited { id, content })?;
            }
            Command::Remove(id) => {
                self.still_queued(id)?;
                self.log(EventKind::MessageRemoved { id })?;
            }
            Command::Move { message, before } if before != Some(message) => {
                self.still_queued(message)?;
                before.map_or(Ok(()), |before| self.still_queued(before))?;
                let id = message;
                self.log(EventKind::MessageMoved { id, before })?;
            }
            Command::Move { .. } => {}
            Command::ToolDone => self.hand_over(true).await,
            Command::Interrupt if self.setup.is_some() => {
                let queued = self.queued()?;
                self.hold(queued.as_ref());
                self.stop(TurnEnd::Interrupted).await;
            }
            Command::Interrupt
                if !self.summary.as_stored().running && !self.summary.background.is_empty() =>
            {
                self.stop_background().await;
            }
            Command::Interrupt => {
                self.write_rest()?;
                if !self.summary.as_stored().running || self.agent.is_none() {
                    return Err(WorkerError::NotRunning);
                }
                self.means_to_stop(true);
                let Some((agent, _)) = &self.agent else {
                    return Err(WorkerError::NotRunning);
                };
                if let Err(error) = agent.interrupt().await {
                    self.means_to_stop(false);
                    return Err(WorkerError::Agent(error));
                }
            }
            Command::Answer {
                question,
                answer,
                device,
            } => {
                if self.summary.question != Some(question) {
                    return Err(WorkerError::NoQuestion);
                }
                let native = self.native.take() == Some(question) && !self.outlived;
                let queued = !native && self.cant_hear_yet();
                let (asked, offer) = self.shared.asked(self.thread)?;
                let answered = answered(&asked, offer.as_ref(), &answer);
                if offer.is_some() && answer == Offer::NEW_THREAD {
                    self.local.notes.push(answered);
                    self.save();
                    let queued = false;
                    self.log(EventKind::Answered {
                        id: question,
                        answer,
                        device,
                        queued,
                    })?;
                    return Ok(());
                }
                if native {
                    let (agent, _) = self.agent.as_ref().ok_or(WorkerError::NoQuestion)?;
                    agent
                        .answer(question, &answer)
                        .map_err(WorkerError::Agent)?;
                    self.is_being_told([answered]);
                    self.save();
                } else {
                    self.nudge(answered);
                    self.local.answers.extend(queued.then_some(question));
                    self.local.wakes = 0;
                    self.local.next_turn_is_free = true;
                    self.local.new_task_is_settled |= offer.is_some();
                    self.save();
                }
                self.log(EventKind::Answered {
                    id: question,
                    answer,
                    device,
                    queued,
                })?;
            }
            Command::Choose(choice) if choice != self.summary.choice => {
                self.log(EventKind::ModelChanged { choice })?;
            }
            Command::Choose(_) => {}
            Command::Rename(title) => {
                let title = title.trim().to_owned();
                if title.is_empty() {
                    return Err(WorkerError::Empty);
                }
                self.log(EventKind::Renamed { title })?;
                self.local.titled = true;
                self.save();
            }
            Command::Suggest(title) => {
                self.suggest(title)?;
            }
            Command::Wake(why) => self.wake(why.clone(), &why),
            Command::Wait(wait) => {
                let waits = self.summary.waits.iter();
                let replaced = waits.filter(|old| old.what.is_same_as(&wait.what));
                let replaced: Vec<_> = replaced.map(|old| old.id).collect();
                if self.summary.waits.len() - replaced.len() >= MOST_WAITS {
                    return Err(WorkerError::TooManyWaits);
                }
                self.log(EventKind::Waiting(wait))?;
                for id in replaced {
                    let (end, note) = (WaitEnd::Cancelled, String::new());
                    self.log(EventKind::WaitOver { id, end, note })?;
                }
            }
            Command::WaitsOver(over) => self.waits_are_over(over)?,
            Command::CancelWait(id) => {
                let found = self.summary.waits.iter().find(|wait| wait.id == id);
                let text = &found.ok_or(WorkerError::NoWait)?.text;
                let note = format!("Stopped waiting for {text}.");
                self.local.notes.push(format!(
                    "The person doesn't want you to wait for {text} anymore."
                ));
                self.save();
                let end = WaitEnd::Cancelled;
                self.log(EventKind::WaitOver { id, end, note })?;
            }
            Command::StopTask(id) => {
                let found = self.summary.background.iter().find(|task| task.id == id);
                let subject = found.map(|task| task.subject.clone());
                let (Some(subject), Some((agent, _))) = (subject, self.agent.as_ref()) else {
                    return Err(WorkerError::NotRunning);
                };
                agent.stop_task(&id).await.map_err(WorkerError::Agent)?;
                let text = format!("Stopped this in the background: {subject}.");
                self.record(EventKind::note(text));
            }
            Command::DontResume => {
                let Some(pause) = self.summary.pause() else {
                    return Err(WorkerError::NotRunning);
                };
                let stored = self.summary.as_stored();
                let window = String::new();
                self.log(EventKind::Paused {
                    window,
                    until_ms: pause.until_ms,
                    auto_resume: false,
                    tries_again: stored.tries_again,
                    cut_off: stored.cut_off,
                })?;
            }
            Command::StartAnyway => {
                let is_held = self.waiting.is_some() && self.shared.slots.puts_off();
                if is_held && !self.starts_anyway {
                    self.waiting = None;
                    self.starts_anyway = true;
                }
            }
            Command::Renew => self.has_new_tools = self.agent.is_some(),
            Command::SignedIn => {
                if self.summary.sign_in.is_some() {
                    self.tries_again = true;
                    self.resume("You're signed in again.").await;
                }
            }
            Command::Ask {
                question,
                choices,
                pick,
                offer,
            } => {
                if self.summary.question.is_some() && !self.outlived {
                    return Err(WorkerError::AlreadyAsking);
                }
                let id = QuestionId::made_at(now_ms());
                self.log(EventKind::Asked {
                    id,
                    question,
                    choices,
                    pick,
                    blocks: false,
                    offer,
                })?;
            }
            Command::EndSuggestion { id, end } => {
                let open = self
                    .shared
                    .store
                    .with(|store| store.suggestions(self.thread))?;
                if !open.iter().any(|(_, suggestion)| suggestion.id == id) {
                    return Err(WorkerError::NoSuggestion);
                }
                self.log(EventKind::SuggestionOver { id, end })?;
            }
            Command::Ready => {}
            Command::Record(kind) => {
                self.log(kind)?;
            }
            Command::Skills(reply) => {
                let agent = self.agent.as_ref();
                let _ = reply.send(agent.and_then(|(agent, _)| agent.skills()));
            }
            Command::Note(text) => {
                self.local.notes.push(text);
                self.save();
            }
            Command::Context { from, text } => {
                self.local.contexts.insert(from, text);
                self.save();
            }
            Command::Pin(pinned) if pinned != self.summary.pinned => {
                self.log(EventKind::Pinned { pinned })?;
            }
            Command::Pin(_) => {}
            Command::Read(upto) if self.summary.unread.is_some_and(|seq| seq <= upto) => {
                self.log(EventKind::Unread {
                    unread: false,
                    because: None,
                })?;
            }
            Command::Read(_) => {}
            Command::Unread(because) => {
                self.log(EventKind::Unread {
                    unread: true,
                    because,
                })?;
            }
            Command::Archive(why) if self.summary.archived.is_none() => {
                let queued = self.queued()?;
                if self.summary.pause().is_some() {
                    self.items_come_back(true);
                }
                self.hold(queued.as_ref());
                self.stop(TurnEnd::Interrupted).await;
                self.log(EventKind::Archived { why })?;
            }
            Command::Archive(_) => {}
            Command::Restore if self.summary.archived.is_some() => {
                self.unpack().await?;
                self.log(EventKind::Restored)?;
            }
            Command::Restore => {}
            Command::Clean {
                cleanup,
                merged_at,
                on_unsaved,
                done,
            } => self.clean(cleanup, merged_at, on_unsaved, done).await,
            Command::DropFolder => self.drop_folder(),
            Command::Forget => self.forget_folder().await?,
            Command::Delete | Command::Quit | Command::Settle => {
                unreachable!("handled by the loop")
            }
        }
        Ok(())
    }

    async fn stop(&mut self, end: TurnEnd) {
        let was_running = self.summary.as_stored().running;
        if was_running && end == TurnEnd::Interrupted {
            self.means_to_stop(true);
        }
        self.let_go(was_running).await;
        self.forget_what_it_left();
        if self.summary.as_stored().running {
            self.record(EventKind::TurnFinished {
                end,
                usage: Usage::default().into(),
            });
        }
        processes::stop_soon(self.thread).await;
    }

    async fn let_go(&mut self, was_running: bool) {
        if self.agent.is_some() {
            processes::remember_whose_is_what().await;
        }
        if let Some((agent, _)) = self.agent.take()
            && was_running
        {
            let _ = tokio::time::timeout(INTERRUPTS_WITHIN, agent.interrupt()).await;
        }
        self.counted_at_its_start = None;
        self.setup = None;
        self.native = None;
        (self.slot, self.waiting, self.starts_anyway) = (None, None, false);
    }

    fn means_to_stop(&mut self, is_stopping: bool) {
        self.local.is_stopping = is_stopping;
        self.save();
    }

    async fn stop_background(&mut self) {
        self.close_agent().await;
        self.agent = None;
        self.cut_off_background("Stopped this in the background");
    }

    async fn delete(&mut self) -> Result<()> {
        self.stop(TurnEnd::Interrupted).await;
        let (repo, tree) = (self.local.repo.clone(), self.local.worktree.clone());
        meh_telemetry::blocking(move || worktree::discard(&repo, &tree)).await??;
        if let Some(session) = self.local.session.clone() {
            let (launcher, profile) = (self.shared.launcher.clone(), self.summary.profile);
            meh_telemetry::blocking(move || launcher.forget(profile, &session)).await?;
        }
        let delete = |store: &mut Store| store.delete(self.thread, now_ms());
        let told = self.shared.store.with(delete)?;
        self.shared.tell(told);
        let _ = self.shared.updates.send(Update::Gone {
            thread: self.thread,
        });
        Ok(())
    }

    fn save(&mut self) {
        self.is_unsaved = true;
        if self.write_unwritten().is_err() {
            return;
        }
        let (thread, change) = (self.thread, self.with_what_changed(Change::default()));
        let error = match self.at_all_costs(|store| store.commit(thread, now_ms(), &change)) {
            Ok(written) => {
                self.all_is_saved();
                return self.logged(written);
            }
            Err(error) => error,
        };
        if !error.may_pass() {
            self.all_is_saved();
        }
        meh_telemetry::report!(error, "gen_ai.conversation.id" = %self.thread, "couldn't save a thread");
    }

    fn cant_hear_yet(&self) -> bool {
        self.summary.as_stored().running
            || self.summary.pause().is_some()
            || self.summary.sign_in.is_some()
            || self.waiting.is_some()
    }

    async fn deliver(&mut self) {
        self.take_in();
        self.hand_over(false).await;
    }

    async fn hand_over(&mut self, between: bool) {
        if self.is_quitting {
            return;
        }
        let working = self.summary.as_stored().running && self.agent.is_some();
        if self.agent_has_last_words() {
            return;
        }
        let is_held = self.summary.pause().is_some() || self.summary.sign_in.is_some();
        let at_once = |(agent, _): &Running| agent.capabilities().steers_at_once;
        let between = between || self.agent.as_ref().is_some_and(at_once);
        let has_no_room = self.out_of_room || !self.unwritten.is_empty();
        if is_held || has_no_room || (working && !between) {
            return;
        }
        let mut items = self.waiting_items();
        items.retain(|item| item.event.is_some() && !item.is_awaited(&self.summary));
        let has_news = self.local.nudge.is_some()
            || items.iter().any(|item| self.starts(item))
            || (working && !items.is_empty());
        let queued = match self.queued() {
            Ok(None) if !has_news => return,
            Ok(queued) => queued,
            Err(error) => return self.fail(error.to_string()),
        };
        let is_new = |queued: &Queued| queued.last > self.local.held_at;
        if !has_news && !queued.as_ref().is_some_and(is_new) {
            return;
        }
        let from_a_person = queued.as_ref().is_some_and(|queued| queued.from_a_person);
        let nobody_asked = !from_a_person && !self.local.next_turn_is_free;
        if nobody_asked && !working && self.local.wakes >= MOST_WAKES {
            return self.set_aside(queued.as_ref(), &items);
        }
        let is_first_turn = queued.is_some() && self.local.session.is_none();
        if !self.summary.as_stored().running && !(self.account_is_ready() && self.has_slot()) {
            return;
        }
        if let Err(error) = self.unpack().await {
            self.hold(queued.as_ref());
            return self.fail(error.to_string());
        }
        if self.begin_setup() {
            return;
        }
        if working && let Some((agent, _)) = &self.agent {
            let mut content = queued
                .as_ref()
                .map_or_else(Vec::new, |queued| queued.content.clone());
            content.extend(self.local.nudge.as_deref().map(note));
            content.extend(words_of(&items).as_deref().map(note));
            if !agent.capabilities().steer {
                return;
            }
            let ids: Vec<_> = items.into_iter().map(|item| item.id).collect();
            if !self.hand(ids.clone()) {
                return;
            }
            let Some((agent, _)) = &self.agent else {
                return;
            };
            match agent.steer(&content).await {
                Ok(()) => {
                    self.traced.told(&content);
                    let nudge = self.local.nudge.take();
                    self.is_being_told(nudge);
                    self.local.next_turn_is_free = false;
                    self.save();
                    self.handed(queued.as_ref());
                }
                Err(NotSent::Unsure) => {
                    self.is_being_told([]);
                    self.come_back(ids, true);
                }
                Err(_) if !ids.is_empty() => self.come_back(ids, false),
                Err(_) => {}
            }
            return;
        }
        let (starting, along): (Vec<_>, Vec<_>) = items
            .into_iter()
            .partition(|item| queued.is_none() && self.starts(item));
        let ids = starting.iter().chain(&along).map(|item| item.id.clone());
        if !self.hand(ids.collect()) {
            return;
        }
        self.local.wakes += u32::from(nobody_asked && !is_first_turn);
        self.local.next_turn_is_free = false;
        let content = if let Some(queued) = &queued {
            self.is_being_told([]);
            queued.content.clone()
        } else {
            let nudge = self.local.nudge.take();
            self.is_being_told(nudge.clone());
            let news: Vec<_> = nudge.into_iter().chain(words_of(&starting)).collect();
            let news = cut(&news.join("\n\n"), MOST_NOTED);
            vec![Block::text(self.with_a_quiet_end(news))]
        };
        self.save();
        self.start_turn(&content, queued, Along::new(&along)).await;
    }

    fn has_slot(&mut self) -> bool {
        if self.slot.is_some() {
            return true;
        }
        if self.waiting.is_some() {
            return false;
        }
        let (slots, starts_anyway) = (&self.shared.slots, self.starts_anyway);
        self.slot = slots.take(starts_anyway);
        if self.slot.is_some() {
            self.starts_anyway = false;
            return true;
        }
        let place = slots.line_up(self.thread, starts_anyway);
        self.waiting = Some(Box::pin(place.comes()));
        false
    }

    fn queued(&self) -> Result<Option<Queued>> {
        self.shared.store.with(|store| self.queued_in(store))
    }

    fn queued_in(&self, store: &Store) -> Result<Option<Queued>> {
        let mut messages = vec![];
        let mut last = 0;
        let mut people = BTreeSet::new();
        let mut senders = vec![];
        let mut after = self.local.delivered;
        loop {
            let page = store.after(self.thread, after, 500)?;
            let Some(end) = page.last() else { break };
            after = end.seq;
            for event in page {
                match event.kind {
                    EventKind::UserMessage {
                        id,
                        content,
                        queued,
                        device,
                        from,
                    } => {
                        if device.is_some() {
                            people.insert(id);
                        }
                        let sender = from.map(|from| format!("\"{}\"", from.title));
                        senders.extend(sender.filter(|sender| !senders.contains(sender)));
                        messages.push((id, content, queued));
                        last = event.seq;
                    }
                    EventKind::MessageEdited { id, content } => {
                        let edited = messages.iter_mut().find(|(its, ..)| *its == id);
                        if let Some((_, old, _)) = edited {
                            *old = content;
                        }
                    }
                    EventKind::MessageRemoved { id } => messages.retain(|(its, ..)| *its != id),
                    EventKind::MessageMoved { id, before } => {
                        if let Some(from) = messages.iter().position(|(its, ..)| *its == id) {
                            let moved = messages.remove(from);
                            let to = before.and_then(|before| {
                                messages.iter().position(|(its, ..)| *its == before)
                            });
                            messages.insert(to.unwrap_or(messages.len()), moved);
                        }
                    }
                    _ => {}
                }
            }
        }
        if messages.is_empty() {
            return Ok(None);
        }
        let from_a_person = messages.iter().any(|(id, ..)| people.contains(id));
        let shown = messages.iter().filter(|(.., queued)| *queued);
        let waiting = shown.map(|(id, ..)| *id).collect();
        let mut content: Vec<_> = messages.into_iter().flat_map(|(_, c, _)| c).collect();
        store.whole(self.thread, &mut content)?;
        Ok(Some(Queued {
            content,
            waiting,
            last,
            from_a_person,
            senders,
        }))
    }

    fn still_queued(&self, message: MessageId) -> Result<()> {
        let queued = self.queued()?;
        let found = queued.is_some_and(|queued| queued.waiting.contains(&message));
        found.then_some(()).ok_or(WorkerError::Taken)
    }

    fn begin_trace(&mut self, content: &[Block]) {
        let harness = self.shared.launcher.harness(self.summary.profile);
        let choice = &self.summary.choice;
        self.traced.begin(self.thread, harness, choice, content);
        self.shared.trace(self.thread, self.traced.here());
    }

    async fn start_turn(&mut self, content: &[Block], queued: Option<Queued>, along: Along) {
        self.begin_trace(content);
        let span = self.traced.span();
        self.launch_and_send(content, queued, along)
            .instrument(span)
            .await;
    }

    async fn launch_and_send(
        &mut self,
        content: &[Block],
        queued: Option<Queued>,
        mut along: Along,
    ) {
        let queued = queued.as_ref();
        let mut content = content.to_vec();
        let news = queued.and_then(|_| self.local.nudge.take());
        self.local.notes.extend(news.clone());
        along.join(&mut content, queued.is_none());
        let is_outdated = self.agent_is_outdated();
        if is_outdated {
            self.close_agent().await;
        }
        if is_outdated || self.agent_is_gone() {
            self.leave_agent();
        }
        let (mut is_new, mut notes_wait, mut left_out) = (false, false, vec![]);
        let names_threads = loop {
            let was_running = self.agent.is_some();
            let mut so_far = None;
            if !was_running {
                match self.start_agent(&content, queued.is_none()).await {
                    Ok(((agent, _), _)) if !agent.is_signed_in() => return self.start_unheard(),
                    Ok((running, before)) => {
                        (is_new, so_far) = (self.local.session.is_none(), before);
                        self.local.session = Some(running.0.session());
                        self.local.has_no_plans |= is_new;
                        self.counted_at_its_start = Some(self.local.counted.clone());
                        self.agent = Some(running);
                        self.has_new_tools = false;
                        self.save();
                    }
                    Err(error) => {
                        meh_telemetry::report!(
                            error,
                            "gen_ai.conversation.id" = %self.thread,
                            "couldn't start an agent"
                        );
                        self.take_back();
                        self.hold(queued);
                        return self.fail(error);
                    }
                }
            }
            if !notes_wait {
                content = self.with_notes(&content, queued.is_none());
            }
            content.splice(0..0, so_far.as_deref().map(note));
            let choice = self.summary.choice.clone();
            let Some((agent, _)) = &mut self.agent else {
                return;
            };
            let names_threads = agent.capabilities().names_threads;
            let Err(error) = agent.send(&content, &choice).await else {
                break names_threads;
            };
            tracing::warn!(
                "gen_ai.conversation.id" = %self.thread,
                "exception.message" = %error,
                "an agent didn't take a message"
            );
            let mut first = None;
            match error {
                NotSent::Stopped if was_running => {
                    self.leave_agent();
                    continue;
                }
                NotSent::Unsure => return self.agent_was_cut_off(None),
                NotSent::Never(_) if along.leave(&mut content) => {
                    self.come_back(std::mem::take(&mut along.ids), false);
                    continue;
                }
                NotSent::Never(_) if queued.is_some() && self.take_notes_out(&mut content) => {
                    notes_wait = true;
                    continue;
                }
                NotSent::Never(why) if let Some(longest) = take_longest(&mut content) => {
                    left_out.push((longest, why));
                    continue;
                }
                NotSent::Never(_) if queued.is_some() => {
                    self.take_back();
                    let answers = std::mem::take(&mut self.local.answers);
                    first = self.take_note_of(queued);
                    self.local.answers = answers;
                }
                NotSent::Never(_) => self.unsaved_items.push(ItemChange::Refuse),
                NotSent::Stopped | NotSent::Refused(_) => {
                    self.take_back();
                    self.hold(queued);
                }
            }
            if is_new {
                (self.agent, self.local.session) = (None, None);
            }
            self.save_with_the_next_event();
            return self.fail_after(first, error.to_string());
        };
        self.tell_next(news);
        self.handed(queued);
        self.say_what_it_didnt_get(&left_out);
        if !self.local.titled && !names_threads {
            let thread = self.thread;
            let _ = self.shared.updates.send(Update::NeedsTitle { thread });
        }
    }

    fn say_what_it_didnt_get(&mut self, left_out: &[(Block, String)]) {
        for (block, why) in left_out {
            let name = match block {
                Block::Text { text } => gist::line(text),
                Block::Resource { uri, .. } => Some(uri.clone()),
                _ => None,
            };
            let name = name.unwrap_or_default();
            let text = format!("The agent didn't get \"{name}\". {}", sentence(why));
            self.record(EventKind::note(text));
        }
    }

    fn suggest(&mut self, title: String) -> Result<()> {
        if !self.local.titled {
            self.local.titled = true;
            self.save();
            if title != self.summary.title {
                self.log(EventKind::Renamed { title })?;
            }
        }
        Ok(())
    }

    fn how_to_launch(&self) -> Launch {
        let title = self.summary.title.clone();
        Launch {
            thread: self.thread,
            title: self.local.titled.then_some(title),
            profile: self.summary.profile,
            folder: self.local.worktree.path.clone(),
            resume: self.local.session.clone(),
            counted: self.local.counted.clone(),
            has_no_plans: self.local.has_no_plans,
            choice: self.summary.choice.clone(),
            port: self.local.port,
        }
    }

    fn start_unheard(&mut self) {
        self.tries_again = false;
        self.take_back();
        self.record(EventKind::TurnStarted);
        self.signed_out();
        self.record(EventKind::TurnFinished {
            end: TurnEnd::Interrupted,
            usage: Usage::default().into(),
        });
    }

    fn with_notes(&mut self, content: &[Block], first: bool) -> Vec<Block> {
        let mut content = content.to_vec();
        let mut notes = std::mem::take(&mut self.local.notes);
        notes.extend(std::mem::take(&mut self.local.contexts).into_values());
        if !notes.is_empty() {
            let most = most_of_each(&notes, MOST_NOTED);
            let notes: Vec<_> = notes.iter().map(|note| cut(note, most)).collect();
            let all = note(&notes.join("\n\n"));
            content.insert(if first { 0 } else { content.len() }, all);
            self.is_being_told(notes);
            self.save();
        }
        content
    }

    fn take_notes_out(&mut self, content: &mut Vec<Block>) -> bool {
        let Some(unheard) = &mut self.local.unheard else {
            return false;
        };
        let notes = std::mem::take(&mut unheard.notes);
        let all = notes.join("\n\n");
        content.retain(|block| !noted(block).is_some_and(|text| all.contains(text)));
        let has_some = !notes.is_empty();
        self.local.notes.splice(0..0, notes);
        self.save();
        has_some
    }

    fn tell_next(&mut self, news: Option<String>) {
        let Some(news) = news else { return };
        let notes = &mut self.local.notes;
        if let Some(at) = notes.iter().rposition(|note| *note == news) {
            notes.remove(at);
            self.nudge(news);
            self.save();
        }
    }

    fn hold(&mut self, queued: Option<&Queued>) {
        self.local.notes.extend(self.local.nudge.take());
        if let Some(queued) = queued {
            self.local.held_at = queued.last;
        }
        self.hold_items();
        self.save_with_the_next_event();
    }

    fn handed(&mut self, queued: Option<&Queued>) {
        match self.take_note_of(queued) {
            Some(delivered) => self.record(delivered),
            None => self.save(),
        }
    }

    fn take_note_of(&mut self, queued: Option<&Queued>) -> Option<EventKind> {
        if queued.is_none() && self.local.answers.is_empty() {
            return None;
        }
        let answers = if self.local.nudge.is_none() {
            std::mem::take(&mut self.local.answers)
        } else {
            vec![]
        };
        let messages = queued.map_or_else(Vec::new, |queued| queued.waiting.clone());
        if let Some(queued) = queued {
            self.local.delivered = queued.last;
        }
        self.save_with_the_next_event();
        let has_any = !messages.is_empty() || !answers.is_empty();
        has_any.then_some(EventKind::Delivered { messages, answers })
    }

    fn wake(&mut self, why: String, note: &str) {
        if self.summary.archived.is_some() {
            self.local.notes.push(why);
        } else if self.summary.as_stored().running || self.local.wakes < MOST_WAKES {
            self.nudge(why);
        } else {
            self.local.notes.push(why);
            self.save_with_the_next_event();
            return self.wait_for_you(None, note);
        }
        self.save();
    }

    fn set_aside(&mut self, queued: Option<&Queued>, items: &[Item]) {
        let said = queued.into_iter().flat_map(|queued| texts(&queued.content));
        self.local.notes.extend(said);
        self.local.notes.extend(self.local.nudge.take());
        self.hold_items();
        self.save_with_the_next_event();
        let delivered = self.take_note_of(queued);
        let senders = queued.map_or(&[][..], |queued| &queued.senders);
        let wrote = wrote(senders);
        let news = items.iter().filter_map(Item::note).chain([wrote.as_str()]);
        let news = news.collect::<Vec<_>>().join(" ");
        self.wait_for_you(delivered, &news);
    }

    fn had_nothing_for_you(&self) -> bool {
        let nothing = self.shared.had_nothing_for_you(self.thread);
        nothing.unwrap_or(false)
    }

    fn wait_for_you(&mut self, first: Option<EventKind>, news: &str) {
        let [unread, note] = now_waits_for_you(news);
        self.record_all(first.into_iter().chain([unread, note]).collect());
        self.alert_that_it_waits(news);
    }

    fn alert_that_it_waits(&self, news: &str) {
        let text = why_it_waits(news);
        let thread = self.thread;
        let _ = self
            .shared
            .updates
            .send(Update::WaitsForYou { thread, text });
    }

    fn fail(&mut self, error: String) {
        self.fail_after(None, error);
    }

    fn fail_after(&mut self, first: Option<EventKind>, error: String) {
        let end = TurnEnd::Failed {
            error: sentence(&error),
        };
        let usage = Usage::default();
        let failed = EventKind::TurnFinished {
            end,
            usage: usage.into(),
        };
        self.record_all(first.into_iter().chain([failed]).collect());
    }

    pub(super) fn cut_off_background(&mut self, why: &str) {
        let tasks = self.summary.background.iter();
        let what: Vec<_> = tasks.map(|task| task.subject.clone()).collect();
        self.forget_what_it_left();
        if !what.is_empty() {
            let text = format!("{why}: {}.", words::all(&what));
            self.record(EventKind::note(text));
        }
    }

    pub(super) fn record(&mut self, kind: EventKind) {
        self.record_all(vec![kind]);
    }

    fn record_all(&mut self, kinds: Vec<EventKind>) {
        let at_ms = now_ms();
        let change = self.with_what_changed(self.change(kinds));
        self.all_is_saved();
        self.unwritten.push_back((at_ms, change));
        if let Err(error) = self.write_unwritten() {
            self.out_of_room |= matches!(error, StoreError::Full);
            self.couldnt_log(&error);
        }
    }

    fn couldnt_log(&self, error: &StoreError) {
        meh_telemetry::report!(error, "gen_ai.conversation.id" = %self.thread, "couldn't log an event");
    }

    async fn catch_up(&mut self) {
        while let Some(output) = self
            .agent
            .as_mut()
            .and_then(|(_, outputs)| outputs.try_recv().ok())
        {
            self.output(Some(output)).await;
        }
    }

    async fn output(&mut self, output: Option<Output>) {
        match output {
            Some(Output::Event(kind)) => {
                let ended = matches!(kind, EventKind::TurnFinished { .. });
                let went_well = matches!(
                    &kind,
                    EventKind::TurnFinished {
                        end: TurnEnd::Finished,
                        ..
                    }
                );
                let done = matches!(&kind, EventKind::Step(step)
                    if step.status != StepStatus::Running && step.helper.is_none());
                if let EventKind::Asked { id, .. } = &kind {
                    self.native = Some(*id);
                }
                if shows_it_heard(&kind) {
                    self.has_heard();
                }
                let had_unread = self.summary.unread.is_some();
                let has_started = kind == EventKind::TurnStarted;
                let used = match &kind {
                    EventKind::TurnFinished { usage, .. } => Some(usage.clone()),
                    _ => None,
                };
                if went_well {
                    self.finish_plan();
                }
                self.record(kind);
                if let Some(used) = used {
                    self.local.counted.add(&used);
                    self.save();
                }
                if has_started {
                    self.say_it_started_over();
                }
                if went_well && !had_unread && self.had_nothing_for_you() {
                    self.record(EventKind::Unread {
                        unread: false,
                        because: None,
                    });
                }
                if done {
                    self.hand_over(true).await;
                }
                if ended {
                    self.native = None;
                    self.outlived = self.summary.question.is_some();
                    if std::mem::take(&mut self.tries_again) && went_well {
                        self.sign_in_works(true);
                    }
                    if self.summary.sign_in.is_some() {
                        self.agent = None;
                        self.forget_what_it_left();
                    }
                    self.deliver().await;
                }
            }
            Some(Output::Live(live)) => {
                let _ = self.shared.updates.send(Update::Live {
                    thread: self.thread,
                    live,
                });
            }
            Some(Output::Quota(readings)) => {
                let profile = self.summary.profile;
                let _ = self
                    .shared
                    .updates
                    .send(Update::Quota { profile, readings });
            }
            Some(Output::Session(session)) => {
                self.local.leave_session();
                self.local.session = Some(session);
                self.counted_at_its_start = Some(self.local.counted.clone());
                self.save();
            }
            Some(Output::HasNoPlans(has_none)) => {
                self.local.has_no_plans = has_none;
                self.save();
            }
            Some(Output::Title(title)) => {
                if let Err(error) = self.suggest(title) {
                    meh_telemetry::report!(error, "gen_ai.conversation.id" = %self.thread, "couldn't name a thread");
                }
            }
            Some(Output::SignedOut) => self.signed_out(),
            Some(Output::CutOff(error)) => self.agent_died(Some(error)).await,
            None => self.agent_died(None).await,
        }
    }

    fn finish_plan(&mut self) {
        let goes_on = self.summary.question.is_some()
            || !self.summary.waits.is_empty()
            || !self.summary.wake_ups.is_empty()
            || !self.summary.background.is_empty();
        if goes_on {
            return;
        }
        if let Ok(Some(items)) = self.shared.plan_of_this_turn(self.thread)
            && let Some(items) = plans::with_the_last_step_done(items)
        {
            self.record(EventKind::Plan { items });
        }
    }

    fn is_behind(&self) -> bool {
        !self.unwritten.is_empty() || self.is_unsaved || self.has_missed_news || self.may_owe_news
    }

    fn when_to_write_again(&mut self) -> Option<Instant> {
        let from_now = || Instant::now() + WRITE_AGAIN;
        let at = self.writes_at.unwrap_or_else(from_now);
        self.writes_at = self.is_behind().then_some(at);
        self.writes_at
    }

    fn resume_in(&self) -> Option<Duration> {
        let pause = self.summary.pause().filter(|pause| pause.goes_on)?;
        let may_resume = !self.is_behind() && self.account_is_ready();
        may_resume.then(|| Duration::from_millis(pause.until_ms.saturating_sub(now_ms())))
    }

    fn why_now(&self) -> &'static str {
        if self.summary.as_stored().tries_again {
            return "Your usage limit may have reset.";
        }
        "Your usage limit has reset."
    }

    fn signed_out(&mut self) {
        let profile = self.summary.profile;
        let name = self.shared.name.lock().unwrap().clone();
        let text = self.shared.launcher.sign_in_words(profile, &name);
        let told = !self.shared.signed_out.lock().unwrap().insert(profile);
        self.record(EventKind::SignInNeeded { text, told });
        self.sign_in_works(false);
    }

    fn sign_in_works(&self, works: bool) {
        let profile = self.summary.profile;
        let update = Update::SignIn { profile, works };
        let _ = self.shared.updates.send(update);
    }

    async fn resume(&mut self, why: &str) {
        self.local.next_turn_is_free = true;
        let was_cut_off = self.pick_up();
        let has_news = self.local.nudge.is_some()
            || self.waiting_items().iter().any(|item| self.starts(item))
            || !matches!(self.queued(), Ok(None));
        if !was_cut_off && !has_news {
            self.nudge(format!("{why} Carry on where you left off."));
        }
        self.save();
        self.record(EventKind::Resumed);
        self.deliver().await;
    }

    fn with_a_quiet_end(&self, news: String) -> String {
        if self.local.wakes == 0 || self.summary.parent.is_some() {
            return news;
        }
        format!("{news}\n\n{NOBODY_ASKED}")
    }

    fn nudge(&mut self, text: String) {
        let before = self.local.nudge.take();
        let all: Vec<_> = before.into_iter().chain([text]).collect();
        self.local.nudge = Some(all.join("\n\n"));
    }
}

fn wrote(senders: &[String]) -> String {
    if senders.is_empty() {
        return String::new();
    }
    format!("{} wrote to it.", words::all(senders))
}

pub(super) fn waits_for_you() -> String {
    format!("It had {MOST_WAKES} turns without you, so now it waits for you.")
}

fn why_it_waits(news: &str) -> String {
    format!("{news} {}", waits_for_you()).trim().to_owned()
}

fn now_waits_for_you(news: &str) -> [EventKind; 2] {
    let unread = EventKind::Unread {
        unread: true,
        because: Some(why_it_waits(news)),
    };
    let note = EventKind::Note {
        text: waits_for_you(),
        waits_for_you: true,
    };
    [unread, note]
}

pub(super) const MOST_NOTED: usize = 200_000;

fn most_of_each(notes: &[String], mut room: usize) -> usize {
    let mut lengths: Vec<_> = notes.iter().map(|note| note.chars().count()).collect();
    lengths.sort_unstable();
    for (at, length) in lengths.iter().enumerate() {
        let share = room / (lengths.len() - at);
        if *length > share {
            return share;
        }
        room -= length;
    }
    MOST_NOTED
}

fn cut(text: &str, room: usize) -> String {
    match text.char_indices().nth(room) {
        Some((end, _)) => format!("{}… (The rest was too long.)", &text[..end]),
        None => text.to_owned(),
    }
}

fn take_longest(content: &mut Vec<Block>) -> Option<Block> {
    let length = |block: &Block| match block {
        _ if noted(block).is_some() => 0,
        Block::Text { text }
        | Block::Resource {
            data: Data::Text(text),
            ..
        } => text.len(),
        _ => 0,
    };
    let said = content.iter().filter(|block| length(block) > 0).count();
    let longest = (0..content.len()).max_by_key(|at| length(&content[*at]))?;
    (said > 1).then(|| content.remove(longest))
}

async fn next_output(
    agent: &mut Option<(Box<dyn Agent>, mpsc::UnboundedReceiver<Output>)>,
) -> Option<Output> {
    match agent {
        Some((_, outputs)) => outputs.recv().await,
        None => std::future::pending().await,
    }
}

async fn turn_came(waiting: &mut Option<WaitingForSlot>) -> Slot {
    match waiting {
        Some(waiting) => waiting.await,
        None => std::future::pending().await,
    }
}

async fn comes(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

async fn sleep(duration: Option<Duration>) {
    tokio::time::sleep(duration.unwrap_or_default()).await;
}
