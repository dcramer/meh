mod steer_read_point;

use super::{
    terms,
    translator::{CAPABILITIES, SIGN_IN_NEEDED, Translator},
};
use meh_harness::{
    Capabilities, Cloud, LiveAgent, NotSent, NotStarted, Output, Reply, SignInSpec, models, now_ms,
    process::Process,
    processes::{Environment, runs_something_besides},
    rpc::{self, INTERNAL, Incoming, NOT_FOUND, Peer, RpcError},
    skills::{BY_ITSELF, in_a_project, in_packs, may_name_one, own_names, spelled_in},
};
use meh_proto::{
    content::{Block, Data},
    event::{EventKind, ModelChoice},
    id::QuestionId,
    profile::{Account, Model},
    skills::Skill,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use steer_read_point::SteerReadPoint;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    process::{Child, Command},
    sync::mpsc,
    time::Instant,
};

const MODEL: &str = "model";
const EFFORT: &str = "thought_level";
const MOST_MODELS: usize = 40;
const SCHEDULE: &str = "schedule";
const WORKFLOW: &str = "run_workflow";
const WORKFLOW_ENDS_WITHIN: Duration = Duration::from_hours(24);
const MAY_GO_ON_WITHIN: Duration = Duration::from_mins(10);

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error("Antigravity sent a reply meh doesn't understand: {0}")]
    Unexpected(&'static str),
    #[error("Antigravity doesn't have that session anymore")]
    Gone,
    #[error("nothing is running")]
    NotRunning,
}

type Result<T> = std::result::Result<T, SessionError>;

impl From<SessionError> for NotStarted {
    fn from(error: SessionError) -> Self {
        match error {
            SessionError::Gone => Self::SessionGone,
            error => Self::Because(error.to_string()),
        }
    }
}

impl From<SessionError> for NotSent {
    fn from(error: SessionError) -> Self {
        match error {
            SessionError::Rpc(error) => error.into(),
            error => Self::Refused(error.to_string()),
        }
    }
}

const HOOK: &str = "MEH_HOOK";

pub struct Meh<'a> {
    pub program: &'a Path,
    pub environment: Environment,
    pub servers: Vec<String>,
}

impl Meh<'_> {
    pub fn mcp_servers(&self) -> Vec<Value> {
        let environment = self.environment.iter();
        let environment: Vec<_> = environment
            .map(|(name, value)| json!({"name": name, "value": value}))
            .collect();
        let one = |name: &str, args: &[&str]| json!({"name": name, "command": self.program, "args": args, "env": environment});
        let others = self.servers.iter().map(|name| one(name, &["mcp", name]));
        [one("meh", &["mcp"])].into_iter().chain(others).collect()
    }
}

pub fn spawn(
    program: &Path,
    sign_in: &SignInSpec,
    folder: &Path,
    meh: Option<&Meh>,
    path: Option<&str>,
) -> std::io::Result<Child> {
    let mut command = Command::new(program);
    command
        .arg("acp")
        .env_remove("GEMINI_API_KEY")
        .envs(path.map(|path| ("PATH", path)))
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    if let Some(Meh {
        program,
        environment,
        ..
    }) = meh
    {
        command
            .arg("--dangerously-skip-permissions")
            .envs(environment)
            .env(HOOK, program);
    }
    if let Some(home) = &sign_in.home {
        command.arg("--gemini-dir").arg(home);
    }
    if let Some(key) = &sign_in.api_key {
        command.env("GEMINI_API_KEY", key);
    }
    if let Some(Cloud { project, location }) = &sign_in.cloud {
        command.env("GOOGLE_CLOUD_PROJECT", project);
        command.env("GOOGLE_CLOUD_LOCATION", location);
    }
    command.env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
    let mut child = command.spawn()?;
    rpc::log_errors("Antigravity", &mut child);
    Ok(child)
}

pub async fn initialize(peer: &Peer, sign_in: &SignInSpec) -> Result<Value> {
    let client = json!({"name": "meh", "title": "meh", "version": meh_link::release::VERSION});
    let can_do = json!({"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false});
    let hello = json!({"protocolVersion": 1, "clientInfo": client, "clientCapabilities": can_do});
    let about = peer.request("initialize", hello).await?;
    let way_in = match sign_in {
        SignInSpec {
            api_key: Some(_), ..
        } => Some("gemini-api-key"),
        SignInSpec { cloud: Some(_), .. } => Some("agent-platform"),
        _ => None,
    };
    if let Some(way_in) = way_in {
        let asked = json!({"methodId": way_in});
        peer.request("authenticate", asked).await?;
    }
    Ok(about)
}

fn option<'a>(options: &'a Value, id: &str) -> Option<&'a Value> {
    let mut options = options.as_array().into_iter().flatten();
    options.find(|option| option["id"] == id)
}

fn values(option: &Value) -> Vec<&Value> {
    let listed = option["options"].as_array().into_iter().flatten();
    let flat = listed.flat_map(|entry| match entry["options"].as_array() {
        Some(group) => group.iter().collect(),
        None => vec![entry],
    });
    flat.collect()
}

fn current(options: &Value, id: &str) -> Option<String> {
    let current = option(options, id)?["currentValue"].as_str()?;
    Some(current.to_owned())
}

async fn set(peer: &Peer, session: &str, id: &str, value: &str) -> Result<Value> {
    let asked = json!({"sessionId": session, "configId": id, "value": value});
    let mut reply = peer.request("session/set_config_option", asked).await?;
    Ok(reply["configOptions"].take())
}

async fn choose(
    peer: &Peer,
    session: &str,
    options: &mut Value,
    choice: &ModelChoice,
) -> Result<()> {
    let wanted = [
        (MODEL, models::chosen(&choice.model)),
        (EFFORT, choice.effort.as_deref()),
    ];
    for (id, wanted) in wanted {
        let Some(wanted) = wanted.filter(|wanted| !wanted.is_empty()) else {
            continue;
        };
        let is_there = option(options, id)
            .is_some_and(|option| values(option).iter().any(|value| value["value"] == wanted));
        let is_set = current(options, id).as_deref() == Some(wanted);
        if (id == MODEL || is_there) && !is_set {
            *options = set(peer, session, id, wanted).await?;
        }
    }
    Ok(())
}

pub type Made = OnceLock<String>;

fn made(opened: &Value, made: &Made) -> Result<String> {
    let id = session_id(opened)?;
    Ok(made.get_or_init(|| id).clone())
}

pub async fn inspect(
    peer: &Peer,
    sign_in: &SignInSpec,
    session: &Made,
) -> Result<(Option<Account>, Vec<Model>)> {
    let folder = std::env::temp_dir();
    let asked = json!({"cwd": folder, "mcpServers": []});
    let mut opened = match peer.request("session/new", asked).await {
        Err(RpcError::Refused(SIGN_IN_NEEDED, ..)) if sign_in.cloud.is_none() => {
            return Ok((None, vec![]));
        }
        opened => opened?,
    };
    let session = made(&opened, session)?;
    let tier = &opened["_meta"]["antigravity"]["tier"];
    let tier = tier.as_str().or(tier["name"].as_str());
    let account = match &sign_in.cloud {
        Some(Cloud { project, location }) => Account::AgentPlatform {
            project: project.clone(),
            location: location.clone(),
        },
        None => Account::Subscription {
            email: None,
            plan: tier.map(str::to_owned),
            organization: None,
        },
    };
    let options = opened["configOptions"].take();
    let models = models(peer, &session, options).await?;
    let _ = peer
        .request("session/close", json!({"sessionId": session}))
        .await;
    Ok((Some(account), models))
}

async fn models(peer: &Peer, session: &str, options: Value) -> Result<Vec<Model>> {
    let usual = current(&options, MODEL);
    let Some(listed) = option(&options, MODEL).map(|option| values(option)) else {
        return Ok(vec![]);
    };
    let mut models = vec![];
    for model in listed.into_iter().take(MOST_MODELS) {
        let text = |key: &str| model[key].as_str().map(str::to_owned);
        let Some(id) = text("value") else { continue };
        let is_default = usual.as_ref() == Some(&id);
        let with_it = if is_default {
            options.clone()
        } else {
            match set(peer, session, MODEL, &id).await {
                Ok(with_it) => with_it,
                Err(SessionError::Rpc(RpcError::Refused(code, ..))) if code != SIGN_IN_NEEDED => {
                    continue;
                }
                Err(error) => return Err(error),
            }
        };
        let efforts = option(&with_it, EFFORT).map(values).unwrap_or_default();
        let efforts = efforts.iter().filter_map(|effort| effort["value"].as_str());
        models.push(Model {
            name: text("name").unwrap_or_else(|| id.clone()),
            description: text("description").unwrap_or_default(),
            efforts: efforts.map(str::to_owned).collect(),
            default_effort: current(&with_it, EFFORT),
            is_default,
            id,
            is_older: false,
        });
    }
    Ok(models)
}

