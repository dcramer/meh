//! Runs one thread on `codex app-server`.
//!
//! Each meh thread gets its own app-server. It's a small process, and this way a
//! crash takes down one thread, each has its own environment, and stopping a
//! thread stops everything it started.

use super::{
    Agent, Capabilities, Output, Reply, SignIn,
    codex::{CAPABILITIES, Translator},
};
use crate::{
    now_ms,
    processes::Environment,
    rpc::{self, Incoming, Peer, RpcError},
};
use meh_proto::{
    content::{Block, Data},
    event::{EventKind, ModelChoice, TurnEnd, Usage},
    id::QuestionId,
    profile::{Account, Model},
};
use serde_json::{Map, Value, json};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    process::{Child, Command},
    sync::mpsc,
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
    #[error("nothing is running")]
    NotRunning,
    #[error("that question was already answered or withdrawn")]
    NoQuestion,
}

type Result<T> = std::result::Result<T, SessionError>;

const LET_GO: Duration = Duration::from_secs(20);

pub struct Options {
    /// The thread's worktree.
    pub folder: PathBuf,
    /// Codex's ID for a thread it already has.
    pub resume: Option<String>,
    pub choice: ModelChoice,
    pub instructions: Option<String>,
    /// Extra Codex config, such as meh's MCP server.
    pub config: Value,
    pub api_key: Option<String>,
    /// It uses a ChatGPT plan that the gateway is signed in to.
    pub on_plan: bool,
}

/// Codex may ask several things in one request. meh asks them one at a time.
struct Asking {
    request: Value,
    current: (QuestionId, String),
    rest: VecDeque<Value>,
    answers: Map<String, Value>,
}

#[derive(Default)]
struct State {
    turn: Option<String>,
    last_finished: Option<String>,
    asking: Option<Asking>,
}

pub struct Session {
    peer: Peer,
    thread: String,
    choice: ModelChoice,
    state: Arc<Mutex<State>>,
    outputs: mpsc::UnboundedSender<Output>,
}

/// How Codex reaches meh: as an MCP server, and as a hook around every tool call.
pub struct Meh<'a> {
    pub program: &'a Path,
    pub environment: Environment,
    /// The project's MCP servers, which mehd passes on.
    pub servers: Vec<String>,
}

impl Meh<'_> {
    /// Config for one thread. Codex gives MCP servers a clean environment, so what
    /// they need is spelled out.
    pub fn config(&self) -> Value {
        let one = |args: Vec<&str>| {
            json!({
                "command": self.program,
                "args": args,
                "env": self.environment,
                // ask_user waits for a person.
                "tool_timeout_sec": 7 * 24 * 60 * 60,
                // The first time, a server may have to be downloaded.
                "startup_timeout_sec": 120,
            })
        };
        let mut servers = Map::from_iter([("meh".to_owned(), one(vec!["mcp"]))]);
        servers.extend(
            self.servers
                .iter()
                .map(|name| (name.clone(), one(vec!["mcp", name]))),
        );
        json!({"mcp_servers": servers})
    }

    fn hooks(&self) -> Vec<String> {
        // Codex runs hooks through a shell.
        let program = self.program.display().to_string().replace('\'', r"'\''");
        let command = json!(format!("'{program}' hook"));
        ["PreToolUse", "PostToolUse"]
            .into_iter()
            .flat_map(|event| {
                let handler = format!("{{type=\"command\",command={command},timeout=30}}");
                [
                    "-c".to_owned(),
                    format!("hooks.{event}=[{{matcher=\"*\",hooks=[{handler}]}}]"),
                ]
            })
            .collect()
    }
}

/// Codex only runs hooks somebody has vouched for, by a hash only Codex can work
/// out. So a first Codex is asked for the hashes, and the arguments returned here go
/// to every later one. They vouch for meh's own hooks, passed on the command line,
/// and for nothing else.
pub async fn vouch(program: &Path, sign_in: &SignIn, meh: &Meh<'_>) -> Result<Vec<String>> {
    let here = std::env::temp_dir();
    let mut child = spawn(program, sign_in, &here, Some(meh), &[])?;
    let pipes = child.stdout.take().zip(child.stdin.take());
    let (stdout, stdin) = pipes.ok_or(SessionError::Unexpected("no pipes"))?;
    let _process = Process::new(child);
    let (peer, _incoming) = rpc::connect(stdout, stdin);
    initialize(&peer, None).await?;
    let reply = peer.request("hooks/list", json!({"cwds": [here]})).await?;
    Ok(vec![
        "-c".to_owned(),
        format!("hooks.state={{{}}}", trusted(&reply)),
    ])
}

