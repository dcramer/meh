mod accounting;
mod agent_events;
pub(super) mod delivery;
mod elicitation;
mod event_commit;
mod expiring;
pub(super) mod folder;
mod goal;
mod idle;
pub(super) mod inbox;
pub(super) mod interrupting;
mod item_text;
mod permissions;
pub(super) mod process;
mod question;
pub(super) mod recovery;
pub(crate) mod replies;
mod scheduler;
pub(super) mod session_handoff;
pub(super) mod session_probe;
mod signing_in;
mod space;
mod stopping;

use super::{Ask, Command, PreparedSpace, Result, Shared, Update, WorkerError, plans, slots::Slot};
use crate::{
    log_error, now_ms,
    panics::{Panics, panicked},
    runner::{
        AttachedSession, CloseOutcome, DurableOutput, EphemeralOutput, NotSent, NumberedOutput,
        RunId, ScriptId, SessionOutput,
    },
    store::{
        Change, Local, PlannedStart, SavedRun, Store, StoreError,
        inbox::{self as items, Body, GoesOn, Id, ItemChange, Kept, Known, NewItem},
    },
    traced::Traced,
};
use delivery::requeue_handover_and_withdraw_history;
use event_commit::{Unsaved, failed, stopped};
use folder::{Cleaning, SettingUp, Unpacking, finished};
use meh_daemon_common::thread_validation::{
    ThreadValidationError, parse_goal_action, validate_message,
};
use meh_link::api::{Hidden, ThreadCommand};
use meh_proto::{
    content::{Block, reworded, words},
    event::{
        Archived, ContextUsed, CutOff, Event, EventKind, ReplyTo, SETUP_STEP, SecretRequest,
        Sender, StepStatus, TurnEnd,
    },
    excerpt,
    id::{DeviceId, EditId, MessageId, ProfileId, QuestionId, SecretRequestId, ThreadId},
    quota::keep_newest,
    thread::{Summary, WaitsForYou},
    usage_totals::UsageTotals,
};
use meh_thread::{
    ClientCursor, EnqueueOutcome, ExternalUpdate, Interrupt, ItemKind, Question, RunnerState,
    arrives, is_quiet_turn, look_again_at,
};
use process::{CloseAgentOutcome, CloseResult, MOST_CLOSE_ATTEMPTS, Next, Process};
use session_probe::{SessionProbe, await_probe};
use std::{
    collections::{BTreeMap, VecDeque},
    future::Future,
    pin::Pin,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::Instant,
};

const CLOSES_WITHIN: Duration = Duration::from_secs(30);
const MINUTE_MS: u64 = 60 * 1000;
pub(crate) const WRITE_AGAIN: Duration = Duration::from_secs(5);
const UNATTENDED_DISMISS_REASON: &str =
    "This is an unattended automation run; no user is present to answer.";

fn as_its_file_has_it(value: Hidden) -> Hidden {
    let value = value.0.trim();
    let ends = if value.contains('\n') { "\n" } else { "" };
    Hidden(format!("{value}{ends}"))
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
        let (summary, local, handed, did_something) = self.store.with(|store| {
            let summary = store.summary(thread)?.ok_or(StoreError::NoThread)?;
            let is_counted = summary.goal.is_some() && summary.as_stored().running;
            let did_something = is_counted && store.has_taken_a_step(thread)?;
            let (local, handed) = (store.local(thread)?, store.handed(thread)?);
            Ok::<_, StoreError>((summary, local, handed, did_something))
        })?;
        let mut actor = Actor {
            outlived: summary.asks_something() && !summary.as_stored().running,
            shared: self.clone(),
            thread,
            did_something,
            summary,
            local,
            process: Process::default(),
            closing: None,
            closing_at: None,
            renewal_was_busy: false,
            native: None,
            forms: VecDeque::new(),
            setup: None,
            unpacking: None,
            restores: vec![],
            cleaning: None,
            slot: None,
            waiting: None,
            traced: Traced::default(),
            tries_again: false,
            tried_sign_in: 0,
            unsaved: None,
            looks: None,
            handed,
            session_probe: None,
            read_ack_deadline_at: None,
            has_missed_news: false,
            has_to_save_first: false,
            facts: VecDeque::new(),
            out_of_room: false,
            is_quitting: false,
            settling: vec![],
            idle_close_at: None,
            stops_the_rest: false,
            gives_way_by: None,
            goes_now: BTreeMap::new(),
            holds_a_step: false,
            writes_at: None,
            pending_ack: None,
            pending_script_acks: vec![],
            waiting_saved: vec![],
            reconcile: None,
            prepared_space: None,
            auto_dismiss: vec![],
        };
        actor.withdraw_orphan()?;
        Ok(actor)
    }

    async fn after_a_panic(self: &Arc<Self>, thread: ThreadId, goes_on: bool) -> Result<Actor> {
        let _ = self.runtime.stop_processes(&[thread], None).await;
        self.trace(thread, None);
        let mut actor = self.actor(thread)?;
        if goes_on {
            actor.recover_after_disconnect(CutOff::Meh, None);
        } else {
            actor.halt_after_repeated_interruptions(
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
                self.clear_live(thread);
                return;
            }
            let goes_on = panics.can_go_on();
            tracing::warn!("gen_ai.conversation.id" = %thread, goes_on, "a thread crashed");
            match self.after_a_panic(thread, goes_on).await {
                Ok(again) if goes_on => actor = again,
                Ok(_) => {
                    self.clear_live(thread);
                    return;
                }
                Err(error) => {
                    meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't start a thread again");
                    self.clear_live(thread);
                    return;
                }
            }
        }
    }
}

type WaitingForSlot = Pin<Box<dyn Future<Output = Slot> + Send>>;

struct WaitingSaved {
    run_id: RunId,
    seq: u64,
    reply: oneshot::Sender<Result<()>>,
}

struct Reconcile {
    run_id: RunId,
    target_seq: u64,
    in_flight: Vec<String>,
    sent: Vec<String>,
    deliver_answer: Option<(QuestionId, String, bool)>,
}

struct RejectedClosing {
    session: AttachedSession,
    attempts: usize,
    gave_up: bool,
}

impl RejectedClosing {
    fn new(session: AttachedSession) -> Self {
        Self {
            session,
            attempts: 0,
            gave_up: false,
        }
    }
}

pub(super) struct Actor {
    shared: Arc<Shared>,
    thread: ThreadId,
    pub(super) summary: Summary,
    local: Local,
    process: Process,
    closing: Option<RejectedClosing>,
    closing_at: Option<Instant>,
    renewal_was_busy: bool,
    native: Option<QuestionId>,
    prepared_space: Option<PreparedSpace>,
    forms: VecDeque<super::elicitation::Form>,
    outlived: bool,
    setup: Option<SettingUp>,
    unpacking: Option<Unpacking>,
    restores: Vec<oneshot::Sender<Result<()>>>,
    cleaning: Option<Cleaning>,
    slot: Option<Slot>,
    waiting: Option<WaitingForSlot>,
    traced: Traced,
    tries_again: bool,
    tried_sign_in: u64,
    unsaved: Option<Unsaved>,
    looks: Option<bool>,
    handed: Vec<String>,
    session_probe: Option<SessionProbe>,
    read_ack_deadline_at: Option<Instant>,
    has_missed_news: bool,
    has_to_save_first: bool,
    facts: VecDeque<ExternalUpdate>,
    out_of_room: bool,
    is_quitting: bool,
    settling: Vec<oneshot::Sender<Result<()>>>,
    idle_close_at: Option<Instant>,
    stops_the_rest: bool,
    gives_way_by: Option<Instant>,
    goes_now: BTreeMap<MessageId, bool>,
    holds_a_step: bool,
    did_something: bool,
    writes_at: Option<Instant>,
    pending_ack: Option<(RunId, u64)>,
    pending_script_acks: Vec<ScriptId>,
    waiting_saved: Vec<WaitingSaved>,
    reconcile: Option<Reconcile>,
    auto_dismiss: Vec<QuestionId>,
}

const MAY_BE_EARLY_MS: u64 = 2 * 60 * 1000;
const CLOSES_AGAIN_WITHIN: Duration = if cfg!(test) {
    Duration::from_millis(10)
} else {
    Duration::from_secs(5)
};

fn output_seq(output: &SessionOutput) -> Option<u64> {
    match output {
        SessionOutput::Durable(NumberedOutput { seq, .. }) => Some(*seq),
        SessionOutput::Ephemeral(_) => None,
    }
}

