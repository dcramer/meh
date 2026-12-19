pub(super) mod asking;
pub(super) mod cut_off;
pub(super) mod folder;
pub(super) mod handing;
pub(super) mod inbox;
mod pull_requests;
mod resting;
pub(super) mod starting_over;
mod writing;

use super::{Ask, Command, Result, Shared, Update, WorkerError, plans, slots::Slot};
use crate::{
    adapter::{Agent, Output},
    now_ms,
    panics::{Panics, panicked},
    processes,
    store::{
        Change, Local, Store, StoreError,
        inbox::{self as items, Body, GO_ON, GoesOn, Id, Item, ItemChange, NewItem},
    },
    traced::Traced,
    worktree,
};
use asking::{Asking, its_answer};
use folder::{Cleaning, SettingUp, finished};
use inbox::{MOST_WAKES, lets_in, wrote};
use meh_proto::{
    content::Block,
    event::{Archived, CutOff, EventKind, Offer, Sender, StepStatus, TurnEnd},
    id::{DeviceId, MessageId, QuestionId, ThreadId},
    tally::Tally,
    thread::{Summary, WaitsForYou},
};
use std::{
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
const INTERRUPTS_WITHIN: Duration = Duration::from_secs(5);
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
            agent: None,
            native: None,
            setup: None,
            cleaning: None,
            slot: None,
            waiting: None,
            starts_anyway: false,
            traced: Traced::default(),
            tries_again: false,
            unsaved: None,
            looks: None,
            handed,
            asking: None,
            should_have_read_it_at: None,
            is_stopped: false,
            began_for: vec![],
            has_missed_news: false,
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
    unsaved: Option<Unsaved>,
    looks: Option<bool>,
    handed: Vec<String>,
    asking: Option<Asking>,
    should_have_read_it_at: Option<Instant>,
    is_stopped: bool,
    began_for: Vec<String>,
    has_missed_news: bool,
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
            let is_behind = self.unsaved.is_some();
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
                    self.look_soon(matches!(command, Command::ToolDone));
                    let result = self.command(command).await;
                    let _ = reply.send(result);
                }
                output = next_output(&mut self.agent), if !is_behind => {
                    self.rests_at = None;
                    self.output(output);
                }
                () = comes(rests_at) => self.rest().await,
                () = comes(should_have_read_it_at) => self.leave_what_reads_nothing(),
                answer = its_answer(&mut self.asking) => self.answered(&answer),
                () = sleep(resume), if resume.is_some() => self.resume(self.why_now()),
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
                self.hand_over(between).await;
            }
            self.ask_if_in_doubt();
            if self.looks.is_none() {
                self.stop_if_full().await;
            }
            if self.looks.is_none() {
                break;
            }
        }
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
        let times = [self.rests_at, self.writes_at, self.should_have_read_it_at];
        let has_time_come = resumes_now || times.into_iter().any(is_due);
        let may_read = has_output && self.unsaved.is_none();
        let runs_beside = self.setup.is_some() || self.cleaning.is_some() || self.asking.is_some();
        may_read || may_start || has_time_come || runs_beside
    }

    async fn command(&mut self, command: Command) -> Result<()> {
        let written = self.write_unsaved();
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
                traceparent,
            } => self.hear(id, content, device, from, traceparent)?,
            Command::Edit { message, content } => {
                if content.is_empty() {
                    return Err(WorkerError::Empty);
                }
                let id = message;
                self.log(EventKind::MessageEdited { id, content })?;
            }
            Command::Remove(id) => self.log(EventKind::MessageRemoved { id })?,
            Command::Move { message, before } if before != Some(message) => {
                let id = message;
                self.log(EventKind::MessageMoved { id, before })?;
            }
            Command::Move { .. } => {}
            Command::Answer {
                question,
                answer,
                device,
            } => self.hear_the_answer(question, answer, device)?,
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
            Command::Tell { events, item, news } => self.tell(events, item, &news)?,
            Command::PullRequest(news) => self.hears_of_its_pull_request(*news)?,
            Command::Wait(wait) => self.wait_for(wait)?,
            Command::WaitsOver(over) => self.waits_are_over(over)?,
            Command::CancelWait(id) => self.cancel_wait(id)?,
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
                    self.resume(GoesOn::SignedIn);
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
                let store = &self.shared.store;
                let open = store.with(|store| store.suggestions(self.thread))?;
                if !open.iter().any(|(_, suggestion)| suggestion.id == id) {
                    return Err(WorkerError::NoSuggestion);
                }
                self.log(EventKind::SuggestionOver { id, end })?;
            }
            Command::Record(kind) => self.log(kind)?,
            Command::Skills(reply) => {
                let agent = self.agent.as_ref();
                let _ = reply.send(agent.and_then(|(agent, _)| agent.skills()));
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
            Command::Archive(why) if self.summary.archived.is_none() => self.archive(why).await?,
            Command::Archive(_) => {}
            Command::Restore if self.summary.archived.is_some() => {
                self.unpack().await?;
                let mut local = self.next_local();
                let has_any = self.waiting_items().iter().any(|item| item.starts);
                if local.waits_for_you == Some(WaitsForYou::Archived) && !has_any {
                    local.waits_for_you = None;
                }
                self.commit(Change {
                    events: vec![EventKind::Restored],
                    local: Some(local),
                    ..Change::default()
                })?;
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
            Command::Interrupt(_) | Command::ToolDone | Command::Ready => {}
            Command::Delete | Command::Quit | Command::Settle => {
                unreachable!("handled by the loop")
            }
        }
        Ok(())
    }

    fn hear(
        &mut self,
        id: Option<MessageId>,
        content: Vec<Block>,
        device: Option<DeviceId>,
        from: Option<Sender>,
        traceparent: Option<String>,
    ) -> Result<()> {
        if content.is_empty() {
            return Err(WorkerError::Empty);
        }
        let store = &self.shared.store;
        if let Some(id) = id
            && store.with(|store| store.has_message(self.thread, id))?
        {
            return Ok(());
        }
        let is_from_a_person = device.is_some();
        let needs_sign_in = self.summary.sign_in.is_some();
        let resumes = is_from_a_person && (needs_sign_in || self.summary.goes_on_when_told());
        let mut local = self.next_local();
        if is_from_a_person {
            local.wakes = 0;
            local.new_task_is_settled = false;
        }
        let goes_on_once_stopped = is_from_a_person && local.is_stopping;
        let holds = |why: &WaitsForYou| !lets_in(*why, is_from_a_person, !is_from_a_person);
        if !goes_on_once_stopped {
            local.waits_for_you = local.waits_for_you.filter(holds);
        }
        let has_no_turns_left = !is_from_a_person && local.wakes >= MOST_WAKES;
        if has_no_turns_left && self.would_start_without_a_person(&local) {
            local.hold(WaitsForYou::OutOfTurns);
        }
        let is_busy =
            self.summary.as_stored().running || self.waiting.is_some() || !self.handed.is_empty();
        let is_behind_others = || self.waiting_items().iter().any(Item::is_message);
        let waits =
            is_busy || has_no_turns_left || local.waits_for_you.is_some() || is_behind_others();
        let news = wrote(&from.iter().map(quoted).collect::<Vec<_>>());
        let said = EventKind::UserMessage {
            id: id.unwrap_or_else(|| MessageId::made_at(now_ms())),
            content,
            device,
            queued: waits || (!resumes && self.is_put_off()),
            from,
        };
        let mut change = Change {
            events: resumes.then_some(EventKind::Resumed).into_iter().collect(),
            ..Change::default()
        };
        change.events.push(said);
        if !goes_on_once_stopped {
            self.wait_behind(&local, &mut change, &news);
        }
        change.local = Some(local);
        self.commit(change)?;
        self.traced.asked_by(traceparent);
        self.tries_again |= resumes && needs_sign_in;
        Ok(())
    }

    fn hear_the_answer(
        &mut self,
        question: QuestionId,
        answer: String,
        device: DeviceId,
    ) -> Result<()> {
        if self.summary.question != Some(question) {
            return Err(WorkerError::NoQuestion);
        }
        let is_native = self.native == Some(question) && !self.outlived && self.agent.is_some();
        let (asked, offer) = self.shared.asked(self.thread)?;
        let runs_elsewhere = offer.is_some() && answer == Offer::NEW_THREAD;
        let is_busy =
            self.summary.as_stored().running || self.is_put_off() || self.waiting.is_some();
        let queued = !is_native && !runs_elsewhere && is_busy;
        let mut local = self.next_local();
        if !runs_elsewhere && !local.is_stopping {
            local.waits_for_you = None;
        }
        if !runs_elsewhere && !is_native {
            local.wakes = 0;
            local.next_turn_is_free = true;
            local.new_task_is_settled |= offer.is_some();
        }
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
        };
        let ids = vec![id];
        if is_native {
            change.items.push(ItemChange::Hand {
                ids: ids.clone(),
                handover: question.to_string(),
            });
        }
        self.commit(change)?;
        let Some((agent, _)) = self.agent.as_ref().filter(|_| is_native) else {
            return Ok(());
        };
        self.native = None;
        if let Err(error) = agent.answer(question, &answer) {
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

    pub(super) fn has_stopped(&self, local: &mut Local) {
        let is_stopped = local.waits_for_you != Some(WaitsForYou::Archived);
        let is_new = |item: &Item| item.is_from_a_person() && !self.began_for.contains(&item.id);
        if is_stopped && self.waiting_items().iter().any(is_new) {
            local.waits_for_you = None;
        }
    }

    fn would_start_without_a_person(&self, local: &Local) -> bool {
        let is_busy =
            self.summary.as_stored().running || !self.handed.is_empty() || self.is_put_off();
        let is_asked =
            local.next_turn_is_free || self.waiting_items().iter().any(Item::is_from_a_person);
        !is_busy && !is_asked
    }

    pub(super) fn has_ended(&self) -> bool {
        self.unsaved.as_ref().is_some_and(Unsaved::ends_the_turn)
    }

    fn is_running(&self) -> bool {
        self.summary.as_stored().running && !self.has_ended()
    }

    async fn interrupt(&mut self, why: WaitsForYou) -> Result<()> {
        let is_running = self.is_running();
        let mut local = self.next_local();
        if is_running && self.would_begin_what_it_hasnt_read() {
            self.catch_up().await;
            if self.is_running() && self.would_begin_what_it_hasnt_read() {
                self.stop_before_it_reads_it(why).await;
                return Ok(());
            }
            return Box::pin(self.interrupt(why)).await;
        }
        if is_running && self.agent.is_some() {
            let before = local.clone();
            local.is_stopping = true;
            local.hold(why);
            self.keep(local);
            let Some((agent, _)) = &self.agent else {
                return Err(WorkerError::NotRunning);
            };
            if let Err(error) = agent.interrupt().await {
                self.keep(before);
                return Err(WorkerError::Agent(error));
            }
            return Ok(());
        }
        let is_about_to = is_running || self.summary.as_stored().due;
        if !is_about_to && self.summary.background.is_empty() {
            return Err(WorkerError::NotRunning);
        }
        if !is_running {
            self.close_agent().await;
            self.catch_up().await;
            local = self.next_local();
        }
        let is_about_to = self.summary.as_stored().due || self.is_running();
        self.halt().await;
        let mut change = self.what_it_leaves(Some("Stopped this in the background"));
        if is_about_to {
            change.events.push(stopped());
            change.items.push(ItemChange::WithdrawAll(GO_ON));
            self.stops_what_is_in_doubt();
        }
        local.hold(why);
        change.local = Some(local);
        self.happened(change);
        Ok(())
    }

    fn would_begin_what_it_hasnt_read(&self) -> bool {
        let agent = self.agent.as_ref();
        self.unread().is_some()
            && agent.is_some_and(|(agent, _)| agent.may_begin_what_it_hasnt_read())
    }

    async fn stop_before_it_reads_it(&mut self, why: WaitsForYou) {
        self.halt().await;
        let mut change = self.what_it_leaves(Some("Stopped this in the background"));
        change.events.push(stopped());
        change.items.push(ItemChange::WithdrawAll(GO_ON));
        let mut local = self.next_local();
        local.hold(why);
        self.has_stopped(&mut local);
        change.local = Some(local);
        self.stops_what_is_in_doubt();
        self.happened(change);
        self.look_soon(false);
    }

    async fn archive(&mut self, why: Archived) -> Result<()> {
        let is_running = self.summary.as_stored().running;
        if is_running {
            let mut local = self.next_local();
            local.is_stopping = true;
            local.hold(WaitsForYou::Archived);
            self.commit(Change {
                local: Some(local),
                ..Change::default()
            })?;
        }
        self.halt().await;
        let mut change = self.what_it_leaves(None);
        change.events.extend(is_running.then(stopped));
        let ends = change.clone();
        let mut local = self.next_local();
        local.hold(WaitsForYou::Archived);
        change.items.push(ItemChange::WithdrawAll(GO_ON));
        change.events.push(EventKind::Archived { why });
        change.local = Some(local);
        self.commit(change).inspect_err(|_| self.happened(ends))
    }

    async fn halt(&mut self) {
        let would_begin = self.would_begin_what_it_hasnt_read();
        if self.agent.is_some() {
            processes::remember_whose_is_what().await;
        }
        if let Some((agent, _)) = self.agent.take()
            && self.summary.as_stored().running
            && !would_begin
        {
            let _ = tokio::time::timeout(INTERRUPTS_WITHIN, agent.interrupt()).await;
        }
        self.counted_at_its_start = None;
        self.setup = None;
        self.native = None;
        (self.slot, self.waiting, self.starts_anyway) = (None, None, false);
        processes::stop_soon(self.thread).await;
    }

    async fn delete(&mut self) -> Result<()> {
        self.halt().await;
        let mut ends = self.what_it_leaves(None);
        ends.events
            .extend(self.summary.as_stored().running.then(stopped));
        self.happened(ends);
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
            && let Some((_, outputs)) = &mut self.agent
            && let Ok(output) = outputs.try_recv()
        {
            self.output(Some(output));
        }
    }

    fn output(&mut self, output: Option<Output>) {
        match output {
            Some(Output::Event(kind)) => self.agent_did(kind),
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
                let mut local = self.next_local();
                local.leave_session();
                local.session = Some(session);
                self.counted_at_its_start = Some(local.counted.clone());
                self.keep(local);
            }
            Some(Output::HasNoPlans(has_none)) => {
                let mut local = self.next_local();
                local.has_no_plans = has_none;
                self.keep(local);
            }
            Some(Output::Title(title)) => {
                let named = self.named(title);
                self.happened(named);
            }
            Some(Output::SignedOut) => {
                let signed_out = self.signed_out();
                self.record(signed_out);
            }
            Some(Output::Heard { handover, is_saved }) => self.heard(handover, is_saved),
            Some(Output::Dropped(handover)) => self.dropped(handover),
            Some(Output::CutOff(error)) => self.agent_died(Some(error)),
            None => self.agent_died(None),
        }
    }

    fn agent_died(&mut self, error: Option<String>) {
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
            local.next_turn_is_free = self.is_running() && !local.is_stopping;
            if std::mem::take(&mut local.is_stopping) {
                self.has_stopped(&mut local);
            }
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
                if local.is_stopping {
                    self.has_stopped(&mut local);
                }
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
                    self.agent = None;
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

    fn why_now(&self) -> GoesOn {
        if self.summary.as_stored().tries_again {
            return GoesOn::LimitMayBeOver;
        }
        GoesOn::LimitIsOver
    }

    fn signed_out(&self) -> EventKind {
        let profile = self.summary.profile;
        let name = self.shared.name.lock().unwrap().clone();
        let text = self.shared.launcher.sign_in_words(profile, &name);
        let told = self.shared.signed_out.lock().unwrap().contains(&profile);
        EventKind::SignInNeeded { text, told }
    }

    fn resume(&mut self, why: GoesOn) {
        let mut local = self.next_local();
        let is_held = local.waits_for_you.is_some();
        local.next_turn_is_free |= !is_held;
        let has_news = !is_held && self.waiting_items().iter().any(|item| item.starts);
        let was_cut_off = self.summary.as_stored().cut_off.is_some();
        let says_so = local.next_turn_is_free && !was_cut_off && !has_news;
        let goes_on = says_so.then(|| self.go_on(why));
        self.happened(Change {
            events: vec![EventKind::Resumed],
            items: goes_on.into_iter().collect(),
            local: Some(local),
        });
        self.look_soon(false);
    }
}

fn quoted(from: &Sender) -> String {
    format!("\"{}\"", from.title)
}

#[cfg(test)]
pub(super) fn texts(content: &[Block]) -> impl Iterator<Item = String> {
    content.iter().filter_map(|block| match block {
        Block::Text { text } => Some(text.clone()),
        _ => None,
    })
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
