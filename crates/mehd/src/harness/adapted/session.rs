use super::{
    account_parser::{self, is_who_pays, may_be_who_pays},
    checks,
    credential_proxy::Door,
    limits,
    protocol::{self as wire, Can, Ended, Said},
};
use crate::{
    adapter::{Output, Reply, Work},
    harness::LiveAgent,
    now_ms,
    rpc::{self, Incoming, Peer, RpcError},
    runner::{AdapterSpec, Capabilities, GivenBack, NotSent, SignInSpec},
};
use meh_harness::{moves_nothing_to_the_background, shown, shows_itself, usage::TurnUsage};
use meh_proto::{
    content::Block,
    event::{EventKind, Live, ModelChoice, Response, Step, StepStatus, TurnEnd},
    id::{MessageId, QuestionId},
    usage_totals::UsageTotals,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc,
    time::timeout,
};

const LARGEST: u64 = 64 * 1024 * 1024;
const MOST_STEPS_AT_ONCE: usize = 1_000;
const MOST_STEPS_KNOWN: usize = 10_000;
const MOST_QUESTIONS_WAITING: usize = 100;
const SAYS_WHO_WITHIN: Duration = Duration::from_secs(20);

#[derive(Debug, PartialEq)]
pub enum NoStart {
    NotSignedIn,
    SessionGone,
    Because(String),
}

impl From<RpcError> for NoStart {
    fn from(error: RpcError) -> Self {
        match error {
            RpcError::Refused(wire::NOT_SIGNED_IN, ..) => Self::NotSignedIn,
            RpcError::Refused(wire::SESSION_GONE, ..) => Self::SessionGone,
            error => Self::Because(error.to_string()),
        }
    }
}

fn not_sent(error: RpcError) -> NotSent {
    match error {
        RpcError::Refused(wire::NEVER, why, _) => NotSent::Never(why),
        RpcError::Refused(wire::NOT_SIGNED_IN, ..) => NotSent::NotSignedIn,
        RpcError::Refused(wire::STOPPED, ..) => NotSent::Stopped,
        RpcError::Refused(wire::UNSURE, ..) => NotSent::Unsure,
        error => error.into(),
    }
}

fn capabilities(can: Can) -> Capabilities {
    Capabilities {
        steer: can.steer,
        steers_at_once: can.steers_at_once,
        names_threads: can.names_threads,
        says_when_blocked: can.says_when_blocked,
    }
}

fn params(what: &impl Serialize) -> Value {
    serde_json::to_value(what).expect("the protocol is plain JSON")
}

struct State {
    session: String,
    can: Can,
    has_limits: bool,
    turn: Option<TurnUsage>,
    unheard: Vec<String>,
    rests: bool,
    may_begin: bool,
    replies: HashMap<String, MessageId>,
    steps: BTreeMap<String, Step>,
    known_as: HashMap<String, String>,
    finished: HashSet<String>,
    questions: HashMap<QuestionId, String>,
    waits_for: Option<QuestionId>,
    asks_later: VecDeque<wire::Question>,
    answered: Vec<String>,
    is_over: bool,
}

impl State {
    fn of(session: String, can: Can, has_limits: bool) -> Self {
        Self {
            session,
            can,
            has_limits,
            turn: None,
            unheard: vec![],
            rests: false,
            may_begin: false,
            replies: HashMap::new(),
            steps: BTreeMap::new(),
            known_as: HashMap::new(),
            finished: HashSet::new(),
            questions: HashMap::new(),
            waits_for: None,
            asks_later: VecDeque::new(),
            answered: vec![],
            is_over: false,
        }
    }

    fn reply(&mut self, named: String) -> MessageId {
        let made = || MessageId::made_at(now_ms());
        *self.replies.entry(named).or_insert_with(made)
    }

    fn settles(&mut self, message: &str) -> bool {
        let at = self.unheard.iter().position(|it| it == message);
        at.map(|at| self.unheard.remove(at)).is_some()
    }

    fn read_the_answer(&mut self, message: &str) -> bool {
        let at = self.answered.iter().position(|it| it == message);
        at.map(|at| self.answered.remove(at)).is_some()
    }

