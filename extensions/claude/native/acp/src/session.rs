use crate::adapter::{Adapter, SessionStart, cancelled};
use agent_client_protocol_schema::v2::{
    AgentResponse, CancelTerminalResponse, CancelToolCallResponse, ClientNotification,
    ClientRequest, CloseSessionResponse, Error, ErrorCode, ExtRequest, ExtResponse, PromptRequest,
    RequestId, SessionConfigOptionValue, SetSessionConfigOptionRequest,
    SetSessionConfigOptionResponse,
};
use meh_acp_client::{
    AcpAgent, Client, Connection, DEFAULT, EFFORT, FromAgent, MODEL, Message, ToAgent,
    content::from_acp, serve,
};
use meh_acp_extensions::{MoveToBackground, MovedToBackground};
use meh_claude::{
    background::Job,
    session::{
        Note, Opened, Sidecar, input, is_anthropics_own, its_skills, not_sent, paid_by_another,
        spelled,
    },
    translator::CAPABILITIES,
};
use meh_harness::{
    Known, LiveEnv, LiveHarness, LiveStart, NotSent, NotStarted, Reply, SignInSpec, StartSession,
    Work,
    background::{LogReader, POLL_INTERVAL, Tail},
    new_uuid, now_ms,
    processes::Environment,
    rpc::Peer,
    skills::as_it_reads_them,
};
use meh_proto::event::ModelChoice;
use serde_json::{Value, json, value::to_raw_value};
use std::{
    collections::HashSet,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::mpsc, time::MissedTickBehavior};

const STOPPED: &str = "Claude Code stopped unexpectedly";

#[derive(Default)]
pub struct Live(meh_claude::Live);

impl LiveHarness for Live {
    fn start<'a>(
        &'a self,
        env: &'a LiveEnv,
        spec: StartSession,
        environment: Environment,
    ) -> Reply<'a, LiveStart> {
        Box::pin(async move {
            let (sidecar, environment) = self.0.sidecar_for(env, &spec, environment).await?;
            start(sidecar, spec, &environment, &env.program).await
        })
    }
}

pub async fn start(
    sidecar: Arc<Sidecar>,
    spec: StartSession,
    environment: &Environment,
    program: &Path,
) -> Result<LiveStart, String> {
    let opened = match sidecar.open(&spec, environment, program).await {
        Ok(opened) => opened,
        Err(NotStarted::SessionGone) => return Ok(LiveStart::SessionGone),
        Err(NotStarted::Because(error)) => return Err(error),
    };
    let Opened {
        peer,
        run,
        session,
        notes,
        paid_by,
    } = opened;
    let native = Arc::new(Native { peer, run });
    if let Some(way) = paid_by {
        return Err(paid_by_another(&way));
    }
    let is_resumed = spec.resume.is_some();
    let (has_no_plans, counted) = match is_resumed {
        true => (spec.has_no_plans, spec.counted),
        false => (true, Default::default()),
    };
    let mut adapter = Adapter::new(SessionStart {
        session: session.clone(),
        folder: spec.folder.clone(),
        is_resumed,
        has_no_plans,
        thinks_in_notes: is_anthropics_own(&spec.sign_in),
    });
    let (stream, incoming) = mpsc::unbounded_channel();
    send(&stream, adapter.starts());
    let adapter = Arc::new(Mutex::new(adapter));
    let resumed = is_resumed.then(|| Resumed {
        sidecar,
        sign_in: spec.sign_in,
        session: session.clone(),
    });
    let connection = Claude(Arc::new(Shared {
        native,
        adapter: adapter.clone(),
        stream: stream.clone(),
        choice: Mutex::new(spec.choice.clone()),
        sent_choice: Mutex::new(spec.choice.clone()),
        arriving: Mutex::default(),
        prompting: tokio::sync::Mutex::new(()),
        resumed,
    }));
    let client = Client::new(session.clone(), spec.folder, counted, has_no_plans)
        .with_account_connector_prefix(meh_claude::translator::ACCOUNT_CONNECTOR_PREFIX);
    let client = Arc::new(Mutex::new(client));
    let (tell, outputs) = mpsc::unbounded_channel();
    tokio::spawn(pump(notes, adapter, stream));
    tokio::spawn(serve(client.clone(), incoming, tell));
    let agent = AcpAgent::new(connection, client, session, CAPABILITIES, spec.choice);
    Ok(LiveStart::Started {
        agent: Box::new(agent),
        outputs,
    })
}

