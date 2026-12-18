use crate::{
    connectors::{Learned, Serving, Source},
    desk::Desk,
    processes::{self, Environment},
    rpc::{self, Incoming, Peer},
    search_path,
};
use meh_link::{api::ConnectorUse, shared::McpServer};
use meh_proto::{
    content::{Block, Data},
    event::EventKind,
    id::{DeviceId, ThreadId},
};
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::process::{Child, Command};

const PROTOCOL: &str = "2025-06-18";
const APPS: &str = "io.modelcontextprotocol/ui";
const PAGE: &str = "text/html;profile=mcp-app";
const STARTING: Duration = Duration::from_secs(120);
const LARGEST_PAGE: usize = 8 * 1024 * 1024;
const NOT_LET_IN: &str = "it says you aren't allowed in";

type Answer = Result<Value, Refusal>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cause {
    NotLetIn,
    NoProgram,
    #[default]
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub code: i64,
    pub message: String,
    pub cause: Cause,
}

impl Refusal {
    fn because(cause: Cause, message: String) -> Self {
        Self {
            cause,
            ..message.into()
        }
    }
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self {
            code: rpc::INTERNAL,
            message,
            cause: Cause::default(),
        }
    }
}

impl From<&str> for Refusal {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        refusal.message
    }
}

#[derive(Clone)]
pub struct Setup {
    pub serving: Serving,
    pub secrets: BTreeMap<String, String>,
    pub token: Option<String>,
    pub folder: PathBuf,
    pub port: Option<u16>,
}

impl Setup {
    fn slot(&self, thread: ThreadId) -> SlotKey {
        let its = (!self.serving.is_remote()).then_some(thread);
        (its, self.serving.source, self.serving.name.clone())
    }

    fn still_fits(&self, new: &Self) -> bool {
        let same_place =
            self.serving.is_remote() || (&self.folder, self.port) == (&new.folder, new.port);
        same_place && self.serving == new.serving && self.secrets == new.secrets
    }
}

type SlotKey = (Option<ThreadId>, Source, String);

type Shared = Arc<tokio::sync::Mutex<Option<(Setup, Arc<Server>)>>>;

#[derive(Default)]
pub struct Proxy {
    slots: Mutex<HashMap<SlotKey, Shared>>,
    said: Mutex<HashMap<(ThreadId, String), String>>,
    locked_out: Mutex<HashSet<(ThreadId, String)>>,
}

struct Server {
    serving: Serving,
    link: Link,
    hello: Value,
    tools: Mutex<Option<Vec<Value>>>,
    pages: tokio::sync::Mutex<HashMap<String, Page>>,
}

enum Link {
    Program { peer: Peer, _child: Child },
    Web(Web),
}

#[derive(Clone)]
struct Page {
    html: String,
    domains: Vec<String>,
}

pub fn plain_name(name: &str) -> String {
    let plain = |c: char| {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            c
        } else {
            '-'
        }
    };
    let name: String = name.chars().map(plain).collect();
    if name == "meh" {
        "meh-server".into()
    } else {
        name
    }
}

impl Proxy {
    async fn server(
        &self,
        desk: &Desk,
        thread: ThreadId,
        name: &str,
    ) -> Result<Arc<Server>, String> {
        let started = match desk.mcp_server(thread, name) {
            Ok(setup) => self.start(desk, thread, setup).await.map_err(String::from),
            Err(error) => Err(error),
        };
        let told = (thread, name.to_owned());
        match started {
            Ok(server) => {
                self.said.lock().unwrap().remove(&told);
                Ok(server)
            }
            Err(error) => {
                let error = format!("{name} didn't start: {error}");
                let before = self.said.lock().unwrap().insert(told, error.clone());
                if before.as_ref() != Some(&error) {
                    let text = format!("{error}.");
                    let _ = desk.worker().record(thread, EventKind::note(text)).await;
                }
                Err(error)
            }
        }
    }