    fn leaves_the_turn(&mut self) -> Option<(TurnUsage, Vec<Output>)> {
        let turn = self.turn.take()?;
        let left = std::mem::take(&mut self.steps).into_values();
        let failed = left.map(|step| {
            let status = StepStatus::Failed;
            Output::Event(EventKind::Step(Step { status, ..step }))
        });
        self.finished.clear();
        self.questions.clear();
        self.waits_for = None;
        self.asks_later.clear();
        self.answered.clear();
        self.replies.clear();
        Some((turn, failed.collect()))
    }

    fn ends(
        &mut self,
        end: TurnEnd,
        its_own_count: Option<UsageTotals>,
        counted: Option<UsageTotals>,
    ) -> Vec<Output> {
        let Some((turn, mut outputs)) = self.leaves_the_turn() else {
            return vec![];
        };
        outputs.push(turn.finish(its_own_count, counted).into_output(end));
        outputs
    }

    fn reads(&mut self, name: &str, method: &str, params: Value) -> Vec<Output> {
        let waits_for_an_answer = method == wire::ASKS && params["blocks"] != false;
        let said = rpc::call(json!({ "method": method }), params);
        let error = match serde_json::from_value(said) {
            Ok(said) => match self.hears(said) {
                Ok(outputs) => return outputs,
                Err(why) => format!("{name}'s adapter {why}"),
            },
            Err(error) => format!("{name}'s adapter returned an unexpected response: {error}"),
        };
        tracing::warn!("{error}");
        match method {
            wire::TURN_ENDED if self.turn.is_some() => {
                self.ends(TurnEnd::Failed { error }, None, None)
            }
            wire::CUT_OFF => self.is_gone(error),
            _ if waits_for_an_answer => self.is_gone(error),
            _ => vec![],
        }
    }

