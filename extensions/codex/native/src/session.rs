use super::{
    param_allowlist,
    translator::{CAPABILITIES, Translator, unwrapped},
};
use meh_harness::{
    Asks, Capabilities, ItsSkills, Known, LiveAgent, NotSent, Output, Reply, SignInSpec,
    background::{
        CommandLogs, LogReader, POLL_INTERVAL, RecentUpdates, TAIL_BYTES, Tail, output_update,
        skip_partial_line,
    },
    models as harness_models, now_ms,
    param_allowlist::unlisted_setting,
    process::Process,
    processes::Environment,
    rpc::{self, INVALID, INVALID_PARAMS, Incoming, Peer, RpcError},
    shell,
    shell_command::command_title,
    skills::as_it_reads_them,
};
use meh_proto::{
    content::{Block, Data},
    event::{BackgroundTask, EventKind, ModelChoice, Step},
    id::QuestionId,
    profile::{Account, Model},
    skills::Skill,
};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    process::{Child, Command},
    sync::mpsc,
    time::MissedTickBehavior,
};

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error("couldn't start Codex: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("Codex sent a reply meh doesn't understand: {0}")]
    Unexpected(&'static str),
    #[error("{0}")]
    Refused(String),
    #[error("Codex doesn't have that session anymore")]
    Gone,
    #[error("nothing is running")]
    NotRunning,
    #[error("that question was already answered or withdrawn")]
    NoQuestion,
}

type Result<T> = std::result::Result<T, SessionError>;

impl From<SessionError> for NotSent {
    fn from(error: SessionError) -> Self {
        match error {
            SessionError::Rpc(RpcError::Refused(INVALID_PARAMS, why, _)) => Self::Never(why),
            SessionError::Rpc(error) => error.into(),
            error => Self::Refused(error.to_string()),
        }
    }
}

const MAX_OUTPUT_DELTAS: u32 = 10_000;
const OUTPUT_ENDS: &str = "\nCodex doesn't pass on more of this output.\n";
const LET_GO: Duration = Duration::from_secs(20);

fn says_its_gone(error: &RpcError, session: &str) -> bool {
    let words = format!("no rollout found for thread id {session}");
    matches!(error, RpcError::Refused(INVALID, said, _) if *said == words)
}

pub struct Options {
    pub folder: PathBuf,
    pub resume: Option<String>,
    pub choice: ModelChoice,
    pub config: Value,
    pub skills: Vec<PathBuf>,
    pub api_key: Option<String>,
    pub on_plan: bool,
}

mod questions;

use questions::{Fields, Questions};

struct Unread {
    handover: String,
    turn: Option<String>,
}

struct Running {
    thread: String,
    process: Option<String>,
    subject: String,
    command: String,
    tail: String,
    deltas: u32,
    is_truncated: bool,
    last_output_ms: Option<u64>,
    logs: CommandLogs,
}

impl Running {
    fn read(thread: &str, item: &Value) -> Self {
        let line = unwrapped(item["command"].as_str().unwrap_or_default());
        let folder = item["cwd"].as_str().unwrap_or_default();
        Self {
            thread: thread.to_owned(),
            process: item["processId"].as_str().map(str::to_owned),
            logs: CommandLogs::new(&line, Path::new(folder), now_ms()),
            subject: command_title(&line).unwrap_or_else(|| "something".to_owned()),
            command: line,
            tail: String::new(),
            deltas: 0,
            is_truncated: false,
            last_output_ms: None,
        }
    }

    fn push_output(&mut self, delta: &str, now_ms: u64) {
        self.tail.push_str(delta);
        self.last_output_ms = Some(now_ms);
        self.deltas += 1;
        if self.deltas == MAX_OUTPUT_DELTAS {
            self.tail.push_str(OUTPUT_ENDS);
        }
        if self.tail.len() > 2 * TAIL_BYTES {
            let from = self.tail.ceil_char_boundary(self.tail.len() - TAIL_BYTES);
            self.tail.drain(..from);
            self.is_truncated = true;
        }
    }

    fn own_tail(&self) -> Tail {
        let text = match self.is_truncated {
            true => skip_partial_line(&self.tail),
            false => &self.tail,
        };
        Tail {
            text: text.to_owned(),
            written_ms: self.last_output_ms,
        }
    }
}

#[derive(Default)]
struct State {
    turn: Option<String>,
    last_finished: Option<String>,
    model: Option<String>,
    unread: Option<Unread>,
    questions: Questions,
    interrupted: bool,
    interrupt_pending: bool,
    commands: BTreeMap<String, Running>,
    left: BTreeMap<String, BackgroundTask>,
    helpers: BTreeMap<String, Option<String>>,
}

impl State {
    fn can_rest(&self) -> bool {
        let is_at_work = self.turn.is_some() || self.questions.is_asking();
        let has_left_something = !self.commands.is_empty() || !self.helpers.is_empty();
        self.last_finished.is_some() && !is_at_work && !has_left_something
    }

    fn saw(&mut self, main: &str, thread: &str, method: &str, params: &Value) {
        let item = &params["item"];
        let command = item["id"]
            .as_str()
            .filter(|_| item["type"] == "commandExecution");
        match (method, command) {
            ("item/started", Some(id)) => {
                self.commands
                    .insert(id.to_owned(), Running::read(thread, item));
            }
            ("item/completed", Some(id)) => drop(self.commands.remove(id)),
            ("item/commandExecution/outputDelta", None) => {
                let of = params["itemId"].as_str();
                let command = of.and_then(|id| self.commands.get_mut(id));
                if let Some((command, delta)) = command.zip(params["delta"].as_str()) {
                    command.push_output(delta, now_ms());
                }
            }
            _ => {}
        }
        if thread != main {
            return self.saw_helper(thread, method, params);
        }
        let turn = params["turn"]["id"].as_str().map(str::to_owned);
        match method {
            "turn/started" => self.turn = turn,
            "turn/completed" => {
                (self.turn, self.last_finished) = (None, turn);
                self.interrupted = false;
                self.interrupt_pending = false;
            }
            _ => {}
        }
    }

    fn update_background<'a>(
        &mut self,
        started: impl Fn(&str) -> Option<&'a Step>,
    ) -> Option<Output> {
        let before = self.left.clone();
        if self.turn.is_none() && self.last_finished.is_some() {
            self.left = self.running_tasks(started);
        }
        self.left
            .retain(|id, _| self.commands.contains_key(id) || self.helpers.contains_key(id));
        let tasks = || self.left.values().cloned().collect();
        (self.left != before).then(|| Output::Event(EventKind::Background { tasks: tasks() }))
    }

    fn running_tasks<'a>(
        &self,
        started: impl Fn(&str) -> Option<&'a Step>,
    ) -> BTreeMap<String, BackgroundTask> {
        let helpers = self.helpers.keys().filter_map(|helper| {
            let step = started(helper)?;
            let task = BackgroundTask {
                id: helper.clone(),
                subject: step.subject.clone(),
                since_ms: None,
                is_left: false,
                helper: Some(step.id.clone()),
            };
            Some((helper.clone(), task))
        });
        let mut all: BTreeMap<_, _> = helpers.collect();
        let commands = self.commands.iter();
        let is_left = commands.filter(|(_, command)| !all.contains_key(&command.thread));
        let left = is_left.map(|(id, command)| {
            let task = BackgroundTask {
                id: id.clone(),
                subject: command.subject.clone(),
                since_ms: None,
                is_left: true,
                helper: None,
            };
            (id.clone(), task)
        });
        let left: Vec<_> = left.collect();
        all.extend(left);
        all
    }

    fn background_commands(&self) -> impl Iterator<Item = (&String, &Running)> {
        let commands = self.commands.iter();
        commands.filter(|(id, _)| self.left.contains_key(*id))
    }

    fn heard_or_dropped(&mut self, main: &str, method: &str, params: &Value) -> Vec<Output> {
        if params["threadId"] != main {
            return vec![];
        }
        let mut said = vec![];
        let names = params["item"]["clientId"].as_str();
        let names = names.filter(|_| method == "item/started");
        let is_named = |unread: &mut Unread| names == Some(&unread.handover);
        if let Some(unread) = self.unread.take_if(is_named) {
            said.push(Output::Heard {
                handover: unread.handover,
                is_saved: false,
            });
        }
        if method == "turn/completed" {
            said.extend(self.dropped());
        }
        said
    }

    fn dropped(&mut self) -> Option<Output> {
        let over = &self.last_finished;
        let is_over = |unread: &mut Unread| unread.turn.is_some() && unread.turn == *over;
        let unread = self.unread.take_if(is_over)?;
        Some(Output::Dropped(unread.handover))
    }

    fn saw_helper(&mut self, helper: &str, method: &str, params: &Value) {
        match (method, params["status"]["type"].as_str()) {
            ("turn/started", _) => {
                let turn = params["turn"]["id"].as_str().map(str::to_owned);
                self.helpers.insert(helper.to_owned(), turn);
            }
            ("thread/status/changed", Some("active")) => {
                self.helpers.entry(helper.to_owned()).or_default();
            }
            ("turn/completed" | "thread/closed", _) | ("thread/status/changed", Some(_)) => {
                self.helpers.remove(helper);
            }
            _ => {}
        }
    }
}