    async fn start(
        &self,
        desk: &Desk,
        thread: ThreadId,
        setup: Setup,
    ) -> Result<Arc<Server>, Refusal> {
        let key = setup.slot(thread);
        let slot = self.slots.lock().unwrap().entry(key).or_default().clone();
        let mut slot = slot.lock().await;
        if let Some((was, server)) = slot.as_ref()
            && was.still_fits(&setup)
            && !server.link.is_closed()
        {
            server.link.use_token(setup.token);
            return Ok(server.clone());
        }
        *slot = None;
        let server = Server::start(thread, &setup).await.inspect_err(|error| {
            desk.connectors().failed(setup.serving.source, error);
            desk.tell_connectors();
        })?;
        let server = Arc::new(server);
        *slot = Some((setup, server.clone()));
        Ok(server)
    }

    fn running(&self, setup: &Setup, thread: ThreadId) -> Option<Arc<Server>> {
        let slot = self.slots.lock().unwrap().get(&setup.slot(thread))?.clone();
        let slot = slot.try_lock().ok()?;
        let (was, server) = slot.as_ref()?;
        (was.still_fits(setup) && !server.link.is_closed()).then(|| server.clone())
    }

    fn known(&self, desk: &Desk, thread: ThreadId, name: &str) -> Option<Learned> {
        let setup = desk.mcp_server(thread, name).ok()?;
        let learned = desk.connectors().learned(&setup.serving)?;
        let changed = self
            .running(&setup, thread)
            .is_some_and(|server| server.link.tools_changed());
        (!changed).then_some(learned)
    }

    async fn learned(&self, desk: &Desk, thread: ThreadId, name: &str) -> Result<Learned, String> {
        let known = self.known(desk, thread, name);
        if let Some(known) = known.as_ref().filter(|known| !known.is_old()) {
            return Ok(known.clone());
        }
        let looking = async {
            let server = self.server(desk, thread, name).await?;
            Ok::<_, String>(server.learn(desk).await?)
        };
        looking.await.or_else(|error| known.ok_or(error))
    }

    pub async fn look(&self, desk: &Desk, setup: &Setup) -> Result<ConnectorUse, String> {
        let source = setup.serving.source;
        let looking = async {
            let server = Server::start(crate::new_thread(), setup).await?;
            server.learn(desk).await
        };
        let learned = looking
            .await
            .inspect_err(|error| desk.connectors().failed(source, error))?;
        Ok(learned.into())
    }

    pub fn forget(&self, thread: ThreadId) {
        self.slots
            .lock()
            .unwrap()
            .retain(|(its, ..), _| *its != Some(thread));
        self.said
            .lock()
            .unwrap()
            .retain(|(its, _), _| *its != thread);
        self.locked_out
            .lock()
            .unwrap()
            .retain(|(its, _)| *its != thread);
    }

    async fn request(
        &self,
        desk: &Desk,
        thread: ThreadId,
        name: &str,
        method: &str,
        params: Value,
    ) -> Answer {
        let server = self.server(desk, thread, name).await?;
        let first = server.link.request(method, params.clone()).await;
        if first.is_ok() || !server.link.forgot_us() {
            return first;
        }
        self.server(desk, thread, name)
            .await?
            .link
            .request(method, params)
            .await
    }

    pub async fn agent(
        &self,
        desk: &Desk,
        thread: ThreadId,
        name: &str,
        method: &str,
        params: Value,
    ) -> Answer {
        match method {
            "initialize" => Ok(self.learned(desk, thread, name).await?.hello),
            "ping" => Ok(json!({})),
            "tools/list" => {
                let tools = self.learned(desk, thread, name).await?.tools;
                let tools: Vec<_> = tools
                    .into_iter()
                    .filter(|tool| is_for(tool, "model"))
                    .collect();
                Ok(json!({"tools": tools}))
            }
            "tools/call" => {
                let answer = self.call_tool(desk, thread, name, params).await;
                self.tell_if_locked_out(desk, thread, name, &answer).await;
                answer
            }
            _ => self.request(desk, thread, name, method, params).await,
        }
    }

    async fn tell_if_locked_out(&self, desk: &Desk, thread: ThreadId, name: &str, answer: &Answer) {
        let key = (thread, name.to_owned());
        let refused = answer.as_ref().err();
        let Some(refused) = refused.filter(|refusal| refusal.cause == Cause::NotLetIn) else {
            self.locked_out.lock().unwrap().remove(&key);
            return;
        };
        if self.locked_out.lock().unwrap().insert(key) {
            let text = format!("{name}: {}.", refused.message);
            let _ = desk.worker().record(thread, EventKind::note(text)).await;
        }
    }