fn session_id(opened: &Value) -> Result<String> {
    let id = opened["sessionId"].as_str().map(str::to_owned);
    id.ok_or(SessionError::Unexpected("session/new"))
}

fn refuse(peer: &Peer, id: Value, method: &str) {
    let _ = if method == "session/request_permission" {
        peer.respond(id, json!({"outcome": {"outcome": "cancelled"}}))
    } else {
        peer.refuse(id, method)
    };
}

async fn resume(peer: &Peer, session: Value) -> Result<Value> {
    let refused = match peer.request("session/resume", session.clone()).await {
        Err(refused @ RpcError::Refused(INTERNAL | NOT_FOUND, ..)) => refused,
        resumed => return Ok(resumed?),
    };
    match peer.request("session/load", session).await {
        Err(RpcError::Refused(NOT_FOUND, ..)) => Err(SessionError::Gone),
        _ => Err(refused.into()),
    }
}

fn before_it_got_this(error: SessionError) -> SessionError {
    match error {
        SessionError::Rpc(RpcError::Unanswered) => RpcError::Closed.into(),
        error => error,
    }
}

pub struct Options {
    pub folder: PathBuf,
    pub resume: Option<String>,
    pub choice: ModelChoice,
    pub servers: Vec<Value>,
    pub skills: Vec<PathBuf>,
    pub sign_in: SignInSpec,
}

struct Asked {
    id: u64,
    handover: String,
    is_first: bool,
    is_heard: bool,
}

#[derive(Default)]
struct State {
    asked: Vec<Asked>,
    deferred_steers: Vec<String>,
    read_point: SteerReadPoint,
    asked_ms: u64,
    takes_no_more: bool,
    was_stopped: bool,
    has_had_a_turn: bool,
    schedules: BTreeSet<String>,
    stays_until: Option<Instant>,
}

impl State {
    fn sees(&mut self, update: &Value) {
        let name = update["name"].as_str();
        if let (Some(SCHEDULE), Some(id)) = (name, update["toolCallId"].as_str()) {
            match update["status"].as_str() {
                Some("completed" | "failed") => self.schedules.remove(id),
                _ => self.schedules.insert(id.to_owned()),
            };
        }
        let stays = if name == Some(WORKFLOW) {
            WORKFLOW_ENDS_WITHIN
        } else if self.asked.is_empty() && works(update) {
            MAY_GO_ON_WITHIN
        } else {
            return;
        };
        self.stays_until = self.stays_until.max(Some(Instant::now() + stays));
    }

    fn is_done(&self) -> bool {
        let may_go_on = self.stays_until.is_some_and(|until| Instant::now() < until);
        let goes_on = may_go_on || !self.schedules.is_empty();
        self.has_had_a_turn && self.asked.is_empty() && !goes_on
    }

    fn has_waiting_steer(&self) -> bool {
        !self.deferred_steers.is_empty()
            || self
                .asked
                .iter()
                .any(|asked| !asked.is_first && !asked.is_heard)
    }

    fn observe(&mut self, update: &Value) -> Vec<Output> {
        let mut settled = vec![];
        if works(update)
            && let Some(first) = self
                .asked
                .first_mut()
                .filter(|asked| asked.is_first && !asked.is_heard)
        {
            first.is_heard = true;
            settled.push(heard(first.handover.clone()));
        }
        let reached = self.read_point.observe(update);
        let ready = reached || (self.read_point.is_reached() && works(update));
        let first_settled = self
            .asked
            .first()
            .is_none_or(|asked| !asked.is_first || asked.is_heard);
        if ready && first_settled && self.has_waiting_steer() {
            settled.extend(self.release_waiting_steers());
        }
        settled
    }

    fn release_waiting_steers(&mut self) -> Vec<Output> {
        let mut settled: Vec<_> = self.deferred_steers.drain(..).map(heard).collect();
        for asked in &mut self.asked {
            if !asked.is_first && !asked.is_heard {
                asked.is_heard = true;
                settled.push(heard(asked.handover.clone()));
            }
        }
        self.read_point.cleared();
        settled
    }
}

fn works(update: &Value) -> bool {
    let kind = update["sessionUpdate"].as_str();
    let does = [
        "agent_message_chunk",
        "agent_thought_chunk",
        "tool_call",
        "plan",
    ];
    kind.is_some_and(|kind| does.contains(&kind))
}

fn heard(handover: String) -> Output {
    Output::Heard {
        handover,
        is_saved: true,
    }
}

pub struct Session {
    peer: Peer,
    id: String,
    options: tokio::sync::Mutex<Value>,
    state: Arc<Mutex<State>>,
    folder: PathBuf,
    skills: Vec<Skill>,
    own_names: BTreeMap<String, String>,
    outputs: mpsc::WeakUnboundedSender<Output>,
}

impl Session {
    pub async fn start(
        reader: impl AsyncRead + Unpin + Send + 'static,
        writer: impl AsyncWrite + Unpin + Send + 'static,
        options: Options,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Output>)> {
        let (peer, incoming) = rpc::connect(reader, writer, Some(terms::RULES));
        let about = initialize(&peer, &options.sign_in).await?;
        let mut asked = json!({
            "cwd": options.folder,
            "mcpServers": options.servers,
        });
        let can_do = &about["agentCapabilities"]["sessionCapabilities"];
        let takes_skills = !can_do["additionalDirectories"].is_null();
        let given = options.skills.as_slice();
        let given = if takes_skills { given } else { &[] };
        if !given.is_empty() {
            asked["additionalDirectories"] = json!(given);
        }
        let (skills, own_names) = (in_packs(given), own_names(given));
        let (mut opened, id) = match options.resume {
            Some(id) => {
                asked["sessionId"] = json!(id);
                (resume(&peer, asked).await?, id)
            }
            None => {
                let opened = peer.request("session/new", asked).await?;
                let id = session_id(&opened)?;
                (opened, id)
            }
        };
        let mut config = opened["configOptions"].take();
        choose(&peer, &id, &mut config, &options.choice).await?;
        let (outputs, receiver) = mpsc::unbounded_channel();
        let state = Arc::new(Mutex::new(State::default()));
        let pump = Pump {
            peer: peer.clone(),
            translator: Translator::new(options.folder.clone()),
            session: id.clone(),
            state: state.clone(),
            outputs,
        };
        let session = Self {
            peer,
            id,
            options: config.into(),
            state,
            folder: options.folder,
            skills,
            own_names,
            outputs: pump.outputs.downgrade(),
        };
        tokio::spawn(pump.run(incoming));
        Ok((session, receiver))
    }

    fn input(&self, content: &[Block]) -> Value {
        let own = |name: &str| self.own_names.get(name).cloned();
        let spell = |name: &str| format!("/{}", own(name).unwrap_or_else(|| name.to_owned()));
        if !may_name_one(content) {
            return input(content).into();
        }
        let now = in_a_project(&self.folder, [BY_ITSELF]).into_iter();
        let now = now.map(|its| Skill {
            name: its.name,
            about: its.about,
            ..Skill::default()
        });
        let all: Vec<_> = self.skills.iter().cloned().chain(now).collect();
        input(&spelled_in(content, &all, spell)).into()
    }

    async fn send(&self, handover: &str, content: &[Block], choice: &ModelChoice) -> Result<()> {
        let mut options = self.options.lock().await;
        let chosen = choose(&self.peer, &self.id, &mut options, choice).await;
        chosen.map_err(before_it_got_this)?;
        let prompt = self.input(content);
        let mut state = self.state.lock().unwrap();
        state.was_stopped = false;
        state.asked_ms = now_ms();
        self.ask(&mut state, handover, prompt, true)?;
        if let Some(outputs) = self.outputs.upgrade() {
            let _ = outputs.send(Output::Event(EventKind::TurnStarted));
        }
        Ok(())
    }