pub struct Session {
    peer: Peer,
    thread: String,
    folder: PathBuf,
    personal: Arc<Personal>,
    state: Arc<Mutex<State>>,
    outputs: mpsc::WeakUnboundedSender<Output>,
}

pub struct Meh<'a> {
    pub program: &'a Path,
    pub environment: Environment,
    pub servers: Vec<String>,
}

impl Meh<'_> {
    pub fn config(&self) -> Value {
        let one = |args: Vec<&str>| {
            json!({
                "command": self.program,
                "args": args,
                "env": self.environment,
                "tool_timeout_sec": 7 * 24 * 60 * 60,
                "startup_timeout_sec": 120,
            })
        };
        let mut mehs_own = one(vec!["mcp"]);
        if meh_link::servers::is_eager_mcp_server(meh_link::servers::MEH) {
            mehs_own["omit_tools_from"] = json!(["deferred"]);
        }
        let mut servers = Map::from_iter([(meh_link::servers::MEH.to_owned(), mehs_own)]);
        servers.extend(self.servers.iter().map(|name| {
            let mut server = one(vec!["mcp", name]);
            if meh_link::servers::is_eager_mcp_server(name) {
                server["omit_tools_from"] = json!(["deferred"]);
            }
            (name.clone(), server)
        }));
        json!({"mcp_servers": servers})
    }

    fn hooks(&self) -> Vec<String> {
        let program = self.program.display().to_string().replace('\'', r"'\''");
        let command = json!(format!("'{program}' hook"));
        let handler = format!("{{type=\"command\",command={command},timeout=30}}");
        vec![
            "-c".to_owned(),
            format!("hooks.PostToolUse=[{{matcher=\"*\",hooks=[{handler}]}}]"),
        ]
    }
}

pub async fn vouch(
    program: &Path,
    sign_in: &SignInSpec,
    meh: &Meh<'_>,
    path: Option<&str>,
) -> Result<Vec<String>> {
    let here = std::env::temp_dir();
    let mut child = spawn(program, sign_in, &here, Some(meh), &[], path)?;
    let pipes = child.stdout.take().zip(child.stdin.take());
    let (stdout, stdin) = pipes.ok_or(SessionError::Unexpected("no pipes"))?;
    let _process = Process::new(child);
    let (peer, _incoming) = rpc::connect(stdout, stdin, Some(param_allowlist::RULES));
    initialize(&peer, None).await?;
    let reply = peer.request("hooks/list", json!({"cwds": [here]})).await?;
    Ok(vec![
        "-c".to_owned(),
        format!("hooks.state={{{}}}", trusted(&reply)),
    ])
}

fn trusted(reply: &Value) -> String {
    let state = mehs_own(reply)
        .map(|hook| format!("{}={{trusted_hash={}}}", hook["key"], hook["currentHash"]));
    state.collect::<Vec<_>>().join(",")
}

fn mehs_own(reply: &Value) -> impl Iterator<Item = &Value> {
    listed(reply, "hooks").filter(|hook| hook["source"] == "sessionFlags")
}

pub fn keeps_the_path(path: &str) -> [String; 2] {
    let its = format!("shell_environment_policy.set.PATH={}", json!(path));
    ["-c".to_owned(), its]
}

const NO_PLUGINS: [&str; 2] = ["-c", "features.plugins=false"];
const NO_GOALS_OF_ITS_OWN: [&str; 2] = ["-c", "features.goals=false"];
const NO_SHELL_SETUP: [&str; 4] = [
    "-c",
    "allow_login_shell=false",
    "-c",
    "features.shell_snapshot=false",
];
const IS_NOT_THERE: [&str; 3] = [
    "no rollout found for thread id",
    "thread not found",
    "invalid thread id",
];
const SAYS_WHAT_SKILLS_ARE_FOR: [&str; 2] = ["-c", "features.omit_skill_descriptions=false"];
const NO_V2_HELPERS: [&str; 2] = ["-c", "features.multi_agent_v2=false"];

pub fn spawn(
    program: &Path,
    sign_in: &SignInSpec,
    folder: &Path,
    meh: Option<&Meh<'_>>,
    more: &[String],
    path: Option<&str>,
) -> std::io::Result<Child> {
    let mut settings = meh.map(Meh::hooks).unwrap_or_default();
    settings.extend(NO_PLUGINS.map(str::to_owned));
    settings.extend(NO_GOALS_OF_ITS_OWN.map(str::to_owned));
    if meh.is_some_and(|meh| shell::is_left_out_in(&meh.environment)) {
        settings.extend(NO_SHELL_SETUP.map(str::to_owned));
    }
    settings.extend(SAYS_WHAT_SKILLS_ARE_FOR.map(str::to_owned));
    settings.extend_from_slice(more);
    if sign_in.plan.is_some() || sign_in.provider.is_some() {
        settings.extend(NO_V2_HELPERS.map(str::to_owned));
    }
    if sign_in.api_key.is_some() {
        let forgets_the_key = ["-c", "cli_auth_credentials_store=\"ephemeral\""];
        settings.extend(forgets_the_key.map(str::to_owned));
    }
    if let Some(setting) = unlisted_setting(&param_allowlist::SETTINGS, &settings) {
        let why = RpcError::Unlisted(setting.to_owned());
        return Err(std::io::Error::other(why));
    }
    let mut command = Command::new(program);
    command
        .arg("app-server")
        .args(settings)
        .envs(path.map(|path| ("PATH", path)))
        .envs(meh.map(|meh| &meh.environment).into_iter().flatten())
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    if !sign_in.as_it_is {
        command
            .env_remove("OPENAI_API_KEY")
            .env_remove("CODEX_API_KEY");
    }
    if let Some(home) = &sign_in.home {
        command.env("CODEX_HOME", home);
    }
    if let Some(provider) = &sign_in.provider
        && provider.delivery == meh_harness::ProviderDelivery::HostProxy
    {
        command.env(super::KEY_INSIDE, &provider.key);
    }
    let mut child = command.spawn()?;
    rpc::log_errors("Codex", &mut child);
    Ok(child)
}

pub async fn forget(peer: &Peer, session: &str) -> Result<()> {
    let asked = json!({"threadId": session});
    match peer.request("thread/delete", asked).await {
        Err(RpcError::Refused(_, why, _)) if IS_NOT_THERE.iter().any(|it| why.starts_with(it)) => {
            Ok(())
        }
        deleted => Ok(deleted.map(drop)?),
    }
}

pub async fn initialize(peer: &Peer, api_key: Option<&str>) -> Result<()> {
    let client = json!({"name": "meh", "title": "meh", "version": meh_link::release::VERSION});
    let capabilities = json!({"experimentalApi": true});
    peer.request(
        "initialize",
        json!({"clientInfo": client, "capabilities": capabilities}),
    )
    .await?;
    peer.notify("initialized", json!({}))?;
    if let Some(key) = api_key {
        peer.request(
            "account/login/start",
            json!({"type": "apiKey", "apiKey": key}),
        )
        .await?;
    }
    Ok(())
}

struct Personal {
    servers: Vec<String>,
    skills: Vec<String>,
    hooks: Map<String, Value>,
}

impl Personal {
    async fn look(peer: &Peer, folder: &Path) -> Result<Self> {
        let read = json!({"cwd": folder, "includeLayers": false});
        let here = json!({"cwds": [folder]});
        let (config, skills, hooks) = tokio::try_join!(
            peer.request("config/read", read),
            peer.request("skills/list", here.clone()),
            peer.request("hooks/list", here),
        )?;
        let servers = config["config"]["mcp_servers"].as_object();
        let skills = listed(&skills, "skills").filter(|skill| skill["scope"] == "user");
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let theirs = listed(&hooks, "hooks").filter(|hook| hook["source"] == "user");
        let off = theirs.map(|hook| (hook, json!({"enabled": false})));
        let ours =
            mehs_own(&hooks).map(|hook| (hook, json!({"trusted_hash": hook["currentHash"]})));
        let states = off.chain(ours);
        Ok(Self {
            servers: servers.into_iter().flat_map(Map::keys).cloned().collect(),
            skills: skills.filter_map(|skill| text(&skill["path"])).collect(),
            hooks: states
                .filter_map(|(hook, state)| Some((text(&hook["key"])?, state)))
                .collect(),
        })
    }

    fn has(&self, skill: &Value) -> bool {
        self.skills.iter().any(|path| skill["path"] == **path)
    }

    fn stays_out_of(&self, config: Value) -> Value {
        let mut config = instead_of(&self.servers, config);
        let off = |path: &String| json!({"path": path, "enabled": false});
        config["skills"] = json!({"config": self.skills.iter().map(off).collect::<Vec<_>>()});
        config["hooks.state"] = json!(self.hooks);
        config["notify"] = json!([]);
        config
    }
}

fn listed<'a>(reply: &'a Value, what: &'a str) -> impl Iterator<Item = &'a Value> {
    let places = reply["data"].as_array().into_iter().flatten();
    places.flat_map(move |place| place[what].as_array().into_iter().flatten())
}