    async fn call_tool(&self, desk: &Desk, thread: ThreadId, name: &str, params: Value) -> Answer {
        let server = self.server(desk, thread, name).await?;
        let tool = server.tool(desk, &params, "model").await;
        let tool = tool.map_err(|refusal| Refusal {
            code: rpc::INTERNAL,
            ..refusal
        })?;
        desk.connectors().count(server.serving.source);
        desk.tell_connectors();
        let mut result = self
            .request(desk, thread, name, "tools/call", params.clone())
            .await?;
        let page = page_of(&tool).filter(|_| result["isError"] != true);
        if let Some(uri) = page {
            match show(desk, thread, name, &server, uri, &params, &result).await {
                Ok(())
                    if result["content"]
                        .as_array()
                        .is_some_and(|all| !all.is_empty()) =>
                {
                    result
                        .as_object_mut()
                        .map(|all| (all.remove("structuredContent"), all.remove("_meta")));
                }
                Ok(()) => {}
                Err(error) => {
                    let text = format!("Couldn't show {name}'s app: {error}");
                    let _ = desk.worker().record(thread, EventKind::note(text)).await;
                }
            }
        }
        Ok(result)
    }

    pub async fn app(
        &self,
        desk: &Desk,
        thread: ThreadId,
        (seq, index): (u64, usize),
        method: &str,
        params: Value,
        device: Option<DeviceId>,
    ) -> Result<Value, String> {
        let worker = desk.worker();
        let say = |error: crate::worker::WorkerError| error.to_string();
        let event = worker
            .after(thread, seq.saturating_sub(1), 1)
            .map_err(say)?
            .pop();
        let block = event
            .filter(|event| event.seq == seq)
            .and_then(|event| match event.kind {
                EventKind::Shown { content, .. } => content.into_iter().nth(index),
                _ => None,
            });
        let Some(Block::App { server: name, .. }) = block else {
            return Err("there's no app there".to_owned());
        };
        if worker.summary(thread).map_err(say)?.archived.is_some() {
            return Err("this thread is archived. Restore it to use its apps".to_owned());
        }
        match method {
            "tools/call" => {
                let server = self.server(desk, thread, &name).await?;
                server.tool(desk, &params, "app").await?;
                Ok(self.request(desk, thread, &name, method, params).await?)
            }
            "resources/read" => Ok(self.request(desk, thread, &name, method, params).await?),
            "ui/message" => {
                let text = texts(&params["content"]);
                if text.is_empty() {
                    return Err("there's nothing in that message".to_owned());
                }
                worker
                    .send(thread, vec![Block::text(text)], device)
                    .await
                    .map_err(say)?;
                Ok(json!({}))
            }
            "ui/update-model-context" => {
                let mut text = texts(&params["content"]);
                if let Some(value) = params
                    .get("structuredContent")
                    .filter(|value| !value.is_null())
                {
                    text = format!("{text}\n{value}").trim().to_owned();
                }
                let text = format!("From {name}'s app, and not from the person:\n{text}");
                worker
                    .set_context(thread, format!("{name}/{seq}/{index}"), text)
                    .await
                    .map_err(say)?;
                Ok(json!({}))
            }
            _ => Err(format!("meh doesn't support {method}")),
        }
    }
}

async fn show(
    desk: &Desk,
    thread: ThreadId,
    name: &str,
    server: &Server,
    uri: &str,
    params: &Value,
    result: &Value,
) -> Result<(), String> {
    let Page { html, domains } = server.page(uri).await?;
    let (uri, input, result) = (uri.to_owned(), params["arguments"].clone(), result.clone());
    let app = Block::App {
        server: name.to_owned(),
        uri,
        html: Data::Text(html),
        domains,
        input,
        result,
    };
    let shown = EventKind::Shown {
        content: vec![app],
        by: name.to_owned(),
    };
    desk.worker()
        .record(thread, shown)
        .await
        .map_err(|error| error.to_string())
}