/// Entries of a TOML table, whose strings are written the way JSON's are.
fn trusted(listed: &Value) -> String {
    let entries = listed["data"].as_array().into_iter().flatten();
    let hooks = entries.flat_map(|entry| entry["hooks"].as_array().into_iter().flatten());
    let own = hooks.filter(|hook| hook["source"] == "sessionFlags");
    let state = own.map(|hook| format!("{}={{trusted_hash={}}}", hook["key"], hook["currentHash"]));
    state.collect::<Vec<_>>().join(",")
}

/// Start the process.
pub fn spawn(
    program: &Path,
    sign_in: &SignIn,
    folder: &Path,
    meh: Option<&Meh<'_>>,
    more: &[String],
) -> std::io::Result<Child> {
    let mut command = Command::new(program);
    command
        .arg("app-server")
        .args(meh.map(Meh::hooks).unwrap_or_default())
        .args(more)
        .envs(meh.map(|meh| &meh.environment).into_iter().flatten())
        // A key in the environment would quietly bill a thread that's meant to use a
        // subscription, so only the profile's own key is used.
        .env_remove("OPENAI_API_KEY")
        .env_remove("CODEX_API_KEY")
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    if let Some(home) = &sign_in.home {
        command.env("CODEX_HOME", home);
    }
    if sign_in.api_key.is_some() {
        // Or Codex writes the key to that folder.
        command.args(["-c", "cli_auth_credentials_store=\"ephemeral\""]);
    }
    let mut child = command.spawn()?;
    rpc::log_errors("Codex", &mut child);
    Ok(child)
}