const ALSO_CALLED_THAT: &str = "_meh";

fn instead_of(theirs: &[String], mut config: Value) -> Value {
    let ours = config["mcp_servers"].as_object_mut().map(std::mem::take);
    let mut servers = Map::new();
    for (name, server) in ours.unwrap_or_default() {
        let is_taken = theirs.contains(&name);
        let name = if is_taken {
            name + ALSO_CALLED_THAT
        } else {
            name
        };
        servers.insert(name, server);
    }
    let off = theirs
        .iter()
        .map(|name| (name.clone(), json!({"enabled": false})));
    servers.extend(off);
    config["mcp_servers"] = servers.into();
    config
}

pub fn server_name(as_codex_knows_it: &str) -> &str {
    let name = as_codex_knows_it.strip_suffix(ALSO_CALLED_THAT);
    name.unwrap_or(as_codex_knows_it)
}

pub async fn account(peer: &Peer, sign_in: &SignInSpec) -> Result<Option<Account>> {
    let reply = peer.request("account/read", json!({})).await?;
    Ok(read_account(&reply["account"], sign_in.as_it_is))
}

fn read_account(account: &Value, as_it_is: bool) -> Option<Account> {
    let text = |key: &str| account[key].as_str().map(str::to_owned);
    match account["type"].as_str() {
        Some("chatgpt") if as_it_is => None,
        Some(way) if as_it_is => Some(Account::on_device(way)),
        Some("chatgpt") => Some(Account::Subscription {
            email: text("email"),
            plan: text("planType"),
            organization: None,
        }),
        Some(_) => Some(Account::unknown_key()),
        None => None,
    }
}

pub async fn models(peer: &Peer) -> Result<Vec<Model>> {
    let mut models = vec![];
    let mut cursor = Value::Null;
    loop {
        let reply = peer
            .request("model/list", json!({"cursor": cursor}))
            .await?;
        let page = reply["data"]
            .as_array()
            .ok_or(SessionError::Unexpected("model/list"))?;
        models.extend(page.iter().filter_map(read_model));
        cursor = reply["nextCursor"].clone();
        if cursor.is_null() {
            return Ok(models);
        }
    }
}

async fn use_packs(peer: &Peer, packs: &[PathBuf]) {
    if packs.is_empty() {
        return;
    }
    let roots = packs.iter().map(|pack| pack.join("skills"));
    let roots = json!({"extraRoots": roots.collect::<Vec<_>>()});
    if let Err(error) = peer.request("skills/extraRoots/set", roots).await {
        tracing::warn!("exception.message" = %error, "Codex can't take the shared skills");
    }
}

async fn skills(peer: &Peer, folder: &Path, personal: &Personal) -> Result<Vec<Skill>> {
    let reply = peer
        .request("skills/list", json!({"cwds": [folder]}))
        .await?;
    let is_of_use = |skill: &&Value| {
        skill["enabled"] != false && skill["scope"] != "system" && !personal.has(skill)
    };
    let read = |skill: &Value| {
        let text = |key: &str| skill[key].as_str().map(str::to_owned);
        let name = text("name")?;
        let about = text("description").unwrap_or_default();
        Some(Skill {
            name,
            about,
            is_only_here: skill["scope"] != "repo",
        })
    };
    let skills = listed(&reply, "skills").filter(is_of_use);
    Ok(skills.filter_map(read).collect())
}

const TURNS_AT_ONCE: u32 = 10;
const NEVER_BEGAN: &str = "thread not loaded: ";

fn may_have_read_what_it_doesnt_list(newest: Option<&Value>) -> bool {
    let is_cut_off = |turn: &&Value| turn["status"] != "completed" && turn["status"] != "failed";
    newest.filter(is_cut_off).is_some_and(|turn| {
        let last = turn["items"].as_array().and_then(|items| items.last());
        last.is_none_or(|item| item["type"] != "userMessage")
    })
}

pub async fn what_it_heard(peer: &Peer, asks: &Asks) -> Result<Known> {
    let mut handovers = vec![];
    let mut would_show_the_rest = None;
    let mut cursor = Value::Null;
    let session = &asks.session;
    loop {
        let page = json!({"threadId": session, "limit": TURNS_AT_ONCE, "cursor": cursor,
            "itemsView": "full"});
        let reply = match peer.request("thread/turns/list", page).await {
            Err(RpcError::Refused(INVALID, why, _)) if why == format!("{NEVER_BEGAN}{session}") => {
                return Ok(Known::NoSession);
            }
            reply => reply?,
        };
        let newest_first = reply["data"]
            .as_array()
            .ok_or(SessionError::Unexpected("thread/turns/list"))?;
        let would_show = *would_show_the_rest
            .get_or_insert_with(|| !may_have_read_what_it_doesnt_list(newest_first.first()));
        let items = newest_first
            .iter()
            .filter_map(|turn| turn["items"].as_array());
        let names = items.flatten().filter_map(|item| item["clientId"].as_str());
        let names: Vec<_> = names.map(str::to_owned).collect();
        let is_among_older = names
            .iter()
            .any(|name| Some(name) == asks.last_known.as_ref());
        let is_wanted = |name: &String| asks.handovers.contains(name);
        handovers.extend(names.into_iter().filter(is_wanted));
        cursor = reply["nextCursor"].clone();
        if cursor.is_null() || is_among_older || handovers.len() >= asks.handovers.len() {
            return Ok(Known::Has {
                handovers,
                would_show_the_rest: would_show,
            });
        }
    }
}

fn read_model(model: &Value) -> Option<Model> {
    let text = |key: &str| model[key].as_str().map(str::to_owned);
    let efforts = model["supportedReasoningEfforts"]
        .as_array()
        .into_iter()
        .flatten();
    Some(Model {
        id: text("model")?,
        name: text("displayName")?,
        description: text("description").unwrap_or_default(),
        efforts: efforts
            .filter_map(|e| e["reasoningEffort"].as_str().map(str::to_owned))
            .collect(),
        default_effort: text("defaultReasoningEffort"),
        is_default: model["isDefault"] == true,
        is_older: false,
    })
}

pub async fn ask_once(
    peer: &Peer,
    mut incoming: mpsc::UnboundedReceiver<Incoming>,
    prompt: &str,
    of_a_provider: Option<&str>,
) -> Result<String> {
    let listed = models(peer).await?;
    let model = match of_a_provider {
        Some(id) => listed.iter().find(|model| model.id == id),
        None => listed.iter().find(|m| m.is_default).or(listed.first()),
    };
    let folder = std::env::temp_dir();
    let personal = Personal::look(peer, &folder).await?;
    let params = json!({"cwd": folder, "ephemeral": true,
        "model": of_a_provider.or(model.map(|model| &*model.id)), "approvalPolicy": "never", "sandbox": "read-only",
        "config": personal.stays_out_of(json!({}))});
    let reply = peer.request("thread/start", params).await?;
    let thread = reply["thread"]["id"]
        .as_str()
        .ok_or(SessionError::Unexpected("thread/start"))?;
    let effort = model.and_then(|model| model.efforts.first());
    let content = input(&[Block::text(prompt)]);
    peer.request(
        "turn/start",
        json!({"threadId": thread, "input": content, "effort": effort}),
    )
    .await?;
    let mut said = None;
    while let Some(message) = incoming.recv().await {
        let Incoming::Notification { method, params } = message else {
            continue;
        };
        match method.as_str() {
            "item/completed" if params["item"]["type"] == "agentMessage" => {
                said = params["item"]["text"].as_str().map(str::to_owned);
            }
            "turn/completed" => {
                let error = params["turn"]["error"]["message"].as_str();
                return said.ok_or_else(|| {
                    SessionError::Refused(error.unwrap_or("Codex didn't answer").to_owned())
                });
            }
            _ => {}
        }
    }
    Err(SessionError::NotRunning)
}