fn texts(content: &Value) -> String {
    let parts = content.as_array().into_iter().flatten();
    parts
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

fn is_for(tool: &Value, whom: &str) -> bool {
    match tool["_meta"]["ui"]["visibility"].as_array() {
        Some(all) => all.iter().any(|one| one == whom),
        None => true,
    }
}

fn page_of(tool: &Value) -> Option<&str> {
    let uri = tool["_meta"]["ui"]["resourceUri"]
        .as_str()
        .or(tool["_meta"]["ui/resourceUri"].as_str());
    uri.filter(|uri| uri.starts_with("ui://"))
}

fn read_page(reply: &Value) -> Result<Page, String> {
    let contents = reply["contents"].as_array().into_iter().flatten();
    let page = contents.into_iter().find(|item| {
        item["mimeType"]
            .as_str()
            .is_some_and(|mime| mime.starts_with("text/html"))
    });
    let page = page.ok_or("its page isn't HTML")?;
    let html = match (page["text"].as_str(), page["blob"].as_str()) {
        (Some(text), _) => text.to_owned(),
        (None, Some(blob)) => {
            use base64::{Engine, engine::general_purpose::STANDARD};
            let bytes = STANDARD.decode(blob).map_err(|_| "its page is damaged")?;
            String::from_utf8(bytes).map_err(|_| "its page isn't text")?
        }
        _ => return Err("its page is empty".to_owned()),
    };
    if html.len() > LARGEST_PAGE {
        return Err("its page is too large".to_owned());
    }
    let csp = &page["_meta"]["ui"]["csp"];
    let listed = [&csp["connectDomains"], &csp["resourceDomains"]]
        .into_iter()
        .filter_map(Value::as_array)
        .flatten();
    let mut domains: Vec<_> = listed
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    domains.sort();
    domains.dedup();
    Ok(Page { html, domains })
}

impl Server {
    async fn start(thread: ThreadId, setup: &Setup) -> Result<Self, Refusal> {
        let starting = async {
            let link = match &setup.serving.server {
                McpServer::Command { command, args, .. } => {
                    let path = search_path::to_start(thread).await;
                    let mut environment = processes::environment(thread, setup.port);
                    environment.extend(path);
                    environment.extend(setup.secrets.clone());
                    run(&setup.serving.name, command, args, setup, &environment)?
                }
                McpServer::Http { url, .. } => Link::Web(Web::new(url, setup)?),
            };
            Self::greet(setup.serving.clone(), link).await
        };
        tokio::time::timeout(STARTING, starting)
            .await
            .unwrap_or_else(|_| Err("it took too long".into()))
    }

    async fn greet(serving: Serving, link: Link) -> Result<Self, Refusal> {
        let hello = json!({
            "protocolVersion": PROTOCOL,
            "capabilities": {"extensions": {APPS: {"mimeTypes": [PAGE]}}},
            "clientInfo": {"name": "meh", "version": meh_link::release::VERSION},
        });
        let mut hello = link.request("initialize", hello).await?;
        if let Link::Web(web) = &link {
            *web.protocol.lock().unwrap() = hello["protocolVersion"].as_str().map(str::to_owned);
        }
        link.notify("notifications/initialized").await?;
        for part in ["tools", "resources", "prompts"] {
            if hello["capabilities"][part].is_object() {
                hello["capabilities"][part] = json!({});
            }
        }
        Ok(Self {
            serving,
            link,
            hello,
            tools: Mutex::default(),
            pages: Default::default(),
        })
    }

    async fn learn(&self, desk: &Desk) -> Result<Learned, Refusal> {
        let tools = self.tools(desk).await?;
        Ok(desk.connectors().learn(&self.serving, &self.hello, &tools))
    }

    async fn tools(&self, desk: &Desk) -> Result<Vec<Value>, Refusal> {
        let changed = self.link.saw_tools_change();
        let known = self.tools.lock().unwrap().clone().filter(|_| !changed);
        if let Some(tools) = known {
            return Ok(tools);
        }
        let (mut tools, mut cursor) = (vec![], Value::Null);
        for _ in 0..100 {
            let params = if cursor.is_null() {
                json!({})
            } else {
                json!({"cursor": cursor})
            };
            let mut reply = self.link.request("tools/list", params).await?;
            if let Value::Array(more) = reply["tools"].take() {
                tools.extend(more);
            }
            cursor = reply["nextCursor"].take();
            if !cursor.is_string() {
                break;
            }
        }
        *self.tools.lock().unwrap() = Some(tools.clone());
        desk.connectors().learn(&self.serving, &self.hello, &tools);
        desk.tell_connectors();
        Ok(tools)
    }

    async fn tool(&self, desk: &Desk, params: &Value, whom: &str) -> Result<Value, Refusal> {
        let tools = self.tools(desk).await?;
        let found = tools
            .into_iter()
            .find(|tool| tool["name"] == params["name"] && is_for(tool, whom));
        found.ok_or_else(|| {
            let name = params["name"].as_str().unwrap_or("that");
            format!("there's no tool called {name}").into()
        })
    }

    async fn page(&self, uri: &str) -> Result<Page, String> {
        let mut pages = self.pages.lock().await;
        if let Some(page) = pages.get(uri) {
            return Ok(page.clone());
        }
        let page = read_page(
            &self
                .link
                .request("resources/read", json!({"uri": uri}))
                .await?,
        )?;
        pages.insert(uri.to_owned(), page.clone());
        Ok(page)
    }
}

fn run(
    name: &str,
    command: &str,
    args: &[String],
    setup: &Setup,
    environment: &Environment,
) -> Result<Link, Refusal> {
    let mut child = Command::new(command)
        .args(args)
        .current_dir(&setup.folder)
        .envs(environment)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => Refusal::because(
                Cause::NoProgram,
                format!("{command} isn't installed on this device"),
            ),
            _ => error.to_string().into(),
        })?;
    let pipes = child.stdout.take().zip(child.stdin.take());
    let (stdout, stdin) = pipes.ok_or("it has no pipes")?;
    rpc::log_errors(name, &mut child);
    let (peer, mut incoming) = rpc::connect(stdout, stdin, None);
    let answering = peer.clone();
    let changed = peer.news();
    tokio::spawn(async move {
        while let Some(message) = incoming.recv().await {
            match message {
                Incoming::Request { id, method, .. } if method == "ping" => {
                    let _ = answering.respond(id, json!({}));
                }
                Incoming::Request { id, method, .. } => {
                    let _ = answering.refuse(id, &method);
                }
                Incoming::Notification { method, .. } => {
                    if method == "notifications/tools/list_changed" {
                        changed.store(true, Ordering::Relaxed);
                    }
                }
                Incoming::Reply { .. } => {}
            }
        }
    });
    Ok(Link::Program {
        peer,
        _child: child,
    })
}