    fn hears(&mut self, said: Said) -> Result<Vec<Output>, String> {
        if self.is_over {
            return Ok(vec![]);
        }
        let event = |event| vec![Output::Event(event)];
        Ok(match said {
            Said::TurnBegan if self.turn.is_none() => {
                self.turn = Some(TurnUsage::default());
                self.rests = false;
                event(EventKind::TurnStarted)
            }
            Said::TurnEnded(wire::TurnEnded { how, used, counted }) if self.turn.is_some() => {
                let end = match how {
                    Ended::Finished => TurnEnd::Finished,
                    Ended::Stopped => TurnEnd::Interrupted,
                    Ended::Failed { error } => TurnEnd::Failed { error },
                };
                self.ends(end, used, counted)
            }
            Said::CutOff { error } => self.is_gone(error),
            Said::Heard { message, saved }
                if self.settles(&message) || self.read_the_answer(&message) =>
            {
                vec![Output::Heard {
                    handover: message,
                    is_saved: saved,
                }]
            }
            Said::Dropped { message } if self.settles(&message) => vec![Output::Dropped(message)],
            Said::Writes { reply, append } if self.turn.is_some() => {
                let message = self.reply(reply);
                vec![Output::Live(Live::Text { message, append })]
            }
            Said::Wrote(its) if self.turn.is_some() => {
                let id = self.reply(its.reply);
                let text = its.text.into_iter().map(|text| Block::Text { text });
                let content: Vec<_> = text.chain(its.content).collect();
                match content.is_empty() {
                    true => return Err("wrote a message without anything in it".to_owned()),
                    false => event(EventKind::AgentMessage { id, content }),
                }
            }
            Said::Thinks if self.turn.is_some() => {
                vec![Output::Live(Live::Thinking { summary: None })]
            }
            Said::Thinking { summary } if self.turn.is_some() => {
                let summary = (!summary.trim().is_empty()).then_some(summary);
                vec![Output::Live(Live::Thinking { summary })]
            }
            Said::Step(step) if self.turn.is_some() => self.step(step),
            Said::Plan { items } => event(EventKind::Plan { items }),
            Said::Compacted => event(EventKind::Compacted),
            Said::Retries { why } => vec![Output::Live(Live::Trouble { text: why })],
            Said::Used(used) if self.turn.is_some() => self.uses(checks::used(used)?),
            Said::ContextUsed(used) => event(EventKind::context_used(used)),
            Said::Limits(its) if self.has_limits => {
                vec![Output::Quota(limits::read(its.limits, now_ms())?)]
            }
            Said::Paused(its) if self.has_limits && self.turn.is_some() => {
                let its = checks::paused(its, now_ms())?;
                event(EventKind::Paused {
                    window: its.window,
                    until_ms: its.until_ms,
                    auto_resume: its.auto_resume,
                    tries_again: its.tries_again,
                    cut_off: None,
                })
            }
            Said::Blocked(blocked) if self.turn.is_some() => event(EventKind::blocked(blocked)),
            Said::Background { tasks } if self.can.runs_in_the_background => {
                let mut tasks = checks::tasks(tasks)?;
                for task in &mut tasks {
                    task.helper = self.helper(task.helper.take());
                }
                event(EventKind::Background { tasks })
            }
            Said::BackgroundSaid(its) if self.can.runs_in_the_background => {
                let its = checks::tail(its)?;
                vec![Output::Live(Live::Background {
                    task: its.task,
                    command: its.command,
                    output: its.output,
                    last_output_ms: its.last_output_ms,
                })]
            }
            Said::Workflow(its) if self.can.runs_in_the_background => {
                let (task, workflow) = checks::workflow(its)?;
                vec![Output::Live(Live::Workflow { task, workflow })]
            }
            Said::WakeUps { wake_ups } => {
                let wake_ups = checks::wake_ups(wake_ups)?;
                event(EventKind::WakeUps { wake_ups })
            }
            Said::PlansNothing { is_so } => vec![Output::HasNoPlans(is_so)],
            Said::Asks(asked) if self.turn.is_some() => {
                let asked = checks::question(asked)?;
                match asked.blocks && self.waits_for.is_some() {
                    true if self.asks_later.len() >= MOST_QUESTIONS_WAITING => {
                        return Err("asked too many questions at once".to_owned());
                    }
                    true => {
                        self.asks_later.push_back(asked);
                        vec![]
                    }
                    false => vec![self.asks(asked)],
                }
            }
            Said::Named { title } if self.can.names_threads => vec![Output::Title(title)],
            Said::Session { session } => {
                let session = checks::session(session)?;
                if session == self.session {
                    vec![]
                } else {
                    self.session = session;
                    vec![Output::Session(self.session.clone())]
                }
            }
            Said::Can(can) if can != self.can => {
                self.can = can;
                vec![Output::Capabilities(capabilities(can))]
            }
            Said::Rests { can, may_begin } => {
                (self.rests, self.may_begin) = (can, may_begin);
                vec![]
            }
            Said::SignedOut => vec![Output::SignedOut],
            Said::TurnBegan
            | Said::TurnEnded(_)
            | Said::Used(_)
            | Said::Heard { .. }
            | Said::Dropped { .. }
            | Said::Writes { .. }
            | Said::Wrote(_)
            | Said::Thinks
            | Said::Thinking { .. }
            | Said::Step(_)
            | Said::Limits(_)
            | Said::Paused(_)
            | Said::Blocked(_)
            | Said::Background { .. }
            | Said::BackgroundSaid(_)
            | Said::Workflow(_)
            | Said::Asks(_)
            | Said::Named { .. }
            | Said::Can(_) => vec![],
        })
    }

    fn asks(&mut self, asked: wire::Question) -> Output {
        let id = QuestionId::made_at(now_ms());
        self.questions.insert(id, asked.question);
        if asked.blocks {
            self.waits_for = Some(id);
        }
        Output::Event(EventKind::Asked {
            id,
            question: asked.text,
            choices: asked.choices,
            pick: asked.pick,
            blocks: asked.blocks,
            offer: None,
        })
    }

    fn asks_the_next(&mut self, answered: QuestionId) -> Option<Output> {
        self.waits_for.take_if(|it| *it == answered)?;
        let next = self.asks_later.pop_front()?;
        Some(self.asks(next))
    }

    fn helper(&self, given: Option<String>) -> Option<String> {
        given.map(|it| self.known_as.get(&it).cloned().unwrap_or(it))
    }