fn send(stream: &mpsc::UnboundedSender<FromAgent>, messages: Vec<Message>) {
    for message in messages {
        let _ = stream.send(FromAgent::Message(message));
    }
}

struct Native {
    peer: Peer,
    run: u64,
}

impl Drop for Native {
    fn drop(&mut self) {
        let _ = self.peer.notify("stop", json!({"run": self.run}));
    }
}

impl Native {
    async fn ask(&self, method: &str, mut params: Value) -> Result<Value, NotSent> {
        params["run"] = self.run.into();
        self.peer.request(method, params).await.map_err(not_sent)
    }
}

struct Resumed {
    sidecar: Arc<Sidecar>,
    sign_in: SignInSpec,
    session: String,
}

impl Resumed {
    async fn has(&self, key: &str) -> Result<bool, NotSent> {
        let keys = [key.to_owned()];
        let known = self
            .sidecar
            .what_it_heard(&self.sign_in, &self.session, &keys, None);
        Ok(match known.await.map_err(not_sent)? {
            Known::NoSession => false,
            Known::Has { handovers, .. } => handovers.contains(&keys[0]),
        })
    }
}

struct Shared {
    native: Arc<Native>,
    adapter: Arc<Mutex<Adapter>>,
    stream: mpsc::UnboundedSender<FromAgent>,
    choice: Mutex<ModelChoice>,
    sent_choice: Mutex<ModelChoice>,
    arriving: Mutex<HashSet<i64>>,
    prompting: tokio::sync::Mutex<()>,
    resumed: Option<Resumed>,
}

struct Arriving<'a> {
    shared: &'a Shared,
    request: i64,
}

impl<'a> Arriving<'a> {
    fn new(shared: &'a Shared, request: i64) -> Self {
        shared.arriving.lock().unwrap().insert(request);
        Self { shared, request }
    }

    fn has_arrived(&self) -> Result<(), NotSent> {
        let is_wanted = self.shared.arriving.lock().unwrap().remove(&self.request);
        let taken_back = || NotSent::Refused("it was taken back".to_owned());
        is_wanted.then_some(()).ok_or_else(taken_back)
    }
}

impl Drop for Arriving<'_> {
    fn drop(&mut self) {
        if self.shared.arriving.lock().unwrap().remove(&self.request) {
            self.shared.say(vec![cancelled(self.request)]);
        }
    }
}

struct Claude(Arc<Shared>);

impl Connection for Claude {
    fn deliver(&self, message: ToAgent) -> Work<Result<(), NotSent>> {
        let claude = self.0.clone();
        Box::pin(async move {
            match message {
                ToAgent::Request(id, ClientRequest::PromptRequest(prompt)) => {
                    claude.prompt(id, *prompt).await
                }
                ToAgent::Request(id, request) => {
                    let answer = claude.answer(request).await;
                    let result = Box::new(answer);
                    claude.say(vec![Message::Response { id, result }]);
                    Ok(())
                }
                ToAgent::Cancel(cancel) => {
                    let RequestId::Number(request) = cancel.request_id else {
                        return Ok(());
                    };
                    if claude.arriving.lock().unwrap().remove(&request) {
                        claude.say(vec![cancelled(request)]);
                        return Ok(());
                    }
                    let key = claude.adapter.lock().unwrap().key_of(request);
                    match key {
                        Some(key) => claude.give_back(&key).await,
                        None => Ok(()),
                    }
                }
                ToAgent::Notification(ClientNotification::CancelSessionNotification(cancel)) => {
                    claude.cancel(&cancel.session_id.0).await
                }
                ToAgent::Notification(_) => Ok(()),
            }
        })
    }
}

fn refused(error: impl ToString) -> Error {
    Error::new(ErrorCode::InternalError.into(), error.to_string())
}

impl Shared {
    fn say(&self, messages: Vec<Message>) {
        send(&self.stream, messages);
    }