impl Link {
    async fn request(&self, method: &str, params: Value) -> Answer {
        match self {
            Self::Program { peer, .. } => {
                peer.request(method, params)
                    .await
                    .map_err(|error| match error {
                        rpc::RpcError::Closed | rpc::RpcError::Unanswered => {
                            "it stopped. Its last words are in mehd's log".into()
                        }
                        rpc::RpcError::Refused(code, message) => Refusal {
                            code,
                            ..message.into()
                        },
                        error @ rpc::RpcError::Unlisted(_) => error.to_string().into(),
                    })
            }
            Self::Web(web) => web.request(method, params).await,
        }
    }

    async fn notify(&self, method: &str) -> Result<(), Refusal> {
        match self {
            Self::Program { peer, .. } => peer
                .notify(method, json!({}))
                .map_err(|error| error.to_string().into()),
            Self::Web(web) => web
                .post(json!({"jsonrpc": "2.0", "method": method}))
                .await
                .map(drop),
        }
    }

    fn is_closed(&self) -> bool {
        match self {
            Self::Program { peer, .. } => peer.is_closed(),
            Self::Web(web) => web.lost.load(Ordering::Relaxed),
        }
    }

    fn forgot_us(&self) -> bool {
        matches!(self, Self::Web(web) if web.lost.load(Ordering::Relaxed))
    }

    fn use_token(&self, token: Option<String>) {
        if let Self::Web(web) = self {
            *web.token.lock().unwrap() = token;
        }
    }

