use super::{Actor, CLOSES_WITHIN};
use crate::{
    adapter::{Catalog, Launch, NotStarted, Prepared},
    install::Program,
    runner::{
        AttachedSession, Capabilities, CloseOutcome, CloseWhen, InterruptOutcome, RunId, Runtime,
        Session, SessionOutput, StartResult,
    },
};
use meh_link::release::Version;
use meh_proto::{
    id::{ProfileId, ThreadId},
    profile::Harness,
    usage_totals::UsageTotals,
};
use std::{future::Future, pin::Pin, sync::Arc, time::Duration};
use tokio::sync::{mpsc::UnboundedReceiver, watch};
use tracing::Instrument;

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
    ended: Option<(RunId, u64)>,
}

#[derive(Default)]
enum State {
    #[default]
    Gone,
    Starting(Starting),
    Runs(Box<Runs>),
}

struct Runs {
    run_id: RunId,
    runner_id: String,
    session: Box<dyn Session>,
    session_id: String,
    capabilities: Capabilities,
    harness: Harness,
    profile: Option<ProfileId>,
    program_version: Option<Version>,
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
}

async fn start_one(
    catalog: &dyn Catalog,
    runtime: &dyn Runtime,
    launch: Launch,
) -> Result<PreparedStart, NotStarted> {
    let (profile, resume) = (launch.profile, launch.resume.clone());
    let Prepared::Ready { spec, hold } = catalog.prepare(launch).await? else {
        return Ok(PreparedStart::NotSignedIn);
    };
    let (thread, harness, program_version) = (spec.thread, spec.harness, spec.program.version);
    let paid_with = spec.paid_with.clone();
    let env_hash = Some(spec.sign_in.env_hash());
    match runtime.start_session(*spec).await {
        Ok(StartResult::Started(started)) => Ok(PreparedStart::Started(Box::new(Runs {
            run_id: started.run_id,
            runner_id: started.runner_id,
            session: started.session,
            session_id: started.id,
            capabilities: started.capabilities,
            harness,
            profile: Some(profile),
            program_version,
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

impl Process {
    fn runs(&self) -> Option<&Runs> {
        match &self.state {
            State::Runs(runs) => Some(runs),
            State::Gone | State::Starting(_) => None,
        }
    }

    fn runs_mut(&mut self) -> Option<&mut Runs> {
        match &mut self.state {
            State::Runs(runs) => Some(runs),
            State::Gone | State::Starting(_) => None,
        }
    }

    pub(super) fn session(&self) -> Option<&dyn Session> {
        self.runs().map(|runs| &*runs.session)
    }

    pub(super) fn run_id(&self) -> Option<&str> {
        self.runs().map(|runs| runs.run_id.as_str())
    }

    pub(super) fn runner_id(&self) -> Option<&str> {
        self.runs().map(|runs| runs.runner_id.as_str())
    }

    pub(super) fn attach(&mut self, attached: AttachedSession, counted: UsageTotals) {
        self.ended = None;
        self.says_when_blocked = attached.capabilities.says_when_blocked;
        let mut accounting = SessionAccounting::default();
        accounting.set_crash_checkpoint(counted);
        self.state = State::Runs(Box::new(Runs {
            run_id: attached.run_id,
            runner_id: attached.runner_id,
            session: attached.session,
            session_id: attached.session_id,
            capabilities: attached.capabilities,
            harness: attached.harness,
            profile: attached.profile,
            program_version: attached.program_version,
            paid_with: attached.paid_with,
            env_hash: attached.env_hash,
            _hold: None,
            outputs: attached.outputs,
            fresh: None,
            accounting,
            has_ended: false,
        }));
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
        self.runs().is_some()
    }

    pub(super) fn fresh(&self) -> Option<Fresh> {
        self.runs()?.fresh
    }

    pub(super) fn is_in_use(&self) -> bool {
        self.is_running() && self.fresh().is_none()
    }

    pub(super) fn has_exited(&self) -> bool {
        self.runs().is_some_and(|runs| runs.outputs.is_closed())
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
        self.ended = None;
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
            State::Runs(runs) => Next::Said(runs.outputs.recv().await.map(Box::new)),
        }
    }

    fn leave_in_background(&mut self, ending: impl Future<Output = ()> + Send + 'static) {
        let (is_left, leaving) = watch::channel(());
        self.leaving = Some(leaving);
        tokio::spawn(async move {
            ending.await;
            drop(is_left);
        });
    }

    pub(super) fn leave(&mut self) -> Option<UsageTotals> {
        match std::mem::take(&mut self.state) {
            State::Runs(mut runs) => {
                let counted = runs.accounting.disconnected();
                if !runs.has_ended {
                    self.leave_in_background(async move {
                        let _ = runs.session.close(CloseWhen::Always).await;
                    });
                }
                counted
            }
            State::Gone | State::Starting(_) => None,
        }
    }

    pub(super) fn leave_rejected(&mut self, attached: AttachedSession) {
        let AttachedSession {
            session, outputs, ..
        } = attached;
        self.leave_in_background(async move {
            let _ = session.close(CloseWhen::Always).await;
            drop(outputs);
        });
    }

    pub(super) fn has_ended(&mut self) -> bool {
        self.runs_mut()
            .is_some_and(|runs| std::mem::replace(&mut runs.has_ended, true))
    }

    pub(super) fn note_ended(&mut self, run_id: RunId, seq: u64) {
        self.ended = Some((run_id, seq));
    }

    pub(super) fn ended(&self) -> Option<&(RunId, u64)> {
        self.ended.as_ref()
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

    pub(super) async fn close(&mut self, when: CloseWhen) -> (CloseOutcome, bool) {
        let Some(runs) = self.runs_mut() else {
            return (CloseOutcome::NotFound, true);
        };
        let closed = tokio::time::timeout(CLOSES_WITHIN, runs.session.close(when)).await;
        let (outcome, ok) = match closed {
            Ok(Ok(CloseOutcome::Busy)) => return (CloseOutcome::Busy, true),
            Ok(Ok(outcome)) => {
                runs.accounting.closed_cleanly();
                (outcome, true)
            }
            Ok(Err(_)) | Err(_) => (CloseOutcome::Closed, false),
        };
        runs.has_ended = true;
        (outcome, ok)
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
    ) {
        let interrupt_if_read = interrupt_if_read && self.is_in_use();
        if let State::Runs(runs) = std::mem::take(&mut self.state) {
            if interrupt_if_read {
                let _ = runs.session.interrupt(has_unread).await;
            }
            let _ = runs.session.close(CloseWhen::Always).await;
        } else {
            self.is_left().await;
        }
        if all {
            let _ = runtime.stop_processes(&[thread], None).await;
        }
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