impl Actor {
    pub(super) fn attach_session(&mut self, session: AttachedSession) -> bool {
        if let Some(profile) = session.profile
            && profile != self.summary.profile
        {
            tracing::warn!(
                "gen_ai.conversation.id" = %self.thread,
                run_id = %session.run_id,
                agent_profile = %profile,
                thread_profile = %self.summary.profile,
                "a surviving agent belongs to another profile, so meh won't attach to it"
            );
            self.closing = Some(RejectedClosing::new(session));
            return false;
        }
        if let Some(saved) = self.local.session.as_deref()
            && !session.session_ids.is_empty()
            && !session.session_ids.iter().any(|its| its == saved)
        {
            tracing::warn!(
                "gen_ai.conversation.id" = %self.thread,
                run_id = %session.run_id,
                saved_session = saved,
                agent_sessions = ?session.session_ids,
                "a surviving agent belongs to another session, so meh won't attach to it"
            );
            self.closing = Some(RejectedClosing::new(session));
            return false;
        }
        let interrupt = self.local.interrupt.as_ref();
        if self.summary.as_stored().running && interrupt.is_some_and(Interrupt::is_asked) {
            self.gives_way_by = Some(Instant::now() + interrupting::GIVES_WAY_WITHIN);
        }
        let was_told = !session.in_flight.is_empty() || !session.sent.is_empty();
        let is_at_it = !session.ended && (session.in_turn || was_told);
        if (self.summary.as_stored().running || is_at_it) && self.slot.is_none() {
            self.slot = Some(self.shared.slots.count());
        }
        let mut deliver_answer = None;
        if let Some(question) = session.pending_question {
            if self.local.is_unattended_now() {
                deliver_answer = Some((question, UNATTENDED_DISMISS_REASON.to_owned(), true));
            } else if self.summary.question == Some(question) {
                self.native = Some(question);
                self.outlived = false;
            } else if !session.in_flight.contains(&question.to_string()) {
                deliver_answer = self
                    .what_it_was_told(question)
                    .map(|(told, dismissed)| (question, told, dismissed));
            }
        }
        let reconcile = Reconcile {
            run_id: session.run_id.clone(),
            target_seq: session.last_seq,
            in_flight: session.in_flight.clone(),
            sent: session.sent.clone(),
            deliver_answer,
        };
        let counted = self.local.counted.clone();
        self.process.attach(session, counted);
        self.reconcile = Some(reconcile);
        true
    }

    pub(super) fn is_closing_session(&self) -> bool {
        self.closing.is_some() || self.process.is_closing()
    }

    pub(super) fn blocks_start(&self) -> bool {
        self.closing
            .as_ref()
            .is_some_and(|closing| !closing.gave_up)
            || (self.process.is_closing() && !self.process.closing_gave_up())
    }

    fn let_rejected_session_go(&mut self) {
        self.closing_at = None;
        self.recover_after_disconnect(CutOff::Meh, None);
        self.look_soon(false);
    }

    async fn close_rejected_session(&mut self) {
        self.retry_closing(false).await;
    }

    pub(super) async fn retry_closing(&mut self, force: bool) {
        if let Some(closing) = self.closing.take() {
            if closing.gave_up && !force {
                if closing.gave_up {
                    self.look_soon(false);
                }
                self.closing = Some(closing);
            } else if let Some(closing) = self.finish_rejected_closing(closing).await {
                if closing.gave_up {
                    self.look_soon(false);
                }
                self.closing = Some(closing);
            }
        }
        if self.process.is_closing()
            && (force || !self.process.closing_gave_up())
            && let Some(action) = self.process.closing_action()
        {
            let result = self.process.request_close(action).await;
            let _ = self.handle_process_close(result).await;
        }
    }

    fn rejected_retry(&mut self, closing: &mut RejectedClosing) {
        closing.attempts += 1;
        if closing.attempts >= MOST_CLOSE_ATTEMPTS {
            closing.gave_up = true;
        } else {
            self.closing_at = Some(Instant::now() + CLOSES_AGAIN_WITHIN);
        }
    }