    fn saw_tools_change(&self) -> bool {
        match self {
            Self::Program { peer, .. } => peer.news().swap(false, Ordering::Relaxed),
            Self::Web(_) => false,
        }
    }

    fn tools_changed(&self) -> bool {
        match self {
            Self::Program { peer, .. } => peer.news().load(Ordering::Relaxed),
            Self::Web(_) => false,
        }
    }
}

struct Web {
    http: reqwest::Client,
    url: String,
    settings: &'static str,
    token: Mutex<Option<String>>,
    session: Mutex<Option<HeaderValue>>,
    protocol: Mutex<Option<String>>,
    next: AtomicU64,
    lost: AtomicBool,
}

pub fn same_place_only() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let same = attempt
            .previous()
            .first()
            .is_some_and(|from| from.origin() == attempt.url().origin());
        if same && attempt.previous().len() < 5 {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

impl Web {
    fn new(url: &str, setup: &Setup) -> Result<Self, String> {
        let mut headers = HeaderMap::new();
        for (name, value) in &setup.secrets {
            let name = HeaderName::try_from(name)
                .map_err(|_| format!("{name} can't be a header's name"))?;
            let mut value = HeaderValue::try_from(value)
                .map_err(|_| format!("the secret for {name} can't be sent"))?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        let http = meh_link::tls::internet()
            .default_headers(headers)
            .redirect(same_place_only())
            .build();
        Ok(Self {
            http: http.map_err(|error| error.to_string())?,
            url: url.to_owned(),
            settings: setup.serving.settings(),
            token: Mutex::new(setup.token.clone()),
            session: Mutex::default(),
            protocol: Mutex::default(),
            next: AtomicU64::new(1),
            lost: AtomicBool::new(false),
        })
    }

    async fn post(&self, message: Value) -> Result<reqwest::Response, Refusal> {
        let mut request = self
            .http
            .post(&self.url)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .body(message.to_string());
        if let Some(token) = self.token.lock().unwrap().as_ref() {
            request = request.bearer_auth(token);
        }
        if let Some(session) = self.session.lock().unwrap().clone() {
            request = request.header("Mcp-Session-Id", session);
        }
        if let Some(protocol) = self.protocol.lock().unwrap().clone() {
            request = request.header("MCP-Protocol-Version", protocol);
        }
        let response = request.send().await.map_err(|error| {
            let host = error
                .url()
                .and_then(|url| url.host_str())
                .unwrap_or(&self.url);
            if error.is_connect() {
                return format!("couldn't reach {host}");
            }
            let mut why: &dyn std::error::Error = &error;
            while let Some(deeper) = why.source() {
                why = deeper;
            }
            why.to_string()
        })?;
        match response.status().as_u16() {
            200..300 => Ok(response),
            401 | 403 => {
                let what = match self.token.lock().unwrap().is_some() {
                    true => "Sign in again",
                    false => "Set its secret",
                };
                let message = format!("{NOT_LET_IN}. {what} in {}", self.settings);
                Err(Refusal::because(Cause::NotLetIn, message))
            }
            404 if self.session.lock().unwrap().is_some() => {
                self.lost.store(true, Ordering::Relaxed);
                Err("it forgot this session. Try again".into())
            }
            status => Err(format!("it answered with an error, {status}").into()),
        }
    }

    async fn request(&self, method: &str, params: Value) -> Answer {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut response = self
            .post(rpc::call(
                json!({"jsonrpc": "2.0", "id": id, "method": method}),
                params,
            ))
            .await?;
        if let Some(session) = response.headers().get("Mcp-Session-Id") {
            *self.session.lock().unwrap() = Some(session.clone());
        }
        let streams = response
            .headers()
            .get(CONTENT_TYPE)
            .is_some_and(|kind| kind.as_bytes().starts_with(b"text/event-stream"));
        let lost = |error: reqwest::Error| format!("lost the connection: {error}");
        if !streams {
            let reply = response.bytes().await.map_err(lost)?;
            let reply = serde_json::from_slice(&reply)
                .map_err(|_| "it answered with something that isn't JSON")?;
            return answer(reply, id).unwrap_or_else(|| Err("it answered something else".into()));
        }
        let mut events = Events::default();
        while let Some(chunk) = response.chunk().await.map_err(lost)? {
            for data in events.read(&chunk) {
                if let Some(answer) = serde_json::from_str(&data)
                    .ok()
                    .and_then(|reply| answer(reply, id))
                {
                    return answer;
                }
            }
        }
        Err("it hung up before it answered".into())
    }
}

fn answer(mut reply: Value, id: u64) -> Option<Answer> {
    if reply["id"] != id {
        return None;
    }
    if let Some(error) = reply.get("error") {
        let why = error["message"]
            .as_str()
            .unwrap_or("it refused without saying why");
        let code = error["code"].as_i64().unwrap_or(rpc::INTERNAL);
        return Some(Err(Refusal { code, ..why.into() }));
    }
    Some(Ok(reply["result"].take()))
}

#[derive(Default)]
struct Events {
    rest: Vec<u8>,
    data: String,
}

impl Events {
    fn read(&mut self, chunk: &[u8]) -> Vec<String> {
        self.rest.extend_from_slice(chunk);
        let mut found = vec![];
        while let Some(end) = self.rest.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.rest.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                if !self.data.is_empty() {
                    found.push(std::mem::take(&mut self.data));
                }
            } else if let Some(data) = line.strip_prefix("data:") {
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(data.strip_prefix(' ').unwrap_or(data));
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_say_who_they_are_for() {
        let tool =
            |visibility: Value| json!({"name": "a", "_meta": {"ui": {"visibility": visibility}}});
        assert!(is_for(&json!({"name": "a"}), "model") && is_for(&json!({"name": "a"}), "app"));
        assert!(!is_for(&tool(json!(["app"])), "model") && is_for(&tool(json!(["app"])), "app"));
        assert!(
            is_for(&tool(json!(["model"])), "model") && !is_for(&tool(json!(["model"])), "app")
        );
    }

    #[test]
    fn a_page_comes_with_the_domains_it_needs() {
        let reply = json!({"contents": [{
            "uri": "ui://a", "mimeType": PAGE, "text": "<p>hi",
            "_meta": {"ui": {"csp": {"connectDomains": ["https://b.dev"], "resourceDomains": ["https://a.dev", "https://b.dev"]}}},
        }]});
        let page = read_page(&reply).unwrap();
        assert_eq!(
            (page.html.as_str(), page.domains),
            (
                "<p>hi",
                vec!["https://a.dev".into(), "https://b.dev".into()]
            )
        );
        assert!(
            read_page(&json!({"contents": [{"mimeType": "text/plain", "text": "x"}]})).is_err()
        );
        assert_eq!(
            page_of(&json!({"_meta": {"ui/resourceUri": "ui://old"}})),
            Some("ui://old")
        );
        assert_eq!(
            page_of(&json!({"_meta": {"ui": {"resourceUri": "https://a.dev"}}})),
            None
        );
    }

    #[test]
    fn a_refusal_keeps_its_code() {
        let refused = json!({"id": 1, "error": {"code": -32601, "message": "Method not found"}});
        let refusal = Refusal {
            code: -32601,
            ..Refusal::from("Method not found")
        };
        assert_eq!(answer(refused.clone(), 1), Some(Err(refusal)));
        assert_eq!(answer(refused, 2), None, "that was for another request");
        assert_eq!(
            answer(json!({"id": 1, "result": {"a": 1}}), 1),
            Some(Ok(json!({"a": 1})))
        );
    }

    #[test]
    fn events_can_be_cut_anywhere() {
        let text = b"event: message\r\ndata: {\"a\":\r\ndata: 1}\r\n\r\n: note\n\ndata: two\n\n";
        for size in 1..text.len() {
            let mut events = Events::default();
            let found: Vec<_> = text
                .chunks(size)
                .flat_map(|chunk| events.read(chunk))
                .collect();
            assert_eq!(found, ["{\"a\":\n1}", "two"], "{size}");
        }
    }

    #[test]
    fn names_are_ones_agents_take() {
        assert_eq!(plain_name("Acme bench.tools"), "Acme-bench-tools");
        assert_eq!(plain_name("meh"), "meh-server");
    }
}
