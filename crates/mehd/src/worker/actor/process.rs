use super::{Actor, CLOSES_WITHIN, INTERRUPTS_WITHIN, writing::stopped};
use crate::{
    adapter::{Agent, Capabilities, Launch, Launcher, NotStarted, Output, Running},
    processes,
    store::inbox::Item,
};
use meh_proto::{id::ThreadId, tally::Tally};
use std::{future::Future, pin::Pin, sync::Arc, time::Duration};
use tokio::sync::mpsc::UnboundedReceiver;
use tracing::Instrument;

pub(in crate::worker) const STARTS_WITHIN: Duration = Duration::from_secs(15 * 60);

type Starting = Pin<Box<dyn Future<Output = Start> + Send>>;

pub(super) type Start = Result<Started, String>;

pub(super) struct Started {
    running: Running,
    starts_over: bool,
}

#[derive(Default)]
pub(super) struct Process {
    state: State,
    has_new_tools: bool,
}

#[derive(Default)]
enum State {
    #[default]
    Gone,
    Starting(Starting),
    Runs(Runs),
}

struct Runs {
    agent: Box<dyn Agent>,
    outputs: UnboundedReceiver<Output>,
    fresh: Option<Fresh>,
    counted: Option<Tally>,
}

#[derive(Clone, Copy)]
pub(super) struct Fresh {
    pub(super) starts_over: bool,
}

pub(super) enum Next {
    Started(Start),
    Said(Option<Output>),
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

    pub(super) fn agent(&self) -> Option<&dyn Agent> {
        self.runs().map(|runs| &*runs.agent)
    }

    pub(super) fn agent_mut(&mut self) -> Option<&mut Box<dyn Agent>> {
        self.runs_mut().map(|runs| &mut runs.agent)
    }

    pub(super) fn can(&self) -> Option<Capabilities> {
        self.agent().map(Agent::capabilities)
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

    pub(super) fn launch(&mut self, launcher: Arc<dyn Launcher>, first: Launch, anew: Launch) {
        let thread = first.thread;
        let launching = async move {
            let has_session = first.resume.is_some();
            let mut started = launcher.launch(first).await;
            let starts_over = has_session && matches!(started, Err(NotStarted::SessionGone));
            if starts_over {
                started = launcher.launch(anew).await;
            }
            let running = started.map_err(|error| error.to_string())?;
            Ok(Started {
                running,
                starts_over,
            })
        };
        let starting = async move {
            let started = tokio::time::timeout(STARTS_WITHIN, launching).await;
            if let Ok(started) = started {
                return started;
            }
            processes::stop_soon(thread).await;
            let minutes = STARTS_WITHIN.as_secs() / 60;
            Err(format!(
                "The agent hadn't started after {minutes} minutes, so meh stopped it"
            ))
        };
        self.has_new_tools = false;
        self.state = State::Starting(Box::pin(starting.in_current_span()));
    }

    pub(super) fn is_there(&mut self, started: Started) {
        let Started {
            running: (agent, outputs),
            starts_over,
        } = started;
        self.state = State::Runs(Runs {
            agent,
            outputs,
            fresh: Some(Fresh { starts_over }),
            counted: None,
        });
    }

    pub(super) fn is_told_the_first(&mut self, counted: Tally) {
        if let Some(runs) = self.runs_mut() {
            (runs.fresh, runs.counted) = (None, Some(counted));
        }
    }

    pub(super) fn counts_from(&mut self, counted: Tally) {
        if let Some(runs) = self.runs_mut() {
            runs.counted = Some(counted);
        }
    }

    pub(super) fn gets_new_tools(&mut self) {
        self.has_new_tools = !self.is_gone();
    }

    pub(super) fn is_outdated(&self) -> bool {
        self.runs().is_some_and(|runs| {
            let is_old = self.has_new_tools || runs.agent.is_outdated();
            is_old && runs.fresh.is_none() && runs.outputs.is_empty() && runs.agent.can_make_way()
        })
    }

    pub(super) fn already_said(&mut self) -> Option<Output> {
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
            State::Runs(runs) => Next::Said(runs.outputs.recv().await),
        }
    }

    pub(super) fn leave(&mut self) -> Option<Tally> {
        match std::mem::take(&mut self.state) {
            State::Runs(runs) => runs.counted,
            State::Gone | State::Starting(_) => None,
        }
    }

    pub(super) async fn close(&mut self) -> bool {
        let Some(runs) = self.runs_mut() else {
            return true;
        };
        processes::remember_whose_is_what().await;
        let closed = tokio::time::timeout(CLOSES_WITHIN, runs.agent.close()).await;
        let has_closed = matches!(closed, Ok(Ok(())));
        if has_closed {
            runs.counted = None;
        }
        has_closed
    }

    pub(super) async fn end(&mut self, thread: ThreadId, interrupts: bool) {
        if !self.is_gone() {
            processes::remember_whose_is_what().await;
        }
        let interrupts = interrupts && self.is_in_use();
        if let State::Runs(runs) = std::mem::take(&mut self.state)
            && interrupts
        {
            let _ = tokio::time::timeout(INTERRUPTS_WITHIN, runs.agent.interrupt()).await;
        }
        processes::stop_soon(thread).await;
    }
}

impl Actor {
    pub(super) fn has_started(&mut self, start: Start) {
        match start {
            Ok(started) if !started.running.0.is_signed_in() => self.start_unheard(),
            Ok(started) => self.process.is_there(started),
            Err(error) => {
                meh_telemetry::report!(
                    error,
                    "gen_ai.conversation.id" = %self.thread,
                    "couldn't start an agent"
                );
                self.couldnt_start(&error);
            }
        }
        self.look_soon(false);
    }

    pub(super) async fn leave_what_nothing_waits_for(&mut self) {
        let (is_running, is_starting) =
            (self.summary.as_stored().running, self.process.is_starting());
        let is_used = (is_running && !is_starting) || !self.handed.is_empty();
        let has_place = is_starting || self.slot.is_some();
        if is_used || !has_place || self.unsaved.is_some() || self.would_start() {
            return;
        }
        if is_starting {
            self.halt().await;
        }
        if is_running {
            self.record(stopped());
        }
        self.slot = None;
        self.traced.leave();
    }

    pub(super) fn would_start(&self) -> bool {
        let store = &self.shared.store;
        let Ok(items) = store.with(|store| store.waiting(self.thread)) else {
            return true;
        };
        let local = &self.local;
        match local.waits_for_you {
            Some(_) => local.next_turn_is_free && items.iter().any(Item::goes_on),
            None => items.iter().any(|item| item.starts),
        }
    }
}
