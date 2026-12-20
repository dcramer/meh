pub(super) mod asking;
pub(super) mod cut_off;
mod deciding;
pub(super) mod folder;
pub(super) mod handing;
pub(super) mod inbox;
pub(super) mod process;
mod resting;
mod signing_in;
pub(super) mod starting_over;
mod stopping;
mod words;
mod writing;

use super::{Ask, Command, Result, Shared, Update, WorkerError, plans, slots::Slot};
use crate::{
    now_ms,
    panics::{Panics, panicked},
    runner::{DurableOutput, EphemeralOutput, SessionOutput},
    store::{
        Change, Local, Store, StoreError,
        inbox::{self as items, Body, GoesOn, Id, ItemChange, Known, NewItem},
    },
    traced::Traced,
    worktree,
};
use asking::{Asking, its_answer};
use folder::{Cleaning, SettingUp, Unpacking, finished};
use meh_proto::{
    content::Block,
    event::{CutOff, EventKind, Offer, Sender, StepStatus, TurnEnd},
    id::{DeviceId, MessageId, QuestionId, ThreadId},
    thread::Summary,
};
use meh_thread::{Arrival, Fact, State, What, arrives, look_again_at};
use process::{Next, Process};
use std::{
    collections::VecDeque,
    future::Future,
    pin::Pin,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::Instant,
};
use writing::{Unsaved, stopped};

const CLOSES_WITHIN: Duration = Duration::from_secs(10);
pub(super) const WRITE_AGAIN: Duration = Duration::from_secs(5);

impl Shared {
    fn trace(&self, thread: ThreadId, traceparent: Option<String>) {
        let mut traces = self.traces.lock().unwrap();
        match traceparent {
            Some(traceparent) => traces.insert(thread, traceparent),
            None => traces.remove(&thread),
        };
    }

    pub(super) fn actor(self: &Arc<Self>, thread: ThreadId) -> Result<Actor> {
        let (summary, local, handed) = self.store.with(|store| {
            let handed = store.handed(thread)?;
            Ok::<_, StoreError>((store.summary(thread)?, store.local(thread)?, handed))
        })?;
        let summary = summary.ok_or(StoreError::NoThread)?;
        Ok(Actor {
            outlived: summary.question.is_some() && !summary.as_stored().running,
            shared: self.clone(),
            thread,
            summary,
            local,
            process: Process::default(),
            native: None,
            setup: None,
            unpacking: None,
            restores: vec![],
            cleaning: None,
            slot: None,
            waiting: None,
            starts_anyway: false,
            traced: Traced::default(),
            tries_again: false,
            tried_sign_in: 0,
            unsaved: None,
            looks: None,
            handed,
            asking: None,
            should_have_read_it_at: None,
            has_missed_news: false,
            has_to_save_first: false,
            facts: VecDeque::new(),
            out_of_room: false,
            is_quitting: false,
            settling: vec![],
            rests_at: None,
            writes_at: None,
        })
    }