    fn steer(&self, handover: &str, content: &[Block]) -> Result<()> {
        let prompt = self.input(content);
        let mut state = self.state.lock().unwrap();
        if state.asked.is_empty() || state.was_stopped {
            return Err(SessionError::NotRunning);
        }
        self.ask(&mut state, handover, prompt, false)
    }

    fn ask(&self, state: &mut State, handover: &str, prompt: Value, is_first: bool) -> Result<()> {
        let asked = json!({"sessionId": self.id, "prompt": prompt});
        let id = self.peer.request_in_order("session/prompt", asked)?;
        if is_first {
            state.deferred_steers.clear();
            state.read_point.prompt_started();
        } else {
            let first = !state.has_waiting_steer();
            state.read_point.steer_sent(first);
        }
        state.asked.push(Asked {
            id,
            handover: handover.to_owned(),
            is_first,
            is_heard: false,
        });
        Ok(())
    }

    fn interrupt(&self) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        if state.asked.is_empty() {
            return Err(SessionError::NotRunning);
        }
        state.was_stopped = true;
        let cancel = json!({"sessionId": self.id});
        Ok(self.peer.notify("session/cancel", cancel)?)
    }
}

struct Pump {
    peer: Peer,
    translator: Translator,
    session: String,
    state: Arc<Mutex<State>>,
    outputs: mpsc::UnboundedSender<Output>,
}

impl Pump {
    async fn run(mut self, mut incoming: mpsc::UnboundedReceiver<Incoming>) {
        while let Some(message) = incoming.recv().await {
            match message {
                Incoming::Notification { method, params } => {
                    if method == "session/update" && params["sessionId"] == self.session.as_str() {
                        let update = &params["update"];
                        let (heard, asked_ms) = {
                            let mut state = self.state.lock().unwrap();
                            state.sees(update);
                            let is_asked = !state.asked.is_empty();
                            let heard = state.observe(update);
                            (heard, is_asked.then_some(state.asked_ms))
                        };
                        if !heard.is_empty() {
                            let mut outputs = self.translator.finish_message();
                            outputs.extend(heard);
                            self.tell(outputs);
                        }
                        if let Some(asked_ms) = asked_ms {
                            self.translator.begins(asked_ms);
                        }
                        let outputs = self.translator.update(update, now_ms());
                        self.tell(outputs);
                    }
                }
                Incoming::Request { id, method, params } => self.request(id, &method, &params),
                Incoming::Reply { id, result } => self.reply(id, result),
            }
        }
        let was_stopped = {
            let mut state = self.state.lock().unwrap();
            if std::mem::take(&mut state.asked).is_empty() {
                return;
            }
            state.was_stopped
        };
        if was_stopped {
            let outputs = self.translator.finish(was_stopped, now_ms());
            return self.tell(outputs);
        }
        let mut outputs = self.translator.is_gone(now_ms());
        outputs.push(Output::CutOff(
            "Antigravity stopped unexpectedly".to_owned(),
        ));
        self.tell(outputs);
    }

    fn tell(&self, outputs: Vec<Output>) {
        for output in outputs {
            let _ = self.outputs.send(output);
        }
    }

    fn reply(&mut self, id: u64, result: std::result::Result<Value, RpcError>) {
        let state = self.state.clone();
        let mut state = state.lock().unwrap();
        let Some(at) = state.asked.iter().position(|asked| asked.id == id) else {
            return;
        };
        let asked = state.asked.remove(at);
        let mut outputs = self.translator.finish_message();
        let is_busy = !asked.is_first
            && !asked.is_heard
            && matches!(result, Err(RpcError::Refused(INTERNAL, ..)));
        if is_busy && !state.takes_no_more {
            state.takes_no_more = true;
            outputs.push(Output::Capabilities(Capabilities {
                steer: false,
                ..CAPABILITIES
            }));
        }
        let was_cancelled = matches!(&result, Ok(reply) if reply["stopReason"] == "cancelled");
        if asked.is_first && result.is_ok() && !was_cancelled {
            state.read_point.prompt_ended();
        }
        let mut settled = vec![];
        if !asked.is_heard {
            match &result {
                Err(_) => settled.push(Output::Dropped(asked.handover)),
                Ok(_) if !asked.is_first && (state.was_stopped || was_cancelled) => {
                    settled.push(Output::Dropped(asked.handover));
                }
                Ok(_)
                    if !asked.is_first
                        && !state.asked.is_empty()
                        && !state.read_point.is_reached() =>
                {
                    state.deferred_steers.push(asked.handover);
                }
                Ok(_) => settled.push(heard(asked.handover)),
            }
        }
        if !state.has_waiting_steer() {
            state.read_point.cleared();
        }
        if !is_busy {
            self.translator.reply(result);
        }
        if state.asked.is_empty() {
            let deferred = std::mem::take(&mut state.deferred_steers);
            let deferred_outputs = deferred.into_iter().map(|handover| {
                if state.was_stopped || was_cancelled {
                    Output::Dropped(handover)
                } else {
                    heard(handover)
                }
            });
            let mut end_settled: Vec<_> = deferred_outputs.collect();
            end_settled.extend(settled);
            state.read_point.cleared();
            state.has_had_a_turn = true;
            if std::mem::take(&mut state.takes_no_more) {
                outputs.push(Output::Capabilities(CAPABILITIES));
            }
            let mut end = self.translator.finish(state.was_stopped, now_ms());
            if !end_settled.is_empty() {
                let at = end.len().saturating_sub(1);
                end.splice(at..at, end_settled);
            }
            outputs.extend(end);
        } else {
            outputs.extend(settled);
        }
        self.tell(outputs);
    }

    fn request(&self, id: Value, method: &str, params: &Value) {
        let was_stopped = self.state.lock().unwrap().was_stopped;
        let choices = params["options"].as_array().into_iter().flatten();
        let mut allows = choices.filter(|choice| {
            let kind = choice["kind"].as_str().unwrap_or_default();
            kind.starts_with("allow")
        });
        match allows.next().filter(|_| !was_stopped) {
            Some(choice) if method == "session/request_permission" => {
                let yes = json!({"outcome": "selected", "optionId": choice["optionId"]});
                let _ = self.peer.respond(id, json!({"outcome": yes}));
            }
            _ => refuse(&self.peer, id, method),
        }
    }
}

pub struct Antigravity {
    pub session: Session,
    pub process: Process,
    pub helpers: PathBuf,
}

impl Antigravity {
    fn left_something_running(&self) -> bool {
        let is_helper = |words: &[String]| matches!(words, [program, mcp, ..] if Path::new(program) == self.helpers && mcp == "mcp");
        let id = self.process.id();
        id.is_some_and(|id| runs_something_besides(id, is_helper))
    }
}

impl LiveAgent for Antigravity {
    fn session(&self) -> String {
        self.session.id.clone()
    }

    fn capabilities(&self) -> Capabilities {
        let state = self.session.state.lock().unwrap();
        Capabilities {
            steer: CAPABILITIES.steer && !state.takes_no_more,
            ..CAPABILITIES
        }
    }

    fn may_begin_what_it_hasnt_read(&self) -> bool {
        let state = self.session.state.lock().unwrap();
        state.asked.iter().any(|asked| !asked.is_heard) || !state.deferred_steers.is_empty()
    }

    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        choice: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        Box::pin(async { Ok(self.session.send(handover, content, choice).await?) })
    }

    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        Box::pin(async { Ok(self.session.steer(handover, content)?) })
    }

    fn interrupt(&self) -> Reply<'_, ()> {
        Box::pin(async { self.session.interrupt().map_err(|e| e.to_string()) })
    }

    fn close(&self) -> Reply<'_, ()> {
        Box::pin(async {
            self.process.end().await;
            Ok(())
        })
    }

    fn can_rest(&self) -> bool {
        let is_done = self.session.state.lock().unwrap().is_done();
        is_done && !self.left_something_running()
    }

    fn stop_task<'a>(&'a self, _: &'a str) -> Reply<'a, ()> {
        meh_harness::runs_nothing_in_the_background()
    }

    fn answer<'a>(&'a self, _: QuestionId, _: &'a str) -> Reply<'a, (), NotSent> {
        let gone = "that question was already answered or withdrawn".to_owned();
        Box::pin(async { Err(NotSent::Refused(gone)) })
    }

    fn move_to_background(&self) -> Reply<'_, bool> {
        meh_harness::moves_nothing_to_the_background()
    }

    fn give_back<'a>(&'a self, _: &'a str) -> Reply<'a, meh_harness::GivenBack> {
        meh_harness::cant_give_back()
    }
}