impl Session {
    pub async fn start(
        reader: impl AsyncRead + Unpin + Send + 'static,
        writer: impl AsyncWrite + Unpin + Send + 'static,
        options: Options,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Output>)> {
        let (peer, incoming) = rpc::connect(reader, writer, Some(param_allowlist::RULES));
        initialize(&peer, options.api_key.as_deref()).await?;
        let personal = Personal::look(&peer, &options.folder).await?;

        use_packs(&peer, &options.skills).await;

        let mut params = json!({
            "cwd": options.folder,
            "model": harness_models::chosen(&options.choice.model),
            "approvalPolicy": "never",
            "sandbox": "danger-full-access",
            "config": personal.stays_out_of(options.config),
        });
        let method = match &options.resume {
            Some(id) => {
                params["threadId"] = json!(id);
                "thread/resume"
            }
            None => "thread/start",
        };
        let patience = Instant::now() + LET_GO;
        let reply = loop {
            match peer.request(method, params.clone()).await {
                Err(error)
                    if error.to_string().contains("active writer") && Instant::now() < patience =>
                {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                Err(error)
                    if (options.resume.as_ref()).is_some_and(|id| says_its_gone(&error, id)) =>
                {
                    return Err(SessionError::Gone);
                }
                reply => break reply?,
            }
        };
        let thread = reply["thread"]["id"]
            .as_str()
            .ok_or(SessionError::Unexpected(method))?;

        let mut translator = Translator::new(thread, options.folder.clone());
        translator.on_plan = options.on_plan;
        translator.set_model(reply["model"].as_str());
        let (outputs, receiver) = mpsc::unbounded_channel();
        let state = Arc::new(Mutex::new(State::default()));
        let pump = Pump {
            peer: peer.clone(),
            translator,
            thread: thread.to_owned(),
            state: state.clone(),
            outputs,
        };
        let session = Self {
            peer,
            thread: thread.to_owned(),
            folder: options.folder,
            personal: Arc::new(personal),
            state,
            outputs: pump.outputs.downgrade(),
        };
        tokio::spawn(pump.run(incoming));
        Ok((session, receiver))
    }

    pub fn id(&self) -> &str {
        &self.thread
    }

    pub fn its_skills(&self) -> ItsSkills {
        let (peer, folder) = (self.peer.clone(), self.folder.clone());
        let personal = self.personal.clone();
        Box::pin(async move {
            let all = skills(&peer, &folder, &personal).await;
            all.map_err(|error| error.to_string())
        })
    }

    async fn input(&self, content: &[Block]) -> Vec<Value> {
        let all = self.its_skills();
        let content = as_it_reads_them(content, all, |name| format!("${name}"));
        input(&content.await)
    }

    pub async fn send(
        &self,
        handover: &str,
        content: &[Block],
        choice: &ModelChoice,
    ) -> Result<()> {
        let params = json!({
            "threadId": self.thread,
            "input": self.input(content).await,
            "model": harness_models::chosen(&choice.model),
            "effort": choice.effort,
            "clientUserMessageId": handover,
        });
        let model = harness_models::chosen(&choice.model).map(str::to_owned);
        if let Some(model) = &model {
            self.state.lock().unwrap().model = Some(model.clone());
        }
        let reply = match self.hands(handover, None, "turn/start", params).await {
            Ok(reply) => reply,
            Err(error) => {
                let mut state = self.state.lock().unwrap();
                if model.is_some() && state.model == model {
                    state.model = None;
                }
                return Err(error);
            }
        };
        let Some(turn) = reply["turn"]["id"].as_str() else {
            tracing::warn!("Codex took a message without naming its turn");
            return Ok(());
        };
        let mut state = self.state.lock().unwrap();
        if let Some(unread) = &mut state.unread {
            unread.turn = Some(turn.to_owned());
        }
        if state.last_finished.as_deref() != Some(turn) {
            state.turn = Some(turn.to_owned());
        }
        if let (Some(dropped), Some(outputs)) = (state.dropped(), self.outputs.upgrade()) {
            let _ = outputs.send(dropped);
        }
        Ok(())
    }

    pub async fn steer(&self, handover: &str, content: &[Block]) -> Result<()> {
        let input = self.input(content).await;
        let turn = self.running()?;
        let params = json!({
            "threadId": self.thread,
            "expectedTurnId": turn,
            "input": input,
            "clientUserMessageId": handover,
        });
        self.hands(handover, Some(turn), "turn/steer", params)
            .await?;
        Ok(())
    }

    async fn hands(
        &self,
        handover: &str,
        turn: Option<String>,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        self.state.lock().unwrap().unread = Some(Unread {
            handover: handover.to_owned(),
            turn,
        });
        let reply = self.peer.request(method, params).await;
        if reply.is_err() {
            self.state.lock().unwrap().unread = None;
        }
        Ok(reply?)
    }

    pub async fn interrupt(&self) -> Result<()> {
        let params = {
            let mut state = self.state.lock().unwrap();
            let turn = state.turn.as_ref().ok_or(SessionError::NotRunning)?;
            let params = json!({"threadId": self.thread, "turnId": turn});
            state.interrupt_pending = true;
            if let Some(outputs) = self.outputs.upgrade() {
                state.questions.interrupt(&self.peer, &outputs);
            }
            params
        };
        let result = self.peer.request("turn/interrupt", params.clone()).await;
        let mut state = self.state.lock().unwrap();
        if state.turn.as_deref() == params["turnId"].as_str() {
            state.interrupt_pending = false;
            state.interrupted = result.is_ok();
            if let Some(outputs) = self.outputs.upgrade() {
                if state.interrupted {
                    state.questions.finish(&self.peer, &outputs, false);
                } else {
                    state.questions.ask_next(&outputs);
                }
            }
        }
        result?;
        Ok(())
    }

    pub fn answer(&self, question: QuestionId, answer: &str) -> Result<()> {
        self.respond(question, answer, false)
    }

    fn dismiss(&self, question: QuestionId, note: &str) -> Result<()> {
        self.respond(question, note, true)
    }

    fn respond(&self, question: QuestionId, text: &str, dismissed: bool) -> Result<()> {
        let outputs = self.outputs.upgrade().ok_or(SessionError::NotRunning)?;
        let mut state = self.state.lock().unwrap();
        state
            .questions
            .respond(&self.peer, &outputs, question, text, dismissed)
    }

    async fn stop_task(&self, id: &str) -> Result<()> {
        let helper = self.state.lock().unwrap().helpers.get(id).cloned();
        if let Some(turn) = helper {
            let turn = turn.ok_or(SessionError::NotRunning)?;
            let params = json!({"threadId": id, "turnId": turn});
            self.peer.request("turn/interrupt", params).await?;
            return Ok(());
        }
        let command = {
            let state = self.state.lock().unwrap();
            let command = state.commands.get(id).ok_or(SessionError::NotRunning)?;
            let process = command.process.clone();
            process.map(|process| json!({"threadId": command.thread, "processId": process}))
        };
        let command = command.ok_or(SessionError::Unexpected("a command without a process"))?;
        let method = "thread/backgroundTerminals/terminate";
        let answer = self.peer.request(method, command).await?;
        match answer["terminated"] == false {
            true => Err(SessionError::NotRunning),
            false => Ok(()),
        }
    }

    pub fn can_rest(&self) -> bool {
        self.state.lock().unwrap().can_rest()
    }

    fn running(&self) -> Result<String> {
        self.state
            .lock()
            .unwrap()
            .turn
            .clone()
            .ok_or(SessionError::NotRunning)
    }
}

pub struct Codex {
    pub session: Session,
    pub process: Process,
}

impl LiveAgent for Codex {
    fn session(&self) -> String {
        self.session.id().to_owned()
    }

    fn capabilities(&self) -> Capabilities {
        CAPABILITIES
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
        Box::pin(async { Ok(self.session.steer(handover, content).await?) })
    }

    fn interrupt(&self) -> Reply<'_, ()> {
        Box::pin(async { self.session.interrupt().await.map_err(|e| e.to_string()) })
    }

    fn close(&self) -> Reply<'_, ()> {
        Box::pin(async {
            if self.process.end().await {
                Ok(())
            } else {
                Err("its process is still running".to_owned())
            }
        })
    }

    fn close_means_process_exited(&self) -> bool {
        true
    }

    fn stop_task<'a>(&'a self, id: &'a str) -> Reply<'a, ()> {
        Box::pin(async { self.session.stop_task(id).await.map_err(|e| e.to_string()) })
    }

    fn answer<'a>(&'a self, question: QuestionId, answer: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(async move { Ok(self.session.answer(question, answer)?) })
    }

    fn dismiss<'a>(&'a self, question: QuestionId, note: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(async move { Ok(self.session.dismiss(question, note)?) })
    }

    fn move_to_background(&self) -> Reply<'_, bool> {
        meh_harness::moves_nothing_to_the_background()
    }

    fn give_back<'a>(&'a self, _: &'a str) -> Reply<'a, meh_harness::GivenBack> {
        meh_harness::cant_give_back()
    }

    fn may_begin_what_it_hasnt_read(&self) -> bool {
        false
    }

    fn can_rest(&self) -> bool {
        self.session.can_rest()
    }
}

fn input(content: &[Block]) -> Vec<Value> {
    let text = |text: &str| json!({"type": "text", "text": text, "text_elements": []});
    content
        .iter()
        .filter_map(|block| match block {
            Block::Text { text: t } => Some(text(t)),
            Block::Image {
                mime,
                data: Data::Base64(data),
                ..
            } => Some(json!({"type": "image", "url": format!("data:{mime};base64,{data}")})),
            Block::ResourceLink { uri, .. } => Some(text(uri)),
            Block::Resource {
                uri,
                data: Data::Text(body),
                ..
            } => Some(text(&format!("{uri}:\n{body}"))),
            _ => None,
        })
        .collect()
}

struct Pump {
    peer: Peer,
    translator: Translator,
    thread: String,
    state: Arc<Mutex<State>>,
    outputs: mpsc::UnboundedSender<Output>,
}