    async fn after_a_panic(self: &Arc<Self>, thread: ThreadId, goes_on: bool) -> Result<Actor> {
        let _ = self.runtime.stop_processes(&[thread], None).await;
        self.trace(thread, None);
        let mut actor = self.actor(thread)?;
        if goes_on {
            actor.was_cut_off(CutOff::Meh, None);
        } else {
            actor.give_up(
                actor.next_local(),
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
    process: Process,
    native: Option<QuestionId>,
    outlived: bool,
    setup: Option<SettingUp>,
    unpacking: Option<Unpacking>,
    restores: Vec<oneshot::Sender<Result<()>>>,
    cleaning: Option<Cleaning>,
    slot: Option<Slot>,
    waiting: Option<WaitingForSlot>,
    starts_anyway: bool,
    traced: Traced,
    tries_again: bool,
    tried_sign_in: u64,
    unsaved: Option<Unsaved>,
    looks: Option<bool>,
    handed: Vec<String>,
    asking: Option<Asking>,
    should_have_read_it_at: Option<Instant>,
    has_missed_news: bool,
    has_to_save_first: bool,
    facts: VecDeque<Fact>,
    out_of_room: bool,
    is_quitting: bool,
    settling: Vec<oneshot::Sender<Result<()>>>,
    rests_at: Option<Instant>,
    writes_at: Option<Instant>,
}

impl Actor {
    async fn run(mut self, commands: &mut mpsc::UnboundedReceiver<Ask>) {
        self.look_soon(false);
        self.end_step().await;
        self.tell_what_it_owes();
        loop {
            let rests_at = self.when_to_rest();
            let writes_at = self.when_to_write_again();
            let should_have_read_it_at = self.when_it_should_have_read_it();
            if commands.is_empty() && !self.has_more_to_do() {
                for reply in self.settling.drain(..) {
                    let _ = reply.send(Ok(()));
                }
            }
            let resume = self.resume_in();
            let a_wait_ends = self.a_wait_ends_in();
            let is_behind = self.unsaved.is_some();
            tokio::select! {
                command = commands.recv() => {
                    let Some((command, reply)) = command else { return };
                    if matches!(command, Command::Settle) {
                        self.settling.push(reply);
                        continue;
                    }
                    if matches!(command, Command::Send { .. } | Command::Restore(_) | Command::Delete | Command::Quit) {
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
                    self.look_soon(matches!(command, Command::ToolDone));
                    let result = self.command(command).await;
                    let _ = reply.send(result);
                }
                next = self.process.next(), if !is_behind => match next {
                    Next::Started(start) => self.has_started(start),
                    Next::Said(output) => {
                        self.rests_at = None;
                        self.output(output);
                    }
                },
                () = comes(rests_at) => self.rest().await,
                () = comes(should_have_read_it_at) => self.leave_what_reads_nothing(),
                answer = its_answer(&mut self.asking) => self.answered(&answer),
                () = sleep(resume), if resume.is_some() => self.resume(self.why_now()),
                () = sleep(a_wait_ends), if a_wait_ends.is_some() => self.look_soon(false),
                () = comes(writes_at) => {
                    self.writes_at = None;
                    if self.write_unsaved().is_ok() {
                        self.look_soon(false);
                    }
                }
                result = finished(self.setup.as_mut()) => {
                    self.set_up(result);
                    self.look_soon(false);
                }
                result = finished(self.unpacking.as_mut()) => {
                    self.unpacked(result);
                    self.look_soon(false);
                }
                result = finished(self.cleaning.as_mut().map(|it| &mut it.running)) => self.cleaned_up(result).await,
                slot = turn_came(&mut self.waiting) => {
                    (self.slot, self.waiting, self.starts_anyway) = (Some(slot), None, false);
                    self.look_soon(false);
                }
            }
            self.end_step().await;
        }
    }

    pub(super) fn asked_by(mut self, traceparent: Option<String>) -> Self {
        self.traced.asked_by(traceparent);
        self
    }

    fn look_soon(&mut self, between: bool) {
        self.looks = Some(self.looks.unwrap_or_default() | between);
    }

    async fn end_step(&mut self) {
        loop {
            while let Some(between) = self.looks.take() {
                self.take_in();
                self.do_whats_next(between).await;
            }
            self.stop_if_full().await;
            if self.looks.is_none() {
                break;
            }
        }
        self.shared.steps_done.fetch_add(1, Ordering::SeqCst);
    }

    fn has_more_to_do(&self) -> bool {
        let has_output = self.process.has_said_more() || self.process.has_exited();
        let may_start = self.waiting.is_some() && self.shared.slots.has_come_to(self.thread);
        let is_now = |left: Option<Duration>| left.is_some_and(|left| left.is_zero());
        let comes_now = is_now(self.resume_in()) || is_now(self.a_wait_ends_in());
        let is_due = |at: Option<Instant>| at.is_some_and(|at| at <= Instant::now());
        let times = [self.rests_at, self.writes_at, self.should_have_read_it_at];
        let has_time_come = comes_now || times.into_iter().any(is_due);
        let may_read = has_output && self.unsaved.is_none();
        let runs_beside = self.setup.is_some()
            || self.unpacking.is_some()
            || self.cleaning.is_some()
            || self.asking.is_some()
            || self.process.is_starting();
        may_read || may_start || has_time_come || runs_beside
    }

    async fn command(&mut self, command: Command) -> Result<()> {
        let command = match command {
            Command::Know(fact) => {
                self.keeps_in_mind(fact);
                return self.show_whats_new();
            }
            command => command,
        };
        let written = self.write_unsaved();
        if let Command::Send { id, .. } = &command
            && self.knows(*id)?
        {
            return Ok(());
        }
        match command {
            Command::Interrupt(why) => return self.interrupt(why).await,
            Command::ToolDone | Command::Ready => return Ok(()),
            _ => written?,
        }
        match command {
            Command::Send {
                id,
                content,
                device,
                from,
                seen,
                traceparent,
            } => {
                if content.is_empty() {
                    return Err(WorkerError::Empty);
                }
                self.is_in_time(device, seen)?;
                self.hear(id, content, device, from, traceparent)?;
            }
            Command::Edit { message, content } => self.reword(message, content)?,
            Command::Remove(id) => self.take_back(id)?,
            Command::Move { message, before } if before != Some(message) => {
                let id = message;
                self.log(EventKind::MessageMoved { id, before })?;
            }
            Command::Move { .. } => {}
            Command::Answer {
                question,
                answer,
                device,
            } => self.hear_the_answer(question, answer, device).await?,
            Command::Choose(choice) if choice != self.summary.choice => {
                self.log(EventKind::ModelChanged { choice })?;
            }
            Command::Choose(_) => {}
            Command::Rename(title) => {
                let title = title.trim().to_owned();
                if title.is_empty() {
                    return Err(WorkerError::Empty);
                }
                let mut local = self.next_local();
                local.titled = true;
                self.commit(Change {
                    events: vec![EventKind::Renamed { title }],
                    local: Some(local),
                    ..Change::default()
                })?;
            }
            Command::Suggest(title) => {
                let named = self.named(title);
                self.commit(named)?;
            }
            Command::Tell { events, item } => self.tell(events, item)?,
            Command::Wait(wait) => self.wait_for(wait).await?,
            Command::CancelWait(id) => self.cancel_wait(id)?,
            Command::StopTask(id) => {
                let found = self.summary.background.iter().find(|task| task.id == id);
                let subject = found.map(|task| task.subject.clone());
                let (Some(subject), Some(session)) = (subject, self.process.session()) else {
                    return Err(WorkerError::NotRunning);
                };
                session.stop_task(&id).await.map_err(WorkerError::Agent)?;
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
            Command::Renew => self.process.gets_new_tools(),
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
                let store = &self.shared.store;
                let open = store.with(|store| store.suggestions(self.thread))?;
                if !open.iter().any(|(_, suggestion)| suggestion.id == id) {
                    return Err(WorkerError::NoSuggestion);
                }
                self.log(EventKind::SuggestionOver { id, end })?;
            }
            Command::Record(kind) => self.log(kind)?,
            Command::Skills(reply) => {
                let session = self.process.session();
                let _ = reply.send(session.and_then(|session| session.skills()));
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
            Command::Archive(why) => self.archive(why).await?,
            Command::Restore(done) => self.restore(done),
            Command::Clean {
                cleanup,
                merged_at,
                on_unsaved,
                done,
            } => self.clean(cleanup, merged_at, on_unsaved, done).await,
            Command::DropFolder => self.drop_folder(),
            Command::Forget { now_ms } => self.forget_folder(now_ms).await?,
            Command::LetGo(done) => {
                let _ = done.send(self.let_go_of_some().await?);
            }
            Command::Know(_) | Command::Interrupt(_) | Command::ToolDone | Command::Ready => {}
            Command::Delete | Command::Quit | Command::Settle => {
                unreachable!("handled by the loop")
            }
        }
        Ok(())
    }

    fn knows(&self, id: Option<MessageId>) -> Result<bool> {
        let store = &self.shared.store;
        Ok(store.with(|store| store.knows(self.thread, id))?)
    }

    fn is_in_time(&self, writer: Option<DeviceId>, seen: Option<u64>) -> Result<()> {
        let Some((writer, seen)) = writer.zip(seen) else {
            return Ok(());
        };
        let (store, open) = (&self.shared.store, self.summary.question);
        let why = store.with(|store| store.too_late(self.thread, seen, writer, open))?;
        why.map_or(Ok(()), |why| Err(WorkerError::TooLate(why)))
    }

    fn reword(&mut self, id: MessageId, content: Vec<Block>) -> Result<()> {
        if content.is_empty() {
            return Err(WorkerError::Empty);
        }
        if !self.knows(Some(id))? {
            return Err(WorkerError::NoMessage);
        }
        let store = &self.shared.store;
        if store.with(|store| store.says(self.thread, id, &content))? {
            return Ok(());
        }
        self.log(EventKind::MessageEdited { id, content })
    }

    fn take_back(&mut self, id: MessageId) -> Result<()> {
        let store = &self.shared.store;
        match store.with(|store| store.message(self.thread, id))? {
            Known::TakenBack => Ok(()),
            Known::Came => self.log(EventKind::MessageRemoved { id }),
            Known::Never => self.commit(Change {
                items: vec![ItemChange::TakeBack(id)],
                ..Change::default()
            }),
        }
    }

    fn hear(
        &mut self,
        id: Option<MessageId>,
        content: Vec<Block>,
        device: Option<DeviceId>,
        from: Option<Sender>,
        traceparent: Option<String>,
    ) -> Result<()> {
        let from_a_person = device.is_some();
        let needs_sign_in = self.summary.sign_in.is_some();
        let resumes = from_a_person && (needs_sign_in || self.summary.goes_on_when_told());
        let mut local = self.next_local();
        if from_a_person {
            local.wakes = 0;
            local.new_task_is_settled = false;
        }
        local.hold.hears(from_a_person);
        let said = EventKind::UserMessage {
            id: id.unwrap_or_else(|| MessageId::made_at(now_ms())),
            content,
            device,
            queued: self.is_queued(What::Message { from_a_person }, resumes, &mut local),
            from,
        };
        let events = resumes.then_some(EventKind::Resumed).into_iter();
        let change = Change {
            events: events.chain([said]).collect(),
            local: Some(local),
            ..Change::default()
        };
        self.commit(change)?;
        self.traced.asked_by(traceparent);
        self.tries_again |= resumes && needs_sign_in;
        Ok(())
    }

    async fn hear_the_answer(
        &mut self,
        question: QuestionId,
        answer: String,
        device: DeviceId,
    ) -> Result<()> {
        if self.summary.question != Some(question) {
            return Err(WorkerError::NoQuestion);
        }
        let is_native =
            self.native == Some(question) && !self.outlived && self.process.is_running();
        let (asked, offer) = self.shared.asked(self.thread)?;
        let runs_elsewhere = offer.is_some() && answer == Offer::NEW_THREAD;
        let mut local = self.next_local();
        if !runs_elsewhere {
            local.hold.hears(true);
        }
        if !runs_elsewhere && !is_native {
            local.wakes = 0;
            local.new_task_is_settled |= offer.is_some();
        }
        let waits_its_turn = !is_native && !runs_elsewhere;
        let queued = waits_its_turn && self.is_queued(What::Answer, false, &mut local);
        let id = items::answer(question);
        let mut change = Change {
            events: vec![EventKind::Answered {
                id: question,
                answer: answer.clone(),
                device,
                queued,
            }],
            items: vec![ItemChange::Put {
                item: NewItem {
                    id: Id::Is(id.clone()),
                    body: Body::Answer {
                        question,
                        asked,
                        offer,
                        answer: answer.clone(),
                        queued,
                    },
                    starts: !runs_elsewhere,
                },
                shown_by: Some(0),
            }],
            local: Some(local),
            ..Change::default()
        };
        let ids = vec![id];
        if is_native {
            change.items.push(ItemChange::Hand {
                ids: ids.clone(),
                handover: question.to_string(),
            });
        }
        self.commit(change)?;
        let Some(session) = self.process.session().filter(|_| is_native) else {
            return Ok(());
        };
        let answered = session.answer(question, &answer).await;
        self.native = None;
        if let Err(error) = answered {
            tracing::warn!(
                "gen_ai.conversation.id" = %self.thread,
                "exception.message" = %error,
                "an agent didn't take an answer"
            );
            self.happened(Change {
                items: vec![ItemChange::TheseComeBack {
                    ids,
                    is_doubtful: false,
                }],
                ..Change::default()
            });
        }
        Ok(())
    }

    fn is_queued(&self, what: What, resumes: bool, local: &mut Local) -> bool {
        let mut thread = self.known(&self.waiting(), local, false);
        if resumes {
            thread.state = State::Resting;
        }
        let arrival = arrives(thread, what);
        if let Arrival::Waits(why) = arrival {
            local.hold.set(why);
        }
        arrival != Arrival::Starts
    }

    pub(super) fn has_ended(&self) -> bool {
        self.unsaved.as_ref().is_some_and(Unsaved::ends_the_turn)
    }

    fn is_running(&self) -> bool {
        self.summary.as_stored().running && !self.has_ended()
    }

    async fn delete(&mut self) -> Result<()> {
        self.finish_unpacking().await;
        self.halt().await;
        let mut ends = self.what_it_leaves(None);
        ends.events
            .extend(self.summary.as_stored().running.then(stopped));
        self.happened(ends);
        let (repo, tree) = (self.local.repo.clone(), self.local.worktree.clone());
        meh_telemetry::blocking(move || worktree::discard(&repo, &tree)).await??;
        if let Some(session) = self.local.session.clone() {
            let (catalog, profile) = (self.shared.catalog.clone(), self.summary.profile);
            meh_telemetry::blocking(move || catalog.forget(profile, &session)).await?;
        }
        let delete = |store: &mut Store| store.delete(self.thread, now_ms());
        let told = self.shared.store.with(delete)?;
        self.shared.tell(told);
        let _ = self.shared.updates.send(Update::Gone {
            thread: self.thread,
        });
        Ok(())
    }

    fn named(&self, title: String) -> Change {
        if self.local.titled {
            return Change::default();
        }
        let mut local = self.next_local();
        local.titled = true;
        let is_new = title != self.summary.title;
        let renamed = is_new.then_some(EventKind::Renamed { title });
        Change {
            events: renamed.into_iter().collect(),
            local: Some(local),
            ..Change::default()
        }
    }

    pub(super) fn what_is_open(&self) -> Option<String> {
        self.summary.question?;
        let (asked, _) = self.shared.asked(self.thread).unwrap_or_default();
        Some(format!(
            "Your question \"{asked}\" is still open. The answer comes as a message, so don't ask \
             it again."
        ))
    }

    async fn catch_up(&mut self) {
        while self.unsaved.is_none()
            && let Some(output) = self.process.already_said()
        {
            self.output(Some(output));
        }
    }

    fn output(&mut self, output: Option<SessionOutput>) {
        match output {
            Some(SessionOutput::Durable(output)) => match output {
                DurableOutput::Event(kind) => self.agent_did(kind),
                DurableOutput::Session(session) => {
                    let mut local = self.next_local();
                    local.leave_session();
                    local.session = Some(session.clone());
                    self.process.set_session_id(session);
                    self.process.counts_from(local.counted.clone());
                    self.keep(local);
                }
                DurableOutput::HasNoPlans(has_none) => {
                    let mut local = self.next_local();
                    local.has_no_plans = has_none;
                    self.keep(local);
                }
                DurableOutput::Title(title) => {
                    let named = self.named(title);
                    self.happened(named);
                }
                DurableOutput::SignedOut => {
                    let signed_out = self.signed_out();
                    self.record(signed_out);
                }
                DurableOutput::Heard { handover, is_saved } => self.heard(handover, is_saved),
                DurableOutput::Dropped(handover) => self.dropped(handover),
                DurableOutput::Ended { error } => self.agent_died(error),
            },
            Some(SessionOutput::Ephemeral(output)) => match output {
                EphemeralOutput::Live(live) => {
                    let _ = self.shared.updates.send(Update::Live {
                        thread: self.thread,
                        live,
                    });
                }
                EphemeralOutput::Quota(readings) => {
                    let profile = self.summary.profile;
                    let _ = self
                        .shared
                        .updates
                        .send(Update::Quota { profile, readings });
                }
                EphemeralOutput::Capabilities(capabilities) => {
                    self.process.set_capabilities(capabilities);
                }
                EphemeralOutput::ToolDone => {
                    self.shared.tool_done_counted(self.thread);
                    self.look_soon(true);
                }
            },
            None => self.agent_died(None),
        }
    }

    fn agent_died(&mut self, error: Option<String>) {
        if self.process.fresh().is_some() {
            return self.died_before_it_was_told(error);
        }
        self.agent_was_cut_off(error);
        self.look_soon(false);
    }

    fn agent_did(&mut self, kind: EventKind) {
        let mut local = self.next_local();
        let mut change = Change::default();
        let begins_or_ends = matches!(
            kind,
            EventKind::TurnStarted
                | EventKind::TurnFinished { .. }
                | EventKind::Paused { .. }
                | EventKind::SignInNeeded { .. }
        );
        if begins_or_ends {
            self.look_soon(false);
        }
        if matches!(
            kind,
            EventKind::Paused { .. } | EventKind::SignInNeeded { .. }
        ) {
            local.hold.next_turn_is_free = self.is_running() && !local.hold.is_stopping();
        }
        match &kind {
            EventKind::TurnStarted if local.starts_over => {
                local.starts_over = false;
                change.events = vec![kind, self.why_it_started_over()];
            }
            EventKind::Compacted => {
                change.and(self.is_sure(&mut local));
                change.events.push(kind);
            }
            EventKind::TurnFinished { end, usage } => {
                change.and(self.is_sure(&mut local));
                change.and(self.leaves_a_session_that_heard_nothing(&mut local));
                local.counted.add(usage);
                let went_well = *end == TurnEnd::Finished;
                let had_nothing = went_well
                    && self.summary.unread.is_none()
                    && self
                        .shared
                        .had_nothing_for_you(self.thread)
                        .unwrap_or(false);
                change
                    .events
                    .extend(self.finished_plan().filter(|_| went_well));
                change.events.push(kind);
                if had_nothing {
                    change.events.push(EventKind::Unread {
                        unread: false,
                        because: None,
                    });
                }
                if self.summary.sign_in.is_some() {
                    change.and(self.what_it_leaves(None));
                    self.process.leave();
                }
            }
            EventKind::Step(step) => {
                if step.status != StepStatus::Running && step.helper.is_none() {
                    self.look_soon(true);
                }
                change.events.push(kind);
            }
            EventKind::Asked { id, .. } => {
                self.native = Some(*id);
                change.events.push(kind);
            }
            _ => change.events.push(kind),
        }
        change.local = Some(local);
        self.happened(change);
    }

    fn finished_plan(&self) -> Option<EventKind> {
        let goes_on = self.summary.question.is_some()
            || !self.summary.waits.is_empty()
            || !self.summary.wake_ups.is_empty()
            || !self.summary.background.is_empty();
        if goes_on {
            return None;
        }
        let items = self.shared.plan_of_this_turn(self.thread).ok()??;
        let items = plans::with_the_last_step_done(items)?;
        Some(EventKind::Plan { items })
    }

    fn is_behind(&self) -> bool {
        self.unsaved.is_some() || self.has_missed_news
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

    fn a_wait_ends_in(&self) -> Option<Duration> {
        let at = look_again_at(&self.summary.waits).filter(|_| !self.is_behind())?;
        Some(Duration::from_millis(at.saturating_sub(now_ms())))
    }

    fn why_now(&self) -> GoesOn {
        if self.summary.as_stored().tries_again {
            return GoesOn::LimitMayBeOver;
        }
        GoesOn::LimitIsOver
    }

    fn resume(&mut self, why: GoesOn) {
        let mut local = self.next_local();
        let is_held = local.hold.why().is_some();
        local.hold.next_turn_is_free |= !is_held;
        let has_news = !is_held && self.waiting_items().iter().any(|item| item.starts);
        let was_cut_off = self.summary.as_stored().cut_off.is_some();
        let says_so = local.hold.next_turn_is_free && !was_cut_off && !has_news;
        let goes_on = says_so.then(|| self.go_on(why));
        self.happened(Change {
            events: vec![EventKind::Resumed],
            items: goes_on.into_iter().collect(),
            local: Some(local),
            ..Change::default()
        });
        self.look_soon(false);
    }
}

#[cfg(test)]
pub(super) fn texts(content: &[Block]) -> impl Iterator<Item = String> {
    content.iter().filter_map(|block| match block {
        Block::Text { text } => Some(text.clone()),
        _ => None,
    })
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