fn input(content: &[Block]) -> Vec<Value> {
    let mut blocks = content.iter().peekable();
    let mut prompt = vec![];
    while let Some(block) = blocks.next() {
        let part = match block {
            Block::Text { text } => {
                let mut joined = text.clone();
                while let Some(Block::Text { text }) = blocks.peek() {
                    joined.push_str("\n\n");
                    joined.push_str(text);
                    blocks.next();
                }
                json!({"type": "text", "text": joined})
            }
            Block::Image {
                mime,
                data: Data::Base64(data),
                ..
            } => json!({"type": "image", "mimeType": mime, "data": data}),
            Block::Audio {
                mime,
                data: Data::Base64(data),
                ..
            } => json!({"type": "audio", "mimeType": mime, "data": data}),
            Block::ResourceLink { uri, name, .. } => {
                json!({"type": "resource_link", "uri": uri, "name": name})
            }
            Block::Resource {
                uri,
                mime,
                data: Data::Text(text),
                ..
            } => {
                let resource = json!({"uri": uri, "mimeType": mime, "text": text});
                json!({"type": "resource", "resource": resource})
            }
            _ => continue,
        };
        prompt.push(part);
    }
    prompt
}

const PLUGIN: &str = "config/plugins/meh";

pub fn install_hooks(settings: &Path) -> std::io::Result<()> {
    let only_in_threads =
        format!("if [ -n \"${HOOK}\" ]; then exec \"${HOOK}\" hook; else echo '{{}}'; fi");
    let ask = json!({"type": "command", "command": only_in_threads, "timeout": 30});
    let hooks = json!({"meh": {
        "PostToolUse": [{"matcher": "write_file|edit_file", "hooks": [ask]}],
    }});
    let about = json!({
        "name": "meh",
        "description": "Added by meh. Passes on what you say mid-turn. It does nothing outside \
                        meh's threads.",
        "version": meh_link::release::VERSION,
    });
    let folder = settings.join(PLUGIN);
    std::fs::create_dir_all(&folder)?;
    for (name, content) in [("plugin.json", about), ("hooks.json", hooks)] {
        let (path, content) = (folder.join(name), content.to_string());
        if std::fs::read_to_string(&path).ok().as_ref() != Some(&content) {
            std::fs::write(path, content)?;
        }
    }
    Ok(())
}