/// Get ready to talk, signing in with the profile's own API key if it has one.
pub async fn initialize(peer: &Peer, api_key: Option<&str>) -> Result<()> {
    let client = json!({"name": "meh", "title": "meh", "version": env!("CARGO_PKG_VERSION")});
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

async fn own_servers(peer: &Peer, folder: &Path) -> Result<Vec<String>> {
    let read = json!({"cwd": folder, "includeLayers": false});
    let reply = peer.request("config/read", read).await?;
    let servers = reply["config"]["mcp_servers"].as_object();
    Ok(servers.into_iter().flat_map(Map::keys).cloned().collect())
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

/// `None` when nobody is signed in.
pub async fn account(peer: &Peer) -> Result<Option<Account>> {
    let reply = peer.request("account/read", json!({})).await?;
    let account = &reply["account"];
    let text = |key: &str| account[key].as_str().map(str::to_owned);
    Ok(match account["type"].as_str() {
        Some("chatgpt") => Some(Account::Subscription {
            email: text("email"),
            plan: text("planType"),
        }),
        Some(_) => Some(Account::unknown_key()),
        None => None,
    })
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
        models.extend(
            page.iter()
                .filter(|m| m["hidden"] != true)
                .filter_map(read_model),
        );
        cursor = reply["nextCursor"].clone();
        if cursor.is_null() {
            return Ok(models);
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
    })
}

/// One short answer, outside any thread and with nothing kept.
pub async fn ask_once(
    peer: &Peer,
    mut incoming: mpsc::UnboundedReceiver<Incoming>,
    system: &str,
    prompt: &str,
) -> Result<String> {
    // Left out, it would be the one in your own config, which the account may not have.
    let listed = models(peer).await?;
    let model = listed.iter().find(|m| m.is_default).or(listed.first());
    let folder = std::env::temp_dir();
    let theirs = own_servers(peer, &folder).await?;
    let params = json!({"cwd": folder, "ephemeral": true, "baseInstructions": system,
        "model": model.map(|model| &model.id), "approvalPolicy": "never", "sandbox": "read-only",
        "config": instead_of(&theirs, json!({}))});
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
    /// Start or resume a thread. What it produces comes out of the receiver,
    /// which ends when Codex does.
    pub async fn start(
        reader: impl AsyncRead + Unpin + Send + 'static,
        writer: impl AsyncWrite + Unpin + Send + 'static,
        options: Options,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Output>)> {
        let (peer, incoming) = rpc::connect(reader, writer);
        initialize(&peer, options.api_key.as_deref()).await?;
        let theirs = own_servers(&peer, &options.folder).await?;

        let mut params = json!({
            "cwd": options.folder,
            "model": options.choice.model,
            "approvalPolicy": "never",
            "sandbox": "danger-full-access",
            "developerInstructions": options.instructions,
            "config": instead_of(&theirs, options.config),
        });
        let method = match options.resume {
            Some(id) => {
                params["threadId"] = id.into();
                "thread/resume"
            }
            None => "thread/start",
        };
        // One Codex at a time has a thread. After meh restarts, the last one may need a
        // moment to let go.
        let patience = Instant::now() + LET_GO;
        let reply = loop {
            match peer.request(method, params.clone()).await {
                Err(error)
                    if error.to_string().contains("active writer") && Instant::now() < patience =>
                {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                reply => break reply?,
            }
        };
        let thread = reply["thread"]["id"]
            .as_str()
            .ok_or(SessionError::Unexpected(method))?;

        let mut translator = Translator::new(thread, options.folder);
        translator.on_plan = options.on_plan;
        let (outputs, receiver) = mpsc::unbounded_channel();
        let state = Arc::new(Mutex::new(State::default()));
        let pump = Pump {
            peer: peer.clone(),
            translator,
            thread: thread.to_owned(),
            state: state.clone(),
            outputs: outputs.clone(),
        };
        let session = Self {
            peer,
            thread: thread.to_owned(),
            choice: options.choice,
            state,
            outputs,
        };
        tokio::spawn(pump.run(incoming));
        Ok((session, receiver))
    }

    /// Codex's ID for this thread, needed to resume it.
    pub fn id(&self) -> &str {
        &self.thread
    }

    /// Applies from the next turn (MS4).
    pub fn choose(&mut self, choice: ModelChoice) {
        self.choice = choice;
    }

    /// Start a turn.
    pub async fn send(&self, content: &[Block]) -> Result<()> {
        let params = json!({
            "threadId": self.thread,
            "input": input(content),
            "model": self.choice.model,
            "effort": self.choice.effort,
        });
        let reply = self.peer.request("turn/start", params).await?;
        let turn = reply["turn"]["id"]
            .as_str()
            .ok_or(SessionError::Unexpected("turn/start"))?;
        let mut state = self.state.lock().unwrap();
        // A very short turn can be over before its own reply is read.
        if state.last_finished.as_deref() != Some(turn) {
            state.turn = Some(turn.to_owned());
        }
        Ok(())
    }

    /// Add to the turn that's running.
    pub async fn steer(&self, content: &[Block]) -> Result<()> {
        let turn = self.running()?;
        let params =
            json!({"threadId": self.thread, "expectedTurnId": turn, "input": input(content)});
        self.peer.request("turn/steer", params).await?;
        Ok(())
    }

    pub async fn interrupt(&self) -> Result<()> {
        let turn = self.running()?;
        let params = json!({"threadId": self.thread, "turnId": turn});
        self.peer.request("turn/interrupt", params).await?;
        Ok(())
    }

    pub fn answer(&self, question: QuestionId, answer: &str) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        let Some(mut asking) = state.asking.take_if(|a| a.current.0 == question) else {
            return Err(SessionError::NoQuestion);
        };
        asking
            .answers
            .insert(asking.current.1.clone(), json!({"answers": [answer]}));
        match asking.rest.pop_front() {
            Some(next) => {
                asking.current = ask(&next, &self.outputs);
                state.asking = Some(asking);
            }
            None => self
                .peer
                .respond(asking.request, json!({"answers": asking.answers}))?,
        }
        Ok(())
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

/// Codex's process. Dropping it stops Codex and everything it started, such as
/// dev servers.
///
/// It's asked first. Codex may be saving a new sign-in token, and killing it then
/// can sign the person out.
pub struct Process(Option<Child>);

const GRACE: std::time::Duration = std::time::Duration::from_secs(5);

impl Process {
    pub fn new(child: Child) -> Self {
        Self(Some(child))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let Some(mut child) = self.0.take() else {
            return;
        };
        let Some(pid) = child.id() else { return };
        // It leads its own group, so this can't reach mehd.
        let signal = move |name: &str| {
            let group = format!("-{pid}");
            let _ = std::process::Command::new("kill")
                .args([name, "--", &group])
                .stderr(Stdio::null())
                .status();
        };
        signal("-TERM");
        // Without a runtime mehd itself is on its way out, and dropping the child
        // here ends it.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if tokio::time::timeout(GRACE, child.wait()).await.is_err() {
                    signal("-KILL");
                }
            });
        }
    }
}

pub struct Codex {
    pub session: Session,
    pub process: Process,
}