    async fn finish_rejected_closing(
        &mut self,
        mut closing: RejectedClosing,
    ) -> Option<RejectedClosing> {
        let run_id = closing.session.run_id.clone();
        if closing.session.ended {
            let last_seq = closing.session.last_seq;
            if self
                .save_closing_stream(&mut closing.session, last_seq)
                .await
            {
                self.shared.runtime.ack(&run_id, last_seq);
                self.let_rejected_session_go();
                return None;
            }
            self.closing_at = Some(Instant::now() + CLOSES_AGAIN_WITHIN);
            return Some(closing);
        }
        let program_match = closing.session.program_match.clone();
        let ended = tokio::time::timeout(
            CLOSES_WITHIN,
            closing
                .session
                .session
                .end(false, false, false, program_match),
        )
        .await;
        let outcome = match ended {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(error)) => {
                tracing::warn!(
                    "gen_ai.conversation.id" = %self.thread,
                    run_id = %run_id,
                    exception.message = %error,
                    "a rejected agent wasn't ended; not starting another for this thread yet"
                );
                self.rejected_retry(&mut closing);
                return Some(closing);
            }
            Err(_) => {
                tracing::warn!(
                    "gen_ai.conversation.id" = %self.thread,
                    run_id = %run_id,
                    "a rejected agent wasn't ended in time; not starting another for this thread yet"
                );
                self.rejected_retry(&mut closing);
                return Some(closing);
            }
        };
        match outcome {
            CloseOutcome::Proven {
                run_id: proof_run,
                last_seq,
            } if proof_run == run_id => {
                if self
                    .save_closing_stream(&mut closing.session, last_seq)
                    .await
                {
                    self.shared.runtime.ack(&run_id, last_seq);
                    self.let_rejected_session_go();
                    return None;
                }
                closing.session.ended = true;
                closing.session.last_seq = last_seq;
                self.closing_at = Some(Instant::now() + CLOSES_AGAIN_WITHIN);
                Some(closing)
            }
            CloseOutcome::Closed => {
                self.save_closing_legacy(&mut closing.session).await;
                self.shared.runtime.ack(&run_id, closing.session.last_seq);
                self.let_rejected_session_go();
                None
            }
            other => {
                tracing::warn!(
                    "gen_ai.conversation.id" = %self.thread,
                    run_id = %run_id,
                    outcome = ?other,
                    "a rejected agent wasn't proven gone; not starting another for this thread yet"
                );
                self.rejected_retry(&mut closing);
                Some(closing)
            }
        }
    }

    async fn handle_process_close(&mut self, result: CloseResult) -> CloseAgentOutcome {
        match result {
            CloseResult::Gone => CloseAgentOutcome::Done,
            CloseResult::Busy => CloseAgentOutcome::Busy,
            CloseResult::Proven { run_id, last_seq } => {
                if self.save_process_through(&run_id, last_seq).await {
                    self.shared.runtime.ack(&run_id, last_seq);
                    self.process.closed_cleanly(&run_id);
                    self.look_soon(false);
                    CloseAgentOutcome::Done
                } else {
                    self.closing_at = Some(Instant::now() + CLOSES_AGAIN_WITHIN);
                    CloseAgentOutcome::Retrying
                }
            }
            CloseResult::LegacyClosed => {
                let Some(run_id) = self.process.run_id().map(str::to_owned) else {
                    return CloseAgentOutcome::Done;
                };
                let last_seq = self.save_process_legacy(&run_id).await;
                if last_seq > 0 {
                    self.shared.runtime.ack(&run_id, last_seq);
                }
                self.process.closed_cleanly(&run_id);
                self.look_soon(false);
                CloseAgentOutcome::Done
            }
            CloseResult::Unproven(reason) => {
                tracing::warn!(
                    "gen_ai.conversation.id" = %self.thread,
                    exception.message = %reason,
                    "an agent didn't close yet"
                );
                let gave_up = self.process.record_close_failure();
                if gave_up {
                    if self.closing.as_ref().is_none_or(|closing| closing.gave_up) {
                        self.closing_at = None;
                    }
                    if self.process.take_gave_up_report() {
                        self.record(EventKind::note(
                            "The old agent couldn't be stopped, so meh stopped trying. Send a \
                             message to try again.",
                        ));
                    }
                    self.look_soon(false);
                    CloseAgentOutcome::GaveUp
                } else {
                    self.closing_at = Some(Instant::now() + CLOSES_AGAIN_WITHIN);
                    CloseAgentOutcome::Retrying
                }
            }
        }
    }

    fn saved_seq_for(&self, run_id: &str) -> u64 {
        self.next_local()
            .run
            .as_ref()
            .filter(|run| run.id == run_id)
            .map_or(0, |run| run.acked)
    }

    fn is_saved_for(&self, run_id: &str, seq: u64) -> bool {
        seq == 0 || self.saved_seq_for(run_id) >= seq
    }

    async fn save_process_through(&mut self, run_id: &str, last_seq: u64) -> bool {
        let profile = self.process.profile();
        while let Some(output) = self.process.already_said() {
            self.output_for(Some(run_id.to_owned()), profile, Some(output), true)
                .await;
        }
        let _ = self.write_unsaved();
        self.is_saved_for(run_id, last_seq)
    }

    async fn save_process_legacy(&mut self, run_id: &str) -> u64 {
        let profile = self.process.profile();
        let mut last = self.saved_seq_for(run_id);
        while let Some(output) = self.process.already_said() {
            if let Some(seq) = output_seq(&output) {
                last = last.max(seq);
            }
            self.output_for(Some(run_id.to_owned()), profile, Some(output), true)
                .await;
        }
        let _ = self.write_unsaved();
        last
    }

    async fn save_closing_stream(&mut self, session: &mut AttachedSession, last_seq: u64) -> bool {
        let run_id = session.run_id.clone();
        let profile = session.profile;
        while let Ok(output) = session.outputs.try_recv() {
            self.output_for(Some(run_id.clone()), profile, Some(output), true)
                .await;
        }
        let _ = self.write_unsaved();
        self.is_saved_for(&run_id, last_seq)
    }

    async fn save_closing_legacy(&mut self, session: &mut AttachedSession) {
        let run_id = session.run_id.clone();
        let profile = session.profile;
        while let Ok(output) = session.outputs.try_recv() {
            self.output_for(Some(run_id.clone()), profile, Some(output), true)
                .await;
        }
        let _ = self.write_unsaved();
    }

    pub(super) fn attach_setup_script(&mut self, script: crate::runner::AttachedScript) {
        if self.summary.as_stored().running && self.slot.is_none() {
            self.slot = Some(self.shared.slots.count());
        }
        self.attach_setup(script);
    }

    pub(super) fn reconciling(&self) -> bool {
        self.reconcile.is_some()
    }

    fn has_saved(&self, run_id: &str, seq: u64) -> bool {
        if seq == 0 {
            return true;
        }
        if self
            .local
            .run
            .as_ref()
            .is_some_and(|run| run.id == run_id && run.acked >= seq)
        {
            return true;
        }
        self.process.run_id() != Some(run_id)
    }

    pub(super) fn wake_waiting_saved(&mut self) {
        let mut remaining = vec![];
        for waiting in std::mem::take(&mut self.waiting_saved) {
            if self.has_saved(&waiting.run_id, waiting.seq) {
                let _ = waiting.reply.send(Ok(()));
            } else {
                remaining.push(waiting);
            }
        }
        self.waiting_saved = remaining;
    }

    async fn maybe_finish_reconcile(&mut self) {
        let ready = self
            .reconcile
            .as_ref()
            .is_some_and(|rec| self.has_saved(&rec.run_id, rec.target_seq));
        let Some(rec) = self.reconcile.take_if(|_| ready) else {
            return;
        };
        let is_missing = |handover: &&String| {
            items::may_be_in_a_session(handover)
                && !rec.in_flight.contains(handover)
                && !rec.sent.contains(handover)
        };
        let handed = self.handed.iter().filter(|_| self.process.is_running());
        let missing: Vec<_> = handed.filter(is_missing).cloned().collect();
        if !missing.is_empty() {
            let mut local = self.next_local();
            let mut items = vec![];
            for handover in missing {
                if !self.summary.as_stored().running && local.began_with.as_ref() == Some(&handover)
                {
                    local.began_with = None;
                }
                items.push(ItemChange::ComeBack {
                    handover,
                    is_doubtful: false,
                });
            }
            self.happened(Change {
                items,
                local: Some(local),
                ..Change::default()
            });
        }
        if let Some((question, answer, dismissed)) = rec.deliver_answer {
            self.passes_on_the_answer(question, &answer, dismissed)
                .await;
        }
        self.look_soon(false);
    }

    async fn run(mut self, commands: &mut mpsc::UnboundedReceiver<Ask>) {
        self.close_rejected_session().await;
        self.look_soon(false);
        self.end_step().await;
        self.tell_what_it_owes();
        loop {
            let idle_close_at = self.idle_close_deadline();
            let writes_at = self.when_to_write_again();
            let read_ack_deadline_at = self.read_ack_deadline();
            if commands.is_empty() && !self.has_more_to_do() {
                for reply in self.settling.drain(..) {
                    let _ = reply.send(Ok(()));
                }
            }
            let resume = self.resume_in();
            let a_wait_ends = self.a_wait_ends_in();
            let closing_at = self.closing_at;
            let is_behind = self.unsaved.is_some();
            if self.can_exit_archived() && self.shared.leaves(self.thread, commands) {
                return;
            }
            let is_left = self.process.is_left();
            let may_leave_then = self.summary.archived.is_some() && self.process.is_leaving();
            tokio::select! {
                command = commands.recv() => {
                    let Some((command, reply)) = command else { return };
                    if matches!(command, Command::Settle) {
                        self.settling.push(reply);
                        continue;
                    }
                    if let Command::WaitSaved { run_id, seq } = command {
                        self.catch_up().await;
                        if self.has_saved(&run_id, seq) {
                            let _ = reply.send(Ok(()));
                        } else {
                            self.waiting_saved.push(WaitingSaved { run_id, seq, reply });
                        }
                        continue;
                    }
                    if matches!(command, Command::Detach) {
                        self.detach_for_restart().await;
                        let _ = reply.send(Ok(()));
                        return;
                    }
                    if let Some(answer) = command.if_expired().filter(|_| self.summary.has_expired()) {
                        let _ = reply.send(answer);
                        continue;
                    }
                    if matches!(command, Command::Send { .. } | Command::Restore(_) | Command::Delete | Command::Quit) {
                        self.stop_cleaning().await;
                    }
                    if matches!(command, Command::Delete) {
                        let deleted = self.delete().await;
                        let is_over = deleted.is_ok();
                        if !is_over {
                            log_error("couldn't archive a thread that can't be deleted yet", self.archive(Archived::ByHand, None).await);
                        }
                        let _ = reply.send(deleted);
                        if is_over {
                            return;
                        }
                        continue;
                    }
                    if matches!(command, Command::Quit) {
                        self.stop_for_shutdown().await;
                        let _ = reply.send(Ok(()));
                        return;
                    }
                    if matches!(command, Command::Elicit(_) | Command::Ask { .. } | Command::AskSecret { .. } | Command::Record { .. } | Command::AskedPermission(_) | Command::SaveOutcome(_) | Command::FinishOutcome { .. } | Command::ArchiveAsThread(_) | Command::Ready) {
                        self.catch_up().await;
                    }
                    self.look_soon(matches!(command, Command::ToolDone));
                    let result = self.command(command).await;
                    let _ = reply.send(result);
                }
                () = elicitation::closed(&mut self.forms) => self.drop_form(),
                next = self.process.next(), if !is_behind => match next {
                    Next::Started(start) => self.has_started(start),
                    Next::Said(output) => {
                        self.idle_close_at = None;
                        if self.process.is_closing() {
                            if let Some(output) = output {
                                let run_id = self.process.run_id().map(str::to_owned);
                                let profile = self.process.profile();
                                self.output_for(run_id, profile, Some(*output), true).await;
                            }
                        } else {
                            self.output(output.map(|output| *output)).await;
                        }
                    }
                },
                () = is_left, if may_leave_then => {}
                () = comes(idle_close_at) => self.close_if_idle_deadline().await,
                () = comes(self.gives_way_by) => self.ends_to_go_on().await,
                () = comes(read_ack_deadline_at) => self.handle_read_ack_timeout(),
                result = await_probe(&mut self.session_probe) => self.handle_probe_result(&result),
                () = sleep(resume), if resume.is_some() => self.resume(self.why_now()),
                () = sleep(a_wait_ends), if a_wait_ends.is_some() => self.look_soon(false),
                () = comes(closing_at), if closing_at.is_some() => {
                    self.closing_at = None;
                    self.close_rejected_session().await;
                }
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
                    (self.slot, self.waiting) = (Some(slot), None);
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
            self.maybe_finish_reconcile().await;
            while let Some(between) = self.looks.take() {
                self.take_in();
                self.advance(between).await;
                self.maybe_finish_reconcile().await;
            }
            self.stop_if_full().await;
            self.name_branch().await;
            self.stop_the_rest().await;
            if self.looks.is_none() {
                break;
            }
        }
        let dismiss = std::mem::take(&mut self.auto_dismiss);
        for id in dismiss {
            self.passes_on_the_answer(id, UNATTENDED_DISMISS_REASON, true)
                .await;
        }
        self.show_form();
        if std::mem::take(&mut self.holds_a_step)
            && let Some(session) = self.process.session()
        {
            session.may_go_on();
        }
        self.shared.steps_done.fetch_add(1, Ordering::SeqCst);
    }

    fn has_more_to_do(&self) -> bool {
        let has_output = self.process.has_said_more() || self.process.has_exited();
        let may_start = self.waiting.is_some() && self.shared.slots.has_come_to(self.thread);
        let is_now = |left: Option<Duration>| left.is_some_and(|left| left.is_zero());
        let comes_now = is_now(self.resume_in()) || is_now(self.a_wait_ends_in());
        let is_due = |at: Option<Instant>| at.is_some_and(|at| at <= Instant::now());
        let times = [
            self.idle_close_at,
            self.writes_at,
            self.read_ack_deadline_at,
            self.gives_way_by,
            self.closing_at,
        ];
        let has_time_come = comes_now || times.into_iter().any(is_due);
        let may_read = has_output && self.unsaved.is_none();
        let runs_beside = self.setup.is_some()
            || self.unpacking.is_some()
            || self.cleaning.is_some()
            || self.session_probe.is_some()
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
            Command::Stop(why) => return self.stop(why).await,
            Command::Interrupt {
                messages,
                keeps_what_runs,
            } => {
                return self.interrupt(messages, keeps_what_runs).await;
            }
            Command::ToolDone | Command::Ready => return Ok(()),
            _ => written?,
        }
        if let Command::Edit { message, .. }
        | Command::Remove(message)
        | Command::BeginEdit { message, .. }
        | Command::Move { message, .. } = &command
        {
            self.try_reclaim_message(*message).await?;
        }
        match command {
            Command::Send {
                id,
                content,
                device,
                from,
                artifact,
                seen,
                settles_new_task,
                reply_to,
                traceparent,
            } => {
                let is_person =
                    meh_proto::event::Author::of(device, from.as_ref(), artifact.as_ref())
                        .is_a_person();
                if let Some(action) = parse_goal_action(&content, is_person)? {
                    self.is_in_time(device, seen, false)?;
                    return self.act_on_goal(id, action);
                }
                validate_message(&content, is_person)?;
                self.is_in_time(is_person.then_some(device).flatten(), seen, true)?;
                self.hear(
                    id,
                    content,
                    is_person.then_some(device).flatten(),
                    from,
                    artifact,
                    settles_new_task,
                    reply_to,
                    traceparent,
                )?;
            }
            Command::Edit {
                message,
                content,
                edit,
            } => self.reword(message, content, edit)?,
            Command::Remove(id) => self.take_back(id)?,
            Command::BeginEdit { message, edit } => self.begin_edit(message, edit)?,
            Command::LeaveEdit { message, edit } => self.leave_edit(message, edit)?,
            Command::SendPaused(id) => self.send_paused(id)?,
            Command::Move { message, before } if before != Some(message) => {
                let id = message;
                self.log(EventKind::MessageMoved { id, before })?;
            }
            Command::Move { .. } => {}
            Command::Answer {
                question,
                answer,
                device,
                from,
                splits_off,
            } => {
                self.hear_the_answer(question, answer, device, from, splits_off)
                    .await?
            }
            Command::DismissQuestion(question) => self.dismiss(question).await?,
            Command::GiveSecret {
                request,
                value,
                device,
            } => self.take_secret(request, value, device).await?,
            Command::Choose(choice) if choice != self.summary.choice => {
                self.log(EventKind::ModelChanged { choice })?;
            }
            Command::Choose(_) => {}
            Command::Rename(title) => {
                let title = excerpt::given(&title).ok_or(ThreadValidationError::EmptyMessage)?;
                self.rename(title, false)?;
            }
            Command::RenameAsThread(title) => {
                let title = excerpt::given(&title).ok_or(ThreadValidationError::EmptyMessage)?;
                if !self.next_local().agents_may_rename {
                    return Err(WorkerError::NamedByThePerson);
                }
                if title != self.summary.title {
                    self.rename(title, true)?;
                }
            }
            Command::Suggest(title) => {
                let named = self.named(title);
                self.commit(named)?;
            }
            Command::Tell { events, item } => self.tell(events, item)?,
            Command::Wait { waits, tool_call } => self.wait_for(waits, tool_call).await?,
            Command::CancelWait(id) => self.cancel_wait(id)?,
            Command::ChangeGoal(asked) => self.change_goal(&asked)?,
            Command::UpdateGoal {
                name,
                end,
                note,
                tool_call,
            } => self.update_goal(&name, end, note, tool_call)?,
            Command::StopTask(id) => {
                let found = self.summary.background.iter().find(|task| task.id == id);
                let Some(subject) = found.map(|task| task.subject.clone()) else {
                    return self.stop_what_it_left(Some(id)).await;
                };
                let session = self.process.session().ok_or(WorkerError::NotRunning)?;
                session.stop_task(&id).await.map_err(WorkerError::Agent)?;
                let text = format!("Stopped this in the background: {subject}.");
                self.record(EventKind::note(text));
            }
            Command::DontResume(until_ms) => {
                let asked = ThreadCommand::DontResume { until_ms };
                if let Some(wont) = asked.changes(&self.summary) {
                    self.log(wont)?;
                }
            }
            Command::SetParent(parent) => {
                let asked = ThreadCommand::SetParent { parent };
                if let Some(changed) = asked.changes(&self.summary) {
                    self.log(changed)?;
                }
            }
            Command::Elicit(form) => self.queue_form(form),
            Command::Renew => self.renews_its_tools(),
            Command::AskedPermission(asked) => self.asked_permission(asked)?,
            Command::SaveOutcome(saved) => self.save_outcome(saved)?,
            Command::FinishOutcome {
                permission,
                not_ready,
            } => self.finish_outcome(permission, &not_ready)?,
            Command::Ask {
                question,
                choices,
                pick,
                offer,
                tool_call,
            } => {
                self.may_ask()?;
                let mut local = self.next_local();
                let question = Question {
                    id: QuestionId::made_at(now_ms()),
                    text: question,
                    choices,
                    pick,
                    offer,
                };
                let asked = self.asks(&mut local, question);
                self.commit(Change {
                    events: asked.into_iter().collect(),
                    local: Some(local),
                    tool_calls: tool_call.into_iter().collect(),
                    ..Change::default()
                })?;
            }
            Command::AskSecret {
                name,
                why,
                minutes,
                tool_call,
            } => {
                self.may_ask()?;
                let id = SecretRequestId::made_at(now_ms());
                let request = SecretRequest {
                    id,
                    name,
                    why,
                    minutes,
                };
                let mut local = self.next_local();
                let events = match self.is_running() {
                    true => {
                        local.needs_secret = Some(request);
                        vec![]
                    }
                    false => vec![EventKind::SecretAsked(request)],
                };
                self.commit(Change {
                    events,
                    local: Some(local),
                    tool_calls: tool_call.into_iter().collect(),
                    ..Change::default()
                })?;
            }
            Command::PlanStart { key, person, done } => {
                let mut local = self.next_local();
                let id = match local.started_suggestions.get(&key).copied() {
                    Some(planned) => planned.thread,
                    None => {
                        let id = crate::new_thread();
                        local
                            .started_suggestions
                            .insert(key, PlannedStart { thread: id, person });
                        self.commit(Change {
                            local: Some(local),
                            ..Change::default()
                        })?;
                        id
                    }
                };
                let _ = done.send(id);
            }
            Command::ClearPlannedStart(key) => {
                let mut local = self.next_local();
                if local.started_suggestions.remove(&key).is_some() {
                    self.commit(Change {
                        local: Some(local),
                        ..Change::default()
                    })?;
                }
            }
            Command::EndSuggestion { id, end, tool_call } => {
                let store = &self.shared.store;
                let open = store.with(|store| store.suggestions(self.thread))?;
                if !open.iter().any(|(_, suggestion)| suggestion.id == id) {
                    return Err(WorkerError::NoSuggestion);
                }
                let mut local = self.next_local();
                let had_planned = local.started_suggestions.remove(&id.to_string()).is_some();
                self.commit(Change {
                    events: vec![EventKind::SuggestionOver { id, end }],
                    local: had_planned.then_some(local),
                    tool_calls: tool_call.into_iter().collect(),
                    ..Change::default()
                })?;
            }
            Command::Record {
                kind,
                auto_wait,
                tool_call,
            } => {
                let mut events = vec![kind];
                if let Some(wait) = auto_wait
                    && let Some((_, began)) = meh_thread::begins(&self.summary.waits, wait)
                {
                    events.extend(began);
                }
                self.commit(Change {
                    events,
                    tool_calls: tool_call.into_iter().collect(),
                    ..Change::default()
                })?;
            }
            Command::SaveToolCall(tool_call) => self.commit(Change {
                tool_calls: vec![tool_call],
                ..Change::default()
            })?,
            Command::NoteSpaceInputsSeen(rev) => {
                let mut local = self.next_local();
                if local.told_of_space.inputs_rev + 1 == rev {
                    local.told_of_space.inputs_rev = rev;
                    self.commit(Change {
                        local: Some(local),
                        ..Change::default()
                    })?;
                }
            }
            Command::Pin(pinned) => {
                let mut local = self.next_local();
                let cleared_unattended = pinned && local.unattended;
                if cleared_unattended {
                    local.unattended = false;
                }
                let mut events = vec![];
                if pinned != self.summary.pinned {
                    events.push(EventKind::Pinned { pinned });
                }
                if !events.is_empty() || cleared_unattended {
                    self.commit(Change {
                        events,
                        local: cleared_unattended.then_some(local),
                        ..Change::default()
                    })?;
                }
            }
            Command::Read(upto) if self.summary.unread.is_some_and(|seq| seq <= upto) => {
                self.log(EventKind::Unread {
                    unread: false,
                    because: None,
                })?;
            }
            Command::Read(_) => {}
            Command::Unread(because) if self.summary.parent.is_none() => {
                self.log(EventKind::Unread {
                    unread: true,
                    because,
                })?;
            }
            Command::Unread(_) => {}
            Command::Archive(why) => self.archive(why, None).await?,
            Command::ArchiveAsThread(from) => self.archive_as_thread(from).await?,
            Command::Expire { archived_at_ms } => self.expire(archived_at_ms).await?,
            Command::Restore(done) => self.restore(done),
            Command::Clean {
                cleanup,
                unsaved_policy,
                done,
            } => self.clean(cleanup, unsaved_policy, done).await,
            Command::Forget => self.forget_folder().await?,
            Command::Know(_)
            | Command::Stop(_)
            | Command::Interrupt { .. }
            | Command::ToolDone
            | Command::Ready => {}
            Command::Delete
            | Command::Quit
            | Command::Detach
            | Command::Settle
            | Command::WaitSaved { .. } => {
                unreachable!("handled by the loop")
            }
        }
        Ok(())
    }

    fn knows(&self, id: Option<MessageId>) -> Result<bool> {
        let store = &self.shared.store;
        Ok(store.with(|store| store.knows(self.thread, id))?)
    }

    fn is_in_time(
        &self,
        writer: Option<DeviceId>,
        seen: Option<ClientCursor>,
        may_answer: bool,
    ) -> Result<()> {
        let Some((writer, seen)) = writer.zip(seen) else {
            return Ok(());
        };
        let still_asks = |kind: &EventKind| may_answer && self.summary.still_asks(kind);
        let store = &self.shared.store;
        let why = store.with(|store| store.too_late(self.thread, &seen, writer, still_asks))?;
        why.map_or(
            Ok(()),
            |why| Err(ThreadValidationError::TooLate(why).into()),
        )
    }

    fn reword(&mut self, id: MessageId, content: Vec<Block>, edit: Option<EditId>) -> Result<()> {
        let store = &self.shared.store;
        let known = store.with(|store| store.message(self.thread, id))?;
        if known == Known::TakenBack && parse_goal_action(&content, true)?.is_some() {
            return Ok(());
        }
        let said = store.with(|store| store.said(self.thread, id))?;
        let said = said.ok_or(ThreadValidationError::NoMessage)?;
        let (before, now) = (words(&said), words(&content));
        let content = reworded(&said, &now);
        validate_message(&content, true)?;
        if edit.is_some_and(|edit| self.next_local().edits.has_ended(edit)) {
            return Ok(());
        }
        let edited = (now != before).then_some(EventKind::MessageEdited { id, content });
        let is_held = store.with(|store| store.holds(self.thread, id))?;
        let mut local = self.next_local();
        local.edits.send(id, edit);
        let sent = is_held.then_some(EventKind::MessageHeld { id, held: false });
        self.commit(Change {
            events: [edited, sent].into_iter().flatten().collect(),
            local: Some(local),
            ..Change::default()
        })
    }

    fn send_paused(&mut self, id: MessageId) -> Result<()> {
        if !self.knows(Some(id))? {
            return Err(ThreadValidationError::NoMessage.into());
        }
        self.send_again(id)
    }

    fn send_again(&mut self, id: MessageId) -> Result<()> {
        let store = &self.shared.store;
        let (is_held, is_waiting) = store.with(|store| {
            Ok::<_, StoreError>((store.holds(self.thread, id)?, store.waits(self.thread, id)?))
        })?;
        let mut local = self.next_local();
        local.edits.send(id, None);
        let is_on_hold =
            is_waiting && (local.hold.why().is_some() || self.summary.archived.is_some());
        let releases = is_held || is_on_hold;
        let resumes = releases && self.hears_a_person(&mut local, false);
        let restored = self.summary.archived.filter(|_| releases);
        let restored = restored.map(|_| EventKind::Restored);
        let resumed = resumes.then_some(EventKind::Resumed);
        let sent = is_held.then_some(EventKind::MessageHeld { id, held: false });
        let tries_again = resumes && self.summary.sign_in.is_some();
        self.commit(Change {
            events: [restored, resumed, sent].into_iter().flatten().collect(),
            local: Some(local),
            ..Change::default()
        })?;
        self.tries_again |= tries_again;
        Ok(())
    }

    fn begin_edit(&mut self, id: MessageId, edit: EditId) -> Result<()> {
        let mut local = self.next_local();
        local.edits.begin(id, edit);
        self.pauses(id, local)
    }

    fn leave_edit(&mut self, id: MessageId, edit: EditId) -> Result<()> {
        let mut local = self.next_local();
        let would_only_lie_there = local.hold.why().is_some();
        local.edits.leave(id, edit, would_only_lie_there);
        self.pauses(id, local)
    }

    fn pauses(&mut self, id: MessageId, local: Local) -> Result<()> {
        let (was_paused, held) = (self.next_local().edits.pause(id), local.edits.pause(id));
        let changes = was_paused != held && self.knows(Some(id))?;
        let events = changes.then_some(EventKind::MessageHeld { id, held });
        self.commit(Change {
            events: events.into_iter().collect(),
            local: Some(local),
            ..Change::default()
        })
    }

    fn hears_a_person(&self, local: &mut Local, settles_new_task: bool) -> bool {
        local.unattended = false;
        local.is_free_again();
        local.new_task_is_settled = settles_new_task;
        local.hold.hears(true);
        self.summary.sign_in.is_some() || self.summary.goes_on_when_told()
    }

    fn take_back(&mut self, id: MessageId) -> Result<()> {
        let mut local = self.next_local();
        local.edits.forget(id);
        let store = &self.shared.store;
        let (events, items) = match store.with(|store| store.message(self.thread, id))? {
            Known::TakenBack => return Ok(()),
            Known::Came => (vec![EventKind::MessageRemoved { id }], vec![]),
            Known::Never => (vec![], vec![ItemChange::TakeBack(id)]),
        };
        self.commit(Change {
            events,
            items,
            local: Some(local),
            ..Change::default()
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "forwards every field of Command::Send"
    )]
    fn hear(
        &mut self,
        id: Option<MessageId>,
        content: Vec<Block>,
        device: Option<DeviceId>,
        from: Option<Sender>,
        artifact: Option<meh_proto::artifact::ArtifactMessageOrigin>,
        settles_new_task: bool,
        reply_to: Option<ReplyTo>,
        traceparent: Option<String>,
    ) -> Result<()> {
        let id = id.unwrap_or_else(|| MessageId::made_at(now_ms()));
        let from_a_person =
            meh_proto::event::Author::of(device, from.as_ref(), artifact.as_ref()).is_a_person();
        let reply_to = if from_a_person {
            self.shared
                .store
                .with(|store| replies::resolve(store, self.thread, reply_to, &content))?
        } else {
            None
        };
        let needs_sign_in = self.summary.sign_in.is_some();
        let mut local = self.next_local();
        let held = local.edits.pause(id);
        let resumes = !held && from_a_person && self.hears_a_person(&mut local, settles_new_task);
        if !from_a_person {
            local.hold.hears(false);
        }
        let said = EventKind::UserMessage {
            id,
            content,
            device: from_a_person.then_some(device).flatten(),
            queued: held
                || self.is_queued(ItemKind::Message { from_a_person }, resumes, &mut local),
            from,
            artifact: artifact.map(Box::new),
            reply_to,
        };
        if let Some(keeps_what_runs) = self.goes_now.remove(&id)
            && self.is_at_work()
            && !held
            && !local.hold.is_stopping()
        {
            let interrupt = || Interrupt::new(keeps_what_runs);
            local.interrupt.get_or_insert_with(interrupt);
        }
        let resumed = resumes.then_some(EventKind::Resumed);
        let paused = held.then_some(EventKind::MessageHeld { id, held });
        let change = Change {
            events: [resumed, Some(said), paused]
                .into_iter()
                .flatten()
                .collect(),
            local: Some(local),
            ..Change::default()
        };
        self.commit(change)?;
        self.traced.asked_by(traceparent);
        self.tries_again |= resumes && needs_sign_in;
        Ok(())
    }

    fn what_it_was_told(&self, question: QuestionId) -> Option<(String, bool)> {
        let (store, id) = (&self.shared.store, question.to_string());
        let ended = store.with(|store| store.how_it_ended(self.thread, &id));
        match ended.ok()?? {
            EventKind::Answered { answer, .. } => Some((answer, false)),
            EventKind::QuestionWithdrawn {
                question,
                dismissed: true,
                ..
            } => Some((item_text::format_dismissed(&question, None), true)),
            _ => None,
        }
    }

    fn was_answered_so(
        &self,
        question: QuestionId,
        answer: &str,
        from: Option<&Sender>,
    ) -> Result<bool> {
        let (store, id) = (&self.shared.store, question.to_string());
        let ended = store.with(|store| store.how_it_ended(self.thread, &id))?;
        let thread = |from: Option<&Sender>| from.map(|from| from.thread);
        Ok(matches!(
            ended,
            Some(EventKind::Answered { answer: before, from: by, .. })
                if before.trim() == answer.trim() && thread(by.as_ref()) == thread(from)
        ))
    }

    async fn hear_the_answer(
        &mut self,
        question: QuestionId,
        answer: String,
        device: DeviceId,
        from: Option<Sender>,
        splits_off: Option<EventKind>,
    ) -> Result<()> {
        if self.summary.question != Some(question) {
            return match self.was_answered_so(question, &answer, from.as_ref())? {
                true => Ok(()),
                false => Err(ThreadValidationError::NoQuestion.into()),
            };
        }
        let is_native = self.holds_its_turn(question);
        let (asked, offer) = self.shared.asked(self.thread)?;
        let from_a_person = from.is_none();
        if !from_a_person {
            let asks = self.shared.store.with(|store| store.asks(self.thread))?;
            if asks.is_none_or(|asks| asks.only_the_person) {
                return Err(WorkerError::OnlyThePerson);
            }
        }
        if self.local.native_form == Some(question) && !is_native {
            return Err(WorkerError::NotRunning);
        }
        if self.local.elicitation == Some(question) {
            let event = EventKind::Answered {
                id: question,
                answer: answer.clone(),
                device,
                queued: false,
                from,
            };
            return self.answer_form(event, Some(&answer));
        }
        let runs_elsewhere = offer
            .as_ref()
            .is_some_and(|offer| answer == offer.new_choice());
        let mut local = self.next_local();
        local.started_suggestions.remove(&question.to_string());
        if !runs_elsewhere {
            local.hold.hears(from_a_person);
        }
        if from_a_person {
            local.tries.clear();
        }
        if from_a_person && !runs_elsewhere && !is_native {
            local.is_free_again();
            local.new_task_is_settled |= offer.is_some();
        }
        let waits_its_turn = !is_native && !runs_elsewhere;
        let queued =
            waits_its_turn && self.is_queued(ItemKind::Answer { from_a_person }, false, &mut local);
        let id = items::answer(question);
        let answered = EventKind::Answered {
            id: question,
            answer: answer.clone(),
            device,
            queued,
            from: from.clone(),
        };
        let change = Change {
            events: [answered].into_iter().chain(splits_off).collect(),
            items: vec![ItemChange::Put {
                item: NewItem {
                    id: Id::Is(id.clone()),
                    body: Body::Answer {
                        question,
                        asked,
                        offer: offer.map(Box::new),
                        answer: answer.clone(),
                        queued,
                        from,
                    },
                    starts: !runs_elsewhere,
                },
                shown_by: Some(0),
            }],
            local: Some(local),
            ..Change::default()
        };
        match is_native {
            true => {
                self.answers_in_its_turn(question, &answer, id, false, change)
                    .await
            }
            false => self.commit(change),
        }
    }

    fn was_told_so(&self, request: SecretRequestId, value: Option<&Hidden>) -> Result<bool> {
        let (store, id) = (&self.shared.store, request.to_string());
        let ended = store.with(|store| store.how_it_ended(self.thread, &id))?;
        Ok(match (ended, value) {
            (Some(EventKind::SecretDeclined { .. }), None) => true,
            (Some(EventKind::SecretGiven { name, .. }), Some(value)) => {
                let files = self.shared.files.get();
                files.is_some_and(|files| files.has_secret(self.thread, &name, value))
            }
            _ => false,
        })
    }

    async fn take_secret(
        &mut self,
        request: SecretRequestId,
        value: Option<Hidden>,
        device: DeviceId,
    ) -> Result<()> {
        let value = value.map(as_its_file_has_it);
        let open = self.summary.secret.clone().filter(|its| its.id == request);
        let Some(SecretRequest {
            id, name, minutes, ..
        }) = open
        else {
            return match self.was_told_so(request, value.as_ref())? {
                true => Ok(()),
                false => Err(WorkerError::NoSecretRequest),
            };
        };
        if value.as_ref().is_some_and(|value| value.0.is_empty()) {
            return Err(ThreadValidationError::EmptyMessage.into());
        }
        let until_ms = now_ms() + u64::from(minutes) * MINUTE_MS;
        let kept = match value {
            Some(value) => {
                let path = self.save_secret(&name, value, until_ms).await?;
                Some(Kept { path, until_ms })
            }
            None => None,
        };
        let mut local = self.next_local();
        local.hold.hears(true);
        local.is_free_again();
        let what = ItemKind::Answer {
            from_a_person: true,
        };
        self.is_queued(what, false, &mut local);
        let told = match kept.clone() {
            Some(Kept { path, until_ms }) => EventKind::SecretGiven {
                id,
                name: name.clone(),
                device,
                path,
                until_ms,
            },
            None => EventKind::SecretDeclined {
                id,
                name: name.clone(),
                device,
            },
        };
        let is_kept = kept.is_some();
        let body = Body::Secret {
            id,
            name: name.clone(),
            kept,
        };
        let saved = self.commit(Change {
            events: vec![told],
            items: vec![ItemChange::Put {
                item: NewItem {
                    id: Id::Is(items::secret(id)),
                    body,
                    starts: true,
                },
                shown_by: Some(0),
            }],
            local: Some(local),
            ..Change::default()
        });
        if saved.is_err()
            && is_kept
            && let Some(files) = self.shared.files.get()
        {
            files.forget_secret(self.thread, &name)?;
        }
        saved
    }

    async fn save_secret(&mut self, name: &str, value: Hidden, until_ms: u64) -> Result<String> {
        let files = self.shared.files.get().cloned();
        let files = files.ok_or_else(|| std::io::Error::other("there's no place for files"))?;
        let (thread, name) = (self.thread, name.to_owned());
        let save = move || files.save_secret(thread, &name, &value, until_ms);
        let path = meh_telemetry::blocking(save).await??;
        Ok(path.display().to_string())
    }

    pub(super) fn forget_secrets(&self) {
        let (files, thread) = (self.shared.files.get(), self.thread);
        if let Some(Err(error)) = files.map(|files| files.forget_secrets(thread)) {
            meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't delete a thread's secrets");
        }
    }

    fn is_queued(&self, what: ItemKind, resumes: bool, local: &mut Local) -> bool {
        let mut thread = self.thread_snapshot(&self.pending_inbox_items(), local, false);
        if resumes {
            thread.state = RunnerState::Resting;
        }
        let arrival = arrives(thread, what);
        if let EnqueueOutcome::Waits(why) = arrival {
            local.hold.set(why);
        }
        arrival != EnqueueOutcome::Starts
    }

    pub(super) fn has_ended(&self) -> bool {
        self.unsaved.as_ref().is_some_and(Unsaved::ends_the_turn)
    }

    fn is_running(&self) -> bool {
        self.summary.as_stored().running && !self.has_ended()
    }

    pub(super) fn leave_process(&mut self) -> Option<UsageTotals> {
        let was_closing = self.process.is_closing();
        let counted = self.process.leave();
        if !was_closing && self.process.is_closing() {
            self.closing_at = Some(Instant::now());
        }
        counted
    }

    async fn delete(&mut self) -> Result<()> {
        self.finish_unpacking().await;
        self.halt().await;
        let mut ends = self.clear_background_work(None);
        if self.summary.as_stored().running {
            let mut local = self.next_local();
            let (choice, usage) = self.settle_forced_usage(&mut local);
            ends.turn_choice = Some(choice);
            ends.events.push(stopped(usage));
            ends.local = Some(local);
        }
        self.happened(ends);
        self.forget_secrets();
        let has_folder = !self.has_no_folder().await;
        self.habitat().discard(has_folder).await?;
        let delete = |store: &mut Store| store.delete(self.thread, now_ms());
        let told = self.shared.store.with(delete)?;
        self.shared.tell(told);
        let _ = self.shared.updates.send(Update::Gone {
            thread: self.thread,
        });
        Ok(())
    }

    fn is_on_what_it_was_opened_with(&self) -> bool {
        let finished = self
            .shared
            .look_up(|reads| reads.turns_that_finished(self.thread));
        finished.is_ok_and(|finished| finished + usize::from(self.is_running()) <= 1)
    }

    fn rename(&mut self, title: &str, agents_may_rename: bool) -> Result<()> {
        let mut local = self.next_local();
        local.names_its_branch |= !local.titled;
        (local.titled, local.agents_may_rename) = (true, agents_may_rename);
        let title = title.to_owned();
        self.commit(Change {
            events: vec![EventKind::Renamed { title }],
            local: Some(local),
            ..Change::default()
        })
    }

    fn named(&self, title: String) -> Change {
        if self.local.titled {
            return Change::default();
        }
        let mut local = self.next_local();
        (local.titled, local.agents_may_rename) = (true, true);
        local.names_its_branch = true;
        let is_new = title != self.summary.title;
        let renamed = is_new.then_some(EventKind::Renamed { title });
        Change {
            events: renamed.into_iter().collect(),
            local: Some(local),
            ..Change::default()
        }
    }

    async fn catch_up(&mut self) {
        while self.unsaved.is_none()
            && let Some(output) = self.process.already_said()
        {
            self.output(Some(output)).await;
        }
    }

    async fn output(&mut self, output: Option<SessionOutput>) {
        let run_id = self.process.run_id().map(str::to_owned);
        let profile = self.process.profile();
        self.output_for(run_id, profile, output, false).await;
    }

    async fn output_for(
        &mut self,
        source_run: Option<String>,
        source_profile: Option<ProfileId>,
        output: Option<SessionOutput>,
        closing: bool,
    ) {
        match output {
            Some(SessionOutput::Durable(NumberedOutput {
                seq,
                output,
                form,
                counted,
            })) => {
                let run_id = source_run;
                if let Some(run_id) = &run_id
                    && seq > 0
                {
                    let already = self
                        .next_local()
                        .run
                        .as_ref()
                        .is_some_and(|run| run.id == *run_id && run.acked >= seq);
                    if already {
                        self.shared.runtime.ack(run_id, seq);
                        return;
                    }
                    self.pending_ack = Some((run_id.clone(), seq));
                }
                match output {
                    DurableOutput::Event(mut kind) => {
                        self.shared.media.describe(kind.content_mut()).await;
                        self.agent_did(kind, form, counted);
                    }
                    DurableOutput::Session(session) => {
                        if self.next_local().session.as_deref() != Some(session.as_str()) {
                            let mut local = self.next_local();
                            local.leave_session();
                            local.session = Some(session.clone());
                            if self.process.run_id() == run_id.as_deref() {
                                self.process.set_session_id(session);
                                self.process.changed_session(local.counted.clone());
                            }
                            self.happened(Change {
                                events: self.forgets_the_context().into_iter().collect(),
                                local: Some(local),
                                ..Change::default()
                            });
                        }
                    }
                    DurableOutput::HasNoPlans(has_none) => {
                        let mut local = self.next_local();
                        local.has_no_plans = has_none;
                        self.keep(local);
                    }
                    DurableOutput::Title(title) => {
                        if self.is_on_what_it_was_opened_with() {
                            let named = self.named(title);
                            self.happened(named);
                        }
                    }
                    DurableOutput::SignedOut => {
                        let signed_out = self.signed_out();
                        self.record(signed_out);
                    }
                    DurableOutput::Heard { handover, is_saved } => {
                        self.mark_handover_heard(handover, is_saved)
                    }
                    DurableOutput::Dropped(handover) => self.handle_handover_dropped(handover),
                    DurableOutput::Ended { error } => {
                        self.process.has_ended();
                        if !closing {
                            self.agent_died(error);
                        }
                    }
                    DurableOutput::SendFailed {
                        handover,
                        is_steer,
                        error,
                    } => self.send_failed(handover, is_steer, error),
                    DurableOutput::AnswerFailed { question, error } => {
                        self.refused_an_answer(question, &error);
                    }
                }
                if let Some((run_id, seq)) = self.pending_ack.take() {
                    let saved = self
                        .next_local()
                        .run
                        .as_ref()
                        .is_some_and(|run| run.id == run_id && run.acked >= seq);
                    if !saved {
                        let mut local = self.next_local();
                        local.run = Some(SavedRun {
                            id: run_id,
                            acked: seq,
                        });
                        self.keep(local);
                    }
                }
            }
            Some(SessionOutput::Ephemeral(output)) => match output {
                EphemeralOutput::Live(live) => {
                    if let Some(live) = self.shared.record_live(self.thread, &live) {
                        let _ = self.shared.updates.send(Update::Live {
                            thread: self.thread,
                            live,
                        });
                    }
                }
                EphemeralOutput::Quota(readings) => {
                    let profile = source_profile.unwrap_or(self.summary.profile);
                    {
                        let mut quotas = self.shared.quotas.lock().unwrap();
                        keep_newest(quotas.entry(profile).or_default(), readings.clone());
                    }
                    let _ = self
                        .shared
                        .updates
                        .send(Update::Quota { profile, readings });
                }
                EphemeralOutput::Capabilities(capabilities) => {
                    if self.process.run_id() == source_run.as_deref() {
                        self.process.set_capabilities(capabilities);
                    }
                }
                EphemeralOutput::ToolDone => {
                    self.shared.tool_done_counted(self.thread);
                    self.holds_a_step = true;
                    self.did_something = true;
                    self.look_soon(true);
                }
            },
            None if !closing => self.agent_died(None),
            None => {}
        }
    }

    fn send_failed(&mut self, handover: String, is_steer: bool, error: NotSent) {
        if !self.handed.contains(&handover) {
            return;
        }
        if is_steer {
            if error == NotSent::Unsure {
                return;
            }
            self.happened(Change {
                items: vec![ItemChange::ComeBack {
                    handover,
                    is_doubtful: false,
                }],
                ..Change::default()
            });
            return self.look_soon(false);
        }
        if error == NotSent::Unsure {
            self.look_soon(false);
            return self.handle_agent_disconnect(None);
        }
        if error == NotSent::Stopped {
            let change = requeue_handover_and_withdraw_history(&handover);
            self.happened(change);
            self.look_soon(false);
            return self.detach_agent();
        }
        let mut local = self.next_local();
        local.hold.set(WaitsForYou::Failed);
        let (choice, usage) = self.settle_forced_usage(&mut local);
        let mut change = requeue_handover_and_withdraw_history(&handover);
        change.turn_choice = Some(choice);
        change.events.push(failed(&error.to_string(), usage));
        change.local = Some(local);
        self.happened(change);
    }

    fn agent_died(&mut self, error: Option<String>) {
        if self.process.fresh().is_some() {
            return self.handle_startup_exit(error);
        }
        self.handle_agent_disconnect(error);
        self.look_soon(false);
    }

    fn replaying_native_question(&self, id: QuestionId) -> bool {
        self.reconciling()
            && self.summary.question == Some(id)
            && self.local.elicitation != Some(id)
            && matches!(self.shared.store.with(|store| store.last_of(self.thread, "asked")),
                Ok(Some(Event { kind: EventKind::Asked { id: asked, blocks: true, .. }, .. })) if asked == id)
    }

    fn agent_did(&mut self, mut kind: EventKind, form: bool, counted: Option<Box<UsageTotals>>) {
        if let EventKind::QuestionWithdrawn {
            id,
            dismissed: false,
            ..
        } = &kind
            && (self.native == Some(*id)
                || self.next_local().native_form == Some(*id)
                || self.replaying_native_question(*id))
        {
            self.native.take_if(|current| current == id);
            if self.summary.question == Some(*id) {
                let (question, _) = self.shared.asked(self.thread).unwrap_or_default();
                self.record(EventKind::QuestionWithdrawn {
                    id: *id,
                    question,
                    dismissed: false,
                });
            }
            return;
        }
        if !agent_events::is_allowed_agent_event(&kind) {
            tracing::warn!("gen_ai.conversation.id" = %self.thread, "an agent said what only meh says");
            return;
        }
        for block in kind.content_mut() {
            if let meh_proto::content::Block::ResourceLink { resource, .. } = block {
                *resource = None;
            }
        }
        if let EventKind::Step(step) = &mut kind
            && let Some(mcp) = step.mcp.as_deref()
            && let meh_proto::event::StepMcpSource::Server { name } = &mcp.source
            && let Some(resolve) = self.shared.resource_origin_resolver.get()
        {
            for block in &mut step.result {
                if let meh_proto::content::Block::ResourceLink { uri, resource, .. } = block {
                    *resource = resolve(self.thread, name, &mcp.tool, uri);
                }
            }
        }
        if let EventKind::Step(step) = &mut kind
            && let Some(mcp) = step.mcp.take()
            && matches!(mcp.source, meh_proto::event::StepMcpSource::Server { .. })
        {
            let fallback_input = mcp.input.clone();
            let resolved = self
                .shared
                .mcp_resolver
                .get()
                .and_then(|resolve| resolve(self.thread, *mcp));
            step.mcp = resolved
                .or_else(|| {
                    let stored = self
                        .shared
                        .store
                        .with(|store| store.step_mcp(self.thread, &step.id))
                        .ok()
                        .flatten()?;
                    Some(meh_proto::event::StepMcp {
                        source: stored.source,
                        tool: stored.tool,
                        input: meh_proto::event::StepMcp::bounded_input(fallback_input),
                    })
                })
                .map(Box::new);
        }
        let mut local = self.next_local();
        if matches!(kind, EventKind::TurnStarted) && local.accounting.choice.is_none() {
            local.accounting.begin(self.summary.choice.clone());
        }
        if let EventKind::Responded(response) = &kind {
            local.accounting.observe(response);
        }
        let mut change = Change::default();
        let changes_what_comes_next = matches!(
            kind,
            EventKind::TurnStarted
                | EventKind::TurnFinished { .. }
                | EventKind::Background { .. }
                | EventKind::Paused { .. }
        );
        if changes_what_comes_next {
            self.look_soon(false);
        }
        if matches!(kind, EventKind::Paused { .. }) {
            local.hold.next_turn_is_free = self.is_running() && !local.hold.is_stopping();
            change.items = self.drops_its_interrupt(&mut local);
        }
        if kind == EventKind::TurnStarted && self.goes_on_by_a_plan() {
            local.wakes += 1;
        }
        match &kind {
            EventKind::TurnStarted => self.did_something = false,
            EventKind::Step(step) => self.did_something |= step.id != SETUP_STEP,
            _ => {}
        }
        match &kind {
            EventKind::TurnStarted if local.starts_over => {
                local.starts_over = false;
                change.events = vec![kind, self.why_it_started_over()];
                change.events.extend(self.forgets_the_context());
            }
            EventKind::ContextUsed(used) => {
                let before = self.summary.context.as_ref();
                if before != Some(&used.clone().or_window_of(before)) {
                    change.events.push(kind);
                }
            }
            EventKind::Compacted => {
                change.and(self.confirm_heard_handovers(&mut local));
                change.events.push(kind);
            }
            EventKind::TurnFinished { end, usage, .. } => {
                let goes_on = self.goes_on_after(end, &mut local, &mut change);
                change.and(self.confirm_heard_handovers(&mut local));
                change.and(self.mark_answers_heard());
                let (reported_choice, settled_usage) =
                    local.accounting.finish_reported(usage, counted.is_some());
                let turn_choice = reported_choice.unwrap_or_else(|| self.summary.choice.clone());
                let synced = counted.is_some();
                match counted {
                    Some(total) => local.counted = *total,
                    None => local.counted.add(&settled_usage),
                }
                change.and(self.discard_empty_new_session(&mut local));
                if synced {
                    self.process.counts_from(local.counted.clone());
                }
                let went_well = *end == TurnEnd::Finished;
                let was_for_the_goal = local.goal_turns.is_for_the_goal();
                local.goal_turns.finishes(self.did_something);
                let question = local.asks.take().filter(|_| went_well);
                let secret = local.needs_secret.take().filter(|_| went_well);
                let asks = question.is_some() || secret.is_some();
                let asked = self.shows_or_holds_back(&mut local, question, secret);
                change
                    .events
                    .extend(self.finished_plan().filter(|_| went_well));
                let stuck = self.gets_stuck(&local, end).filter(|_| !asks && !goes_on);
                let is_wake_up = local.wakes > 0 && !was_for_the_goal;
                let nothing_for_you = went_well
                    && !asks
                    && stuck.is_none()
                    && !was_for_the_goal
                    && self.is_quiet_turn(is_wake_up);
                change.events.extend(asked);
                change.events.extend(stuck);
                change.turn_choice = Some(turn_choice);
                change.events.push(EventKind::TurnFinished {
                    end: end.clone(),
                    usage: settled_usage,
                    nothing_for_you,
                    goes_on,
                });
                if self.summary.sign_in.is_some() {
                    change.and(self.clear_background_work(None));
                    self.leave_process();
                }
            }
            EventKind::Step(step) => {
                if step.status != StepStatus::Running && step.helper.is_none() {
                    self.look_soon(true);
                }
                change.events.push(kind);
            }
            EventKind::Asked {
                id, blocks: true, ..
            } => {
                if local.is_unattended_now() {
                    self.auto_dismiss.push(*id);
                } else {
                    self.native = Some(*id);
                    local.native_form = form.then_some(*id);
                    change.events.push(kind);
                }
            }
            EventKind::Asked {
                id,
                question,
                choices,
                pick,
                blocks: false,
                offer,
            } => {
                if !local.is_unattended_now() {
                    let question = Question {
                        id: *id,
                        text: question.clone(),
                        choices: choices.clone(),
                        pick: *pick,
                        offer: offer.clone(),
                    };
                    let asked = self.asks(&mut local, question);
                    change.events.extend(asked);
                }
            }
            _ => change.events.push(kind),
        }
        change.local = Some(local);
        self.happened(change);
    }

    fn forgets_the_context(&self) -> Option<EventKind> {
        let used = self.summary.context.as_ref();
        let is_known = used.is_some_and(|used| used != &ContextUsed::default());
        is_known.then(|| EventKind::ContextUsed(ContextUsed::default()))
    }

    fn goes_on_by_a_plan(&self) -> bool {
        if self.is_running() || self.was_told() {
            return false;
        }
        let planned = self.summary.wake_ups.iter().filter_map(|it| it.at_ms);
        let is_due = |at: u64| at <= now_ms() + MAY_BE_EARLY_MS;
        !self.summary.waits_for_its_background() || planned.min().is_some_and(is_due)
    }

    fn is_quiet_turn(&self, is_wake_up: bool) -> bool {
        let still_waiting = !self.summary.waits.is_empty()
            || !self.summary.wake_ups.is_empty()
            || self.summary.waits_for_its_background();
        let turn = self.shared.store.with(|store| store.this_turn(self.thread));
        log_error("couldn't read a turn", turn)
            .is_some_and(|turn| is_quiet_turn(&turn, is_wake_up, still_waiting))
    }

    fn finished_plan(&self) -> Option<EventKind> {
        let goes_on = self.summary.goal.is_some()
            || self.summary.asks_something()
            || self.next_local().asks.is_some()
            || self.next_local().needs_secret.is_some()
            || !self.summary.waits.is_empty()
            || !self.summary.wake_ups.is_empty()
            || self.summary.permission.is_some()
            || self.summary.waits_for_its_background();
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
        let may_resume =
            !self.is_behind() && self.account_is_ready() && !self.is_stopped_by_its_agent();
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
        let goes_on = says_so.then(|| self.queue_resume_item(why));
        self.happened(Change {
            events: vec![EventKind::Resumed],
            items: goes_on.into_iter().collect(),
            local: Some(local),
            ..Change::default()
        });
        self.look_soon(false);
    }

    pub(super) fn is_already_ended(&self, run_id: &str, last_seq: u64) -> bool {
        self.local
            .run
            .as_ref()
            .is_some_and(|run| run.id == run_id && run.acked >= last_seq)
    }

    pub(super) fn has_setup(&self) -> bool {
        self.local.setup.is_some()
    }

    pub(super) fn can_attach_cleanup(&self) -> bool {
        !self.local.removed && (self.summary.archived.is_some() || self.is_over())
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