    async fn prompt(&self, id: i64, prompt: PromptRequest) -> Result<(), NotSent> {
        let arriving = Arriving::new(self, id);
        let _one_at_a_time = self.prompting.lock().await;
        let key = prompt.idempotency_key.map(|key| key.to_string());
        let is_new = key.is_none();
        let key = key.unwrap_or_else(new_uuid);
        let is_known = !is_new && {
            let (is_held, is_inserted) = {
                let adapter = self.adapter.lock().unwrap();
                (adapter.is_holding(&key), adapter.has_inserted(&key))
            };
            if is_held {
                arriving.has_arrived()?;
                self.sends_its_choice();
                let mut adapter = self.adapter.lock().unwrap();
                adapter.holds(id, &key, prompt.prompt);
                return Ok(());
            }
            let resumed = self.resumed.as_ref().filter(|_| !is_inserted);
            is_inserted
                || match resumed {
                    Some(resumed) => resumed.has(&key).await.unwrap_or(false),
                    None => false,
                }
        };
        if is_known {
            arriving.has_arrived()?;
            self.sends_its_choice();
            let said = self.adapter.lock().unwrap().was_inserted_before(id, &key);
            self.say(said);
            return Ok(());
        }
        let blocks: Vec<_> = prompt.prompt.iter().filter_map(from_acp).collect();
        let skills = its_skills(self.native.peer.clone(), self.native.run);
        let blocks = as_it_reads_them(&blocks, skills, spelled).await;
        let content = input(blocks.into_owned());
        arriving.has_arrived()?;
        let choice = self.choice.lock().unwrap().clone();
        let is_same_choice = *self.sent_choice.lock().unwrap() == choice;
        let (steers, turns) = {
            let mut adapter = self.adapter.lock().unwrap();
            adapter.holds(id, &key, prompt.prompt);
            (adapter.in_turn() && is_same_choice, adapter.turns())
        };
        let mut params = json!({"handover": key, "content": content});
        let method = if steers {
            "steer"
        } else {
            params["model"] = json!(choice.model);
            params["effort"] = json!(choice.effort);
            "send"
        };
        let handed = self.native.ask(method, params).await;
        let mut adapter = self.adapter.lock().unwrap();
        if let Err(error) = handed {
            adapter.didnt_get(&key);
            return Err(error);
        }
        self.sent_choice.lock().unwrap().clone_from(&choice);
        let said = match steers {
            true => vec![],
            false => adapter.begin_after(turns),
        };
        self.say(said);
        Ok(())
    }

    fn sends_its_choice(&self) {
        let choice = self.choice.lock().unwrap().clone();
        *self.sent_choice.lock().unwrap() = choice;
    }

    async fn give_back(&self, key: &str) -> Result<(), NotSent> {
        let given = self
            .native
            .ask("give_back", json!({"handover": key}))
            .await?;
        if given["is_back"] == true {
            let said = self.adapter.lock().unwrap().gave_back(key);
            self.say(said);
        }
        Ok(())
    }

    async fn cancel(&self, session: &str) -> Result<(), NotSent> {
        let is_child = session != self.adapter.lock().unwrap().session();
        if is_child {
            let task = json!({"task": session});
            return self.native.ask("stop_task", task).await.map(drop);
        }
        let held = {
            let mut adapter = self.adapter.lock().unwrap();
            adapter.interrupting();
            adapter.held_keys()
        };
        for key in held {
            self.give_back(&key).await?;
        }
        self.native.ask("interrupt", json!({})).await.map(drop)
    }

    async fn answer(&self, request: ClientRequest) -> Result<AgentResponse, Error> {
        match request {
            ClientRequest::SetSessionConfigOptionRequest(option) => self.choose(*option),
            ClientRequest::CancelTerminalRequest(its) => {
                self.stop_task(&its.terminal_id.0).await?;
                let done = CancelTerminalResponse::new();
                Ok(AgentResponse::CancelTerminalResponse(Box::new(done)))
            }
            ClientRequest::CancelToolCallRequest(its) => {
                self.stop_task(&its.tool_call_id.0).await?;
                let done = CancelToolCallResponse::new();
                Ok(AgentResponse::CancelToolCallResponse(Box::new(done)))
            }
            ClientRequest::CloseSessionRequest(_) => {
                self.native.ask("stop", json!({})).await.map_err(refused)?;
                let done = CloseSessionResponse::new();
                Ok(AgentResponse::CloseSessionResponse(Box::new(done)))
            }
            ClientRequest::ExtMethodRequest(request) => self.extension(*request).await,
            _ => Err(Error::method_not_found()),
        }
    }