impl Pump {
    async fn run(mut self, mut incoming: mpsc::UnboundedReceiver<Incoming>) {
        let mut recent = RecentUpdates::default();
        let mut reader = LogReader::default();
        let mut poll = tokio::time::interval(POLL_INTERVAL);
        poll.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let has_output = self
                .state
                .lock()
                .unwrap()
                .background_commands()
                .next()
                .is_some();
            let message = tokio::select! {
                biased;
                message = incoming.recv() => message,
                _ = poll.tick(), if has_output => {
                    self.send_command_output(&mut recent, &mut reader).await;
                    continue;
                }
            };
            match message {
                Some(Incoming::Notification { method, params }) => {
                    self.notification(&method, &params);
                }
                Some(Incoming::Request { id, method, params }) => {
                    self.request(id, &method, params);
                }
                Some(Incoming::Reply { .. }) => {}
                None => break,
            }
        }
        let mut state = self.state.lock().unwrap();
        state.questions.finish(&self.peer, &self.outputs, false);
        if state.turn.take().is_some() {
            let error = "Codex stopped unexpectedly".to_owned();
            let _ = self.outputs.send(Output::CutOff(error));
        }
    }

    async fn send_command_output(&self, recent: &mut RecentUpdates, reader: &mut LogReader) {
        let commands: Vec<_> = {
            let state = self.state.lock().unwrap();
            recent.retain(|task| state.left.contains_key(task));
            reader.retain(|task| state.left.contains_key(task));
            let commands = state.background_commands();
            let read = commands.map(|(id, command)| {
                let own = command.own_tail();
                (
                    id.clone(),
                    command.command.clone(),
                    own,
                    command.logs.clone(),
                )
            });
            read.collect()
        };
        for (id, command, own, logs) in commands {
            let tail = reader.latest(&id, own, &logs).await;
            if let Some(live) = recent.unless_repeated(&id, output_update(&id, &command, &tail)) {
                let _ = self.outputs.send(Output::Live(live));
            }
        }
    }

    fn notification(&mut self, method: &str, params: &Value) {
        if let Some(model) = self.state.lock().unwrap().model.take() {
            self.translator.set_model(Some(&model));
        }
        if let Some(thread) = params["threadId"].as_str() {
            let mut state = self.state.lock().unwrap();
            if thread == self.thread {
                match method {
                    "turn/completed" => {
                        let clean = params["turn"]["status"] == "completed"
                            && !state.interrupted
                            && !state.interrupt_pending;
                        state.questions.finish(&self.peer, &self.outputs, clean);
                    }
                    "serverRequest/resolved" => state
                        .questions
                        .resolved(&params["requestId"], &self.outputs),
                    _ if method.starts_with("item/") => {
                        state.questions.heard_user_input(&self.outputs)
                    }
                    _ => {}
                }
            }
            state.saw(&self.thread, thread, method, params);
            let mut all = state.heard_or_dropped(&self.thread, method, params);
            all.extend(state.update_background(|helper| self.translator.started(helper)));
            for said in all {
                let _ = self.outputs.send(said);
            }
        }
        for output in self.translator.notification(method, params, now_ms()) {
            let _ = self.outputs.send(output);
        }
    }

    fn request(&mut self, id: Value, method: &str, mut params: Value) {
        let reply = match method {
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                json!({"decision": "accept"})
            }
            "item/permissions/requestApproval" => {
                json!({"permissions": params["permissions"].take(), "scope": "session"})
            }
            "mcpServer/elicitation/request" => {
                let mut state = self.state.lock().unwrap();
                let active = state.turn.is_some()
                    && !state.interrupted
                    && !state.interrupt_pending
                    && params["threadId"] == self.thread
                    && (params["turnId"].is_null()
                        || params["turnId"].as_str() == state.turn.as_deref());
                match questions::form(&params, active) {
                    Ok(fields) => {
                        state.questions.enqueue(id, fields);
                        return state.questions.ask_next(&self.outputs);
                    }
                    Err(reply) => reply,
                }
            }
            "item/tool/requestUserInput" => {
                let mut state = self.state.lock().unwrap();
                if let Value::Array(questions) = params["questions"].take()
                    && !questions.is_empty()
                    && !state.interrupted
                {
                    state
                        .questions
                        .enqueue(id, Fields::UserInput(questions.into()));
                    if !state.interrupt_pending {
                        state.questions.ask_next(&self.outputs);
                    }
                    return;
                }
                json!({"answers": {}})
            }
            _ => {
                let _ = self.peer.refuse(id, method);
                return;
            }
        };
        let _ = self.peer.respond(id, reply);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::event::Live;
    use meh_proto::event::TurnEnd;

    #[test]
    fn a_key_codex_saved_itself_belongs_to_the_device() {
        let key = json!({"type": "apiKey"});
        assert_eq!(read_account(&key, true), Some(Account::on_device("apiKey")));
        assert_eq!(read_account(&key, false), Some(Account::unknown_key()));
        let plan = json!({"type": "chatgpt", "email": "dana@acme.dev", "planType": "pro"});
        assert_eq!(read_account(&plan, true), None, "that's the usual sign-in");
        assert_eq!(read_account(&json!(null), true), None);
    }
    use tokio::io::{
        AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf,
        duplex, split,
    };

    mod elicitation;
    mod state_machine;

    struct Fake {
        lines: Lines<BufReader<ReadHalf<DuplexStream>>>,
        writer: WriteHalf<DuplexStream>,
    }

    impl Fake {
        async fn next(&mut self) -> Value {
            serde_json::from_str(&self.lines.next_line().await.unwrap().unwrap()).unwrap()
        }

        async fn say(&mut self, message: Value) {
            self.writer
                .write_all(format!("{message}\n").as_bytes())
                .await
                .unwrap();
        }

        async fn serve(&mut self, method: &str, result: Value) -> Value {
            let mut request = self.next().await;
            assert_eq!(request["method"], method);
            self.say(json!({"id": request["id"], "result": result}))
                .await;
            request["params"].take()
        }
    }

    async fn start(
        resume: Option<&str>,
    ) -> (Session, mpsc::UnboundedReceiver<Output>, Fake, Value) {
        start_as(resume, default_choice()).await
    }

    async fn start_as(
        resume: Option<&str>,
        choice: ModelChoice,
    ) -> (Session, mpsc::UnboundedReceiver<Output>, Fake, Value) {
        let (ours, theirs) = duplex(1 << 16);
        let (reader, writer) = split(theirs);
        let mut fake = Fake {
            lines: BufReader::new(reader).lines(),
            writer,
        };
        let options = Options {
            skills: vec![],
            on_plan: false,
            folder: "/work".into(),
            resume: resume.map(str::to_owned),
            choice,
            config: json!({}),
            api_key: None,
        };
        let (reader, writer) = split(ours);
        let serve = async {
            fake.serve("initialize", json!({})).await;
            assert_eq!(fake.next().await["method"], "initialized");
            let theirs = json!({"config": {"mcp_servers": {"docs": {"url": "https://docs.dev"}}}});
            fake.serve("config/read", theirs).await;
            let skill = |name: &str, scope: &str| {
                json!({"name": name, "scope": scope,
                "path": format!("/{scope}/{name}/SKILL.md")})
            };
            let skills = json!({"skills": [skill("mine", "user"), skill("look", "repo")]});
            fake.serve("skills/list", json!({"data": [skills]})).await;
            let hook = |source: &str| json!({"key": format!("{source}:stop:0:0"), "source": source, "currentHash": "sha256:1"});
            let hooks = json!({"hooks": [hook("user"), hook("project"), hook("sessionFlags")]});
            fake.serve("hooks/list", json!({"data": [hooks]})).await;
            let method = if resume.is_some() {
                let first = fake.next().await;
                let message = "thread main already has an active writer";
                let error = json!({"code": -32600, "message": message});
                fake.say(json!({"id": first["id"], "error": error})).await;
                "thread/resume"
            } else {
                "thread/start"
            };
            fake.serve(method, json!({"thread": {"id": "main"}})).await
        };
        let (session, params) = tokio::join!(Session::start(reader, writer, options), serve);
        let (session, outputs) = session.unwrap();
        (session, outputs, fake, params)
    }

    fn turn(method: &str, status: &str) -> Value {
        json!({"method": method, "params": {"threadId": "main", "turn": {"id": "t1", "status": status}}})
    }

    #[test]
    fn only_a_session_codex_cant_find_is_gone() {
        let is_gone = |code, words: &str| {
            says_its_gone(
                &RpcError::Refused(code, words.to_owned(), Value::Null),
                "019da681",
            )
        };
        assert!(is_gone(INVALID, "no rollout found for thread id 019da681"));
        let unreadable = "failed to read thread: no rollout found for thread id 019da681";
        assert!(!is_gone(INVALID, unreadable));
        assert!(!is_gone(INVALID, "no rollout found for thread id 019d9c14"));
        let internal = rpc::INTERNAL;
        assert!(!is_gone(
            internal,
            "no rollout found for thread id 019da681"
        ));
        assert!(!says_its_gone(&RpcError::Closed, "019da681"));
    }

    #[test]
    fn vouches_only_for_mehs_own_hooks() {
        let hook = |source: &str| json!({"source": source, "key": source, "currentHash": "h"});
        let listed = json!({"data": [{"hooks": [hook("sessionFlags"), hook("project")]}]});
        assert_eq!(trusted(&listed), r#""sessionFlags"={trusted_hash="h"}"#);
    }

    #[tokio::test]
    async fn runs_without_asking_for_permission() {
        let (_session, _outputs, mut fake, params) = start(None).await;
        assert_eq!(params["approvalPolicy"], "never");
        assert_eq!(params["sandbox"], "danger-full-access");
        let method = "item/commandExecution/requestApproval";
        fake.say(json!({"id": "a", "method": method, "params": {}}))
            .await;
        assert_eq!(fake.next().await["result"], json!({"decision": "accept"}));
        fake.say(json!({"id": "b", "method": "something/new", "params": {}}))
            .await;
        assert!(
            fake.next().await["error"].is_object(),
            "an unknown request still gets a reply"
        );
    }

    fn default_choice() -> ModelChoice {
        ModelChoice {
            model: "gpt-5.5".into(),
            effort: Some("high".into()),
        }
    }

    #[tokio::test]
    async fn sends_steers_and_interrupts_the_running_turn() {
        let (session, mut outputs, mut fake, _) = start(Some("main")).await;
        assert!(matches!(
            session.interrupt().await,
            Err(SessionError::NotRunning)
        ));

        let hello = [Block::text("hello")];
        let choice = default_choice();
        let (sent, params) = tokio::join!(
            session.send("h-1", &hello, &choice),
            fake.serve("turn/start", json!({"turn": {"id": "t1"}}))
        );
        sent.unwrap();
        assert_eq!(
            (&params["model"], &params["effort"]),
            (&"gpt-5.5".into(), &"high".into())
        );

        let (steered, params) = tokio::join!(
            session.steer("h-2", &hello),
            fake.serve("turn/steer", json!({"turnId": "t1"}))
        );
        steered.unwrap();
        assert_eq!(params["expectedTurnId"], "t1");
        assert_eq!(params["clientUserMessageId"], "h-2");
        assert!(
            outputs.try_recv().is_err(),
            "its OK doesn't mean it read that"
        );

        let (stopped, _) =
            tokio::join!(session.interrupt(), fake.serve("turn/interrupt", json!({})));
        stopped.unwrap();
        fake.say(turn("turn/completed", "interrupted")).await;
        let dropped = Some(Output::Dropped("h-2".into()));
        assert_eq!(outputs.recv().await, dropped);
        assert!(matches!(
            outputs.recv().await,
            Some(Output::Event(EventKind::TurnFinished {
                end: TurnEnd::Interrupted,
                ..
            }))
        ));
        assert!(matches!(
            session.steer("h-1", &hello).await,
            Err(SessionError::NotRunning)
        ));
    }

    #[tokio::test]
    async fn codex_names_what_it_read_and_hands_back_what_it_didnt() {
        let (session, mut outputs, mut fake, _) = start(None).await;
        let hello = [Block::text("hello")];
        let choice = default_choice();
        let begins = json!({"turn": {"id": "t1"}});
        let (sent, params) = tokio::join!(
            session.send("h-1", &hello, &choice),
            fake.serve("turn/start", begins)
        );
        sent.unwrap();
        assert_eq!(params["clientUserMessageId"], "h-1");
        let reads = |thread: &str, handover: &str| {
            let item = json!({"type": "userMessage", "id": "u", "clientId": handover,
                "content": []});
            json!({"method": "item/started",
                "params": {"threadId": thread, "turnId": "t1", "item": item}})
        };
        fake.say(turn("turn/started", "inProgress")).await;
        fake.say(reads("helper", "h-1")).await;
        fake.say(reads("main", "h-1")).await;
        let started = Some(Output::Event(EventKind::TurnStarted));
        assert_eq!(outputs.recv().await, started);
        let heard = Output::Heard {
            handover: "h-1".into(),
            is_saved: false,
        };
        assert_eq!(outputs.recv().await, Some(heard));
        let (steered, _) = tokio::join!(
            session.steer("h-2", &hello),
            fake.serve("turn/steer", json!({"turnId": "t1"}))
        );
        steered.unwrap();
        fake.say(turn("turn/completed", "completed")).await;
        assert_eq!(outputs.recv().await, Some(Output::Dropped("h-2".into())));
        let last = outputs.recv().await;
        assert!(matches!(
            last,
            Some(Output::Event(EventKind::TurnFinished { .. }))
        ));
    }

    #[tokio::test]
    async fn a_session_says_what_it_heard_and_whether_its_there_at_all() {
        let (session, _outputs, mut fake, _) = start(None).await;
        let peer = session.peer.clone();
        let asks = |last_known: Option<&str>| Asks {
            thread: meh_proto::id::ThreadId::made_at(1),
            profile: meh_proto::id::ProfileId::made_at(1),
            session: "main".into(),
            handovers: vec!["h-2".into(), "h-9".into()],
            last_known: last_known.map(str::to_owned),
        };
        let turn = |names: &[&str]| {
            let items = names
                .iter()
                .map(|name| json!({"type": "userMessage", "clientId": name}));
            json!({"status": "completed", "items": items.collect::<Vec<_>>()})
        };
        let newest = json!({"data": [turn(&["h-3"]), turn(&["h-1", "h-2"])], "nextCursor": "c"});
        let oldest = json!({"data": [turn(&["h-0"])], "nextCursor": null});
        let has_one = Known::Has {
            handovers: vec!["h-2".into()],
            would_show_the_rest: true,
        };
        let all = async |fake: &mut Fake| {
            let first = fake.serve("thread/turns/list", newest.clone()).await;
            assert_eq!(
                first["itemsView"], "full",
                "a summary leaves out what came mid-turn"
            );
            let second = fake.serve("thread/turns/list", oldest.clone()).await;
            assert_eq!(second["cursor"], "c");
        };
        let everything = asks(None);
        let (known, ()) = tokio::join!(what_it_heard(&peer, &everything), all(&mut fake));
        assert_eq!(known.unwrap(), has_one);
        let since = asks(Some("h-1"));
        let (known, _) = tokio::join!(
            what_it_heard(&peer, &since),
            fake.serve("thread/turns/list", newest.clone())
        );
        assert_eq!(known.unwrap(), has_one, "what's older can't have it");
        let failed = async |fake: &mut Fake, why: &str| {
            let request = fake.next().await;
            let error = json!({"code": INVALID, "message": why});
            fake.say(json!({"id": request["id"], "error": error})).await;
        };
        let gone = failed(&mut fake, "thread not loaded: main");
        let (known, ()) = tokio::join!(what_it_heard(&peer, &since), gone);
        assert_eq!(known.unwrap(), Known::NoSession);
        let unclear = failed(&mut fake, "the disk is on fire");
        let (known, ()) = tokio::join!(what_it_heard(&peer, &since), unclear);
        assert!(known.is_err());
    }

    #[test]
    fn a_cut_off_turn_may_have_read_a_message_a_moment_before_its_listed() {
        let asked = json!({"type": "userMessage", "clientId": "h-1"});
        let ran = json!({"type": "commandExecution", "status": "completed"});
        for (status, items, may_have) in [
            ("completed", vec![&asked, &ran], false),
            ("interrupted", vec![], true),
            ("interrupted", vec![&asked], false),
            ("interrupted", vec![&asked, &ran], true),
            ("inProgress", vec![&asked, &ran], true),
        ] {
            let turn = json!({"status": status, "items": items});
            let may = may_have_read_what_it_doesnt_list(Some(&turn));
            assert_eq!(may, may_have, "{turn}");
        }
        assert!(!may_have_read_what_it_doesnt_list(None));
    }

    #[tokio::test]
    async fn a_turn_that_ends_before_its_reply_is_not_left_running() {
        let (session, mut outputs, mut fake, _) = start(None).await;
        let hello = [Block::text("hello")];
        let choice = default_choice();
        let serve = async {
            let request = fake.next().await;
            fake.say(turn("turn/started", "inProgress")).await;
            fake.say(turn("turn/completed", "completed")).await;
            outputs.recv().await;
            outputs.recv().await;
            fake.say(json!({"id": request["id"], "result": {"turn": {"id": "t1"}}}))
                .await;
        };
        let (sent, ()) = tokio::join!(session.send("h-1", &hello, &choice), serve);
        sent.unwrap();
        assert!(matches!(
            session.interrupt().await,
            Err(SessionError::NotRunning)
        ));
    }

    #[tokio::test]
    async fn several_questions_are_asked_one_at_a_time() {
        let (session, mut outputs, mut fake, _) = start(None).await;
        let questions = json!([
            {"id": "q1", "question": "Which?", "options": [{"label": "A"}, {"label": "B (Recommended)"}]},
            {"id": "q2", "question": "Why?", "options": null},
        ]);
        let method = "item/tool/requestUserInput";
        fake.say(json!({"id": 9, "method": method, "params": {"questions": questions}}))
            .await;

        let Some(Output::Event(EventKind::Asked {
            id: first,
            pick,
            blocks: true,
            ..
        })) = outputs.recv().await
        else {
            panic!()
        };
        assert_eq!(pick, Some(1));
        session.answer(first, "B (Recommended)").unwrap();
        let Some(Output::Event(EventKind::Asked { id: second, .. })) = outputs.recv().await else {
            panic!()
        };
        assert!(matches!(
            session.answer(first, "again"),
            Err(SessionError::NoQuestion)
        ));
        session.answer(second, "because").unwrap();
        let expected = json!({"answers": {
            "q1": {"answers": ["B (Recommended)"]}, "q2": {"answers": ["because"]}}});
        assert_eq!(
            fake.next().await,
            json!({"jsonrpc": "2.0", "id": 9, "result": expected})
        );
    }

    #[tokio::test]
    async fn a_question_asked_while_another_is_open_comes_after_it() {
        let (session, mut outputs, mut fake, _) = start(None).await;
        for name in ["one", "two"] {
            let questions = json!([{"id": name, "question": name}]);
            fake.say(json!({"id": name, "method": "item/tool/requestUserInput",
                "params": {"questions": questions}}))
                .await;
        }
        for name in ["one", "two"] {
            let Some(Output::Event(EventKind::Asked { id, question, .. })) = outputs.recv().await
            else {
                panic!()
            };
            assert_eq!(question, name);
            assert!(outputs.try_recv().is_err());
            session.answer(id, "yes").unwrap();
            let answer = fake.next().await;
            assert_eq!(answer["id"], name);
            let expected = json!({name: {"answers": ["yes"]}});
            assert_eq!(answer["result"]["answers"], expected);
        }
    }

    #[tokio::test]
    async fn a_crash_mid_turn_cuts_the_turn_off() {
        let (_session, mut outputs, mut fake, _) = start(None).await;
        fake.say(turn("turn/started", "inProgress")).await;
        assert_eq!(
            outputs.recv().await,
            Some(Output::Event(EventKind::TurnStarted))
        );
        drop(fake);
        let error = "Codex stopped unexpectedly".to_owned();
        assert_eq!(outputs.recv().await, Some(Output::CutOff(error)));
    }

    #[tokio::test]
    async fn codex_says_whether_it_took_a_message_it_failed_on() {
        let failed = async |reply: Option<(i64, &str)>| {
            let (session, _outputs, mut fake, _) = start(None).await;
            let hello = [Block::text("hello")];
            let choice = default_choice();
            let serve = async {
                let request = fake.next().await;
                if let Some((code, message)) = reply {
                    let error = json!({"code": code, "message": message});
                    fake.say(json!({"id": request["id"], "error": error})).await;
                    return Some(fake);
                }
                drop(fake);
                None
            };
            let (sent, _still_there) = tokio::join!(session.send("h-1", &hello, &choice), serve);
            NotSent::from(sent.unwrap_err())
        };
        let refused = failed(Some((INVALID, "no such model"))).await;
        assert_eq!(refused, NotSent::Refused("no such model".into()));
        let too_long = failed(Some((INVALID_PARAMS, "Input is too long."))).await;
        assert_eq!(too_long, NotSent::Never("Input is too long.".into()));
        assert_eq!(failed(None).await, NotSent::Unsure);

        let (session, mut outputs, fake, _) = start(None).await;
        drop(fake);
        assert_eq!(meh_testing::soon(outputs.recv()).await, None);
        let sent = session
            .send("h-1", &[Block::text("hello")], &default_choice())
            .await;
        assert_eq!(NotSent::from(sent.unwrap_err()), NotSent::Stopped);
    }

    #[test]
    fn codex_can_rest_once_nothing_it_or_a_helper_started_still_runs() {
        let mut state = State::default();
        assert!(!state.can_rest(), "it hasn't had a turn yet");
        let mut saw = |thread: &str, method: &str, params: Value| {
            state.saw("main", thread, method, &params);
            state.can_rest()
        };
        let command = json!({"item": {"type": "commandExecution", "id": "c1"}});
        let says = json!({"item": {"type": "agentMessage", "id": "m1"}});
        let turn = json!({"turn": {"id": "t1"}});
        let status = |kind: &str| json!({"status": {"type": kind}});
        assert!(!saw("main", "turn/started", turn.clone()));
        assert!(!saw("main", "item/started", command.clone()));
        assert!(!saw("main", "item/started", says));
        assert!(!saw("main", "turn/completed", turn.clone()), "it left c1");
        assert!(saw("main", "item/completed", command.clone()));

        assert!(!saw("helper", "turn/started", turn.clone()));
        assert!(!saw("helper", "item/started", command.clone()));
        assert!(!saw("helper", "turn/completed", turn), "it left c1");
        assert!(saw("helper", "item/completed", command));
        assert!(!saw("helper", "thread/status/changed", status("active")));
        assert!(saw("helper", "thread/status/changed", status("idle")));
    }

    #[test]
    fn what_codex_or_a_helper_left_running_is_said_until_it_ends() {
        let mut state = State::default();
        let mut saw = |thread: &str, method: &str, params: Value| {
            state.saw("main", thread, method, &params);
            let said = state.update_background(|_| None)?;
            let Output::Event(EventKind::Background { tasks }) = said else {
                panic!("{said:?}")
            };
            assert!(tasks.iter().all(|task| task.is_left));
            let each = tasks.into_iter().map(|task| (task.id, task.subject));
            Some(each.collect::<Vec<_>>())
        };
        let command = |id: &str, line: &str| json!({"item": {"type": "commandExecution", "id": id, "command": line}});
        let turn = json!({"turn": {"id": "t1"}});
        let is = |id: &str, subject: &str| (id.to_owned(), subject.to_owned());

        assert_eq!(saw("main", "turn/started", turn.clone()), None);
        let server = command("c1", "/bin/zsh -lc 'npm run dev'");
        assert_eq!(saw("main", "item/started", server.clone()), None);
        assert_eq!(saw("helper", "item/started", command("c2", "make")), None);
        assert_eq!(saw("helper", "turn/completed", turn.clone()), None);
        let left = [is("c1", "npm run dev"), is("c2", "make")];
        assert_eq!(saw("main", "turn/completed", turn.clone()).unwrap(), left);

        assert_eq!(saw("main", "turn/started", turn.clone()), None);
        assert_eq!(saw("main", "item/started", command("c3", "ls")), None);
        let ended = saw("helper", "item/completed", command("c2", "make"));
        assert_eq!(ended.unwrap(), [is("c1", "npm run dev")]);
        assert_eq!(saw("main", "item/completed", command("c3", "ls")), None);
        assert_eq!(saw("main", "turn/completed", turn), None);
        assert_eq!(saw("main", "item/completed", server).unwrap(), []);
    }

    #[test]
    fn output_says_where_codex_stops_passing_it_on() {
        let mut command = Running::read("main", &json!({"command": "npm run dev"}));
        for _ in 1..MAX_OUTPUT_DELTAS {
            command.push_output("GET /\n", 1);
        }
        let output = |command: &Running| command.own_tail().text.trim_end().to_owned();
        assert!(output(&command).ends_with("GET /"));
        command.push_output("GET /", 1);
        assert!(output(&command).ends_with(OUTPUT_ENDS.trim()));
    }

    #[test]
    fn a_helper_that_works_on_after_the_turn_is_said_and_only_then_what_it_left() {
        let step =
            json!({"id": "s1", "action": "other", "subject": "find it", "status": "running"});
        let step: Step = serde_json::from_value(step).unwrap();
        let mut state = State::default();
        let mut saw = |thread: &str, method: &str, params: Value| {
            state.saw("main", thread, method, &params);
            let said = state.update_background(|helper| (helper == "h1").then_some(&step))?;
            let Output::Event(EventKind::Background { tasks }) = said else {
                panic!("{said:?}")
            };
            let each = tasks.into_iter();
            Some(
                each.map(|it| (it.id, it.helper, it.is_left))
                    .collect::<Vec<_>>(),
            )
        };
        let turn = json!({"turn": {"id": "t1"}});
        let server = json!({"item": {"type": "commandExecution", "id": "c1", "command": "make"}});
        assert_eq!(saw("main", "turn/started", turn.clone()), None);
        assert_eq!(saw("h1", "turn/started", turn.clone()), None);
        assert_eq!(saw("h1", "item/started", server.clone()), None);
        let helper = ("h1".to_owned(), Some("s1".to_owned()), false);
        let after = saw("main", "turn/completed", turn.clone());
        assert_eq!(after.unwrap(), [helper]);
        let command = ("c1".to_owned(), None, true);
        assert_eq!(saw("h1", "turn/completed", turn).unwrap(), [command]);
        assert_eq!(saw("h1", "item/completed", server).unwrap(), []);
    }

    #[tokio::test(start_paused = true)]
    async fn what_a_command_left_running_prints_is_told() {
        let (session, mut outputs, mut fake, _) = start(None).await;
        let main = session.id().to_owned();
        let of = |method: &str, more: Value| {
            let mut params = json!({"threadId": main});
            let more = more.as_object().unwrap().clone();
            params.as_object_mut().unwrap().extend(more);
            json!({"method": method, "params": params})
        };
        let prints = |delta: &str| {
            let delta = json!({"itemId": "c1", "delta": delta});
            of("item/commandExecution/outputDelta", delta)
        };
        let turn = json!({"turn": {"id": "t1", "status": "completed"}});
        let item =
            json!({"item": {"type": "commandExecution", "id": "c1", "command": "npm run dev"}});
        fake.say(of("turn/started", turn.clone())).await;
        fake.say(of("item/started", item)).await;
        fake.say(prints("10%\r55%\rready\n")).await;
        fake.say(of("turn/completed", turn)).await;
        let mut printed = async || {
            loop {
                if let Some(Output::Live(Live::Background {
                    output,
                    last_output_ms,
                    ..
                })) = outputs.recv().await
                {
                    assert!(last_output_ms.is_some());
                    return output;
                }
            }
        };
        assert_eq!(printed().await, "ready");
        fake.say(prints(&"x".repeat(3 * TAIL_BYTES))).await;
        fake.say(prints("\nGET /")).await;
        while printed().await != "GET /" {}
    }

    #[test]
    fn a_command_left_running_is_named_by_what_it_mainly_runs() {
        let script = "bash -lc 'cd web && npm run dev > dev.log 2>&1'";
        let running = Running::read("main", &json!({"command": script, "cwd": "/work"}));
        assert_eq!(running.subject, "npm run dev");
        let logs = CommandLogs::new("npm run dev > web/dev.log", Path::new("/work"), 0);
        assert_eq!(running.logs.files(), logs.files());
    }

    #[tokio::test]
    async fn a_helper_that_works_on_can_be_stopped() {
        let (session, _outputs, mut fake, _) = start(None).await;
        let started = json!({"threadId": "h1", "turn": {"id": "t9"}});
        fake.say(json!({"method": "turn/started", "params": started}))
            .await;
        let is_known = async || session.state.lock().unwrap().helpers.contains_key("h1");
        meh_testing::until(is_known, |known| *known).await;
        let (stopped, asked) = tokio::join!(
            session.stop_task("h1"),
            fake.serve("turn/interrupt", json!({}))
        );
        stopped.unwrap();
        assert_eq!(asked, json!({"threadId": "h1", "turnId": "t9"}));
    }

    #[tokio::test]
    async fn one_command_codex_left_running_can_be_stopped() {
        let (session, _outputs, mut fake, _) = start(None).await;
        let item = json!({"type": "commandExecution", "id": "c1", "command": "npm run dev",
            "processId": "p7"});
        let started = json!({"threadId": session.id(), "item": item});
        fake.say(json!({"method": "item/started", "params": started}))
            .await;
        let is_known = async || session.state.lock().unwrap().commands.contains_key("c1");
        meh_testing::until(is_known, |known| *known).await;
        let method = "thread/backgroundTerminals/terminate";
        let refuses = fake.serve(method, json!({"terminated": false}));
        let (stopped, _) = tokio::join!(session.stop_task("c1"), refuses);
        assert!(stopped.is_err(), "it still runs");
        let (stopped, asked) = tokio::join!(
            session.stop_task("c1"),
            fake.serve(method, json!({"terminated": true}))
        );
        stopped.unwrap();
        assert_eq!(asked, json!({"threadId": session.id(), "processId": "p7"}));
        assert!(session.stop_task("c2").await.is_err());
    }

    #[tokio::test]
    async fn a_closed_codex_has_ended() {
        let (session, _outputs, _fake, _) = start(None).await;
        let child = Command::new("sleep").arg("60").process_group(0).spawn();
        let child = child.unwrap();
        let pid = child.id().unwrap().to_string();
        let codex = Codex {
            session,
            process: Process::new(child),
        };
        codex.close().await.unwrap();
        let found = std::process::Command::new("kill")
            .args(["-0", &pid])
            .output();
        assert!(!found.unwrap().status.success());
    }

    #[tokio::test]
    async fn a_model_chosen_for_a_turn_reaches_the_translator_immediately() {
        let (session, mut outputs, mut fake, _) = start(None).await;
        let hello = [Block::text("hello")];
        let choice = ModelChoice {
            model: "gpt-next".into(),
            effort: None,
        };
        let (sent, _) = tokio::join!(
            session.send("h-1", &hello, &choice),
            fake.serve("turn/start", json!({"turn": {"id": "t1"}}))
        );
        sent.unwrap();
        fake.say(turn("turn/started", "inProgress")).await;
        fake.say(json!({"method": "thread/tokenUsage/updated", "params": {
            "threadId": "main",
            "turnId": "t1",
            "tokenUsage": {
                "total": {"inputTokens": 100, "outputTokens": 1},
                "last": {"inputTokens": 100, "outputTokens": 1, "totalTokens": 101}
            }
        }}))
        .await;
        let responded = loop {
            if let Output::Event(EventKind::Responded(response)) =
                meh_testing::soon(outputs.recv()).await.unwrap()
            {
                break response;
            }
        };
        assert_eq!(responded.model.as_deref(), Some("gpt-next"));
    }

    #[tokio::test]
    async fn the_default_model_lets_codex_pick() {
        let choice = ModelChoice {
            model: meh_link::api::agents::EVERY_DEVICE_TAKES.into(),
            effort: None,
        };
        let (session, _outputs, mut fake, params) = start_as(None, choice.clone()).await;
        assert_eq!(params["model"], Value::Null);
        let hello = [Block::text("hello")];
        let (sent, turn) = tokio::join!(
            session.send("h-1", &hello, &choice),
            fake.serve("turn/start", json!({"turn": {"id": "t1"}}))
        );
        sent.unwrap();
        assert_eq!(turn["model"], Value::Null);
    }

    #[tokio::test]
    async fn a_thread_leaves_out_what_a_person_set_up_and_keeps_the_repositorys_and_mehs() {
        for resume in [None, Some("main")] {
            let (_session, _outputs, _fake, params) = start(resume).await;
            let expected = json!({
                "mcp_servers": {"docs": {"enabled": false}},
                "skills": {"config": [{"path": "/user/mine/SKILL.md", "enabled": false}]},
                "hooks.state": {
                    "user:stop:0:0": {"enabled": false},
                    "sessionFlags:stop:0:0": {"trusted_hash": "sha256:1"},
                },
                "notify": [],
            });
            assert_eq!(params["config"], expected);
        }
    }

    #[test]
    fn a_thread_has_mehs_servers_and_none_of_codexs_own() {
        let theirs = ["docs".to_owned(), "github".to_owned()];
        let ours = json!({"mcp_servers": {"meh": {"command": "meh"}, "docs": {"command": "meh"}}});
        let expected = json!({"mcp_servers": {
            "meh": {"command": "meh"},
            "docs_meh": {"command": "meh"},
            "docs": {"enabled": false},
            "github": {"enabled": false},
        }});
        assert_eq!(instead_of(&theirs, ours), expected);
        assert_eq!(instead_of(&[], json!({})), json!({"mcp_servers": {}}));
        assert_eq!(server_name("docs_meh"), "docs");
        assert_eq!(server_name("meh"), "meh");
    }

    #[test]
    fn meh_and_meh_spaces_are_omitted_from_deferred_tools() {
        let meh = Meh {
            program: Path::new("/opt/meh/mehd"),
            environment: Environment::new(),
            servers: vec![
                meh_link::servers::SPACES.to_owned(),
                meh_link::servers::ARTIFACTS.to_owned(),
                meh_link::servers::CONNECTORS.to_owned(),
                "docs".to_owned(),
            ],
        };
        let config = meh.config();
        let servers = &config["mcp_servers"];
        assert_eq!(servers["meh"]["omit_tools_from"], json!(["deferred"]));
        assert_eq!(
            servers[meh_link::servers::SPACES]["omit_tools_from"],
            json!(["deferred"])
        );
        assert!(
            servers[meh_link::servers::ARTIFACTS]
                .get("omit_tools_from")
                .is_none()
        );
        assert!(
            servers[meh_link::servers::CONNECTORS]
                .get("omit_tools_from")
                .is_none()
        );
        assert!(servers["docs"].get("omit_tools_from").is_none());
    }

    #[tokio::test]
    async fn spawn_disables_v2_helpers_locally_for_plans_and_providers() {
        let folder = meh_testing::TestDir::new();
        meh_testing::write_stub_script(&folder, "codex", "printf '%s\n' \"$@\"");
        let codex = folder.join("codex");
        let run = |sign_in: SignInSpec| {
            let codex = codex.clone();
            let folder = folder.to_path_buf();
            async move {
                let mut child = spawn(&codex, &sign_in, &folder, None, &[], None).unwrap();
                let mut out = String::new();
                tokio::io::AsyncReadExt::read_to_string(
                    &mut child.stdout.take().unwrap(),
                    &mut out,
                )
                .await
                .unwrap();
                let _ = child.wait().await;
                out
            }
        };
        let plan = SignInSpec {
            plan: Some(meh_harness::PlanSpec {
                name: "chatgpt".into(),
                api: "https://api.openai.com/v1".into(),
            }),
            ..SignInSpec::default()
        };
        assert!(run(plan).await.contains("features.multi_agent_v2=false"));
        let provider = SignInSpec {
            provider: Some(meh_harness::ProviderSpec::default()),
            ..SignInSpec::default()
        };
        assert!(
            run(provider)
                .await
                .contains("features.multi_agent_v2=false")
        );
        let api_key = SignInSpec {
            api_key: Some("sk-test".into()),
            ..SignInSpec::default()
        };
        assert!(!run(api_key).await.contains("features.multi_agent_v2=false"));
    }
}