pub fn remove_hooks(settings: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(settings.join(PLUGIN)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_harness::skills::IN_A_PLUGIN;
    use meh_proto::event::{Live, TurnEnd};
    use tokio::io::{
        AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf,
        duplex, split,
    };

    mod stories;

    struct Agy {
        heard: Lines<BufReader<ReadHalf<DuplexStream>>>,
        says: WriteHalf<DuplexStream>,
    }

    impl Agy {
        async fn hears(&mut self, method: &str) -> Value {
            let line = self.heard.next_line().await.unwrap().unwrap();
            let message: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(message["method"], method, "{message}");
            message
        }

        async fn say(&mut self, message: Value) {
            let line = format!("{message}\n");
            self.says.write_all(line.as_bytes()).await.unwrap();
        }

        async fn answer(&mut self, asked: &Value, result: Value) {
            self.say(json!({"jsonrpc": "2.0", "id": asked["id"], "result": result}))
                .await;
        }

        async fn refuse(&mut self, asked: &Value, code: i64, why: &str) {
            let error = json!({"code": code, "message": why});
            self.say(json!({"jsonrpc": "2.0", "id": asked["id"], "error": error}))
                .await;
        }

        async fn update(&mut self, update: Value) {
            let params = json!({"sessionId": SESSION, "update": update});
            self.say(json!({"jsonrpc": "2.0", "method": "session/update", "params": params}))
                .await;
        }

        async fn writes(&mut self, text: &str) {
            self.update(json!({"sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": text}}))
                .await;
        }

        async fn opens(&mut self) -> Value {
            let hello = self.hears("initialize").await;
            self.answer(&hello, json!({"protocolVersion": 1})).await;
            let new = self.hears("session/new").await;
            let opened = json!({"sessionId": SESSION, "configOptions": config("flash", "low")});
            self.answer(&new, opened).await;
            new
        }
    }

    const HANDOVER: &str = "first";
    const LATER: &str = "second";
    const SESSION: &str = "ec33ebf9-0cba-4100-8142-c61503f6c587";

    fn config(model: &str, effort: &str) -> Value {
        let value = |value: &str| json!({"value": value, "name": value.to_uppercase()});
        let mut options = vec![json!({"id": "model", "currentValue": model, "options": [
            {"name": "Gemini", "options": [value("flash"), value("pro")]},
        ]})];
        if model == "flash" {
            let levels = [value("low"), value("high")];
            let effort = json!({"id": "thought_level", "currentValue": effort, "options": levels});
            options.push(effort);
        }
        json!(options)
    }

    fn choice(model: &str, effort: Option<&str>) -> ModelChoice {
        ModelChoice {
            model: model.to_owned(),
            effort: effort.map(str::to_owned),
        }
    }

    fn options(resume: Option<&str>, choice: ModelChoice) -> Options {
        Options {
            skills: vec![],
            folder: "/work/api".into(),
            resume: resume.map(str::to_owned),
            choice,
            servers: vec![json!({"name": "meh"})],
            sign_in: SignInSpec::default(),
        }
    }

    fn wires() -> (Agy, ReadHalf<DuplexStream>, WriteHalf<DuplexStream>) {
        let (ours, theirs) = duplex(64 * 1024);
        let (reader, writer) = split(ours);
        let (heard, says) = split(theirs);
        let heard = BufReader::new(heard).lines();
        (Agy { heard, says }, reader, writer)
    }

    async fn started() -> (Session, mpsc::UnboundedReceiver<Output>, Agy) {
        let (mut agy, reader, writer) = wires();
        let start = Session::start(reader, writer, options(None, choice("", None)));
        let (session, _) = tokio::join!(start, agy.opens());
        let (session, outputs) = session.unwrap();
        (session, outputs, agy)
    }

    fn says(text: &str) -> Vec<Block> {
        vec![Block::text(text)]
    }

    async fn next(outputs: &mut mpsc::UnboundedReceiver<Output>) -> EventKind {
        loop {
            match meh_testing::soon(outputs.recv()).await.unwrap() {
                Output::Event(EventKind::Responded(_)) => {}
                Output::Event(kind) => return kind,
                Output::SignedOut => panic!("signed out"),
                _ => {}
            }
        }
    }

    async fn hears_next(outputs: &mut mpsc::UnboundedReceiver<Output>) -> Output {
        loop {
            let said = meh_testing::soon(outputs.recv()).await.unwrap();
            if matches!(said, Output::Heard { .. } | Output::Dropped(_)) {
                return said;
            }
        }
    }

    fn text_of_live(output: Option<Output>) -> String {
        match output.unwrap() {
            Output::Live(Live::Text { append, .. }) => append,
            _ => String::new(),
        }
    }

    fn text(kind: &EventKind) -> &str {
        match kind {
            EventKind::AgentMessage { content, .. } => match &content[..] {
                [Block::Text { text }] => text,
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn adjacent_texts_are_paragraphs_and_attachments_stay_between_them() {
        let image = json!({"type": "image", "mimeType": "image/png", "data": "aQ=="});
        let audio = json!({"type": "audio", "mimeType": "audio/wav", "data": "YQ=="});
        let link = json!({"type": "resource_link", "uri": "file:///a", "name": "a"});
        let resource = json!({"type": "resource", "resource": {
            "uri": "file:///b", "mimeType": "text/plain", "text": "File contents"
        }});
        let blocks = [
            Block::text("One"),
            Block::text("Two"),
            Block::text("Three"),
            Block::from_mcp(&image).unwrap(),
            Block::text("Four"),
            Block::from_mcp(&audio).unwrap(),
            Block::from_mcp(&link).unwrap(),
            Block::from_mcp(&resource).unwrap(),
            Block::text("Five"),
            Block::text("Six"),
        ];
        let text = |text: &str| json!({"type": "text", "text": text});
        assert_eq!(
            input(&blocks),
            [
                text("One\n\nTwo\n\nThree"),
                image,
                text("Four"),
                audio,
                link,
                resource,
                text("Five\n\nSix"),
            ]
        );
    }

    #[tokio::test]
    async fn a_new_thread_gets_mehs_server_and_your_model_and_nothing_more() {
        let (mut agy, reader, writer) = wires();
        let start = Session::start(reader, writer, options(None, choice("pro", Some("high"))));
        let agys = async {
            let new = agy.opens().await;
            assert_eq!(new["params"]["cwd"], "/work/api");
            assert_eq!(new["params"]["mcpServers"], json!([{"name": "meh"}]));
            assert_eq!(new["params"].as_object().unwrap().len(), 2);
            let set = agy.hears("session/set_config_option").await;
            assert_eq!(set["params"]["configId"], "model");
            assert_eq!(set["params"]["value"], "pro");
            let now = json!({"configOptions": config("pro", "")});
            agy.answer(&set, now).await;
        };
        let (session, ()) = tokio::join!(start, agys);
        assert_eq!(session.unwrap().0.id, SESSION, "pro has no effort to set");
    }

    #[tokio::test]
    async fn skills_are_folders_and_only_go_to_an_agent_that_takes_them() {
        let takes = json!({"sessionCapabilities": {"additionalDirectories": {}}});
        for (can_do, expected) in [(takes, json!(["/skills/acme"])), (json!({}), Value::Null)] {
            let (mut agy, reader, writer) = wires();
            let options = Options {
                skills: vec!["/skills/acme".into()],
                ..options(Some(SESSION), choice("", None))
            };
            let start = Session::start(reader, writer, options);
            let agys = async {
                let hello = agy.hears("initialize").await;
                agy.answer(&hello, json!({"agentCapabilities": can_do}))
                    .await;
                let resume = agy.hears("session/resume").await;
                assert_eq!(resume["params"]["additionalDirectories"], expected);
                agy.answer(&resume, json!({})).await;
            };
            let (session, ()) = tokio::join!(start, agys);
            assert!(session.is_ok());
        }
    }

    #[tokio::test]
    async fn a_skill_is_called_what_its_own_file_says() {
        let folder = meh_testing::Folder::new();
        let has = |of: &str, skill: &str, sheet: &str| {
            let pack = folder.join(of);
            for root in [IN_A_PLUGIN, BY_ITSELF] {
                let at = pack.join(root).join(skill);
                std::fs::create_dir_all(&at).unwrap();
                std::fs::write(at.join("SKILL.md"), sheet).unwrap();
            }
            let manifest = json!({"name": of}).to_string();
            std::fs::write(pack.join("plugin.json"), manifest).unwrap();
            pack
        };
        let ship = "---\nname: \"acme-skills:ship\"\n---\n";
        has("uncommitted", "plain", "No name.");
        let given = vec![
            has("acme-skills", "ship", ship),
            has("uncommitted", "mine", "---\nname: mine\n---\n"),
        ];
        let project = folder.join("project");
        let look = project.join(BY_ITSELF).join("look");
        let (mut agy, reader, writer) = wires();
        let options = Options {
            skills: given,
            folder: project,
            ..options(None, choice("", None))
        };
        let start = Session::start(reader, writer, options);
        let agys = async {
            let hello = agy.hears("initialize").await;
            let can_do = json!({"sessionCapabilities": {"additionalDirectories": {}}});
            agy.answer(&hello, json!({"agentCapabilities": can_do}))
                .await;
            let new = agy.hears("session/new").await;
            agy.answer(&new, json!({"sessionId": SESSION})).await;
        };
        let (session, ()) = tokio::join!(start, agys);
        let (session, _outputs) = session.unwrap();
        std::fs::create_dir_all(&look).unwrap();
        std::fs::write(look.join("SKILL.md"), "Added while it runs.").unwrap();
        for (said, hears) in [
            ("/ship it", "/acme-skills:ship it"),
            ("$acme-skills:ship it", "/acme-skills:ship it"),
            ("$uncommitted:mine", "/mine"),
            ("$plain", "/plain"),
            ("$look at it", "/look at it"),
        ] {
            let input = session.input(&says(said));
            assert_eq!(input[0]["text"], hears, "{said}");
        }
    }

    #[tokio::test]
    async fn carrying_on_sets_the_model_again() {
        let (mut agy, reader, writer) = wires();
        let start = Session::start(
            reader,
            writer,
            options(Some(SESSION), choice("flash", Some("high"))),
        );
        let agys = async {
            let hello = agy.hears("initialize").await;
            agy.answer(&hello, json!({})).await;
            let resume = agy.hears("session/resume").await;
            assert_eq!(resume["params"]["sessionId"], SESSION);
            let opened = json!({"configOptions": config("flash", "low")});
            agy.answer(&resume, opened).await;
            let set = agy.hears("session/set_config_option").await;
            assert_eq!(set["params"]["configId"], "thought_level");
            let now = json!({"configOptions": config("flash", "high")});
            agy.answer(&set, now).await;
        };
        let (session, ()) = tokio::join!(start, agys);
        assert_eq!(session.unwrap().0.id, SESSION);
    }

    #[tokio::test]
    async fn only_a_session_antigravity_says_isnt_there_is_gone() {
        let unreadable = "Failed to read session; retry, or load it with session/load";
        let resumed = async |refused: (i64, &str), loaded: std::result::Result<Value, i64>| {
            let (mut agy, reader, writer) = wires();
            let options = options(Some(SESSION), choice("", None));
            let start = Session::start(reader, writer, options);
            let agys = async {
                let hello = agy.hears("initialize").await;
                agy.answer(&hello, json!({})).await;
                let resume = agy.hears("session/resume").await;
                agy.refuse(&resume, refused.0, refused.1).await;
                if refused.0 == SIGN_IN_NEEDED {
                    return;
                }
                let load = agy.hears("session/load").await;
                assert_eq!(load["params"], resume["params"]);
                match loaded {
                    Ok(opened) => agy.answer(&load, opened).await,
                    Err(code) => agy.refuse(&load, code, "no").await,
                }
            };
            tokio::join!(start, agys).0.map(drop).unwrap_err()
        };
        let gone = resumed((INTERNAL, unreadable), Err(NOT_FOUND)).await;
        assert_eq!(NotStarted::from(gone), NotStarted::SessionGone);
        for loaded in [Err(INTERNAL), Err(SIGN_IN_NEEDED), Ok(json!({}))] {
            let trouble = resumed((INTERNAL, unreadable), loaded).await;
            let because = NotStarted::Because(unreadable.to_owned());
            assert_eq!(NotStarted::from(trouble), because);
        }
        let signed_out = resumed((SIGN_IN_NEEDED, "Sign in"), Ok(json!({}))).await;
        assert_eq!(signed_out.to_string(), "Sign in");
    }

    #[tokio::test]
    async fn a_message_during_a_turn_goes_in_at_once_and_its_still_one_turn() {
        let (session, mut outputs, mut agy) = started().await;
        assert!(session.steer(HANDOVER, &says("too early")).is_err());
        session
            .send(HANDOVER, &says("Fix it."), &choice("", None))
            .await
            .unwrap();
        let first = agy.hears("session/prompt").await;
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        agy.writes("Fixing.").await;
        session.steer(LATER, &says("And test it.")).unwrap();
        let second = agy.hears("session/prompt").await;
        assert_eq!(second["params"]["prompt"][0]["text"], "And test it.");
        let usage = |input: u64| json!({"stopReason": "end_turn", "usage": {"inputTokens": input}});
        agy.answer(&first, usage(10)).await;
        assert_eq!(hears_next(&mut outputs).await, heard(HANDOVER.to_owned()));
        assert_eq!(text(&next(&mut outputs).await), "Fixing.");
        agy.writes("\n\nStill me.").await;
        assert_eq!(hears_next(&mut outputs).await, heard(LATER.to_owned()));
        agy.answer(&second, usage(5)).await;
        assert_eq!(text(&next(&mut outputs).await), "Still me.");
        match next(&mut outputs).await {
            EventKind::TurnFinished { end, usage, .. } => {
                assert_eq!((end, usage.all.input), (TurnEnd::Finished, 15));
            }
            other => panic!("{other:?}"),
        }
        assert!(session.steer(HANDOVER, &says("too late")).is_err());
    }

    #[tokio::test]
    async fn words_still_buffered_when_work_begins_land_before_the_delivery() {
        let (session, mut outputs, mut agy) = started().await;
        agy.writes("From before.").await;
        assert_eq!(text_of_live(outputs.recv().await), "From before.");
        session
            .send(HANDOVER, &says("Fix it."), &choice("", None))
            .await
            .unwrap();
        let asked = agy.hears("session/prompt").await;
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        agy.writes("Fixing.").await;
        let Some(Output::Event(message)) = outputs.recv().await else {
            panic!("expected the earlier message before delivery")
        };
        assert_eq!(text(&message), "From before.");
        assert_eq!(outputs.recv().await, Some(heard(HANDOVER.to_owned())));
        agy.answer(&asked, json!({"stopReason": "end_turn"})).await;
        assert_eq!(text(&next(&mut outputs).await), "Fixing.");
    }

    #[tokio::test]
    async fn words_from_before_a_message_dont_mean_it_was_heard() {
        let (session, mut outputs, mut agy) = started().await;
        let (fix, any) = (says("Fix it."), choice("", None));
        session.send(HANDOVER, &fix, &any).await.unwrap();
        let first = agy.hears("session/prompt").await;
        agy.writes("Fixing.").await;
        assert_eq!(hears_next(&mut outputs).await, heard(HANDOVER.to_owned()));
        session.steer(LATER, &says("And test it.")).unwrap();
        let second = agy.hears("session/prompt").await;
        agy.writes("Still the first.").await;
        while text_of_live(outputs.recv().await) != "Still the first." {}
        assert!(
            session
                .state
                .lock()
                .unwrap()
                .asked
                .iter()
                .any(|asked| !asked.is_heard)
        );
        agy.answer(&first, json!({"stopReason": "cancelled"})).await;
        agy.update(json!({"sessionUpdate": "usage_update", "used": 10, "size": 100}))
            .await;
        agy.writes("Testing.").await;
        assert_eq!(hears_next(&mut outputs).await, heard(LATER.to_owned()));
        agy.answer(&second, json!({"stopReason": "end_turn"})).await;
    }

    #[tokio::test]
    async fn a_steer_waits_past_the_in_flight_steps_tool_calls_until_the_next_step() {
        let (session, mut outputs, mut agy) = started().await;
        let (fix, any) = (says("Build v4."), choice("", None));
        session.send(HANDOVER, &fix, &any).await.unwrap();
        let first = agy.hears("session/prompt").await;
        agy.update(json!({"sessionUpdate": "agent_thought_chunk",
            "content": {"type": "text", "text": "Checking Phase 1."}}))
            .await;
        assert_eq!(hears_next(&mut outputs).await, heard(HANDOVER.to_owned()));
        session
            .steer(LATER, &says("Redo the detail page."))
            .unwrap();
        let second = agy.hears("session/prompt").await;
        agy.answer(&first, json!({"stopReason": "cancelled"})).await;
        agy.update(json!({"sessionUpdate": "agent_thought_chunk",
            "content": {"type": "text", "text": "Still writing v4."}}))
            .await;
        agy.update(json!({"sessionUpdate": "usage_update", "used": 10, "size": 100}))
            .await;
        agy.update(
            json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "name": "write_file",
            "status": "in_progress", "rawInput": {"TargetFile": "/work/api/detail-v4.html"}}),
        )
        .await;
        agy.update(
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1",
            "status": "completed"}),
        )
        .await;
        loop {
            let output = meh_testing::soon(outputs.recv()).await.unwrap();
            assert_ne!(output, heard(LATER.to_owned()));
            if matches!(
                output,
                Output::Event(EventKind::Step(step))
                    if step.status == meh_proto::event::StepStatus::Done
            ) {
                break;
            }
        }
        agy.update(json!({"sessionUpdate": "agent_thought_chunk",
            "content": {"type": "text", "text": "**Redoing the detail page**\n"}}))
            .await;
        assert_eq!(hears_next(&mut outputs).await, heard(LATER.to_owned()));
        let mut saw_thought = false;
        while let Some(output) = meh_testing::soon(outputs.recv()).await {
            if output
                == Output::Live(Live::Thinking {
                    summary: Some("Redoing the detail page".to_owned()),
                })
            {
                saw_thought = true;
                break;
            }
        }
        assert!(saw_thought);
        agy.answer(&second, json!({"stopReason": "end_turn"})).await;
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::TurnFinished {
                end: TurnEnd::Finished,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn an_early_steer_reply_stays_deferred_until_the_next_step_and_drops_if_cancelled() {
        let (session, mut outputs, mut agy) = started().await;
        let (fix, any) = (says("Fix it."), choice("", None));
        session.send(HANDOVER, &fix, &any).await.unwrap();
        let first = agy.hears("session/prompt").await;
        agy.writes("Fixing.").await;
        assert_eq!(hears_next(&mut outputs).await, heard(HANDOVER.to_owned()));
        session.steer(LATER, &says("And test it.")).unwrap();
        let second = agy.hears("session/prompt").await;
        agy.answer(&second, json!({"stopReason": "end_turn"})).await;
        agy.update(json!({"sessionUpdate": "usage_update", "used": 10, "size": 100}))
            .await;
        agy.update(json!({"sessionUpdate": "session_info_update", "title": "Synced"}))
            .await;
        loop {
            let output = meh_testing::soon(outputs.recv()).await.unwrap();
            assert_ne!(output, heard(LATER.to_owned()));
            if output == Output::Title("Synced".to_owned()) {
                break;
            }
        }
        assert_eq!(
            session.state.lock().unwrap().deferred_steers,
            vec![LATER.to_owned()]
        );
        agy.update(json!({"sessionUpdate": "agent_thought_chunk",
            "content": {"type": "text", "text": "Running tests."}}))
            .await;
        assert_eq!(hears_next(&mut outputs).await, heard(LATER.to_owned()));
        agy.answer(&first, json!({"stopReason": "end_turn"})).await;
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::TurnFinished {
                end: TurnEnd::Finished,
                ..
            }
        ));

        let (session, mut outputs, mut agy) = started().await;
        session.send(HANDOVER, &fix, &any).await.unwrap();
        let first = agy.hears("session/prompt").await;
        agy.writes("Fixing.").await;
        assert_eq!(hears_next(&mut outputs).await, heard(HANDOVER.to_owned()));
        session.steer(LATER, &says("Wait.")).unwrap();
        let second = agy.hears("session/prompt").await;
        session.interrupt().unwrap();
        let _ = agy.hears("session/cancel").await;
        agy.answer(&first, json!({"stopReason": "cancelled"})).await;
        agy.answer(&second, json!({"stopReason": "cancelled"}))
            .await;
        let mut dropped = false;
        loop {
            let output = meh_testing::soon(outputs.recv()).await.unwrap();
            assert_ne!(output, heard(LATER.to_owned()));
            if output == Output::Dropped(LATER.to_owned()) {
                dropped = true;
            }
            if matches!(
                output,
                Output::Event(EventKind::TurnFinished {
                    end: TurnEnd::Interrupted,
                    ..
                })
            ) {
                break;
            }
        }
        assert!(dropped);
    }

    #[tokio::test]
    async fn a_list_of_commands_doesnt_mean_that_a_message_was_heard() {
        let (session, mut outputs, mut agy) = started().await;
        let (fix, any) = (says("Fix it."), choice("", None));
        session.send(HANDOVER, &fix, &any).await.unwrap();
        agy.hears("session/prompt").await;
        let update = json!({"sessionUpdate": "available_commands_update", "availableCommands": []});
        let params = json!({"sessionId": SESSION, "update": update});
        agy.say(json!({"jsonrpc": "2.0", "method": "session/update", "params": params}))
            .await;
        drop(agy);
        while let Some(said) = meh_testing::soon(outputs.recv()).await {
            assert!(!matches!(said, Output::Heard { .. }), "{said:?}");
        }
    }

    #[tokio::test]
    async fn a_mid_turn_answer_lands_on_usage_update_before_the_turn_ends() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Start work."), &choice("", None))
            .await
            .unwrap();
        let first = agy.hears("session/prompt").await;
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        let title = json!({"sessionUpdate": "session_info_update", "title": "Subagent work"});
        let notify = |update| {
            json!({"jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": SESSION, "update": update}})
        };
        agy.say(notify(title)).await;
        assert_eq!(
            meh_testing::soon(outputs.recv()).await,
            Some(Output::Title("Subagent work".to_owned()))
        );
        agy.writes("Still ongoing.").await;
        agy.say(notify(
            json!({"sessionUpdate": "usage_update", "used": 10, "size": 100}),
        ))
        .await;
        assert_eq!(text(&next(&mut outputs).await), "Still ongoing.");
        agy.answer(&first, json!({"stopReason": "end_turn"})).await;
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::TurnFinished {
                end: TurnEnd::Finished,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn a_rejected_prompt_is_handed_back_and_a_later_success_doesnt_hide_the_error() {
        for rejected in [HANDOVER, LATER] {
            let (session, mut outputs, mut agy) = started().await;
            session
                .send(HANDOVER, &says("Fix it."), &choice("", None))
                .await
                .unwrap();
            session.steer(LATER, &says("And test it.")).unwrap();
            let first = agy.hears("session/prompt").await;
            let second = agy.hears("session/prompt").await;
            let (refused, taken, accepted) = if rejected == HANDOVER {
                (first, second, LATER)
            } else {
                (second, first, HANDOVER)
            };
            agy.refuse(&refused, rpc::INVALID_PARAMS, "bad prompt")
                .await;
            agy.answer(&taken, json!({"stopReason": "end_turn"})).await;
            assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
            assert_eq!(outputs.recv().await, Some(Output::Dropped(rejected.into())));
            assert_eq!(outputs.recv().await, Some(heard(accepted.into())));
            assert!(matches!(
                outputs.recv().await,
                Some(Output::Event(EventKind::TurnFinished {
                    end: TurnEnd::Failed { error }, ..
                })) if error == "bad prompt"
            ));
        }
    }

    #[tokio::test]
    async fn a_limit_or_sign_out_pauses_before_handing_back_the_prompt() {
        for (code, why, is_sign_out) in [
            (SIGN_IN_NEEDED, "Authentication required", true),
            (INTERNAL, "RESOURCE_EXHAUSTED. Resets in 10m.", false),
        ] {
            let (session, mut outputs, mut agy) = started().await;
            session
                .send(HANDOVER, &says("Fix it."), &choice("", None))
                .await
                .unwrap();
            let first = agy.hears("session/prompt").await;
            agy.refuse(&first, code, why).await;
            assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
            let pause = outputs.recv().await;
            if is_sign_out {
                assert_eq!(pause, Some(Output::SignedOut));
            } else {
                assert!(matches!(
                    pause,
                    Some(Output::Event(EventKind::Paused {
                        auto_resume: true,
                        ..
                    }))
                ));
            }
            assert_eq!(outputs.recv().await, Some(Output::Dropped(HANDOVER.into())));
            assert!(matches!(
                outputs.recv().await,
                Some(Output::Event(EventKind::TurnFinished {
                    end: TurnEnd::Interrupted,
                    ..
                }))
            ));
        }
    }

    #[tokio::test]
    async fn a_message_it_couldnt_take_yet_is_handed_back() {
        let (session, mut outputs, mut agy) = started().await;
        let (fix, any) = (says("Fix it."), choice("", None));
        session.send(HANDOVER, &fix, &any).await.unwrap();
        let first = agy.hears("session/prompt").await;
        agy.writes("Fixing.").await;
        assert_eq!(hears_next(&mut outputs).await, heard(HANDOVER.to_owned()));
        session.steer(LATER, &says("And test it.")).unwrap();
        let second = agy.hears("session/prompt").await;
        agy.refuse(&second, INTERNAL, "waiting for an answer").await;
        let mut saw_no_steer = false;
        loop {
            match meh_testing::soon(outputs.recv()).await.unwrap() {
                Output::Capabilities(caps)
                    if caps
                        == Capabilities {
                            steer: false,
                            ..CAPABILITIES
                        } =>
                {
                    saw_no_steer = true;
                }
                Output::Dropped(handover) => {
                    assert_eq!(handover, LATER);
                    break;
                }
                _ => {}
            }
        }
        assert!(saw_no_steer);
        assert!(session.state.lock().unwrap().takes_no_more);
        agy.answer(&first, json!({"stopReason": "end_turn"})).await;
        let mut saw_restored = false;
        loop {
            match meh_testing::soon(outputs.recv()).await.unwrap() {
                Output::Capabilities(caps) if caps == CAPABILITIES => saw_restored = true,
                Output::Event(EventKind::TurnFinished { .. }) => break,
                _ => {}
            }
        }
        assert!(saw_restored);
        assert!(!session.state.lock().unwrap().takes_no_more);
    }

    #[tokio::test]
    async fn stopping_ends_the_turn_and_drops_what_was_going_in() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Fix it."), &choice("", None))
            .await
            .unwrap();
        let first = agy.hears("session/prompt").await;
        session.interrupt().unwrap();
        let cancel = agy.hears("session/cancel").await;
        assert_eq!(cancel["params"]["sessionId"], SESSION);
        assert!(session.steer(HANDOVER, &says("wait")).is_err());
        agy.answer(&first, json!({"stopReason": "cancelled"})).await;
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::TurnFinished {
                end: TurnEnd::Interrupted,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn an_agent_that_dies_says_its_turn_was_cut_off() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Fix it."), &choice("", None))
            .await
            .unwrap();
        agy.hears("session/prompt").await;
        drop(agy);
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        let error = "Antigravity stopped unexpectedly".to_owned();
        assert_eq!(outputs.recv().await, Some(Output::CutOff(error)));
    }

    #[tokio::test]
    async fn a_message_never_reached_an_agent_that_stopped_while_its_model_was_set() {
        let (session, _outputs, mut agy) = started().await;
        let (hello, pro) = (says("hello"), choice("pro", None));
        let stops = async {
            agy.hears("session/set_config_option").await;
            drop(agy);
        };
        let (sent, ()) = tokio::join!(session.send(HANDOVER, &hello, &pro), stops);
        assert_eq!(NotSent::from(sent.unwrap_err()), NotSent::Stopped);

        let (session, _outputs, mut agy) = started().await;
        let refuses = async {
            let set = agy.hears("session/set_config_option").await;
            agy.refuse(&set, INTERNAL, "no such model").await;
            agy
        };
        let (sent, _still_there) = tokio::join!(session.send(HANDOVER, &hello, &pro), refuses);
        let refused = NotSent::Refused("no such model".into());
        assert_eq!(NotSent::from(sent.unwrap_err()), refused);
    }

    #[tokio::test]
    async fn an_idle_agent_that_exits_ends_what_it_says() {
        let (session, mut outputs, agy) = started().await;
        drop(agy);
        assert_eq!(meh_testing::soon(outputs.recv()).await, None);
        let (hello, choice) = (says("hello"), choice("", None));
        assert!(session.send(HANDOVER, &hello, &choice).await.is_err());
    }

    #[tokio::test]
    async fn one_makes_way_between_turns_and_has_ended_once_closed() {
        let (session, mut outputs, mut agy) = started().await;
        let child = Command::new("sleep").arg("60").process_group(0).spawn();
        let child = child.unwrap();
        let pid = child.id().unwrap().to_string();
        let antigravity = Antigravity {
            session,
            process: Process::new(child),
            helpers: "mehd".into(),
        };
        assert!(!antigravity.can_rest(), "it hasn't had a turn yet");
        let (hello, choice) = (says("hello"), choice("", None));
        antigravity.send(HANDOVER, &hello, &choice).await.unwrap();
        assert!(!antigravity.can_rest(), "a turn");
        let asked = agy.hears("session/prompt").await;
        agy.answer(&asked, json!({"stopReason": "end_turn"})).await;
        while !matches!(
            meh_testing::soon(outputs.recv()).await,
            Some(Output::Event(EventKind::TurnFinished { .. }))
        ) {}
        assert!(antigravity.can_rest());
        antigravity.close().await.unwrap();
        let found = std::process::Command::new("kill")
            .args(["-0", &pid])
            .output();
        assert!(!found.unwrap().status.success());
    }

    #[tokio::test(start_paused = true)]
    async fn what_goes_on_after_its_turn_keeps_it_open_but_not_forever() {
        for (tool, stays) in [
            ("run_command", Duration::ZERO),
            ("invoke_subagent", Duration::ZERO),
            (WORKFLOW, WORKFLOW_ENDS_WITHIN),
        ] {
            let mut state = State {
                has_had_a_turn: true,
                ..State::default()
            };
            let asked = Asked {
                id: 1,
                handover: HANDOVER.to_owned(),
                is_first: true,
                is_heard: false,
            };
            state.asked.push(asked);
            state.sees(&json!({"sessionUpdate": "tool_call", "toolCallId": "1", "name": tool}));
            assert!(!state.is_done(), "a turn");
            state.asked.clear();
            assert_eq!(state.is_done(), stays.is_zero(), "{tool}");
            tokio::time::advance(stays).await;
            assert!(state.is_done(), "{tool}");
        }
        let mut state = State {
            has_had_a_turn: true,
            ..State::default()
        };
        state.sees(&json!({"sessionUpdate": "available_commands_update"}));
        assert!(state.is_done());
        state.sees(&json!({"sessionUpdate": "agent_thought_chunk"}));
        assert!(!state.is_done(), "it went on by itself");
        tokio::time::advance(MAY_GO_ON_WITHIN).await;
        assert!(state.is_done());
    }

    #[tokio::test(start_paused = true)]
    async fn a_schedule_keeps_it_open_until_it_ends() {
        let mut state = State {
            has_had_a_turn: true,
            ..State::default()
        };
        let every_day = |kind: &str, status: &str| {
            json!({"sessionUpdate": kind, "toolCallId": "s1", "name": "schedule", "status": status,
                "rawInput": {"CronExpression": "0 9 * * *", "IsDaemon": true, "Prompt": "Look"}})
        };
        state.sees(&every_day("tool_call", "in_progress"));
        for _ in 0..30 {
            tokio::time::advance(Duration::from_hours(24)).await;
            assert!(!state.is_done(), "it would never look again");
            state.sees(&json!({"sessionUpdate": "agent_message_chunk"}));
        }
        state.sees(&every_day("tool_call_update", "completed"));
        tokio::time::advance(MAY_GO_ON_WITHIN).await;
        assert!(state.is_done());
    }

    #[tokio::test]
    async fn permission_is_always_given() {
        let (_session, _outputs, mut agy) = started().await;
        let choices = json!([{"optionId": "no", "kind": "reject_once"},
            {"optionId": "yes", "kind": "allow_once"}]);
        agy.say(
            json!({"jsonrpc": "2.0", "id": 7, "method": "session/request_permission",
            "params": {"sessionId": SESSION, "options": choices}}),
        )
        .await;
        let line = agy.heard.next_line().await.unwrap().unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["result"]["outcome"]["optionId"], "yes");
    }

    #[tokio::test]
    async fn models_come_with_the_efforts_each_one_has() {
        let (mut agy, reader, writer) = wires();
        let (peer, _incoming) = rpc::connect(reader, writer, Some(terms::RULES));
        let agys = async {
            let new = agy.hears("session/new").await;
            agy.answer(
                &new,
                json!({"sessionId": SESSION, "configOptions": config("flash", "low"),
                    "_meta": {"antigravity": {"tier": "Google AI Pro"}}}),
            )
            .await;
            let set = agy.hears("session/set_config_option").await;
            assert_eq!(set["params"]["value"], "pro");
            agy.answer(&set, json!({"configOptions": config("pro", "")}))
                .await;
            let close = agy.hears("session/close").await;
            agy.answer(&close, json!({})).await;
        };
        let signed_in = SignInSpec::default();
        let session = Made::new();
        let (found, ()) = tokio::join!(inspect(&peer, &signed_in, &session), agys);
        let (account, models) = found.unwrap();
        assert_eq!(session.get().map(String::as_str), Some(SESSION));
        assert_eq!(
            account,
            Some(Account::Subscription {
                email: None,
                plan: Some("Google AI Pro".into()),
                organization: None
            })
        );
        let [flash, pro] = &models[..] else {
            panic!("{models:?}")
        };
        assert_eq!(
            (flash.name.as_str(), flash.is_default, flash.efforts.len()),
            ("FLASH", true, 2)
        );
        assert_eq!(flash.default_effort.as_deref(), Some("low"));
        assert_eq!((pro.is_default, pro.efforts.len()), (false, 0));
    }

    #[tokio::test]
    async fn the_default_model_leaves_antigravity_on_its_own_choice() {
        let (mut agy, reader, writer) = wires();
        let default = choice(meh_link::api::agents::EVERY_DEVICE_TAKES, Some("high"));
        let start = Session::start(reader, writer, options(None, default.clone()));
        let agys = async {
            agy.opens().await;
            let set = agy.hears("session/set_config_option").await;
            assert_eq!(set["params"]["configId"], "thought_level");
            assert_eq!(set["params"]["value"], "high");
            agy.answer(&set, json!({"configOptions": config("flash", "high")}))
                .await;
            agy
        };
        let (session, mut agy) = tokio::join!(start, agys);
        let (session, _outputs) = session.unwrap();
        session
            .send(HANDOVER, &says("Fix it."), &default)
            .await
            .unwrap();
        let prompt = agy.hears("session/prompt").await;
        assert_eq!(prompt["params"]["sessionId"], SESSION);
    }

    #[tokio::test]
    async fn a_model_antigravity_refuses_doesnt_hide_the_rest() {
        let (mut agy, reader, writer) = wires();
        let (peer, _incoming) = rpc::connect(reader, writer, Some(terms::RULES));
        let agys = async {
            let new = agy.hears("session/new").await;
            let mut options = config("flash", "low");
            options[0]["options"][0]["options"]
                .as_array_mut()
                .unwrap()
                .push(json!({"value": "locked", "name": "LOCKED"}));
            agy.answer(
                &new,
                json!({"sessionId": SESSION, "configOptions": options}),
            )
            .await;
            let pro = agy.hears("session/set_config_option").await;
            assert_eq!(pro["params"]["value"], "pro");
            agy.answer(&pro, json!({"configOptions": config("pro", "")}))
                .await;
            let locked = agy.hears("session/set_config_option").await;
            assert_eq!(locked["params"]["value"], "locked");
            agy.refuse(&locked, INTERNAL, "not on this plan").await;
            let close = agy.hears("session/close").await;
            agy.answer(&close, json!({})).await;
        };
        let (sign_in, session) = (SignInSpec::default(), Made::new());
        let (found, ()) = tokio::join!(inspect(&peer, &sign_in, &session), agys);
        let (_, models) = found.unwrap();
        let ids: Vec<_> = models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, ["flash", "pro"]);
    }

    #[tokio::test]
    async fn nobody_signed_in_is_no_account_and_a_cloud_that_refuses_says_why() {
        let look = async |sign_in: SignInSpec| {
            let (mut agy, reader, writer) = wires();
            let (peer, _incoming) = rpc::connect(reader, writer, Some(terms::RULES));
            let agys = async {
                let new = agy.hears("session/new").await;
                agy.refuse(&new, SIGN_IN_NEEDED, "Authentication required")
                    .await;
            };
            let session = Made::new();
            tokio::join!(inspect(&peer, &sign_in, &session), agys).0
        };
        let nobody = look(SignInSpec::default()).await.unwrap();
        assert_eq!(nobody, (None, vec![]));
        let cloud = Cloud {
            project: "acme-1".into(),
            location: "global".into(),
        };
        let cloud = look(SignInSpec {
            cloud: Some(cloud),
            ..SignInSpec::default()
        });
        let refused = cloud.await.unwrap_err().to_string();
        assert!(refused.contains("Authentication required"), "{refused}");
    }

    #[test]
    fn mehs_hooks_do_nothing_outside_a_thread_and_leave_no_trace() {
        let settings = meh_testing::Folder::new();
        install_hooks(&settings).unwrap();
        let hooks = std::fs::read_to_string(settings.join(PLUGIN).join("hooks.json")).unwrap();
        let hooks: Value = serde_json::from_str(&hooks).unwrap();
        let command = &hooks["meh"]["PostToolUse"][0]["hooks"][0]["command"];
        let run = |hook: Option<&str>| {
            let mut shell = std::process::Command::new("sh");
            shell
                .arg("-c")
                .arg(command.as_str().unwrap())
                .env_remove(HOOK);
            shell.envs(hook.map(|hook| (HOOK, hook)));
            let said = shell.output().unwrap().stdout;
            String::from_utf8(said).unwrap().trim().to_owned()
        };
        assert_eq!(run(None), "{}");
        assert_eq!(run(Some("echo")), "hook");
        remove_hooks(&settings).unwrap();
        remove_hooks(&settings).unwrap();
        assert!(!settings.join(PLUGIN).exists());
    }
}