    fn step_id(&mut self, given: &str) -> String {
        if let Some(step) = self.steps.get(given) {
            return step.id.clone();
        }
        if self.known_as.len() >= MOST_STEPS_KNOWN {
            let steps = &self.steps;
            self.known_as.retain(|it, _| steps.contains_key(it));
        }
        let id = MessageId::made_at(now_ms()).to_string();
        self.known_as.insert(given.to_owned(), id.clone());
        id
    }

    fn step(&mut self, said: wire::Step) -> Vec<Output> {
        let given = said.id;
        let is_known = self.steps.contains_key(&given);
        let from = said.tool.as_deref().and_then(|tool| tool.split_once('.'));
        if from.is_some_and(|(server, tool)| shows_itself(server, tool)) {
            return vec![];
        }
        let subject = match from {
            Some((server, tool)) if said.tool.as_ref() == Some(&said.subject) => {
                shown(server, tool)
            }
            _ => said.subject,
        };
        let is_one_too_many = !is_known && self.steps.len() >= MOST_STEPS_AT_ONCE;
        let is_over = said.status != StepStatus::Running;
        if is_one_too_many && !is_over {
            return vec![];
        }
        if is_over && !is_known && self.finished.contains(&given) {
            return vec![];
        }
        if is_over && self.finished.len() < MOST_STEPS_KNOWN {
            self.finished.insert(given.clone());
        }
        let helper = self.helper(said.helper);
        let mcp = from.and_then(|(server, tool)| {
            meh_proto::event::StepMcp::from_server(server, tool, said.input)
        });
        let step = Step {
            id: self.step_id(&given),
            kind: said.kind,
            subject,
            status: said.status,
            files: said.files,
            result: said.result,
            helper,
            tool: said.tool,
            brief: None,
            about: said.about,
            mcp,
        };
        let begins = || {
            Output::Event(EventKind::Step(Step {
                status: StepStatus::Running,
                ..step.clone()
            }))
        };
        match (step.status, is_known) {
            (StepStatus::Running, true) => vec![],
            (StepStatus::Running, false) => {
                let outputs = vec![begins()];
                self.steps.insert(given, step);
                outputs
            }
            (_, true) => {
                self.steps.remove(&given);
                vec![Output::Event(EventKind::Step(step))]
            }
            (_, false) => vec![begins(), Output::Event(EventKind::Step(step))],
        }
    }

    fn uses(&mut self, used: wire::Used) -> Vec<Output> {
        let response = Response {
            began_ms: used.began_ms,
            ended_ms: used.ended_ms,
            model: used.model,
            usage: used.usage,
            first_chunk_ms: used.first_chunk_ms,
            helper: self.helper(used.helper),
            cut_off: used.cut_off,
        };
        let Some(turn) = &mut self.turn else {
            return vec![];
        };
        turn.record(&response);
        vec![Output::Event(EventKind::responded(response))]
    }

    fn is_gone(&mut self, error: String) -> Vec<Output> {
        if self.turn.is_none() {
            return vec![];
        }
        self.is_over = true;
        let Some((_turn, mut outputs)) = self.leaves_the_turn() else {
            return vec![];
        };
        outputs.push(Output::CutOff(error));
        outputs
    }
}

pub struct Paid {
    pub by: Option<SignInSpec>,
    pub adapter: AdapterSpec,
}

impl Paid {
    fn is_by_its_profile(&self, said: Option<wire::Who>) -> Result<(), NoStart> {
        let Some(sign_in) = &self.by else {
            return Ok(());
        };
        let found = account_parser::read(said, &self.adapter, sign_in.as_it_is);
        let found = found.map_err(NoStart::Because)?;
        let pays = match self.adapter.in_a_sandbox {
            true => may_be_who_pays,
            false => is_who_pays,
        };
        match pays(sign_in, found.as_ref()) {
            true => Ok(()),
            false => Err(NoStart::NotSignedIn),
        }
    }
}

pub type MayGoOn = Box<dyn Fn() -> Work<()> + Send + Sync>;

pub struct Session {
    peer: Peer,
    state: Arc<Mutex<State>>,
    outputs: mpsc::WeakUnboundedSender<Output>,
    paid: Paid,
}