impl Agent for Codex {
    fn session(&self) -> String {
        self.session.id().to_owned()
    }

    fn capabilities(&self) -> Capabilities {
        CAPABILITIES
    }

    fn send<'a>(&'a mut self, content: &'a [Block], choice: &'a ModelChoice) -> Reply<'a, ()> {
        self.session.choose(choice.clone());
        Box::pin(async { self.session.send(content).await.map_err(|e| e.to_string()) })
    }

    fn steer<'a>(&'a self, content: &'a [Block]) -> Reply<'a, ()> {
        Box::pin(async { self.session.steer(content).await.map_err(|e| e.to_string()) })
    }

    fn interrupt(&self) -> Reply<'_, ()> {
        Box::pin(async { self.session.interrupt().await.map_err(|e| e.to_string()) })
    }

    fn answer(&self, question: QuestionId, answer: &str) -> std::result::Result<(), String> {
        self.session
            .answer(question, answer)
            .map_err(|e| e.to_string())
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

fn ask(question: &Value, outputs: &mpsc::UnboundedSender<Output>) -> (QuestionId, String) {
    let id = QuestionId::new(now_ms());
    let choices: Vec<_> = question["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|option| option["label"].as_str().map(str::to_owned))
        .collect();
    let pick = choices
        .iter()
        .position(|label| label.ends_with("(Recommended)"));
    let text = question["question"].as_str().unwrap_or_default().to_owned();
    let _ = outputs.send(Output::Event(EventKind::Asked {
        id,
        question: text,
        choices,
        pick,
    }));
    (id, question["id"].as_str().unwrap_or_default().to_owned())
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
        while let Some(message) = incoming.recv().await {
            match message {
                Incoming::Notification { method, params } => self.notification(&method, &params),
                Incoming::Request { id, method, params } => self.request(id, &method, params),
            }
        }
        let mut state = self.state.lock().unwrap();
        state.asking = None;
        if state.turn.take().is_some() {
            let end = TurnEnd::Failed {
                error: "Codex stopped unexpectedly".to_owned(),
            };
            let kind = EventKind::TurnFinished {
                end,
                usage: Usage::default(),
            };
            let _ = self.outputs.send(Output::Event(kind));
        }
    }

    fn notification(&mut self, method: &str, params: &Value) {
        if params["threadId"] == self.thread.as_str() {
            let turn = params["turn"]["id"].as_str().map(str::to_owned);
            let mut state = self.state.lock().unwrap();
            match method {
                "turn/started" => state.turn = turn,
                "turn/completed" => {
                    (state.turn, state.last_finished, state.asking) = (None, turn, None);
                }
                _ => {}
            }
        }
        for output in self.translator.notification(method, params, now_ms()) {
            let _ = self.outputs.send(output);
        }
    }

    /// Agents never wait for permission (S1). With approvals off Codex shouldn't
    /// ask, but if it does, the answer is yes.
    fn request(&mut self, id: Value, method: &str, mut params: Value) {
        let reply = match method {
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                json!({"decision": "accept"})
            }
            "execCommandApproval" | "applyPatchApproval" => json!({"decision": "approved"}),
            "item/permissions/requestApproval" => {
                json!({"permissions": params["permissions"].take(), "scope": "session"})
            }
            "mcpServer/elicitation/request" => {
                json!({"action": "decline", "content": null, "_meta": null})
            }
            "item/tool/requestUserInput" => {
                let mut rest: VecDeque<_> = match params["questions"].take() {
                    Value::Array(questions) => questions.into(),
                    _ => VecDeque::new(),
                };
                let Some(first) = rest.pop_front() else {
                    let _ = self.peer.respond(id, json!({"answers": {}}));
                    return;
                };
                let mut state = self.state.lock().unwrap();
                let current = ask(&first, &self.outputs);
                state.asking = Some(Asking {
                    request: id,
                    current,
                    rest,
                    answers: Map::new(),
                });
                return;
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
    use tokio::io::{
        AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf,
        duplex, split,
    };

    /// Codex's side of the conversation, played by the test.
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

        /// Expect a request, reply to it, and return what was asked for.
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
        let (ours, theirs) = duplex(1 << 16);
        let (reader, writer) = split(theirs);
        let mut fake = Fake {
            lines: BufReader::new(reader).lines(),
            writer,
        };
        let options = Options {
            on_plan: false,
            folder: "/work".into(),
            resume: resume.map(str::to_owned),
            choice: ModelChoice {
                model: "gpt-5.5".into(),
                effort: Some("high".into()),
            },
            instructions: None,
            config: json!({}),
            api_key: None,
        };
        let (reader, writer) = split(ours);
        let serve = async {
            fake.serve("initialize", json!({})).await;
            assert_eq!(fake.next().await["method"], "initialized");
            let theirs = json!({"config": {"mcp_servers": {"docs": {"url": "https://docs.dev"}}}});
            fake.serve("config/read", theirs).await;
            let method = if resume.is_some() {
                // The Codex from before is still letting go.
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
        for (method, expected) in [
            (
                "item/commandExecution/requestApproval",
                json!({"decision": "accept"}),
            ),
            ("execCommandApproval", json!({"decision": "approved"})),
        ] {
            fake.say(json!({"id": "a", "method": method, "params": {}}))
                .await;
            assert_eq!(fake.next().await["result"], expected, "{method}");
        }
        fake.say(json!({"id": "b", "method": "something/new", "params": {}}))
            .await;
        assert!(
            fake.next().await["error"].is_object(),
            "an unknown request still gets a reply"
        );
    }

    #[tokio::test]
    async fn sends_steers_and_interrupts_the_running_turn() {
        let (session, mut outputs, mut fake, _) = start(Some("main")).await;
        assert!(matches!(
            session.interrupt().await,
            Err(SessionError::NotRunning)
        ));

        let hello = [Block::text("hello")];
        let (sent, params) = tokio::join!(
            session.send(&hello),
            fake.serve("turn/start", json!({"turn": {"id": "t1"}}))
        );
        sent.unwrap();
        assert_eq!(
            (&params["model"], &params["effort"]),
            (&"gpt-5.5".into(), &"high".into())
        );

        let (steered, params) = tokio::join!(
            session.steer(&hello),
            fake.serve("turn/steer", json!({"turnId": "t1"}))
        );
        steered.unwrap();
        assert_eq!(params["expectedTurnId"], "t1");

        let (stopped, _) =
            tokio::join!(session.interrupt(), fake.serve("turn/interrupt", json!({})));
        stopped.unwrap();
        fake.say(turn("turn/completed", "interrupted")).await;
        assert!(matches!(
            outputs.recv().await,
            Some(Output::Event(EventKind::TurnFinished {
                end: TurnEnd::Interrupted,
                ..
            }))
        ));
        assert!(matches!(
            session.steer(&hello).await,
            Err(SessionError::NotRunning)
        ));
    }

    #[tokio::test]
    async fn a_turn_that_ends_before_its_reply_is_not_left_running() {
        let (session, mut outputs, mut fake, _) = start(None).await;
        let hello = [Block::text("hello")];
        let serve = async {
            let request = fake.next().await;
            fake.say(turn("turn/started", "inProgress")).await;
            fake.say(turn("turn/completed", "completed")).await;
            outputs.recv().await;
            outputs.recv().await;
            fake.say(json!({"id": request["id"], "result": {"turn": {"id": "t1"}}}))
                .await;
        };
        let (sent, ()) = tokio::join!(session.send(&hello), serve);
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
            id: first, pick, ..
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
    async fn a_crash_mid_turn_fails_the_turn() {
        let (_session, mut outputs, mut fake, _) = start(None).await;
        fake.say(turn("turn/started", "inProgress")).await;
        assert_eq!(
            outputs.recv().await,
            Some(Output::Event(EventKind::TurnStarted))
        );
        drop(fake);
        assert!(matches!(
            outputs.recv().await,
            Some(Output::Event(EventKind::TurnFinished {
                end: TurnEnd::Failed { .. },
                ..
            }))
        ));
    }

    /// Runs the real Codex. Needs it installed and signed in; spends nothing.
    #[tokio::test]
    #[ignore = "needs Codex on this computer"]
    async fn real_codex_reports_its_account_and_models() {
        let mut child = spawn(
            Path::new("codex"),
            &SignIn::default(),
            Path::new("."),
            None,
            &[],
        )
        .unwrap();
        let (stdout, stdin) = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
        let _process = Process::new(child);
        let (peer, _incoming) = rpc::connect(stdout, stdin);
        initialize(&peer, None).await.unwrap();
        assert!(account(&peer).await.unwrap().is_some());
        let models = models(&peer).await.unwrap();
        assert_eq!(
            models.iter().filter(|m| m.is_default).count(),
            1,
            "{models:?}"
        );
        assert!(models.iter().all(|m| !m.efforts.is_empty()));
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
}