    async fn stop_task(&self, task: &str) -> Result<(), Error> {
        let stopped = self.native.ask("stop_task", json!({"task": task})).await;
        stopped.map(drop).map_err(refused)
    }

    async fn extension(&self, request: ExtRequest) -> Result<AgentResponse, Error> {
        if &*request.method != MoveToBackground::METHOD {
            return Err(Error::method_not_found());
        }
        let moved = self.native.ask("move_to_background", json!({})).await;
        let has_moved = moved.map_err(refused)?["has_moved"] == true;
        let moved = to_raw_value(&MovedToBackground { has_moved }).map_err(refused)?;
        let response = ExtResponse::new(Arc::from(moved));
        Ok(AgentResponse::ExtMethodResponse(Box::new(response)))
    }

    fn choose(&self, option: SetSessionConfigOptionRequest) -> Result<AgentResponse, Error> {
        let SessionConfigOptionValue::Id { value } = option.value else {
            return Err(Error::invalid_params());
        };
        let value = value.0.to_string();
        let mut choice = self.choice.lock().unwrap();
        match &*option.config_id.0 {
            MODEL => choice.model = value,
            EFFORT => choice.effort = Some(value).filter(|value| value != DEFAULT),
            _ => return Err(Error::invalid_params()),
        }
        let done = SetSessionConfigOptionResponse::new(vec![]);
        Ok(AgentResponse::SetSessionConfigOptionResponse(Box::new(
            done,
        )))
    }
}

async fn look(logs: &mut LogReader, jobs: &[Job]) -> Vec<(String, Tail)> {
    logs.retain(|task| jobs.iter().any(|job| job.task == task));
    let mut tails = vec![];
    for job in jobs {
        if let Ok(own) = Tail::read(&job.output).await {
            let tail = logs.latest(&job.task, own, &job.logs).await;
            tails.push((job.task.clone(), tail));
        }
    }
    tails
}

async fn pump(
    mut notes: mpsc::UnboundedReceiver<Note>,
    adapter: Arc<Mutex<Adapter>>,
    stream: mpsc::UnboundedSender<FromAgent>,
) {
    let mut logs = LogReader::default();
    let mut looks = tokio::time::interval(POLL_INTERVAL);
    looks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let reason = loop {
        let (due, has_something) = {
            let adapter = adapter.lock().unwrap();
            (adapter.deadline(), adapter.has_something_to_look_at())
        };
        let due_in = due.map(|at| Duration::from_millis(at.saturating_sub(now_ms())));
        let note = tokio::select! {
            biased;
            note = notes.recv() => note,
            _ = looks.tick(), if has_something => {
                let jobs = adapter.lock().unwrap().jobs();
                let tails = look(&mut logs, &jobs).await;
                send(&stream, adapter.lock().unwrap().looks(tails));
                continue;
            }
            () = tokio::time::sleep(due_in.unwrap_or_default()), if due_in.is_some() => {
                send(&stream, adapter.lock().unwrap().tick(now_ms()));
                continue;
            }
        };
        let mut adapter = adapter.lock().unwrap();
        let said = match note {
            Some(Note::Message(message)) => adapter.message(&message, now_ms()),
            Some(Note::Title(title)) => adapter.title(title),
            Some(Note::WakeUps(planned)) => adapter.plans(&planned),
            Some(Note::OnDisk(jobs)) => {
                adapter.finds_on_disk(&jobs);
                vec![]
            }
            Some(Note::Reached(tell)) => {
                let _ = stream.send(FromAgent::Flushed(tell));
                vec![]
            }
            Some(Note::Closed(reason)) => break reason,
            None => break None,
        };
        send(&stream, said);
    };
    let reason = reason.unwrap_or_else(|| STOPPED.to_owned());
    let _ = stream.send(FromAgent::Closed(Some(reason)));
}
