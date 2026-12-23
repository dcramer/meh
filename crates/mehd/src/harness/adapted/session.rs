use super::{
    door::Door,
    limits,
    protocol::{self as wire, Can, Ended, Said},
    who::{self, is_who_pays},
};
use crate::{
    adapter::{Output, Reply, Work},
    harness::LiveAgent,
    now_ms,
    process::Process,
    rpc::{self, Incoming, Peer, RpcError},
    runner::{AdapterSpec, Capabilities, GivenBack, NotSent, SignInSpec},
};
use meh_proto::{
    content::Block,
    event::{EventKind, Live, ModelChoice, Response, Step, StepStatus, TurnEnd},
    id::{MessageId, QuestionId},
    tally::Tally,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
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
    can: Can,
    has_limits: bool,
    in_turn: bool,
    unheard: Vec<String>,
    rests: bool,
    may_begin: bool,
    replies: HashMap<String, MessageId>,
    steps: BTreeMap<String, Step>,
    questions: HashMap<QuestionId, String>,
    used: Tally,
}

impl State {
    fn of(can: Can, has_limits: bool) -> Self {
        Self {
            can,
            has_limits,
            in_turn: false,
            unheard: vec![],
            rests: false,
            may_begin: false,
            replies: HashMap::new(),
            steps: BTreeMap::new(),
            questions: HashMap::new(),
            used: Tally::default(),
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

    fn ends(&mut self, end: TurnEnd) -> Vec<Output> {
        let left = std::mem::take(&mut self.steps).into_values();
        let mut outputs: Vec<_> = left
            .map(|step| {
                let status = StepStatus::Failed;
                Output::Event(EventKind::Step(Step { status, ..step }))
            })
            .collect();
        self.in_turn = false;
        self.questions.clear();
        self.replies.clear();
        outputs.push(Output::Event(EventKind::TurnFinished {
            end,
            usage: std::mem::take(&mut self.used),
            nothing_for_you: false,
            goes_on: false,
        }));
        outputs
    }

    fn hears(&mut self, said: Said) -> Vec<Output> {
        let event = |event| vec![Output::Event(event)];
        match said {
            Said::TurnBegan if !self.in_turn => {
                (self.in_turn, self.rests) = (true, false);
                event(EventKind::TurnStarted)
            }
            Said::TurnEnded(end) if self.in_turn => self.ends(match end {
                Ended::Finished => TurnEnd::Finished,
                Ended::Stopped => TurnEnd::Interrupted,
                Ended::Failed { error } => TurnEnd::Failed { error },
            }),
            Said::Heard { message, saved } if self.settles(&message) => vec![Output::Heard {
                handover: message,
                is_saved: saved,
            }],
            Said::Dropped { message } if self.settles(&message) => vec![Output::Dropped(message)],
            Said::Writes { reply, append } if self.in_turn => {
                let message = self.reply(reply);
                vec![Output::Live(Live::Text { message, append })]
            }
            Said::Wrote { reply, text } if self.in_turn => {
                let id = self.reply(reply);
                let content = vec![Block::Text { text }];
                event(EventKind::AgentMessage { id, content })
            }
            Said::Thinks if self.in_turn => vec![Output::Live(Live::Thinking)],
            Said::Step(step) if self.in_turn => self.step(step),
            Said::Plan { items } => event(EventKind::Plan { items }),
            Said::Compacted => event(EventKind::Compacted),
            Said::Retries { why } => vec![Output::Live(Live::Trouble { text: why })],
            Said::Used(used) => self.uses(used),
            Said::Limits(its) if self.has_limits => match limits::read(its.limits, now_ms()) {
                Ok(readings) => vec![Output::Quota(readings)],
                Err(why) => {
                    tracing::warn!("an adapter {why}");
                    vec![]
                }
            },
            Said::Blocked(blocked) if self.in_turn => event(EventKind::blocked(blocked)),
            Said::Background { tasks } if self.can.runs_in_the_background => {
                event(EventKind::Background { tasks })
            }
            Said::Asks(asked) if self.in_turn => {
                let id = QuestionId::made_at(now_ms());
                self.questions.insert(id, asked.question);
                event(EventKind::Asked {
                    id,
                    question: asked.text,
                    choices: asked.choices,
                    pick: None,
                    blocks: true,
                    offer: None,
                })
            }
            Said::Withdraws { question } => {
                let its = self.questions.iter().find(|(_, its)| **its == question);
                let Some(id) = its.map(|(id, _)| *id) else {
                    return vec![];
                };
                self.questions.remove(&id);
                event(EventKind::QuestionWithdrawn {
                    id,
                    question: String::new(),
                    dismissed: false,
                })
            }
            Said::Named { title } if self.can.names_threads => vec![Output::Title(title)],
            Said::Can(can) if can != self.can => {
                self.can = can;
                vec![Output::Capabilities(capabilities(can))]
            }
            Said::Rests { can, may_begin } => {
                (self.rests, self.may_begin) = (can, may_begin);
                vec![]
            }
            Said::SignedOut => vec![Output::SignedOut],
            _ => vec![],
        }
    }

    fn step(&mut self, said: wire::Step) -> Vec<Output> {
        let is_known = self.steps.contains_key(&said.id);
        let step = Step {
            id: said.id,
            kind: said.kind,
            subject: said.subject,
            status: said.status,
            files: said.files,
            result: said.result,
            helper: None,
            tool: said.tool,
            brief: None,
            about: None,
        };
        let begins = |status| {
            Output::Event(EventKind::Step(Step {
                status,
                ..step.clone()
            }))
        };
        match (step.status, is_known) {
            (StepStatus::Running, true) => vec![],
            (StepStatus::Running, false) if self.steps.len() >= MOST_STEPS_AT_ONCE => vec![],
            (StepStatus::Running, false) => {
                let outputs = vec![begins(StepStatus::Running)];
                self.steps.insert(step.id.clone(), step);
                outputs
            }
            (_, true) => {
                self.steps.remove(&step.id);
                vec![Output::Event(EventKind::Step(step))]
            }
            (_, false) => vec![
                begins(StepStatus::Running),
                Output::Event(EventKind::Step(step)),
            ],
        }
    }

    fn uses(&mut self, used: wire::Used) -> Vec<Output> {
        let response = Response {
            began_ms: used.began_ms,
            ended_ms: used.ended_ms,
            model: Some(used.model),
            usage: Some(used.usage),
            ..Response::default()
        };
        self.used.add(&response.clone().into());
        vec![Output::Event(EventKind::Responded(response))]
    }

    fn is_gone(&mut self, name: &str) -> Vec<Output> {
        if !self.in_turn {
            return vec![];
        }
        let left = std::mem::take(&mut self.steps).into_values();
        let failed = left.map(|step| {
            let status = StepStatus::Failed;
            Output::Event(EventKind::Step(Step { status, ..step }))
        });
        let mut outputs: Vec<_> = failed.collect();
        self.in_turn = false;
        outputs.push(Output::CutOff(format!("{name} stopped unexpectedly")));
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
        let found = who::read(said, &self.adapter, sign_in.as_it_is);
        let found = found.map_err(NoStart::Because)?;
        match is_who_pays(sign_in, found.as_ref()) {
            true => Ok(()),
            false => Err(NoStart::NotSignedIn),
        }
    }
}

pub type MayGoOn = Box<dyn Fn() -> Work<()> + Send + Sync>;

pub struct Session {
    peer: Peer,
    id: String,
    state: Arc<Mutex<State>>,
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
            NoStart::Because(format!("{name}'s adapter answered something odd: {error}"))
        })?;
        paid.is_by_its_profile(started.who)?;
        let has_limits = paid.by.is_some();
        let state = Arc::new(Mutex::new(State::of(started.can, has_limits)));
        let (outputs, receiver) = mpsc::unbounded_channel();
        let listens = listen(
            name,
            peer.clone(),
            state.clone(),
            incoming,
            outputs,
            may_go_on,
        );
        tokio::spawn(listens);
        let id = started.session;
        let its = Self {
            peer,
            id,
            state,
            paid,
        };
        Ok((its, receiver))
    }

    async fn is_still_paid_by_its_profile(&self) -> Result<(), NotSent> {
        if self.paid.by.is_none() {
            return Ok(());
        }
        let name = &self.paid.adapter.name;
        let answer = self.peer.request(wire::WHO, json!({}));
        let answer = timeout(SAYS_WHO_WITHIN, answer).await.map_err(|_| {
            NotSent::Refused(format!("{name}'s adapter didn't say who's signed in"))
        })?;
        let its: wire::IsIn =
            serde_json::from_value(answer.map_err(not_sent)?).map_err(|error| {
                NotSent::Refused(format!("{name}'s adapter answered something odd: {error}"))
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
        if taken.is_err() {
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
                let said = rpc::call(json!({ "method": method }), params);
                match serde_json::from_value::<Said>(said) {
                    Ok(said) => tell(state.lock().unwrap().hears(said)),
                    Err(error) => tracing::warn!("{name}'s adapter said something odd: {error}"),
                }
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
    tell(state.lock().unwrap().is_gone(&name));
}

pub struct Adapted {
    pub session: Session,
    pub process: Process,
    pub _door: Option<Door>,
}

impl LiveAgent for Adapted {
    fn session(&self) -> String {
        self.session.id.clone()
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
            let is_back = its.given_back && self.session.state.lock().unwrap().settles(handover);
            Ok(match is_back {
                true => GivenBack::Back,
                false => GivenBack::Read,
            })
        })
    }

    fn interrupt(&self) -> Reply<'_, ()> {
        self.asks(wire::STOP, Value::Null)
    }

    fn close(&self) -> Reply<'_, ()> {
        Box::pin(async {
            self.process.end().await;
            Ok(())
        })
    }

    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()> {
        let task = task.to_owned();
        self.asks(wire::STOP_TASK, params(&wire::StopTask { task }))
    }

    fn answer(&self, question: QuestionId, answer: &str) -> Result<(), String> {
        let its = self
            .session
            .state
            .lock()
            .unwrap()
            .questions
            .remove(&question);
        let its = its.ok_or("that question was already answered or withdrawn")?;
        let answer = params(&wire::Answer {
            question: its,
            answer: answer.to_owned(),
        });
        let asked = self.session.peer.notify(wire::ANSWER, answer);
        asked.map_err(|error| error.to_string())
    }

    fn may_begin_what_it_hasnt_read(&self) -> bool {
        let state = self.session.state.lock().unwrap();
        state.may_begin && !state.unheard.is_empty()
    }

    fn can_rest(&self) -> bool {
        let state = self.session.state.lock().unwrap();
        state.rests && !state.in_turn && state.unheard.is_empty()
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

impl From<&ModelChoice> for wire::Choice {
    fn from(choice: &ModelChoice) -> Self {
        Self {
            model: choice.model.clone(),
            effort: choice.effort.clone(),
        }
    }
}

#[cfg(test)]
mod tests;
