use super::{Actor, CLOSES_WITHIN};
use crate::{
    adapter::{Catalog, Launch, NotStarted, Prepared},
    install::Program,
    runner::{
        AttachedSession, Capabilities, CloseOutcome, CloseWhen, InterruptOutcome, ProgramMatch,
        RunId, Runtime, Session, SessionOutput, StartResult, transport::CONNECTION_CLOSED,
    },
};
use meh_link::release::Version;
use meh_proto::{
    id::{ProfileId, ThreadId},
    profile::Harness,
    usage_totals::UsageTotals,
};
use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Waker},
    time::Duration,
};
use tokio::sync::{mpsc::UnboundedReceiver, watch};
use tokio::time::timeout;
use tracing::Instrument;

pub(super) const MOST_CLOSE_ATTEMPTS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CloseAgentOutcome {
    Busy,
    Done,
    Retrying,
    GaveUp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClosingAction {
    Close(CloseWhen),
    End {
        interrupt_if_read: bool,
        has_unread: bool,
        stop_all: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CloseResult {
    Gone,
    Busy,
    Proven { run_id: RunId, last_seq: u64 },
    LegacyClosed,
    Unproven(String),
}

type ClosingTask = Pin<Box<dyn Future<Output = CloseResult> + Send>>;

struct Closing {
    runs: Box<Runs>,
    action: ClosingAction,
    active_action: Option<ClosingAction>,
    task: Option<ClosingTask>,
    ready_result: Option<CloseResult>,
    proof: Option<(RunId, u64)>,
    attempts: usize,
    gave_up: bool,
    reported_gave_up: bool,
    rejected: bool,
    detached: bool,
    outputs_open: bool,
    leaving: Option<watch::Sender<()>>,
}

impl Closing {
    fn new(runs: Box<Runs>, action: ClosingAction, rejected: bool) -> Self {
        Self {
            runs,
            action,
            active_action: None,
            task: None,
            ready_result: None,
            proof: None,
            attempts: 0,
            gave_up: false,
            reported_gave_up: false,
            rejected,
            detached: false,
            outputs_open: true,
            leaving: None,
        }
    }

    fn spawn(&mut self, action: ClosingAction) {
        let session = self.runs.session.clone();
        let run_id = self.runs.run_id.clone();
        let program_match = self.runs.program_match.clone();
        let future = async move {
            let result = match action {
                ClosingAction::Close(when) => timeout(CLOSES_WITHIN, session.close(when)).await,
                ClosingAction::End {
                    interrupt_if_read,
                    has_unread,
                    stop_all,
                } => {
                    timeout(
                        CLOSES_WITHIN,
                        session.end(interrupt_if_read, has_unread, stop_all, program_match),
                    )
                    .await
                }
            };
            map_close_result(run_id, result)
        };
        self.action = action;
        self.active_action = Some(action);
        self.proof = None;
        self.ready_result = None;
        self.task = Some(Box::pin(future));
    }

    fn poll_once(&mut self) {
        if self.ready_result.is_some() {
            return;
        }
        let Some(task) = self.task.as_mut() else {
            return;
        };
        let mut context = Context::from_waker(Waker::noop());
        if let Poll::Ready(result) = task.as_mut().poll(&mut context) {
            self.task = None;
            self.ready_result = Some(result);
        }
    }

    fn finish_result(&mut self, result: CloseResult) -> Option<(CloseResult, ClosingAction)> {
        self.task = None;
        let active = self.active_action.take().unwrap_or(self.action);
        if matches!(result, CloseResult::Busy) {
            if matches!(self.action, ClosingAction::End { .. }) {
                self.attempts = 0;
                self.gave_up = false;
                let action = self.action;
                self.spawn(action);
                return None;
            }
            return Some((result, self.action));
        }
        if needs_new_action(active, self.action) {
            self.attempts = 0;
            self.gave_up = false;
            let action = self.action;
            self.spawn(action);
            return None;
        }
        if let CloseResult::Proven { run_id, last_seq } = &result {
            self.proof = Some((run_id.clone(), *last_seq));
            self.gave_up = false;
        }
        Some((result, self.action))
    }
}
fn map_close_result(
    run_id: String,
    result: Result<Result<CloseOutcome, String>, tokio::time::error::Elapsed>,
) -> CloseResult {
    match result {
        Err(_) => CloseResult::Unproven("the runner didn't answer in time".to_owned()),
        Ok(Err(error)) if error == CONNECTION_CLOSED => CloseResult::LegacyClosed,
        Ok(Err(error)) => CloseResult::Unproven(error),
        Ok(Ok(CloseOutcome::Busy)) => CloseResult::Busy,
        Ok(Ok(CloseOutcome::Closed | CloseOutcome::NotFound)) => CloseResult::LegacyClosed,
        Ok(Ok(CloseOutcome::Proven {
            run_id: proof_run,
            last_seq,
        })) if proof_run == run_id => CloseResult::Proven {
            run_id: proof_run,
            last_seq,
        },
        Ok(Ok(CloseOutcome::Proven { .. })) => {
            CloseResult::Unproven("its runner named a different run".to_owned())
        }
        Ok(Ok(CloseOutcome::Unproven { reason })) => CloseResult::Unproven(reason),
    }
}

fn needs_new_action(active: ClosingAction, wanted: ClosingAction) -> bool {
    active != wanted
        && (matches!(active, ClosingAction::End { .. })
            || matches!(wanted, ClosingAction::End { .. }))
}

pub(in crate::worker) const STARTS_WITHIN: Duration = Duration::from_secs(15 * 60);

type Starting = Pin<Box<dyn Future<Output = Start> + Send>>;

pub(super) type Start = Result<Started, String>;

pub(super) struct Started {
    outcome: PreparedStart,
    starts_over: bool,
}

enum PreparedStart {
    Started(Box<Runs>),
    NotSignedIn,
}

#[derive(Default)]
pub(super) struct Process {
    state: State,
    says_when_blocked: bool,
    leaving: Option<watch::Receiver<()>>,
}

#[derive(Default)]
enum State {
    #[default]
    Gone,
    Starting(Starting),
    Runs(Box<Runs>),
    Closing(Box<Closing>),
}

struct Runs {
    run_id: RunId,
    runner_id: String,
    session: Arc<dyn Session>,
    session_id: String,
    capabilities: Capabilities,
    harness: Harness,
    profile: Option<ProfileId>,
    program_version: Option<Version>,
    program_match: Option<ProgramMatch>,
    paid_with: Option<String>,
    env_hash: Option<String>,
    _hold: Option<Program>,
    outputs: UnboundedReceiver<SessionOutput>,
    fresh: Option<Fresh>,
    accounting: SessionAccounting,
    has_ended: bool,
}

#[derive(Default)]
struct SessionAccounting {
    crash_checkpoint: Option<UsageTotals>,
}

impl SessionAccounting {
    fn set_crash_checkpoint(&mut self, baseline: UsageTotals) {
        self.crash_checkpoint = Some(baseline);
    }

    fn closed_cleanly(&mut self) {
        self.crash_checkpoint = None;
    }

    fn disconnected(&mut self) -> Option<UsageTotals> {
        self.crash_checkpoint.take()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Fresh {
    pub(super) starts_over: bool,
}

pub(super) enum Next {
    Started(Start),
    Said(Option<Box<SessionOutput>>),
    Closed {
        result: CloseResult,
        action: ClosingAction,
    },
}

async fn start_one(
    catalog: &dyn Catalog,
    runtime: &dyn Runtime,
    launch: Launch,
) -> Result<PreparedStart, NotStarted> {
    let (profile, resume) = (launch.profile, launch.resume.clone());
    let Prepared::Ready {
        spec,
        program_match,
        hold,
    } = catalog.prepare(launch).await?
    else {
        return Ok(PreparedStart::NotSignedIn);
    };
    let (thread, harness, program_version) = (spec.thread, spec.harness, spec.program.version);
    let paid_with = spec.paid_with.clone();
    let env_hash = Some(spec.sign_in.env_hash());
    match runtime.start_session(*spec, program_match.clone()).await {
        Ok(StartResult::Started(started)) => Ok(PreparedStart::Started(Box::new(Runs {
            run_id: started.run_id,
            runner_id: started.runner_id,
            session: Arc::from(started.session),
            session_id: started.id,
            capabilities: started.capabilities,
            harness,
            profile: Some(profile),
            program_version,
            program_match,
            paid_with,
            env_hash,
            _hold: hold,
            outputs: started.outputs,
            fresh: None,
            accounting: SessionAccounting::default(),
            has_ended: false,
        }))),
        Ok(StartResult::NotSignedIn) => Ok(PreparedStart::NotSignedIn),
        Ok(StartResult::SessionGone) => match resume {
            Some(session) => Err(catalog.why_session_gone(thread, profile, session).await?),
            None => Err(NotStarted::SessionGone),
        },
        Ok(StartResult::Failed(error)) => Err(NotStarted::Because(error)),
        Err(error) => Err(NotStarted::Because(error)),
    }
}

fn runs_from_attached(attached: AttachedSession, counted: UsageTotals) -> Box<Runs> {
    let mut accounting = SessionAccounting::default();
    accounting.set_crash_checkpoint(counted);
    Box::new(Runs {
        run_id: attached.run_id,
        runner_id: attached.runner_id,
        session: Arc::from(attached.session),
        session_id: attached.session_id,
        capabilities: attached.capabilities,
        harness: attached.harness,
        profile: attached.profile,
        program_version: attached.program_version,
        program_match: attached.program_match,
        paid_with: attached.paid_with,
        env_hash: attached.env_hash,
        _hold: None,
        outputs: attached.outputs,
        fresh: None,
        accounting,
        has_ended: false,
    })
}

impl Process {
    fn runs(&self) -> Option<&Runs> {
        match &self.state {
            State::Runs(runs) => Some(runs),
            State::Closing(closing) => Some(&closing.runs),
            State::Gone | State::Starting(_) => None,
        }
    }

    fn runs_mut(&mut self) -> Option<&mut Runs> {
        match &mut self.state {
            State::Runs(runs) => Some(runs),
            State::Closing(closing) => Some(&mut closing.runs),
            State::Gone | State::Starting(_) => None,
        }
    }

    pub(super) fn session(&self) -> Option<&dyn Session> {
        self.runs().map(|runs| &*runs.session)
    }

    pub(super) fn run_id(&self) -> Option<&str> {
        self.runs().map(|runs| runs.run_id.as_str())
    }

    pub(super) fn attach(&mut self, attached: AttachedSession, counted: UsageTotals) {
        self.says_when_blocked = attached.capabilities.says_when_blocked;
        self.state = State::Runs(runs_from_attached(attached, counted));
    }

    fn watch_closing(&mut self, closing: &mut Closing) {
        if !self.is_leaving() {
            let (tx, rx) = watch::channel(());
            self.leaving = Some(rx);
            closing.leaving = Some(tx);
        }
    }

    pub(super) fn reject(&mut self, attached: AttachedSession, counted: UsageTotals) {
        self.says_when_blocked = attached.capabilities.says_when_blocked;
        let ended = attached.ended;
        let last_seq = attached.last_seq;
        let runs = runs_from_attached(attached, counted);
        let action = ClosingAction::End {
            interrupt_if_read: false,
            has_unread: false,
            stop_all: false,
        };
        let mut closing = Closing::new(runs, action, true);
        self.watch_closing(&mut closing);
        if ended {
            let run_id = closing.runs.run_id.clone();
            closing.active_action = Some(action);
            closing.ready_result = Some(CloseResult::Proven { run_id, last_seq });
        } else {
            closing.spawn(action);
        }
        self.state = State::Closing(Box::new(closing));
    }

    pub(super) fn profile(&self) -> Option<ProfileId> {
        self.runs().and_then(|runs| runs.profile)
    }

    pub(super) fn session_id(&self) -> Option<String> {
        self.runs().map(|runs| runs.session_id.clone())
    }

    pub(super) fn set_session_id(&mut self, session_id: String) {
        if let Some(runs) = self.runs_mut() {
            runs.session_id = session_id;
        }
    }

    pub(super) fn can(&self) -> Option<Capabilities> {
        self.runs().map(|runs| runs.capabilities)
    }

    pub(super) fn set_capabilities(&mut self, capabilities: Capabilities) {
        if let Some(runs) = self.runs_mut() {
            runs.capabilities = capabilities;
            self.says_when_blocked = capabilities.says_when_blocked;
        }
    }

    pub(super) fn says_when_blocked(&self) -> bool {
        self.says_when_blocked
    }

    pub(super) fn is_gone(&self) -> bool {
        matches!(self.state, State::Gone)
    }

    pub(super) fn is_starting(&self) -> bool {
        matches!(self.state, State::Starting(_))
    }

    pub(super) fn is_running(&self) -> bool {
        matches!(self.state, State::Runs(_))
    }

    pub(super) fn fresh(&self) -> Option<Fresh> {
        self.runs()?.fresh
    }

    pub(super) fn is_in_use(&self) -> bool {
        self.is_running() && self.fresh().is_none()
    }

    pub(super) fn has_exited(&self) -> bool {
        matches!(&self.state, State::Runs(runs) if runs.outputs.is_closed())
    }

    pub(super) fn is_closing(&self) -> bool {
        matches!(self.state, State::Closing(_))
    }

    pub(super) fn has_closing_task(&self) -> bool {
        matches!(&self.state, State::Closing(closing) if closing.task.is_some())
    }

    pub(super) fn closing_proof(&self) -> Option<(RunId, u64)> {
        match &self.state {
            State::Closing(closing) => closing.proof.clone(),
            _ => None,
        }
    }

    pub(super) fn closing_rejected(&self) -> bool {
        matches!(&self.state, State::Closing(closing) if closing.rejected)
    }

    pub(super) fn closing_is_detached(&self) -> bool {
        matches!(&self.state, State::Closing(closing) if closing.detached)
    }

    pub(super) fn closing_gave_up(&self) -> bool {
        matches!(&self.state, State::Closing(closing) if closing.gave_up)
    }

    pub(super) fn closing_action(&self) -> Option<ClosingAction> {
        match &self.state {
            State::Closing(closing) => Some(closing.action),
            _ => None,
        }
    }

    pub(super) fn restore_busy(&mut self) {
        if let State::Closing(closing) = std::mem::replace(&mut self.state, State::Gone) {
            self.state = State::Runs(closing.runs);
        }
    }

    pub(super) fn record_close_failure(&mut self) -> bool {
        let Some(closing) = self.closing_mut() else {
            return false;
        };
        closing.attempts += 1;
        if closing.attempts >= MOST_CLOSE_ATTEMPTS {
            closing.gave_up = true;
            true
        } else {
            false
        }
    }

    fn closing_mut(&mut self) -> Option<&mut Closing> {
        match &mut self.state {
            State::Closing(closing) => Some(closing),
            _ => None,
        }
    }

    pub(super) fn take_gave_up_report(&mut self) -> bool {
        let Some(closing) = self.closing_mut() else {
            return false;
        };
        if closing.gave_up && !closing.reported_gave_up {
            closing.reported_gave_up = true;
            true
        } else {
            false
        }
    }

    pub(super) fn closed_cleanly(&mut self, run_id: &str) {
        if self.run_id() != Some(run_id) {
            return;
        }
        match std::mem::replace(&mut self.state, State::Gone) {
            State::Runs(mut runs) => {
                runs.accounting.closed_cleanly();
            }
            State::Closing(mut closing) => {
                closing.runs.accounting.closed_cleanly();
            }
            _ => {}
        }
    }

    pub(super) fn has_said_more(&self) -> bool {
        self.runs().is_some_and(|runs| !runs.outputs.is_empty())
    }

    pub(super) fn launch(
        &mut self,
        catalog: Arc<dyn Catalog>,
        runtime: Arc<dyn Runtime>,
        first: Launch,
        anew: Launch,
    ) {
        let thread = first.thread;
        let stop_runtime = runtime.clone();
        let is_left = self.is_left();
        let launching = async move {
            is_left.await;
            let has_session = first.resume.is_some();
            let mut started = start_one(&*catalog, &*runtime, first).await;
            let starts_over = has_session && matches!(started, Err(NotStarted::SessionGone));
            if starts_over {
                started = start_one(&*catalog, &*runtime, anew).await;
            }
            let outcome = started.map_err(|error| error.to_string())?;
            Ok(Started {
                outcome,
                starts_over,
            })
        };
        let starting = async move {
            let started = tokio::time::timeout(STARTS_WITHIN, launching).await;
            if let Ok(started) = started {
                return started;
            }
            let _ = stop_runtime.stop_processes(&[thread], None).await;
            let minutes = STARTS_WITHIN.as_secs() / 60;
            Err(format!(
                "The agent hadn't started after {minutes} minutes, so meh stopped it"
            ))
        };
        self.says_when_blocked = false;
        self.state = State::Starting(Box::pin(starting.in_current_span()));
    }

    fn is_there(&mut self, mut its: Box<Runs>, starts_over: bool) {
        its.fresh = Some(Fresh { starts_over });
        self.says_when_blocked = its.capabilities.says_when_blocked;
        self.state = State::Runs(its);
    }

    pub(super) fn is_told_the_first(&mut self, counted: UsageTotals) {
        if let Some(runs) = self.runs_mut() {
            runs.fresh = None;
            runs.accounting.set_crash_checkpoint(counted);
        }
    }

    pub(super) fn counts_from(&mut self, counted: UsageTotals) {
        if let Some(runs) = self.runs_mut() {
            runs.accounting.set_crash_checkpoint(counted);
        }
    }

    pub(super) fn changed_session(&mut self, counted: UsageTotals) {
        if let Some(runs) = self.runs_mut() {
            runs.accounting.set_crash_checkpoint(counted);
        }
    }

    pub(super) fn wants_replacement(
        &self,
        lacks_new_tools: bool,
        env_now: Option<String>,
        catalog: &dyn Catalog,
        runtime: &dyn Runtime,
    ) -> bool {
        self.runs().is_some_and(|runs| {
            let env_changed = runs
                .env_hash
                .as_ref()
                .zip(env_now)
                .is_some_and(|(before, now)| *before != now);
            let is_old = lacks_new_tools
                || env_changed
                || catalog.is_outdated(runs.harness, runs.program_version)
                || runtime.is_runner_old(&runs.runner_id);
            is_old && runs.fresh.is_none() && runs.outputs.is_empty()
        })
    }

    pub(super) fn is_paid_otherwise(&self, now: Option<String>) -> bool {
        let before = self.runs().and_then(|runs| runs.paid_with.as_ref());
        before.zip(now).is_some_and(|(before, now)| *before != now)
    }

    pub(super) fn already_said(&mut self) -> Option<SessionOutput> {
        self.runs_mut()?.outputs.try_recv().ok()
    }

    pub(super) async fn next(&mut self) -> Next {
        match &mut self.state {
            State::Gone => std::future::pending().await,
            State::Starting(starting) => {
                let start = starting.await;
                self.state = State::Gone;
                Next::Started(start)
            }
            State::Runs(runs) => match runs.outputs.recv().await {
                Some(output) => Next::Said(Some(Box::new(output))),
                None => Next::Said(None),
            },
            State::Closing(closing) => loop {
                if let Some(result) = closing.ready_result.take() {
                    match closing.finish_result(result) {
                        Some((result, action)) => {
                            return Next::Closed { result, action };
                        }
                        None => continue,
                    }
                }
                if closing.task.is_some() {
                    enum Event {
                        Done(CloseResult),
                        Output(Option<Box<SessionOutput>>),
                    }
                    let event = {
                        let Closing {
                            runs,
                            task,
                            outputs_open,
                            ..
                        } = &mut **closing;
                        if *outputs_open {
                            tokio::select! {
                                biased;
                                result = task.as_mut().unwrap() => Event::Done(result),
                                output = runs.outputs.recv() => {
                                    Event::Output(output.map(Box::new))
                                },
                            }
                        } else {
                            Event::Done(task.as_mut().unwrap().await)
                        }
                    };
                    match event {
                        Event::Output(Some(output)) => {
                            return Next::Said(Some(output));
                        }
                        Event::Output(None) => {
                            closing.outputs_open = false;
                        }
                        Event::Done(result) => match closing.finish_result(result) {
                            Some((result, action)) => {
                                return Next::Closed { result, action };
                            }
                            None => continue,
                        },
                    }
                } else if closing.outputs_open {
                    match closing.runs.outputs.recv().await {
                        Some(output) => return Next::Said(Some(Box::new(output))),
                        None => closing.outputs_open = false,
                    }
                } else if closing.proof.is_some() {
                    std::future::pending().await
                } else {
                    return Next::Closed {
                        result: CloseResult::LegacyClosed,
                        action: closing.action,
                    };
                }
            },
        }
    }

    pub(super) fn start_close(&mut self, action: ClosingAction) -> Option<CloseResult> {
        let result = match &mut self.state {
            State::Gone | State::Starting(_) => Some(CloseResult::Gone),
            State::Runs(_) => {
                let State::Runs(runs) = std::mem::replace(&mut self.state, State::Gone) else {
                    unreachable!()
                };
                let mut closing = Closing::new(runs, action, false);
                self.watch_closing(&mut closing);
                closing.spawn(action);
                self.state = State::Closing(Box::new(closing));
                None
            }
            State::Closing(closing) => {
                if closing.action != action {
                    let needs_task = closing.task.is_none()
                        || matches!(closing.action, ClosingAction::End { .. })
                        || matches!(action, ClosingAction::End { .. });
                    if needs_task && closing.task.is_none() {
                        closing.action = action;
                        closing.proof = None;
                        closing.attempts = 0;
                        closing.gave_up = false;
                        closing.spawn(action);
                        self.poll_closing_once();
                        return None;
                    }
                    closing.action = action;
                }
                if closing.task.is_some() || closing.ready_result.is_some() {
                    None
                } else if let Some((run_id, last_seq)) = closing.proof.clone() {
                    if closing.action == action {
                        Some(CloseResult::Proven { run_id, last_seq })
                    } else {
                        closing.proof = None;
                        if closing.gave_up {
                            closing.attempts = 0;
                            closing.gave_up = false;
                        }
                        closing.spawn(action);
                        self.poll_closing_once();
                        None
                    }
                } else {
                    if closing.gave_up {
                        closing.attempts = 0;
                        closing.gave_up = false;
                    }
                    closing.spawn(action);
                    self.poll_closing_once();
                    None
                }
            }
        };
        if result.is_none() {
            self.poll_closing_once();
        }
        result
    }

    fn poll_closing_once(&mut self) {
        if let State::Closing(closing) = &mut self.state {
            closing.poll_once();
        }
    }

    pub(super) fn leave(&mut self) -> Option<UsageTotals> {
        let action = ClosingAction::End {
            interrupt_if_read: false,
            has_unread: false,
            stop_all: false,
        };
        match &mut self.state {
            State::Runs(_) => {
                let State::Runs(mut runs) = std::mem::replace(&mut self.state, State::Gone) else {
                    unreachable!()
                };
                let counted = runs.accounting.disconnected();
                if runs.has_ended {
                    return counted;
                }
                let mut closing = Closing::new(runs, action, false);
                closing.detached = true;
                self.watch_closing(&mut closing);
                closing.spawn(action);
                self.state = State::Closing(Box::new(closing));
                counted
            }
            State::Closing(closing) => {
                let counted = closing.runs.accounting.disconnected();
                if !matches!(closing.action, ClosingAction::End { .. }) {
                    closing.action = action;
                    if closing.task.is_none() {
                        closing.proof = None;
                        closing.attempts = 0;
                        closing.gave_up = false;
                        closing.spawn(action);
                    }
                }
                counted
            }
            State::Gone | State::Starting(_) => None,
        }
    }

    pub(super) fn has_ended(&mut self) {
        if let Some(runs) = self.runs_mut() {
            runs.has_ended = true;
        }
    }

    pub(super) fn is_leaving(&self) -> bool {
        let leaving = self.leaving.as_ref();
        leaving.is_some_and(|leaving| leaving.has_changed().is_ok())
    }

    pub(super) fn is_left(&self) -> impl Future<Output = ()> + Send + use<> {
        let leaving = self.leaving.clone();
        async move {
            if let Some(mut leaving) = leaving {
                while leaving.changed().await.is_ok() {}
            }
        }
    }

    pub(super) async fn interrupt(&mut self, has_unread: bool) -> InterruptOutcome {
        let Some(session) = self.session() else {
            return InterruptOutcome::NotRunning;
        };
        match session.interrupt(has_unread).await {
            Ok(outcome) => outcome,
            Err(error) => InterruptOutcome::Failed(error),
        }
    }

    pub(super) async fn end(
        &mut self,
        runtime: &dyn Runtime,
        thread: ThreadId,
        interrupt_if_read: bool,
        has_unread: bool,
        all: bool,
    ) -> Option<CloseResult> {
        let interrupt_if_read = interrupt_if_read && self.is_in_use();
        if self.runs().is_some() {
            return self.start_close(ClosingAction::End {
                interrupt_if_read,
                has_unread,
                stop_all: all,
            });
        }
        let _ = std::mem::take(&mut self.state);
        self.is_left().await;
        if all {
            let _ = runtime.stop_processes(&[thread], None).await;
        }
        Some(CloseResult::Gone)
    }
}

impl Actor {
    pub(super) fn has_started(&mut self, start: Start) {
        match start {
            Ok(Started {
                outcome: PreparedStart::NotSignedIn,
                ..
            }) => {
                if !self.has_a_newer_sign_in() {
                    self.start_unheard();
                }
            }
            Ok(Started {
                outcome: PreparedStart::Started(its),
                starts_over,
            }) => self.process.is_there(its, starts_over),
            Err(error) => {
                meh_telemetry::report!(
                    error,
                    "gen_ai.conversation.id" = %self.thread,
                    "couldn't start an agent"
                );
                self.fail_turn_start(&error);
            }
        }
        self.look_soon(false);
    }
}