impl Session {
    pub async fn start(
        paid: Paid,
        reader: impl AsyncRead + Unpin + Send + 'static,
        writer: impl AsyncWrite + Unpin + Send + 'static,
        start: &wire::Start,
        may_go_on: MayGoOn,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Output>), NoStart> {
        let name = paid.adapter.name.clone();
        let (peer, incoming) = rpc::connect_within(LARGEST, |_| Ok(()), reader, writer, None);
        let answer = peer.request(wire::START, params(start)).await?;
        let started: wire::Started = serde_json::from_value(answer).map_err(|error| {
            NoStart::Because(format!(
                "{name}'s adapter returned an unexpected response: {error}"
            ))
        })?;
        paid.is_by_its_profile(started.who)?;
        let has_limits = paid.by.is_some();
        let id = checks::session(started.session);
        let id = id.map_err(|why| NoStart::Because(format!("{name}'s adapter {why}")))?;
        let state = Arc::new(Mutex::new(State::of(id, started.can, has_limits)));
        let (outputs, receiver) = mpsc::unbounded_channel();
        let its = Self {
            peer: peer.clone(),
            state: state.clone(),
            outputs: outputs.downgrade(),
            paid,
        };
        let listens = listen(name, peer, state, incoming, outputs, may_go_on);
        tokio::spawn(listens);
        Ok((its, receiver))
    }

    async fn is_still_paid_by_its_profile(&self) -> Result<(), NotSent> {
        if self.paid.by.is_none() {
            return Ok(());
        }
        let name = &self.paid.adapter.name;
        let answer = self.peer.request(wire::WHO, json!({}));
        let answer = timeout(SAYS_WHO_WITHIN, answer).await.map_err(|_| {
            NotSent::Refused(format!(
                "{name}'s adapter didn't return the signed-in account"
            ))
        })?;
        let its: wire::IsIn =
            serde_json::from_value(answer.map_err(not_sent)?).map_err(|error| {
                NotSent::Refused(format!(
                    "{name}'s adapter returned an unexpected response: {error}"
                ))
            })?;
        self.paid
            .is_by_its_profile(its.who)
            .map_err(|why| match why {
                NoStart::Because(why) => NotSent::Refused(why),
                NoStart::NotSignedIn | NoStart::SessionGone => NotSent::NotSignedIn,
            })
    }

    async fn hand_over(&self, method: &str, message: &str, asked: Value) -> Result<(), NotSent> {
        let unheard = |state: &mut State| state.unheard.push(message.to_owned());
        unheard(&mut self.state.lock().unwrap());
        let taken = self.peer.request(method, asked).await.map_err(not_sent);
        if taken.as_ref().is_err_and(|why| *why != NotSent::Unsure) {
            self.state.lock().unwrap().settles(message);
        }
        taken.map(drop)
    }
}

async fn listen(
    name: String,
    peer: Peer,
    state: Arc<Mutex<State>>,
    mut incoming: mpsc::UnboundedReceiver<Incoming>,
    outputs: mpsc::UnboundedSender<Output>,
    may_go_on: MayGoOn,
) {
    let tell = |all: Vec<Output>| all.into_iter().for_each(|it| drop(outputs.send(it)));
    while let Some(message) = incoming.recv().await {
        match message {
            Incoming::Notification { method, params } => {
                let mut state = state.lock().unwrap();
                tell(state.reads(&name, &method, params));
            }
            Incoming::Request { id, method, .. } if method == wire::BETWEEN_STEPS => {
                let (may_go_on, peer) = (may_go_on(), peer.clone());
                tokio::spawn(async move {
                    may_go_on.await;
                    let _ = peer.respond(id, Value::Null);
                });
            }
            Incoming::Request { id, method, .. } => drop(peer.refuse(id, &method)),
            Incoming::Reply { .. } => {}
        }
    }
    let error = format!("{name} stopped unexpectedly");
    tell(state.lock().unwrap().is_gone(error));
}

pub type Ends = Box<dyn Fn() -> Work<()> + Send + Sync>;

pub struct Adapted {
    pub session: Session,
    pub ends: Ends,
    pub _door: Option<Door>,
}

