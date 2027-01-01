mod steer_read_point;

use super::{
    param_allowlist,
    translator::{CAPABILITIES, SIGN_IN_NEEDED, translator},
};
use meh_acp::{AgentCapabilities, ClientCapabilities, Translator, config_options, protocol as acp};
use meh_harness::{
    Capabilities, Cloud, LiveAgent, NotSent, NotStarted, Output, Reply, SignInSpec,
    elicitation::{
        FormRequest, FormState, FormStep, accept_result, cancel_result, decline_result,
        parse_form_request,
    },
    now_ms,
    process::Process,
    processes::{Environment, runs_something_besides},
    rpc::{self, INTERNAL, INVALID_PARAMS, Incoming, NOT_FOUND, Peer, RpcError},
    skills::{BY_ITSELF, in_a_project, may_name_one, own_names, spelled_in},
};
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice},
    id::QuestionId,
    profile::{Account, Model},
    skills::Skill,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use steer_read_point::SteerReadPoint;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    process::{Child, Command},
    sync::{Notify, mpsc},
    time::Instant,
};

const MOST_MODELS: usize = 40;
const SCHEDULE: &str = "schedule";
const WORKFLOW: &str = "run_workflow";
const WORKFLOW_ENDS_WITHIN: Duration = Duration::from_hours(24);
const MAY_GO_ON_WITHIN: Duration = Duration::from_mins(10);
const AUTONOMOUS_SETTLE: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error("Antigravity sent a reply meh doesn't understand: {0}")]
    Unexpected(&'static str),
    #[error("Antigravity doesn't have that session anymore")]
    Gone,
    #[error("Antigravity didn't answer")]
    Silent,
    #[error("nothing is running")]
    NotRunning,
    #[error("that question was already answered or withdrawn")]
    NoQuestion,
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
        [one(meh_link::servers::MEH, &["mcp"])]
            .into_iter()
            .chain(others)
            .collect()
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

pub async fn initialize(peer: &Peer, sign_in: &SignInSpec) -> Result<AgentCapabilities> {
    let way_in = match sign_in {
        SignInSpec {
            api_key: Some(_), ..
        } => Some("gemini-api-key"),
        SignInSpec { cloud: Some(_), .. } => Some("agent-platform"),
        _ => None,
    };
    let capabilities = ClientCapabilities {
        elicitation_form: true,
        meta: None,
    };
    Ok(acp::initialize(peer, meh_link::release::VERSION, &capabilities, way_in).await?)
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
    let opened = match peer.request("session/new", asked).await {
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
    let models = config_options::list_models(
        peer,
        &session,
        &opened,
        MOST_MODELS,
        MOST_MODELS,
        config_options::RefusedModel::Skip,
    )
    .await?;
    let _ = peer
        .request("session/close", json!({"sessionId": session}))
        .await;
    Ok((Some(account), models))
}

fn session_id(opened: &Value) -> Result<String> {
    acp::session_id(opened).ok_or(SessionError::Unexpected("session/new"))
}

struct EmptyDir(PathBuf);

impl EmptyDir {
    fn new() -> std::io::Result<Self> {
        Self::create_in(&std::env::temp_dir())
    }

    fn create_in(parent: &Path) -> std::io::Result<Self> {
        let path = parent.join(format!("meh-agy-ask-{}", meh_harness::new_uuid()));
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for EmptyDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub async fn ask_once(
    peer: &Peer,
    mut incoming: mpsc::UnboundedReceiver<Incoming>,
    prompt: &str,
    model: &str,
    session: &Made,
) -> Result<String> {
    let folder = EmptyDir::new().map_err(|_| SessionError::NotRunning)?;
    let asked = json!({"cwd": &folder.0, "mcpServers": []});
    let mut opened = peer.request("session/new", asked).await?;
    let session = made(&opened, session)?;
    if let Some(model) = meh_harness::models::chosen(model) {
        let mut config = opened["configOptions"].take();
        let choice = ModelChoice {
            model: model.to_owned(),
            effort: None,
        };
        let _ = config_options::apply_choice(peer, &session, &mut config, &choice).await;
    }
    let prompt = json!({"sessionId": session, "prompt": input(&[Block::text(prompt)])});
    let asked = peer.request_in_order("session/prompt", prompt)?;
    let mut said = String::new();
    while let Some(message) = incoming.recv().await {
        match message {
            Incoming::Notification { method, params }
                if method == "session/update" && params["sessionId"] == session.as_str() =>
            {
                let update = &params["update"];
                if update["sessionUpdate"] == "agent_message_chunk" {
                    said.push_str(update["content"]["text"].as_str().unwrap_or_default());
                }
            }
            Incoming::Notification { .. } => {}
            Incoming::Request { id, method, .. } => refuse_in_ask(peer, id, &method),
            Incoming::Reply { id, result } if id == asked => {
                result?;
                let _ = peer
                    .request("session/close", json!({"sessionId": session}))
                    .await;
                let said = said.trim().to_owned();
                return if said.is_empty() {
                    Err(SessionError::Silent)
                } else {
                    Ok(said)
                };
            }
            Incoming::Reply { .. } => {}
        }
    }
    Err(SessionError::Silent)
}

fn refuse_in_ask(peer: &Peer, id: Value, method: &str) {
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

fn current_model(config: &Value) -> Option<String> {
    config_options::current(
        config,
        config_options::MODEL_CATEGORY,
        config_options::MODEL_IDS,
    )
}

fn effective_model(config: &Value, choice: &ModelChoice) -> Option<String> {
    meh_harness::models::chosen(&choice.model)
        .map(str::to_owned)
        .or_else(|| current_model(config))
}

pub struct Options {
    pub folder: PathBuf,
    pub resume: Option<String>,
    pub choice: ModelChoice,
    pub servers: Vec<Value>,
    pub skills: Vec<PathBuf>,
    pub sign_in: SignInSpec,
    pub cost_baseline: Option<u64>,
}

struct Asked {
    id: u64,
    handover: String,
    is_first: bool,
    is_heard: bool,
}

struct PendingElicitation {
    request_id: Value,
    tool_call_id: Option<String>,
    current: Option<QuestionId>,
    form: FormState,
    answered_handovers: Vec<String>,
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
    autonomous_turn: bool,
    adopted_autonomous: bool,
    autonomous_generating: bool,
    awaiting_model_after_tool: bool,
    autonomous_calls: BTreeSet<String>,
    autonomous_deadline: Option<Instant>,
    suppress_autonomous_until: Option<Instant>,
    schedules: BTreeSet<String>,
    stays_until: Option<Instant>,
    elicitations: VecDeque<PendingElicitation>,
    in_flight_answers: Vec<(Option<String>, Vec<String>)>,
    last_question_ms: u64,
    model: Option<String>,
}

impl State {
    fn in_turn(&self) -> bool {
        !self.asked.is_empty() || self.autonomous_turn
    }

    fn is_suppressing_autonomous(&self) -> bool {
        self.suppress_autonomous_until
            .is_some_and(|until| Instant::now() < until)
    }

    fn clear_autonomous(&mut self) {
        self.autonomous_turn = false;
        self.autonomous_generating = false;
        self.awaiting_model_after_tool = false;
        self.autonomous_calls.clear();
        self.autonomous_deadline = None;
    }

    fn refresh_autonomous_deadline(&mut self) {
        if !self.autonomous_turn
            || !self.asked.is_empty()
            || !self.autonomous_calls.is_empty()
            || !self.elicitations.is_empty()
        {
            self.autonomous_deadline = None;
            return;
        }
        let wait = if self.autonomous_generating {
            MAY_GO_ON_WITHIN
        } else {
            AUTONOMOUS_SETTLE
        };
        self.autonomous_deadline = Some(Instant::now() + wait);
    }

    fn observe_autonomous(&mut self, update: &Value, was_schedule: bool) {
        let Some(kind) = update["sessionUpdate"].as_str() else {
            self.refresh_autonomous_deadline();
            return;
        };
        match kind {
            "agent_thought_chunk" | "agent_message_chunk" => {
                if update["content"]["text"]
                    .as_str()
                    .is_some_and(|text| !text.trim().is_empty())
                {
                    if self.autonomous_calls.is_empty() {
                        self.awaiting_model_after_tool = false;
                    }
                    self.autonomous_generating = true;
                }
            }
            "plan" => {
                self.autonomous_generating = true;
            }
            "tool_call" => {
                if let Some(id) = update["toolCallId"].as_str()
                    && !was_schedule
                    && update["name"].as_str() != Some(SCHEDULE)
                    && !self.schedules.contains(id)
                {
                    if matches!(update["status"].as_str(), Some("completed" | "failed")) {
                        self.autonomous_calls.remove(id);
                        self.awaiting_model_after_tool = true;
                        if self.autonomous_calls.is_empty() {
                            self.autonomous_generating = true;
                        }
                    } else {
                        self.autonomous_calls.insert(id.to_owned());
                        self.awaiting_model_after_tool = true;
                        self.autonomous_generating = false;
                    }
                }
            }
            "tool_call_update" => {
                if let Some(id) = update["toolCallId"].as_str()
                    && !was_schedule
                    && update["name"].as_str() != Some(SCHEDULE)
                    && !self.schedules.contains(id)
                {
                    if matches!(update["status"].as_str(), Some("completed" | "failed")) {
                        self.autonomous_calls.remove(id);
                        self.awaiting_model_after_tool = true;
                        if self.autonomous_calls.is_empty() {
                            self.autonomous_generating = true;
                        }
                    } else {
                        self.autonomous_calls.insert(id.to_owned());
                        self.awaiting_model_after_tool = true;
                        self.autonomous_generating = false;
                    }
                }
            }
            "usage_update" => {
                if self.autonomous_calls.is_empty()
                    && std::mem::take(&mut self.awaiting_model_after_tool)
                {
                    self.autonomous_generating = true;
                } else {
                    self.awaiting_model_after_tool = false;
                    self.autonomous_generating = false;
                }
            }
            _ => {}
        }
        self.refresh_autonomous_deadline();
    }

    fn sees(&mut self, update: &Value) {
        let name = update["name"].as_str();
        if let (Some(SCHEDULE), Some(id)) = (name, update["toolCallId"].as_str()) {
            match update["status"].as_str() {
                Some("completed" | "failed") => self.schedules.remove(id),
                _ => self.schedules.insert(id.to_owned()),
            };
        } else if let Some(id) = update["toolCallId"].as_str()
            && matches!(update["status"].as_str(), Some("completed" | "failed"))
        {
            self.schedules.remove(id);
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
        let goes_on = may_go_on || !self.schedules.is_empty() || !self.elicitations.is_empty();
        self.has_had_a_turn && !self.in_turn() && !goes_on
    }

    fn next_question_id(&mut self) -> QuestionId {
        let at = now_ms().max(self.last_question_ms.saturating_add(1));
        self.last_question_ms = at;
        QuestionId::made_at(at)
    }

    fn emit_next_question(&mut self, outputs: &mpsc::UnboundedSender<Output>) {
        if self
            .elicitations
            .front()
            .is_none_or(|pending| pending.current.is_some() || pending.form.is_empty())
        {
            return;
        }
        let id = self.next_question_id();
        let pending = self.elicitations.front_mut().unwrap();
        let asked = pending.form.current_asked(id).unwrap();
        let _ = outputs.send(Output::FormQuestion(asked));
        pending.current = Some(id);
    }

    fn cancel_elicitations(&mut self, peer: &Peer) -> Vec<Output> {
        let mut dropped = Vec::new();
        for pending in self.elicitations.drain(..) {
            let _ = peer.respond(pending.request_id, cancel_result());
            dropped.extend(pending.answered_handovers.into_iter().map(Output::Dropped));
        }
        dropped
    }

    fn drain_in_flight_answers(&mut self, as_heard: bool) -> Vec<Output> {
        self.in_flight_answers
            .drain(..)
            .flat_map(|(_, handovers)| handovers)
            .map(|handover| {
                if as_heard {
                    heard(handover)
                } else {
                    Output::Dropped(handover)
                }
            })
            .collect()
    }

    fn settle_answers_on(&mut self, update: &Value) -> Vec<Output> {
        if self.in_flight_answers.is_empty() || self.was_stopped {
            return Vec::new();
        }
        if update["sessionUpdate"] == "tool_call_update"
            && matches!(update["status"].as_str(), Some("completed" | "failed"))
            && let Some(call_id) = update["toolCallId"].as_str()
        {
            let mut settled = Vec::new();
            let mut remaining = Vec::new();
            for (id, handovers) in self.in_flight_answers.drain(..) {
                if id.as_deref() == Some(call_id) {
                    settled.extend(handovers.into_iter().map(heard));
                } else {
                    remaining.push((id, handovers));
                }
            }
            self.in_flight_answers = remaining;
            return settled;
        }
        if works(update) {
            let mut settled = Vec::new();
            let mut remaining = Vec::new();
            for (id, handovers) in self.in_flight_answers.drain(..) {
                if id.is_none() {
                    settled.extend(handovers.into_iter().map(heard));
                } else {
                    remaining.push((id, handovers));
                }
            }
            self.in_flight_answers = remaining;
            return settled;
        }
        Vec::new()
    }

    fn has_waiting_steer(&self) -> bool {
        !self.deferred_steers.is_empty()
            || self
                .asked
                .iter()
                .any(|asked| !asked.is_first && !asked.is_heard)
    }

    fn observe(&mut self, update: &Value) -> Vec<Output> {
        let mut settled = self.settle_answers_on(update);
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
        let first_settled = self
            .asked
            .first()
            .is_none_or(|asked| !asked.is_first || asked.is_heard);
        if reached && first_settled && self.has_waiting_steer() {
            settled.extend(self.release_waiting_steers());
        }
        settled
    }

    fn is_mid_sentence_with_waiting_steer(&self) -> bool {
        self.has_waiting_steer() && self.read_point.is_mid_sentence()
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
    acp::is_activity(update)
}

fn starts_autonomous(update: &Value, is_schedule: bool) -> bool {
    match update["sessionUpdate"].as_str() {
        Some("agent_message_chunk" | "agent_thought_chunk") => update["content"]["text"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty()),
        Some("tool_call") => !is_schedule && update["name"].as_str() != Some(SCHEDULE),
        Some("plan") => true,
        _ => false,
    }
}

fn is_turn_output(output: &Output) -> bool {
    matches!(
        output,
        Output::Live(meh_proto::event::Live::Text { .. } | meh_proto::event::Live::Thinking { .. })
            | Output::Event(
                EventKind::AgentMessage { .. } | EventKind::Step(_) | EventKind::Plan { .. }
            )
    )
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
    wake: Arc<Notify>,
    folder: PathBuf,
    own_names: BTreeMap<String, String>,
    outputs: mpsc::WeakUnboundedSender<Output>,
}

impl Session {
    pub async fn start(
        reader: impl AsyncRead + Unpin + Send + 'static,
        writer: impl AsyncWrite + Unpin + Send + 'static,
        options: Options,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Output>)> {
        let (peer, incoming) = rpc::connect(reader, writer, Some(param_allowlist::RULES));
        let about = initialize(&peer, &options.sign_in).await?;
        let mut asked = json!({
            "cwd": options.folder,
            "mcpServers": options.servers,
        });
        let given = options.skills.as_slice();
        let given = if about.additional_directories {
            given
        } else {
            &[]
        };
        if !given.is_empty() {
            asked["additionalDirectories"] = json!(given);
        }
        let own_names = own_names(given);
        let is_resume = options.resume.is_some();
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
        config_options::apply_choice(&peer, &id, &mut config, &options.choice).await?;
        let model = effective_model(&config, &options.choice);
        let names = options
            .servers
            .iter()
            .filter_map(|its| its["name"].as_str());
        let names = names.map(str::to_owned).collect();
        let mut translator = translator(options.folder.clone(), names);
        translator.set_model(model.clone());
        if is_resume {
            translator.set_cost_baseline(options.cost_baseline);
        }
        let (outputs, receiver) = mpsc::unbounded_channel();
        let state = Arc::new(Mutex::new(State {
            model,
            ..State::default()
        }));
        let wake = Arc::new(Notify::new());
        let pump = Pump {
            peer: peer.clone(),
            translator,
            session: id.clone(),
            state: state.clone(),
            wake: wake.clone(),
            outputs,
        };
        let session = Self {
            peer,
            id,
            options: config.into(),
            state,
            wake,
            folder: options.folder,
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
        let given = self.own_names.keys().cloned();
        let now = in_a_project(&self.folder, [BY_ITSELF]).into_iter();
        let named = |name| Skill {
            name,
            ..Skill::default()
        };
        let all: Vec<_> = given.chain(now.map(|its| its.name)).map(named).collect();
        input(&spelled_in(content, &all, spell)).into()
    }

    async fn send(&self, handover: &str, content: &[Block], choice: &ModelChoice) -> Result<()> {
        let mut options = self.options.lock().await;
        let chosen = config_options::apply_choice(&self.peer, &self.id, &mut options, choice)
            .await
            .map_err(SessionError::from);
        chosen.map_err(before_it_got_this)?;
        let model = effective_model(&options, choice);
        let prompt = self.input(content);
        let mut state = self.state.lock().unwrap();
        state.model = model;
        state.was_stopped = false;
        state.suppress_autonomous_until = None;
        state.adopted_autonomous = false;
        state.asked_ms = now_ms();
        self.ask(&mut state, handover, prompt, true)?;
        let already_in_turn = state.autonomous_turn;
        state.clear_autonomous();
        if !already_in_turn && let Some(outputs) = self.outputs.upgrade() {
            let _ = outputs.send(Output::Event(EventKind::TurnStarted));
        }
        drop(state);
        self.wake.notify_one();
        Ok(())
    }

    fn steer(&self, handover: &str, content: &[Block]) -> Result<()> {
        let prompt = self.input(content);
        let mut state = self.state.lock().unwrap();
        if !state.in_turn() || state.was_stopped {
            return Err(SessionError::NotRunning);
        }
        let was_autonomous = state.autonomous_turn && state.asked.is_empty();
        self.ask(&mut state, handover, prompt, false)?;
        if was_autonomous {
            state.adopted_autonomous = true;
        }
        state.clear_autonomous();
        drop(state);
        self.wake.notify_one();
        Ok(())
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
        if !state.in_turn() {
            return Err(SessionError::NotRunning);
        }
        state.was_stopped = true;
        let dropped = state.cancel_elicitations(&self.peer);
        if let Some(outputs) = self.outputs.upgrade() {
            for output in dropped {
                let _ = outputs.send(output);
            }
        }
        let autonomous = state.autonomous_turn && state.asked.is_empty();
        drop(state);
        let cancel = json!({"sessionId": self.id});
        let sent = self.peer.notify("session/cancel", cancel);
        if autonomous {
            self.wake.notify_one();
        }
        Ok(sent?)
    }

    fn answer(&self, question: QuestionId, answer: &str) -> Result<()> {
        let outputs = self.outputs.upgrade().ok_or(SessionError::NotRunning)?;
        let mut state = self.state.lock().unwrap();
        let matches_question = |pending: &PendingElicitation| pending.current == Some(question);
        if !state.elicitations.front().is_some_and(matches_question) {
            return Err(SessionError::NoQuestion);
        }
        if self.peer.is_closed() {
            return Err(SessionError::NotRunning);
        }
        let mut pending = state.elicitations.pop_front().unwrap();
        pending.current = None;
        match pending.form.answer(answer) {
            FormStep::Retry(_) => {
                let retry_id = state.next_question_id();
                let _ = outputs.send(heard(question.to_string()));
                let _ = outputs.send(Output::FormQuestion(
                    pending.form.current_asked(retry_id).unwrap(),
                ));
                pending.current = Some(retry_id);
                state.elicitations.push_front(pending);
            }
            FormStep::Next => {
                pending.answered_handovers.push(question.to_string());
                state.elicitations.push_front(pending);
                state.emit_next_question(&outputs);
            }
            FormStep::Complete(content) => {
                if self
                    .peer
                    .respond(pending.request_id, accept_result(content))
                    .is_err()
                {
                    for handover in pending.answered_handovers {
                        let _ = outputs.send(Output::Dropped(handover));
                    }
                    return Err(SessionError::NotRunning);
                }
                pending.answered_handovers.push(question.to_string());
                state
                    .in_flight_answers
                    .push((pending.tool_call_id, pending.answered_handovers));
                state.emit_next_question(&outputs);
                let autonomous = state.autonomous_turn;
                if autonomous && state.elicitations.is_empty() {
                    state.autonomous_generating = true;
                    state.refresh_autonomous_deadline();
                }
                drop(state);
                if autonomous {
                    self.wake.notify_one();
                }
            }
        }
        Ok(())
    }

    fn dismiss(&self, question: QuestionId) -> Result<()> {
        let outputs = self.outputs.upgrade().ok_or(SessionError::NotRunning)?;
        let mut state = self.state.lock().unwrap();
        let matches_question = |pending: &PendingElicitation| pending.current == Some(question);
        if !state.elicitations.front().is_some_and(matches_question) {
            return Err(SessionError::NoQuestion);
        }
        if self.peer.is_closed() {
            return Err(SessionError::NotRunning);
        }
        let pending = state.elicitations.pop_front().unwrap();
        if self
            .peer
            .respond(pending.request_id, decline_result())
            .is_err()
        {
            for handover in pending.answered_handovers {
                let _ = outputs.send(Output::Dropped(handover));
            }
            return Err(SessionError::NotRunning);
        }
        for handover in pending.answered_handovers {
            let _ = outputs.send(Output::Dropped(handover));
        }
        state
            .in_flight_answers
            .push((pending.tool_call_id, vec![question.to_string()]));
        state.emit_next_question(&outputs);
        let autonomous = state.autonomous_turn;
        if autonomous && state.elicitations.is_empty() {
            state.autonomous_generating = true;
            state.refresh_autonomous_deadline();
        }
        drop(state);
        if autonomous {
            self.wake.notify_one();
        }
        Ok(())
    }
}

struct Pump {
    peer: Peer,
    translator: Translator,
    session: String,
    state: Arc<Mutex<State>>,
    wake: Arc<Notify>,
    outputs: mpsc::UnboundedSender<Output>,
}

impl Pump {
    async fn run(mut self, mut incoming: mpsc::UnboundedReceiver<Incoming>) {
        loop {
            let deadline = self.state.lock().unwrap().autonomous_deadline;
            let settle = async {
                match deadline {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                message = incoming.recv() => match message {
                    Some(message) => self.handle(message),
                    None => break,
                },
                () = self.wake.notified() => {
                    let stop = {
                        let state = self.state.lock().unwrap();
                        state.autonomous_turn && state.asked.is_empty() && state.was_stopped
                    };
                    if stop {
                        self.finish_autonomous_turn();
                    }
                }
                () = settle => self.finish_autonomous_turn(),
            }
        }
        let (was_stopped, dropped) = {
            let mut state = self.state.lock().unwrap();
            let mut dropped: Vec<Output> = state
                .elicitations
                .drain(..)
                .flat_map(|pending| pending.answered_handovers)
                .map(Output::Dropped)
                .collect();
            dropped.extend(state.drain_in_flight_answers(false));
            let had_turn = !std::mem::take(&mut state.asked).is_empty() || state.autonomous_turn;
            state.clear_autonomous();
            if !had_turn {
                drop(state);
                self.tell(dropped);
                return;
            }
            (state.was_stopped, dropped)
        };
        if !dropped.is_empty() {
            self.tell(dropped);
        }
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

    fn handle(&mut self, message: Incoming) {
        match message {
            Incoming::Notification { method, params } => {
                if method == "session/update" && params["sessionId"] == self.session.as_str() {
                    self.update(&params["update"]);
                }
            }
            Incoming::Request { id, method, params } => self.request(id, &method, &params),
            Incoming::Reply { id, result } => self.reply(id, result),
        }
    }

    fn update(&mut self, update: &Value) {
        if update["sessionUpdate"] == "config_option_update"
            && update.get("configOptions").is_some_and(Value::is_array)
            && let Some(model) = current_model(&update["configOptions"])
        {
            self.state.lock().unwrap().model = Some(model);
        }
        self.sync_model();
        let now = now_ms();
        let (heard, asked_ms, may_continue, started_autonomous, skip_suppressed, was_schedule) = {
            let mut state = self.state.lock().unwrap();
            let is_asked = !state.asked.is_empty();
            let skip_suppressed = !is_asked
                && !state.autonomous_turn
                && (state.was_stopped || state.is_suppressing_autonomous())
                && update["sessionUpdate"] != "session_info_update";
            if skip_suppressed {
                (Vec::new(), None, false, false, true, false)
            } else {
                let was_schedule = update["name"].as_str() == Some(SCHEDULE)
                    || update["toolCallId"]
                        .as_str()
                        .is_some_and(|id| state.schedules.contains(id));
                state.sees(update);
                let started_autonomous =
                    !is_asked && !state.autonomous_turn && starts_autonomous(update, was_schedule);
                if started_autonomous {
                    state.autonomous_turn = true;
                    state.asked_ms = now;
                    state.read_point.prompt_started();
                }
                if state.autonomous_turn {
                    state.observe_autonomous(update, was_schedule);
                }
                let heard = state.observe(update);
                let may_continue = update["sessionUpdate"] == "usage_update"
                    && state.is_mid_sentence_with_waiting_steer();
                let is_named_call_update = !state.in_turn()
                    && update["sessionUpdate"] == "tool_call_update"
                    && ["title", "name"].iter().any(|key| update[*key].is_string());
                let asked_ms = if state.in_turn() {
                    Some(state.asked_ms)
                } else if is_named_call_update {
                    Some(now)
                } else {
                    None
                };
                (
                    heard,
                    asked_ms,
                    may_continue,
                    started_autonomous,
                    false,
                    was_schedule,
                )
            }
        };
        if skip_suppressed {
            return;
        }
        if may_continue && heard.is_empty() {
            let outputs = self.translator.observe_usage_update(update);
            self.tell(outputs);
            return;
        }
        if started_autonomous {
            self.tell(vec![Output::Event(EventKind::TurnStarted)]);
        }
        if !heard.is_empty() {
            let mut outputs = self.translator.finish_message();
            outputs.extend(heard);
            self.tell(outputs);
        }
        if let Some(asked_ms) = asked_ms {
            self.translator.begins(asked_ms);
        }
        let outputs = self.translator.update(update, now);
        if outputs.is_empty() {
            return;
        }
        let needs_start = !started_autonomous && outputs.iter().any(is_turn_output) && {
            let mut state = self.state.lock().unwrap();
            if !state.in_turn() && !state.was_stopped && !state.is_suppressing_autonomous() {
                state.autonomous_turn = true;
                state.asked_ms = now;
                state.read_point.prompt_started();
                state.observe_autonomous(update, was_schedule);
                true
            } else {
                false
            }
        };
        if needs_start {
            self.tell(vec![Output::Event(EventKind::TurnStarted)]);
        }
        self.tell(outputs);
    }

    fn sync_model(&mut self) {
        let model = self.state.lock().unwrap().model.clone();
        self.translator.set_model(model);
    }

    fn finish_autonomous_turn(&mut self) {
        let (was_stopped, settled, restores_steer) = {
            let mut state = self.state.lock().unwrap();
            if !state.autonomous_turn || !state.asked.is_empty() {
                return;
            }
            state.clear_autonomous();
            state.read_point.cleared();
            state.has_had_a_turn = true;
            let was_stopped = std::mem::take(&mut state.was_stopped);
            if was_stopped {
                state.suppress_autonomous_until = Some(Instant::now() + AUTONOMOUS_SETTLE);
            }
            let restores_steer = std::mem::take(&mut state.takes_no_more);
            let mut settled = if was_stopped {
                state.cancel_elicitations(&self.peer)
            } else {
                Vec::new()
            };
            settled.extend(state.drain_in_flight_answers(!was_stopped));
            (was_stopped, settled, restores_steer)
        };
        let mut outputs = Vec::new();
        if restores_steer {
            outputs.push(Output::Capabilities(CAPABILITIES));
        }
        let mut end = self.translator.finish(was_stopped, now_ms());
        if !settled.is_empty() {
            let at = end.len().saturating_sub(1);
            end.splice(at..at, settled);
        }
        outputs.extend(end);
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
        self.translator.set_model(state.model.clone());
        let Some(at) = state.asked.iter().position(|asked| asked.id == id) else {
            return;
        };
        let asked = state.asked.remove(at);
        let mut outputs = vec![];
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
        let ended_cleanly = result.is_ok() && !state.was_stopped && !was_cancelled;
        let answers_a_steer = state.asked.iter().any(|asked| asked.is_heard);
        if asked.is_first && result.is_ok() && !was_cancelled && !answers_a_steer {
            state.read_point.prompt_ended();
        }
        let mut settled = if asked.is_first && !ended_cleanly {
            state.drain_in_flight_answers(false)
        } else {
            Vec::new()
        };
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
        let may_continue =
            state.read_point.is_generating() || state.is_mid_sentence_with_waiting_steer();
        let is_heard = settled
            .iter()
            .any(|output| matches!(output, Output::Heard { .. }));
        let returns_to_autonomous =
            state.asked.is_empty() && is_busy && state.adopted_autonomous && !state.was_stopped;
        if (state.asked.is_empty() && !returns_to_autonomous) || is_heard || !may_continue {
            outputs.splice(0..0, self.translator.finish_message());
        }
        if !state.has_waiting_steer() {
            state.read_point.cleared();
        }
        if !is_busy {
            self.translator.reply(result);
        }
        if state.asked.is_empty() {
            let was_adopted = std::mem::take(&mut state.adopted_autonomous);
            if returns_to_autonomous {
                state.autonomous_turn = true;
                state.autonomous_generating = true;
                state.refresh_autonomous_deadline();
                outputs.extend(settled);
                drop(state);
                self.tell(outputs);
                return;
            }
            let was_stopped = std::mem::take(&mut state.was_stopped);
            if was_adopted && was_stopped {
                state.suppress_autonomous_until = Some(Instant::now() + AUTONOMOUS_SETTLE);
            }
            let cancelled_elicitations = state.cancel_elicitations(&self.peer);
            let final_answers = state.drain_in_flight_answers(ended_cleanly);
            let deferred = std::mem::take(&mut state.deferred_steers);
            let deferred_outputs = deferred.into_iter().map(|handover| {
                if was_stopped || was_cancelled {
                    Output::Dropped(handover)
                } else {
                    heard(handover)
                }
            });
            let mut end_settled: Vec<_> = deferred_outputs.collect();
            end_settled.extend(cancelled_elicitations);
            end_settled.extend(final_answers);
            end_settled.extend(settled);
            state.read_point.cleared();
            state.has_had_a_turn = true;
            if std::mem::take(&mut state.takes_no_more) {
                outputs.push(Output::Capabilities(CAPABILITIES));
            }
            let mut end = self.translator.finish(was_stopped, now_ms());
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

    fn request(&mut self, id: Value, method: &str, params: &Value) {
        if method == "elicitation/create" {
            if !params["sessionId"].is_null()
                && params["sessionId"].as_str() != Some(self.session.as_str())
            {
                let _ = self.peer.fail(id, INVALID_PARAMS, "unknown session");
                return;
            }
            let mut state = self.state.lock().unwrap();
            if !state.in_turn() || state.was_stopped {
                let _ = self.peer.respond(id, cancel_result());
                return;
            }
            match parse_form_request(params) {
                FormRequest::UnsupportedMode => {
                    let _ = self
                        .peer
                        .fail(id, INVALID_PARAMS, "unsupported elicitation mode");
                }
                FormRequest::Decline => {
                    let _ = self.peer.respond(id, decline_result());
                }
                FormRequest::Form(fields) => {
                    let tool_call_id = params["toolCallId"].as_str().map(str::to_owned);
                    if let Some(call_id) = tool_call_id.as_deref() {
                        self.translator.mark_elicited(call_id);
                    }
                    let flushed = self.translator.finish_message();
                    self.tell(flushed);
                    state.elicitations.push_back(PendingElicitation {
                        request_id: id,
                        tool_call_id,
                        current: None,
                        form: FormState::new(fields),
                        answered_handovers: Vec::new(),
                    });
                    state.autonomous_deadline = None;
                    state.emit_next_question(&self.outputs);
                }
            }
            return;
        }
        let was_stopped = self.state.lock().unwrap().was_stopped;
        acp::respond_permission(&self.peer, id, method, params, !was_stopped);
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

    fn answer<'a>(&'a self, question: QuestionId, answer: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(async move { Ok(self.session.answer(question, answer)?) })
    }

    fn dismiss<'a>(&'a self, question: QuestionId, _note: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(async move { Ok(self.session.dismiss(question)?) })
    }

    fn move_to_background(&self) -> Reply<'_, bool> {
        meh_harness::moves_nothing_to_the_background()
    }

    fn give_back<'a>(&'a self, _: &'a str) -> Reply<'a, meh_harness::GivenBack> {
        meh_harness::cant_give_back()
    }
}

fn input(content: &[Block]) -> Vec<Value> {
    acp::encode_prompt(content, None).expect("unchecked prompt encoding")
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

    mod state_machine;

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
            cost_baseline: None,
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
                Output::Event(EventKind::Responded(_) | EventKind::ContextUsed(_)) => {}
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
        let folder = meh_testing::TestDir::new();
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
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        assert_eq!(text_of_live(outputs.recv().await), "From before.");
        session
            .send(HANDOVER, &says("Fix it."), &choice("", None))
            .await
            .unwrap();
        let asked = agy.hears("session/prompt").await;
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

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum MidStream {
        Steer,
        Usage,
        FirstReply(&'static str),
        SteerReply,
        SteerRefused,
    }

    async fn transcript_with(mid_stream: &[MidStream], halves: [&str; 2]) -> Vec<String> {
        let (session, mut outputs, mut agy) = started().await;
        let (ask, any) = (says("How do I update it?"), choice("", None));
        session.send(HANDOVER, &ask, &any).await.unwrap();
        let first = agy.hears("session/prompt").await;
        agy.writes(halves[0]).await;
        assert_eq!(hears_next(&mut outputs).await, heard(HANDOVER.to_owned()));
        while text_of_live(outputs.recv().await) != halves[0] {}
        let usage = json!({"sessionUpdate": "usage_update", "used": 10, "size": 100});
        let mut steer = None;
        for happens in mid_stream {
            match happens {
                MidStream::Steer => {
                    session.steer(LATER, &says("And on Windows?")).unwrap();
                    steer = Some(agy.hears("session/prompt").await);
                }
                MidStream::Usage => {
                    agy.update(usage.clone()).await;
                    let is_generating =
                        async || session.state.lock().unwrap().read_point.is_generating();
                    meh_testing::until(is_generating, |generating| !generating).await;
                }
                MidStream::FirstReply(reason) => {
                    agy.answer(&first, json!({"stopReason": reason})).await;
                }
                MidStream::SteerReply => {
                    let asked = steer.as_ref().unwrap();
                    agy.answer(asked, json!({"stopReason": "end_turn"})).await;
                }
                MidStream::SteerRefused => {
                    agy.refuse(steer.as_ref().unwrap(), INTERNAL, "busy").await;
                }
            }
        }
        agy.writes(halves[1]).await;
        agy.update(usage).await;
        agy.update(json!({"sessionUpdate": "agent_thought_chunk",
            "content": {"type": "text", "text": "Now Windows."}}))
            .await;
        agy.writes("Same on Windows.").await;
        for asked in [Some(first), steer].into_iter().flatten() {
            agy.answer(&asked, json!({"stopReason": "end_turn"})).await;
        }
        let mut transcript = vec![];
        loop {
            match meh_testing::soon(outputs.recv()).await.unwrap() {
                Output::Event(EventKind::TurnFinished { .. }) => return transcript,
                Output::Event(said @ EventKind::AgentMessage { .. }) => {
                    transcript.push(text(&said).to_owned());
                }
                Output::Heard { handover, .. } => transcript.push(format!("<{handover}>")),
                _ => {}
            }
        }
    }

    #[tokio::test]
    async fn a_steer_never_splits_the_sentence_being_written() {
        use MidStream::{FirstReply, Steer, SteerRefused, SteerReply, Usage};
        let halves = [
            "If a CLI has no built-in updater (e.g",
            ". an npm package): update it yourself.",
        ];
        let whole = halves.concat();
        for mid_stream in [
            &[Steer][..],
            &[Steer, FirstReply("cancelled")],
            &[Steer, SteerReply],
            &[Steer, Usage],
            &[Steer, Usage, FirstReply("cancelled")],
            &[Steer, FirstReply("cancelled"), Usage],
            &[Steer, Usage, SteerReply],
            &[Steer, FirstReply("end_turn")],
            &[Steer, Usage, FirstReply("end_turn")],
        ] {
            assert_eq!(
                transcript_with(mid_stream, halves).await,
                [whole.as_str(), "<second>", "Same on Windows."],
                "{mid_stream:?}"
            );
        }
        assert_eq!(
            transcript_with(&[Steer, SteerRefused], halves).await,
            [whole.as_str(), "Same on Windows."]
        );
        assert_eq!(
            transcript_with(&[Usage, Steer, FirstReply("cancelled")], halves).await,
            [halves[0], halves[1], "<second>", "Same on Windows."]
        );
    }

    #[tokio::test]
    async fn a_steer_lands_between_two_steps_that_only_write() {
        use MidStream::{FirstReply, Steer, Usage};
        for halves in [
            ["Updated both.", "On Windows too."],
            ["- npm\n- a system package", "On Windows too."],
            ["- npm\n- a system package", "\n\nOn Windows too."],
        ] {
            for mid_stream in [
                &[Steer, FirstReply("cancelled"), Usage][..],
                &[Steer, Usage],
                &[Usage, Steer],
                &[Steer, FirstReply("end_turn")],
            ] {
                assert_eq!(
                    transcript_with(mid_stream, halves).await,
                    [halves[0], "<second>", "On Windows too.", "Same on Windows."],
                    "{mid_stream:?}"
                );
            }
        }
    }

    #[tokio::test]
    async fn a_late_reply_to_the_first_prompt_doesnt_split_the_answer_to_a_steer() {
        for reason in ["cancelled", "end_turn"] {
            let (session, mut outputs, mut agy) = started().await;
            let (ask, any) = (says("How do I update it?"), choice("", None));
            session.send(HANDOVER, &ask, &any).await.unwrap();
            let first = agy.hears("session/prompt").await;
            agy.writes("With npm.").await;
            assert_eq!(hears_next(&mut outputs).await, heard(HANDOVER.to_owned()));
            session.steer(LATER, &says("And on Windows?")).unwrap();
            let second = agy.hears("session/prompt").await;
            agy.update(json!({"sessionUpdate": "usage_update", "used": 10, "size": 100}))
                .await;
            agy.writes("On Windows.").await;
            assert_eq!(hears_next(&mut outputs).await, heard(LATER.to_owned()));
            agy.answer(&first, json!({"stopReason": reason})).await;
            agy.writes(" Same as here.").await;
            agy.answer(&second, json!({"stopReason": "end_turn"})).await;
            assert_eq!(
                text(&next(&mut outputs).await),
                "On Windows. Same as here.",
                "{reason}"
            );
        }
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
    async fn a_limit_written_as_text_pauses_the_thread() {
        let (session, mut outputs, mut agy) = started().await;
        let (fix, any) = (says("Fix it."), choice("", None));
        session.send(HANDOVER, &fix, &any).await.unwrap();
        let first = agy.hears("session/prompt").await;
        agy.writes("\n⚠ Individual quota reached. Resets in 10m.\n")
            .await;
        agy.answer(&first, json!({"stopReason": "end_turn"})).await;
        let mut events = vec![];
        while !matches!(events.last(), Some(EventKind::TurnFinished { .. })) {
            if let Output::Event(event) = meh_testing::soon(outputs.recv()).await.unwrap() {
                events.push(event);
            }
        }
        assert!(
            events.iter().any(|event| matches!(
                event,
                EventKind::Paused {
                    auto_resume: true,
                    ..
                }
            )),
            "{events:?}"
        );
        let wrote = |event: &EventKind| matches!(event, EventKind::AgentMessage { .. });
        assert!(!events.iter().any(wrote), "{events:?}");
        assert!(matches!(
            events.last(),
            Some(EventKind::TurnFinished {
                end: TurnEnd::Interrupted,
                ..
            })
        ));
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
    async fn initialize_advertises_form_elicitation() {
        let (mut agy, reader, writer) = wires();
        let start = Session::start(reader, writer, options(None, choice("flash", None)));
        let agys = async {
            let hello = agy.hears("initialize").await;
            assert_eq!(
                hello["params"]["clientCapabilities"]["elicitation"],
                json!({"form": {}})
            );
            agy.answer(&hello, json!({})).await;
            let new = agy.hears("session/new").await;
            agy.answer(
                &new,
                json!({"sessionId": SESSION, "configOptions": config("flash", "low")}),
            )
            .await;
            agy
        };
        let (session, _agy) = tokio::join!(start, agys);
        session.unwrap();
    }

    #[tokio::test]
    async fn elicitation_asks_questions_sequentially_and_replies_with_answers() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Help me choose."), &choice("flash", None))
            .await
            .unwrap();
        let prompt = agy.hears("session/prompt").await;
        assert_eq!(
            outputs.recv().await,
            Some(Output::Event(EventKind::TurnStarted))
        );
        agy.writes("Let me ask.").await;
        agy.say(json!({
            "jsonrpc": "2.0",
            "id": "e1",
            "method": "elicitation/create",
            "params": {
                "sessionId": SESSION,
                "mode": "form",
                "message": "The agent has 2 questions.",
                "requestedSchema": {
                    "type": "object",
                    "properties": {
                        "q1": {
                            "type": "string",
                            "title": "Tea or Coffee?",
                            "oneOf": [
                                {"const": "1", "title": "(Recommended) Tea"},
                                {"const": "2", "title": "Coffee"}
                            ]
                        },
                        "q1_other": {"type": "string", "title": "Other"},
                        "q2": {
                            "type": "array",
                            "title": "Toppings?",
                            "items": {
                                "anyOf": [
                                    {"const": "1", "title": "Milk"},
                                    {"const": "2", "title": "Sugar"}
                                ]
                            }
                        },
                        "q2_other": {"type": "string", "title": "Other"}
                    }
                }
            }
        }))
        .await;

        let mut first_id = None;
        let mut saw_message = false;
        while first_id.is_none() {
            match outputs.recv().await.unwrap() {
                Output::Event(EventKind::AgentMessage { .. }) => saw_message = true,
                Output::FormQuestion(EventKind::Asked {
                    id,
                    question,
                    choices,
                    pick,
                    blocks: true,
                    ..
                }) => {
                    assert!(saw_message);
                    assert_eq!(question, "Tea or Coffee?");
                    assert_eq!(choices, ["(Recommended) Tea", "Coffee"]);
                    assert_eq!(pick, Some(0));
                    first_id = Some(id);
                }
                _ => {}
            }
        }
        let first_id = first_id.unwrap();
        assert!(outputs.try_recv().is_err());

        session.answer(first_id, "(Recommended) Tea").unwrap();
        assert!(matches!(
            session.answer(first_id, "Coffee"),
            Err(SessionError::NoQuestion)
        ));

        let Some(Output::FormQuestion(EventKind::Asked {
            id: second_id,
            question,
            choices,
            pick,
            blocks: true,
            ..
        })) = outputs.recv().await
        else {
            panic!("expected second question")
        };
        assert_ne!(first_id, second_id);
        assert_eq!(
            question,
            "Toppings? (pick one, or reply with comma-separated choices)"
        );
        assert_eq!(choices, ["Milk", "Sugar"]);
        assert_eq!(pick, None);

        session.answer(second_id, "Oat milk").unwrap();
        let line = agy.heard.next_line().await.unwrap().unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], "e1");
        assert_eq!(
            reply["result"],
            json!({"action": "accept", "content": {"q1": "1", "q2_other": "Oat milk"}})
        );

        agy.writes("Done.").await;
        agy.answer(&prompt, json!({"stopReason": "end_turn"})).await;

        let mut heard_ids = Vec::new();
        while let Some(output) = outputs.recv().await {
            match output {
                Output::Heard { handover, is_saved } if is_saved => heard_ids.push(handover),
                Output::Event(EventKind::TurnFinished { .. }) => break,
                _ => {}
            }
        }
        assert!(heard_ids.contains(&first_id.to_string()), "{heard_ids:?}");
        assert!(heard_ids.contains(&second_id.to_string()), "{heard_ids:?}");
    }

    #[tokio::test]
    async fn interrupting_cancels_pending_elicitation_and_rejects_url_mode() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Start."), &choice("flash", None))
            .await
            .unwrap();
        let prompt = agy.hears("session/prompt").await;
        assert_eq!(
            outputs.recv().await,
            Some(Output::Event(EventKind::TurnStarted))
        );

        agy.say(json!({
            "jsonrpc": "2.0",
            "id": "u1",
            "method": "elicitation/create",
            "params": {"sessionId": SESSION, "mode": "url", "url": "https://example.com"}
        }))
        .await;
        let line = agy.heard.next_line().await.unwrap().unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], "u1");
        assert_eq!(reply["error"]["code"], INVALID_PARAMS);

        agy.say(json!({
            "jsonrpc": "2.0",
            "id": "d1",
            "method": "elicitation/create",
            "params": {"sessionId": SESSION, "mode": "form", "requestedSchema": {"type": "object", "properties": {}}}
        }))
        .await;
        let line = agy.heard.next_line().await.unwrap().unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], "d1");
        assert_eq!(reply["result"], json!({"action": "decline"}));

        agy.say(json!({
            "jsonrpc": "2.0",
            "id": "e2",
            "method": "elicitation/create",
            "params": {
                "sessionId": SESSION,
                "mode": "form",
                "requestedSchema": {
                    "type": "object",
                    "properties": {"q1": {"type": "string", "title": "Continue?"}}
                }
            }
        }))
        .await;
        assert!(matches!(
            outputs.recv().await,
            Some(Output::FormQuestion(EventKind::Asked { blocks: true, .. }))
        ));

        session.interrupt().unwrap();
        let first_line = agy.heard.next_line().await.unwrap().unwrap();
        let second_line = agy.heard.next_line().await.unwrap().unwrap();
        let messages: Vec<Value> = [first_line, second_line]
            .into_iter()
            .map(|line| serde_json::from_str(&line).unwrap())
            .collect();
        assert!(
            messages
                .iter()
                .any(|msg| msg["id"] == "e2" && msg["result"] == json!({"action": "cancel"})),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|msg| msg["method"] == "session/cancel"),
            "{messages:?}"
        );
        agy.answer(&prompt, json!({"stopReason": "cancelled"}))
            .await;
    }

    #[tokio::test]
    async fn interrupting_partially_answered_form_drops_earlier_answers() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Start."), &choice("flash", None))
            .await
            .unwrap();
        let prompt = agy.hears("session/prompt").await;
        assert_eq!(
            outputs.recv().await,
            Some(Output::Event(EventKind::TurnStarted))
        );
        agy.say(json!({
            "jsonrpc": "2.0",
            "id": "e1",
            "method": "elicitation/create",
            "params": {
                "sessionId": SESSION,
                "mode": "form",
                "requestedSchema": {
                    "type": "object",
                    "properties": {
                        "q1": {"type": "string", "title": "First?"},
                        "q2": {"type": "string", "title": "Second?"}
                    }
                }
            }
        }))
        .await;
        let Some(Output::FormQuestion(EventKind::Asked { id: first_id, .. })) =
            outputs.recv().await
        else {
            panic!("expected first question")
        };
        session.answer(first_id, "Alpha").unwrap();
        let Some(Output::FormQuestion(EventKind::Asked { .. })) = outputs.recv().await else {
            panic!("expected second question")
        };

        session.interrupt().unwrap();
        let first_line = agy.heard.next_line().await.unwrap().unwrap();
        let second_line = agy.heard.next_line().await.unwrap().unwrap();
        let messages: Vec<Value> = [first_line, second_line]
            .into_iter()
            .map(|line| serde_json::from_str(&line).unwrap())
            .collect();
        assert!(
            messages
                .iter()
                .any(|msg| msg["id"] == "e1" && msg["result"] == json!({"action": "cancel"})),
            "{messages:?}"
        );
        assert_eq!(
            outputs.recv().await,
            Some(Output::Dropped(first_id.to_string()))
        );

        agy.answer(&prompt, json!({"stopReason": "cancelled"}))
            .await;
        let mut saw_finished = false;
        while let Some(output) = outputs.recv().await {
            assert!(
                !matches!(&output, Output::Heard { handover, .. } if handover == &first_id.to_string()),
                "cancelled answer must not be marked heard: {output:?}"
            );
            if matches!(output, Output::Event(EventKind::TurnFinished { .. })) {
                saw_finished = true;
                break;
            }
        }
        assert!(saw_finished);
    }

    #[tokio::test]
    async fn dismissing_elicitation_declines_without_submitting_false_and_drops_earlier_answers() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Start."), &choice("flash", None))
            .await
            .unwrap();
        let prompt = agy.hears("session/prompt").await;
        assert_eq!(
            outputs.recv().await,
            Some(Output::Event(EventKind::TurnStarted))
        );
        agy.say(json!({
            "jsonrpc": "2.0",
            "id": "e1",
            "method": "elicitation/create",
            "params": {
                "sessionId": SESSION,
                "toolCallId": "ask-1",
                "mode": "form",
                "requestedSchema": {
                    "type": "object",
                    "properties": {
                        "q1": {"type": "string", "title": "Name?"},
                        "q2": {"type": "boolean", "title": "Deploy now?"}
                    }
                }
            }
        }))
        .await;
        let Some(Output::FormQuestion(EventKind::Asked { id: first_id, .. })) =
            outputs.recv().await
        else {
            panic!("expected first question")
        };
        session.answer(first_id, "api").unwrap();
        let Some(Output::FormQuestion(EventKind::Asked { id: second_id, .. })) =
            outputs.recv().await
        else {
            panic!("expected second question")
        };

        session.dismiss(second_id).unwrap();
        let line = agy.heard.next_line().await.unwrap().unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], "e1");
        assert_eq!(reply["result"], json!({"action": "decline"}));
        assert_eq!(
            outputs.recv().await,
            Some(Output::Dropped(first_id.to_string()))
        );

        agy.update(json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "ask-1",
            "status": "completed"
        }))
        .await;
        assert_eq!(
            outputs.recv().await,
            Some(Output::Heard {
                handover: second_id.to_string(),
                is_saved: true
            })
        );
        agy.answer(&prompt, json!({"stopReason": "end_turn"})).await;
    }

    #[tokio::test]
    async fn metadata_updates_and_steer_replies_do_not_settle_answers_and_eof_drops_them() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Start."), &choice("flash", None))
            .await
            .unwrap();
        let _prompt = agy.hears("session/prompt").await;
        assert_eq!(
            outputs.recv().await,
            Some(Output::Event(EventKind::TurnStarted))
        );
        agy.say(json!({
            "jsonrpc": "2.0",
            "id": "e1",
            "method": "elicitation/create",
            "params": {
                "sessionId": SESSION,
                "toolCallId": "ask-1",
                "mode": "form",
                "requestedSchema": {
                    "type": "object",
                    "properties": {"q1": {"type": "string", "title": "Choice?"}}
                }
            }
        }))
        .await;
        let Some(Output::FormQuestion(EventKind::Asked { id: q1, .. })) = outputs.recv().await
        else {
            panic!("expected question")
        };
        session.answer(q1, "Yes").unwrap();
        let _ = agy.heard.next_line().await.unwrap().unwrap();

        agy.update(json!({"sessionUpdate": "session_info_update", "title": "Working"}))
            .await;
        assert_eq!(
            outputs.recv().await,
            Some(Output::Title("Working".to_owned()))
        );

        session.steer(LATER, &says("Wait.")).unwrap();
        let steer = agy.hears("session/prompt").await;
        agy.refuse(&steer, INTERNAL, "busy").await;
        assert!(matches!(
            outputs.recv().await,
            Some(Output::Capabilities(_))
        ));
        assert_eq!(
            outputs.recv().await,
            Some(Output::Dropped(LATER.to_owned()))
        );

        agy.update(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "other-tool",
            "name": "read_file",
            "title": "Read file",
            "kind": "read",
            "status": "in_progress"
        }))
        .await;
        assert!(matches!(
            outputs.recv().await,
            Some(Output::Heard { handover, .. }) if handover == HANDOVER
        ));
        assert!(matches!(
            outputs.recv().await,
            Some(Output::Event(EventKind::Step(_)))
        ));
        assert!(outputs.try_recv().is_err());

        drop(agy);
        let mut saw_dropped = false;
        while let Some(output) = outputs.recv().await {
            assert!(
                !matches!(&output, Output::Heard { handover, .. } if handover == &q1.to_string()),
                "unconfirmed answer must not be marked heard on disconnect: {output:?}"
            );
            if output == Output::Dropped(q1.to_string()) {
                saw_dropped = true;
            }
            if matches!(output, Output::CutOff(_)) {
                break;
            }
        }
        assert!(saw_dropped);
    }

    #[tokio::test]
    async fn answer_during_steer_prompt_settles_as_heard_when_steer_finishes() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("First."), &choice("flash", None))
            .await
            .unwrap();
        let first = agy.hears("session/prompt").await;
        assert_eq!(
            outputs.recv().await,
            Some(Output::Event(EventKind::TurnStarted))
        );
        session.steer(LATER, &says("Follow up.")).unwrap();
        let steer = agy.hears("session/prompt").await;

        agy.answer(&first, json!({"stopReason": "end_turn"})).await;
        assert_eq!(
            outputs.recv().await,
            Some(Output::Heard {
                handover: HANDOVER.to_owned(),
                is_saved: true
            })
        );

        agy.say(json!({
            "jsonrpc": "2.0",
            "id": "e1",
            "method": "elicitation/create",
            "params": {
                "sessionId": SESSION,
                "toolCallId": "ask-steer",
                "mode": "form",
                "requestedSchema": {
                    "type": "object",
                    "properties": {"q1": {"type": "string", "title": "Confirm?"}}
                }
            }
        }))
        .await;
        let Some(Output::FormQuestion(EventKind::Asked { id: q1, .. })) = outputs.recv().await
        else {
            panic!("expected question")
        };
        session.answer(q1, "Yes").unwrap();
        let _ = agy.heard.next_line().await.unwrap().unwrap();

        agy.answer(&steer, json!({"stopReason": "end_turn"})).await;
        let mut saw_heard = false;
        while let Some(output) = outputs.recv().await {
            assert_ne!(output, Output::Dropped(q1.to_string()));
            if output
                == (Output::Heard {
                    handover: q1.to_string(),
                    is_saved: true,
                })
            {
                saw_heard = true;
            }
            if matches!(output, Output::Event(EventKind::TurnFinished { .. })) {
                break;
            }
        }
        assert!(saw_heard);
    }

    #[tokio::test]
    async fn wrong_session_and_out_of_turn_elicitation_do_not_emit_questions() {
        let (_session, mut outputs, mut agy) = started().await;
        agy.say(json!({
            "jsonrpc": "2.0",
            "id": "wrong",
            "method": "elicitation/create",
            "params": {
                "sessionId": "other-session",
                "mode": "form",
                "requestedSchema": {
                    "type": "object",
                    "properties": {"q1": {"type": "string", "title": "Other?"}}
                }
            }
        }))
        .await;
        let line = agy.heard.next_line().await.unwrap().unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], "wrong");
        assert_eq!(reply["error"]["code"], INVALID_PARAMS);

        agy.say(json!({
            "jsonrpc": "2.0",
            "id": "idle",
            "method": "elicitation/create",
            "params": {
                "sessionId": SESSION,
                "mode": "form",
                "requestedSchema": {
                    "type": "object",
                    "properties": {"q1": {"type": "string", "title": "Idle?"}}
                }
            }
        }))
        .await;
        let line = agy.heard.next_line().await.unwrap().unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], "idle");
        assert_eq!(reply["result"], json!({"action": "cancel"}));
        assert!(outputs.try_recv().is_err());
    }

    #[tokio::test]
    async fn invalid_answer_reasks_field_preserves_prior_answers_and_accepts_retry() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Start."), &choice("flash", None))
            .await
            .unwrap();
        let prompt = agy.hears("session/prompt").await;
        assert_eq!(
            outputs.recv().await,
            Some(Output::Event(EventKind::TurnStarted))
        );
        agy.say(json!({
            "jsonrpc": "2.0",
            "id": "e1",
            "method": "elicitation/create",
            "params": {
                "sessionId": SESSION,
                "mode": "form",
                "requestedSchema": {
                    "type": "object",
                    "properties": {
                        "q1": {"type": "string", "title": "Service?"},
                        "q2": {"type": "integer", "title": "Retries?", "minimum": 1}
                    },
                    "required": ["q1", "q2"]
                }
            }
        }))
        .await;
        let Some(Output::FormQuestion(EventKind::Asked { id: q1, .. })) = outputs.recv().await
        else {
            panic!("expected first question")
        };
        session.answer(q1, "worker").unwrap();
        let Some(Output::FormQuestion(EventKind::Asked { id: q2, .. })) = outputs.recv().await
        else {
            panic!("expected second question")
        };

        session.answer(q2, "not a number").unwrap();
        assert_eq!(
            outputs.recv().await,
            Some(Output::Heard {
                handover: q2.to_string(),
                is_saved: true
            })
        );
        let Some(Output::FormQuestion(EventKind::Asked {
            id: q2_retry,
            question: retry_prompt,
            blocks: true,
            ..
        })) = outputs.recv().await
        else {
            panic!("expected retry question")
        };
        assert_ne!(q2_retry, q2);
        assert!(retry_prompt.contains("Retries?"), "{retry_prompt}");
        assert!(retry_prompt.contains("whole number"), "{retry_prompt}");

        session.answer(q2_retry, "3").unwrap();
        let line = agy.heard.next_line().await.unwrap().unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], "e1");
        assert_eq!(
            reply["result"],
            json!({"action": "accept", "content": {"q1": "worker", "q2": 3}})
        );

        agy.answer(&prompt, json!({"stopReason": "end_turn"})).await;
    }

    #[tokio::test]
    async fn models_come_with_the_efforts_each_one_has() {
        let (mut agy, reader, writer) = wires();
        let (peer, _incoming) = rpc::connect(reader, writer, Some(param_allowlist::RULES));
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
        let (peer, _incoming) = rpc::connect(reader, writer, Some(param_allowlist::RULES));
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
            let (peer, _incoming) = rpc::connect(reader, writer, Some(param_allowlist::RULES));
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
        let settings = meh_testing::TestDir::new();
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

    #[tokio::test(start_paused = true)]
    async fn autonomous_wakeup_after_prompt_emits_turn_started_and_turn_finished() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Start checks."), &choice("", None))
            .await
            .unwrap();
        let first = agy.hears("session/prompt").await;
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        agy.writes("Waiting for background command.").await;
        agy.answer(&first, json!({"stopReason": "end_turn"})).await;
        assert_eq!(
            text(&next(&mut outputs).await),
            "Waiting for background command."
        );
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::TurnFinished {
                end: TurnEnd::Finished,
                ..
            }
        ));

        agy.writes("\n\n").await;
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(outputs.try_recv().is_err());

        agy.update(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "bg1",
            "title": "Run checks",
            "kind": "execute",
            "status": "in_progress",
            "rawInput": {"CommandLine": "mise look see"}
        }))
        .await;
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::Step(step) if step.id == "bg1" && step.status == meh_proto::event::StepStatus::Running
        ));

        agy.update(json!({"sessionUpdate": "usage_update", "used": 10, "size": 100}))
            .await;
        tokio::time::sleep(AUTONOMOUS_SETTLE + Duration::from_secs(1)).await;
        while let Ok(output) = outputs.try_recv() {
            assert!(
                !matches!(output, Output::Event(EventKind::TurnFinished { .. })),
                "tool still running: {output:?}"
            );
        }

        agy.update(json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "bg1",
            "status": "completed"
        }))
        .await;
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::Step(step) if step.id == "bg1" && step.status == meh_proto::event::StepStatus::Done
        ));
        agy.update(json!({"sessionUpdate": "usage_update", "used": 15, "size": 100}))
            .await;
        tokio::time::sleep(AUTONOMOUS_SETTLE + Duration::from_secs(5)).await;
        while let Ok(output) = outputs.try_recv() {
            assert!(
                !matches!(output, Output::Event(EventKind::TurnFinished { .. })),
                "model still thinking after tool step usage_update: {output:?}"
            );
        }

        agy.update(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "sched1",
            "name": "schedule",
            "title": "Schedule",
            "kind": "other",
            "status": "in_progress"
        }))
        .await;
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::Step(step) if step.id == "sched1"
        ));
        agy.update(json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "sched1",
            "status": "in_progress"
        }))
        .await;

        agy.writes("Screenshots checked; waiting on reviews.").await;
        agy.update(json!({"sessionUpdate": "usage_update", "used": 20, "size": 100}))
            .await;
        assert_eq!(
            text(&next(&mut outputs).await),
            "Screenshots checked; waiting on reviews."
        );
        tokio::time::sleep(AUTONOMOUS_SETTLE + Duration::from_millis(1)).await;
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::Step(step) if step.id == "sched1"
        ));
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::TurnFinished {
                end: TurnEnd::Finished,
                ..
            }
        ));

        agy.writes("Second wakeup.").await;
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        agy.update(json!({"sessionUpdate": "usage_update", "used": 30, "size": 100}))
            .await;
        assert_eq!(text(&next(&mut outputs).await), "Second wakeup.");
        tokio::time::sleep(AUTONOMOUS_SETTLE + Duration::from_millis(1)).await;
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::TurnFinished {
                end: TurnEnd::Finished,
                ..
            }
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn autonomous_turn_can_be_steered_and_interrupted() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Run in background."), &choice("", None))
            .await
            .unwrap();
        let first = agy.hears("session/prompt").await;
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        agy.answer(&first, json!({"stopReason": "end_turn"})).await;
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::TurnFinished {
                end: TurnEnd::Finished,
                ..
            }
        ));

        agy.writes("Woke up.").await;
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        session.steer(LATER, &says("Busy steer.")).unwrap();
        let busy = agy.hears("session/prompt").await;
        agy.refuse(&busy, INTERNAL, "busy").await;
        let mut saw_dropped = false;
        let mut saw_no_steer = false;
        for _ in 0..4 {
            match outputs.recv().await {
                Some(Output::Dropped(id)) if id == LATER => {
                    saw_dropped = true;
                    if saw_no_steer {
                        break;
                    }
                }
                Some(Output::Capabilities(caps)) if !caps.steer => {
                    saw_no_steer = true;
                    if saw_dropped {
                        break;
                    }
                }
                Some(Output::Event(EventKind::TurnFinished { .. })) => {
                    panic!("busy steer must not end running autonomous turn");
                }
                _ => {}
            }
        }
        assert!(saw_dropped && saw_no_steer);
        agy.writes(" Still going.").await;
        agy.update(json!({"sessionUpdate": "usage_update", "used": 10, "size": 100}))
            .await;
        assert_eq!(text(&next(&mut outputs).await), "Woke up. Still going.");
        tokio::time::sleep(AUTONOMOUS_SETTLE + Duration::from_millis(1)).await;
        let mut restored_steer = false;
        let mut finished = false;
        while !(restored_steer && finished) {
            match meh_testing::soon(outputs.recv()).await {
                Some(Output::Capabilities(caps)) if caps.steer => restored_steer = true,
                Some(Output::Event(EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                })) => finished = true,
                Some(_) => {}
                None => panic!("expected restored steer and TurnFinished"),
            }
        }

        agy.writes("Interrupted busy steer.").await;
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        session.steer(LATER, &says("Stop while busy.")).unwrap();
        let busy_stopped = agy.hears("session/prompt").await;
        session.interrupt().unwrap();
        let _ = agy.hears("session/cancel").await;
        agy.refuse(&busy_stopped, INTERNAL, "busy").await;
        assert_eq!(text(&next(&mut outputs).await), "Interrupted busy steer.");
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::TurnFinished {
                end: TurnEnd::Interrupted,
                ..
            }
        ));
        tokio::time::sleep(AUTONOMOUS_SETTLE).await;

        agy.writes("Woke up again.").await;
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        session.steer(LATER, &says("Also check iOS.")).unwrap();
        let steered = agy.hears("session/prompt").await;
        agy.update(json!({"sessionUpdate": "usage_update", "used": 10, "size": 100}))
            .await;
        assert_eq!(text(&next(&mut outputs).await), "Woke up again.");
        tokio::time::sleep(AUTONOMOUS_SETTLE + Duration::from_secs(1)).await;
        agy.writes("Checked iOS.").await;
        assert_eq!(hears_next(&mut outputs).await, heard(LATER.to_owned()));
        agy.answer(&steered, json!({"stopReason": "end_turn"}))
            .await;
        assert_eq!(text(&next(&mut outputs).await), "Checked iOS.");
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::TurnFinished {
                end: TurnEnd::Finished,
                ..
            }
        ));

        agy.writes("Working again.").await;
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        session.interrupt().unwrap();
        let cancel = agy.hears("session/cancel").await;
        assert_eq!(cancel["params"]["sessionId"], SESSION);
        assert_eq!(text(&next(&mut outputs).await), "Working again.");
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::TurnFinished {
                end: TurnEnd::Interrupted,
                ..
            }
        ));

        agy.writes("Stale tail.").await;
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(outputs.try_recv().is_err());

        tokio::time::sleep(AUTONOMOUS_SETTLE).await;
        agy.writes("Later cron tick.").await;
        assert_eq!(next(&mut outputs).await, EventKind::TurnStarted);
        agy.update(json!({"sessionUpdate": "usage_update", "used": 40, "size": 100}))
            .await;
        assert_eq!(text(&next(&mut outputs).await), "Later cron tick.");
        tokio::time::sleep(AUTONOMOUS_SETTLE + Duration::from_millis(1)).await;
        assert!(matches!(
            next(&mut outputs).await,
            EventKind::TurnFinished {
                end: TurnEnd::Finished,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn ask_once_collects_text_and_cancels_permission_requests() {
        let (mut agy, reader, writer) = wires();
        let (peer, incoming) = rpc::connect(reader, writer, Some(param_allowlist::RULES));
        let session = Made::new();
        let asking = ask_once(&peer, incoming, "Name this thread", "default", &session);
        let server = async {
            let new = agy.hears("session/new").await;
            assert_eq!(new["params"]["mcpServers"], json!([]));
            agy.answer(&new, json!({"sessionId": SESSION, "configOptions": []}))
                .await;
            let prompt = agy.hears("session/prompt").await;
            assert_eq!(prompt["params"]["sessionId"], SESSION);
            agy.say(json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "session/request_permission",
                "params": {"sessionId": SESSION, "options": []}
            }))
            .await;
            let reply_line = agy.heard.next_line().await.unwrap().unwrap();
            let reply: Value = serde_json::from_str(&reply_line).unwrap();
            assert_eq!(reply["id"], 9);
            assert_eq!(reply["result"]["outcome"]["outcome"], "cancelled");
            agy.writes("Fix ").await;
            agy.writes("token refresh").await;
            agy.answer(&prompt, json!({"stopReason": "end_turn"})).await;
            let close = agy.hears("session/close").await;
            assert_eq!(close["params"]["sessionId"], SESSION);
            agy.answer(&close, json!({})).await;
        };
        let (said, ()) = tokio::join!(asking, server);
        assert_eq!(said.unwrap(), "Fix token refresh");
        assert_eq!(session.get().map(String::as_str), Some(SESSION));
    }

    async fn next_turn_usage(
        outputs: &mut mpsc::UnboundedReceiver<Output>,
    ) -> meh_proto::usage_totals::UsageTotals {
        loop {
            if let Some(Output::Event(EventKind::TurnFinished { usage, .. })) =
                meh_testing::soon(outputs.recv()).await
            {
                return usage;
            }
        }
    }

    #[tokio::test]
    async fn cached_replies_use_antigravity_layout_and_reset_on_model_switch() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Hi"), &choice("", None))
            .await
            .unwrap();
        let prompt = agy.hears("session/prompt").await;
        agy.answer(
            &prompt,
            json!({
                "stopReason": "end_turn",
                "usage": {
                    "inputTokens": 20000,
                    "outputTokens": 100,
                    "cachedReadTokens": 15000,
                    "thoughtTokens": 80
                }
            }),
        )
        .await;
        let usage = next_turn_usage(&mut outputs).await;
        assert_eq!(
            (
                usage.all.input,
                usage.all.output,
                usage.all.cache_read,
                usage.all.cache_write
            ),
            (20000, 100, 15000, 0)
        );

        session
            .send(HANDOVER, &says("Hi"), &choice("", None))
            .await
            .unwrap();
        let prompt = agy.hears("session/prompt").await;
        agy.answer(
            &prompt,
            json!({
                "stopReason": "end_turn",
                "usage": {
                    "inputTokens": 138,
                    "outputTokens": 17,
                    "cachedReadTokens": 10,
                    "cachedWriteTokens": 5,
                    "totalTokens": 155
                }
            }),
        )
        .await;
        let usage = next_turn_usage(&mut outputs).await;
        assert_eq!((usage.all.input, usage.all.output), (123, 17));

        session
            .send(HANDOVER, &says("Hi"), &choice("", None))
            .await
            .unwrap();
        let prompt = agy.hears("session/prompt").await;
        agy.answer(
            &prompt,
            json!({
                "stopReason": "end_turn",
                "usage": {
                    "inputTokens": 100,
                    "outputTokens": 20,
                    "cachedReadTokens": 60
                }
            }),
        )
        .await;
        let usage = next_turn_usage(&mut outputs).await;
        assert_eq!(usage.all.input, 40, "same model keeps learned layout");

        let hi = says("Hi");
        let pro = choice("pro", None);
        let (sent, prompt) = tokio::join!(session.send(HANDOVER, &hi, &pro), async {
            let set = agy.hears("session/set_config_option").await;
            assert_eq!(set["params"]["configId"], "model");
            agy.answer(&set, json!({"configOptions": config("pro", "")}))
                .await;
            agy.hears("session/prompt").await
        });
        sent.unwrap();
        agy.answer(
            &prompt,
            json!({
                "stopReason": "end_turn",
                "usage": {
                    "inputTokens": 100,
                    "outputTokens": 20,
                    "cachedReadTokens": 60
                }
            }),
        )
        .await;
        let usage = next_turn_usage(&mut outputs).await;
        assert_eq!(usage.all.input, 100, "model switch resets learned layout");
    }

    #[tokio::test]
    async fn a_waiting_steer_mid_sentence_keeps_both_the_sentence_and_context() {
        let (session, mut outputs, mut agy) = started().await;
        let (ask, any) = (says("How do I update it?"), choice("", None));
        session.send(HANDOVER, &ask, &any).await.unwrap();
        let first = agy.hears("session/prompt").await;
        agy.writes("If a CLI has no built-in updater (e.g").await;
        assert_eq!(hears_next(&mut outputs).await, heard(HANDOVER.to_owned()));
        session.steer(LATER, &says("And on Windows?")).unwrap();
        let steer = agy.hears("session/prompt").await;

        agy.update(json!({"sessionUpdate": "usage_update", "used": 10, "size": 100}))
            .await;
        let context = loop {
            match meh_testing::soon(outputs.recv()).await.unwrap() {
                Output::Event(EventKind::ContextUsed(used)) => break used,
                other => assert!(
                    !matches!(other, Output::Event(EventKind::AgentMessage { .. })),
                    "usage update split the sentence: {other:?}"
                ),
            }
        };
        assert_eq!(
            context,
            meh_proto::event::ContextUsed {
                tokens: 10,
                window: Some(100),
                model: Some("flash".to_owned())
            }
        );

        agy.writes(". an npm package): update it yourself.").await;
        agy.update(json!({"sessionUpdate": "usage_update", "used": 12, "size": 100}))
            .await;
        agy.update(json!({"sessionUpdate": "agent_thought_chunk",
            "content": {"type": "text", "text": "Now Windows."}}))
            .await;
        agy.writes("Same on Windows.").await;
        for asked in [Some(first), Some(steer)].into_iter().flatten() {
            agy.answer(&asked, json!({"stopReason": "end_turn"})).await;
        }
        let mut transcript = vec![];
        loop {
            match meh_testing::soon(outputs.recv()).await.unwrap() {
                Output::Event(EventKind::TurnFinished { .. }) => break,
                Output::Event(said @ EventKind::AgentMessage { .. }) => {
                    transcript.push(text(&said).to_owned());
                }
                Output::Heard { handover, .. } => transcript.push(format!("<{handover}>")),
                _ => {}
            }
        }
        assert_eq!(
            transcript,
            [
                "If a CLI has no built-in updater (e.g. an npm package): update it yourself.",
                "<second>",
                "Same on Windows."
            ]
        );
    }

    #[tokio::test]
    async fn usage_update_cost_reaches_the_turn_usage() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Hi"), &choice("", None))
            .await
            .unwrap();
        let prompt = agy.hears("session/prompt").await;
        for amount in [0.01, 0.015, 0.015] {
            agy.update(json!({
                "sessionUpdate": "usage_update",
                "used": 10,
                "size": 100,
                "cost": {"amount": amount, "currency": "USD"}
            }))
            .await;
        }
        agy.answer(&prompt, json!({"stopReason": "end_turn"})).await;
        let usage = next_turn_usage(&mut outputs).await;
        assert_eq!(usage.all.cost_micros, Some(15_000));

        session
            .send(HANDOVER, &says("Hi"), &choice("", None))
            .await
            .unwrap();
        let prompt = agy.hears("session/prompt").await;
        agy.update(json!({
            "sessionUpdate": "usage_update",
            "used": 20,
            "size": 100,
            "cost": {"amount": 0.020, "currency": "USD"}
        }))
        .await;
        agy.answer(&prompt, json!({"stopReason": "end_turn"})).await;
        let usage = next_turn_usage(&mut outputs).await;
        assert_eq!(usage.all.cost_micros, Some(5_000));
    }

    #[tokio::test]
    async fn a_resumed_session_keeps_the_counted_cost_baseline() {
        let (mut agy, reader, writer) = wires();
        let mut options = options(Some(SESSION), choice("", None));
        options.cost_baseline = Some(100_000);
        let start = Session::start(reader, writer, options);
        let agys = async {
            let hello = agy.hears("initialize").await;
            agy.answer(&hello, json!({})).await;
            let resume = agy.hears("session/resume").await;
            assert_eq!(resume["params"]["sessionId"], SESSION);
            let opened = json!({"sessionId": SESSION, "configOptions": config("flash", "low")});
            agy.answer(&resume, opened).await;
        };
        let (session, ()) = tokio::join!(start, agys);
        let (session, mut outputs) = session.unwrap();
        session
            .send(HANDOVER, &says("Hi"), &choice("", None))
            .await
            .unwrap();
        let prompt = agy.hears("session/prompt").await;
        agy.update(json!({
            "sessionUpdate": "usage_update",
            "used": 10,
            "size": 100,
            "cost": {"amount": 0.15, "currency": "USD"}
        }))
        .await;
        agy.answer(&prompt, json!({"stopReason": "end_turn"})).await;
        let usage = next_turn_usage(&mut outputs).await;
        assert_eq!(usage.all.cost_micros, Some(50_000));
    }

    #[tokio::test]
    async fn json_rpc_refusal_after_an_accepted_reply_keeps_its_usage() {
        let (session, mut outputs, mut agy) = started().await;
        session
            .send(HANDOVER, &says("Fix it."), &choice("", None))
            .await
            .unwrap();
        let first = agy.hears("session/prompt").await;
        session.steer(LATER, &says("And test it.")).unwrap();
        let second = agy.hears("session/prompt").await;
        agy.answer(
            &first,
            json!({
                "stopReason": "end_turn",
                "usage": {"inputTokens": 10, "outputTokens": 2}
            }),
        )
        .await;
        agy.refuse(&second, rpc::INVALID_PARAMS, "too late").await;
        let usage = next_turn_usage(&mut outputs).await;
        assert_eq!((usage.all.input, usage.all.output), (10, 2));
    }
}