impl LiveAgent for Adapted {
    fn session(&self) -> String {
        self.session.state.lock().unwrap().session.clone()
    }

    fn capabilities(&self) -> Capabilities {
        capabilities(self.session.state.lock().unwrap().can)
    }

    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        choice: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        let asked = params(&wire::Say {
            message: handover.to_owned(),
            content: content.to_vec(),
            choice: choice.into(),
        });
        Box::pin(async move {
            self.session.is_still_paid_by_its_profile().await?;
            self.session.hand_over(wire::SAY, handover, asked).await
        })
    }

    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        let asked = params(&wire::Steer {
            message: handover.to_owned(),
            content: content.to_vec(),
        });
        Box::pin(self.session.hand_over(wire::STEER, handover, asked))
    }

    fn give_back<'a>(&'a self, handover: &'a str) -> Reply<'a, GivenBack> {
        let message = handover.to_owned();
        let asked = params(&wire::GiveBack { message });
        Box::pin(async move {
            let answer = self.session.peer.request(wire::GIVE_BACK, asked).await;
            let answer = answer.map_err(|error| error.to_string())?;
            let its: wire::GivenBack =
                serde_json::from_value(answer).map_err(|error| error.to_string())?;
            Ok(match its.given_back {
                None => GivenBack::CantSay,
                Some(true) if self.session.state.lock().unwrap().settles(handover) => {
                    GivenBack::Back
                }
                Some(_) => GivenBack::Read,
            })
        })
    }

    fn move_to_background(&self) -> Reply<'_, bool> {
        if !self.session.state.lock().unwrap().can.moves_to_background {
            return moves_nothing_to_the_background();
        }
        Box::pin(async {
            let asked = self
                .session
                .peer
                .request(wire::MOVE_TO_BACKGROUND, json!({}));
            let answer = asked.await.map_err(|error| error.to_string())?;
            let its: wire::Moved =
                serde_json::from_value(answer).map_err(|error| error.to_string())?;
            Ok(its.has_moved)
        })
    }

    fn interrupt(&self) -> Reply<'_, ()> {
        self.asks(wire::STOP, Value::Null)
    }

    fn close(&self) -> Reply<'_, ()> {
        Box::pin(async {
            (self.ends)().await;
            Ok(())
        })
    }

    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()> {
        let task = task.to_owned();
        self.asks(wire::STOP_TASK, params(&wire::StopTask { task }))
    }

    fn answer<'a>(&'a self, question: QuestionId, answer: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(async move {
            let state = &self.session.state;
            let message = question.to_string();
            let its = {
                let mut state = state.lock().unwrap();
                let Some(its) = state.questions.remove(&question) else {
                    let gone = "that question was already answered or withdrawn";
                    return Err(NotSent::Refused(gone.to_owned()));
                };
                state.answered.push(message.clone());
                let next = state.asks_the_next(question);
                if let Some((next, outputs)) = next.zip(self.session.outputs.upgrade()) {
                    let _ = outputs.send(next);
                }
                its
            };
            let asked = params(&wire::Answer {
                message: message.clone(),
                question: its,
                answer: answer.to_owned(),
            });
            let taken = self.session.peer.request(wire::ANSWER, asked).await;
            let taken = taken.map(drop).map_err(not_sent);
            if taken.as_ref().is_err_and(|why| *why != NotSent::Unsure) {
                state.lock().unwrap().read_the_answer(&message);
            }
            taken
        })
    }

    fn may_begin_what_it_hasnt_read(&self) -> bool {
        let state = self.session.state.lock().unwrap();
        state.may_begin && !state.unheard.is_empty()
    }

    fn can_rest(&self) -> bool {
        let state = self.session.state.lock().unwrap();
        state.rests && state.turn.is_none() && state.unheard.is_empty()
    }
}

impl Adapted {
    fn asks(&self, method: &'static str, asked: Value) -> Reply<'_, ()> {
        Box::pin(async move {
            let done = self.session.peer.request(method, asked).await;
            done.map(drop).map_err(|error| error.to_string())
        })
    }
}

#[cfg(test)]
mod tests;
