//! Stands between a thread's agent and the project's MCP servers (GW29).
//!
//! The servers run next to the agent, and mehd is what they talk to. That's how a tool
//! can come with an app: mehd says it can show them (IA1), keeps the tools only an app
//! may use away from the agent (IA2), puts the app's page in the conversation (IA3), and
//! answers what the app asks for (IA4).

use crate::{
    desk::Desk,
    processes::{self, Environment},
    rpc::{self, Incoming, Peer},
};
use meh_link::shared::McpServer;
use meh_proto::{
    content::{Block, Data, INLINE_LIMIT},
    event::EventKind,
    id::{DeviceId, ThreadId},
};
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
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
/// `npx` may have to download it first.
const STARTING: Duration = Duration::from_secs(120);
const LARGEST_PAGE: usize = 8 * 1024 * 1024;

type Answer = Result<Value, Refusal>;

/// A server's no, with its code. Agents act on those: "no such method" means try the
/// older way, and anything else can leave one waiting for minutes.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub code: i64,
    pub message: String,
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self {
            code: rpc::INTERNAL,
            message,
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

/// What's needed to start one server for one thread.
#[derive(Clone, PartialEq)]
pub struct Setup {
    pub server: McpServer,
    pub secrets: BTreeMap<String, String>,
    pub folder: PathBuf,
    pub port: Option<u16>,
}

/// One server in one thread.
#[derive(Default)]
struct Slot {
    running: Option<(Setup, Arc<Server>)>,
    /// Why it didn't start, if you've been told. Agents try several times.
    said: Option<String>,
}

/// One server for one thread. Locked for as long as it's starting.
type Shared = Arc<tokio::sync::Mutex<Slot>>;

#[derive(Default)]
pub struct Proxy {
    slots: Mutex<HashMap<(ThreadId, String), Shared>>,
}

struct Server {
    link: Link,
    /// What it said about itself.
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

/// Agents put a server's name in front of its tools' names, which only take these.
pub fn plain_name(name: &str) -> String {
    let plain = |c: char| {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            c
        } else {
            '-'
        }
    };
    let name: String = name.chars().map(plain).collect();
    // meh's own tools are there under this name.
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
        let setup = desk.mcp_server(thread, name)?;
        let slot = self
            .slots
            .lock()
            .unwrap()
            .entry((thread, name.to_owned()))
            .or_default()
            .clone();
        let mut slot = slot.lock().await;
        if let Some((was, server)) = slot.running.as_ref()
            && *was == setup
            && !server.link.is_closed()
        {
            return Ok(server.clone());
        }
        // The old one goes first, or both could want the same port.
        slot.running = None;
        match Server::start(thread, name, &setup).await {
            Ok(server) => {
                let server = Arc::new(server);
                *slot = Slot {
                    running: Some((setup, server.clone())),
                    said: None,
                };
                Ok(server)
            }
            Err(error) => {
                let error = format!("{name} didn't start: {error}");
                if slot.said.as_ref() != Some(&error) {
                    let text = format!("{error}.");
                    let _ = desk.worker().record(thread, EventKind::Note { text }).await;
                    slot.said = Some(error.clone());
                }
                Err(error)
            }
        }
    }

    /// Ask one something. One that forgot who we are, because it was restarted, didn't
    /// do what we asked, so it's safe to ask again.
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

    /// Anything the agent asks a server.
    pub async fn agent(
        &self,
        desk: &Desk,
        thread: ThreadId,
        name: &str,
        method: &str,
        params: Value,
    ) -> Answer {
        let server = self.server(desk, thread, name).await?;
        match method {
            "initialize" => Ok(server.hello.clone()),
            "ping" => Ok(json!({})),
            "tools/list" => {
                let tools = server.tools().await?;
                let tools: Vec<_> = tools
                    .into_iter()
                    .filter(|tool| is_for(tool, "model"))
                    .collect();
                Ok(json!({"tools": tools}))
            }
            "tools/call" => {
                let tool = server.tool(&params, "model").await?;
                let mut result = self
                    .request(desk, thread, name, method, params.clone())
                    .await?;
                let page = page_of(&tool).filter(|_| result["isError"] != true);
                if let Some(uri) = page {
                    match show(desk, thread, name, &server, uri, &params, &result).await {
                        // What was only for the app is no use to the agent.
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
                            let _ = desk.worker().record(thread, EventKind::Note { text }).await;
                        }
                    }
                }
                Ok(result)
            }
            _ => self.request(desk, thread, name, method, params).await,
        }
    }

    /// Anything an app in the conversation asks. Which server it belongs to comes from
    /// the log, and never from the app.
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
                server.tool(&params, "app").await?;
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

/// Put a tool's app in the conversation, with what it needs to draw.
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
    let html = if html.len() > INLINE_LIMIT {
        let id = desk
            .worker()
            .put_blob(thread, "text/html", html.as_bytes())
            .map_err(|e| e.to_string())?;
        Data::Blob {
            id,
            bytes: html.len() as u64,
        }
    } else {
        Data::Text(html)
    };
    let (uri, input, result) = (uri.to_owned(), params["arguments"].clone(), result.clone());
    let app = Block::App {
        server: name.to_owned(),
        uri,
        html,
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

/// Whether a tool is for the agent ("model") or for apps ("app"). Both, unless it says.
fn is_for(tool: &Value, whom: &str) -> bool {
    match tool["_meta"]["ui"]["visibility"].as_array() {
        Some(all) => all.iter().any(|one| one == whom),
        None => true,
    }
}

fn page_of(tool: &Value) -> Option<&str> {
    // The second is how it was written before the specification settled.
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
    async fn start(thread: ThreadId, name: &str, setup: &Setup) -> Result<Self, String> {
        let starting = async {
            match &setup.server {
                McpServer::Command { command, args, .. } => {
                    let mut environment = processes::environment(thread, setup.port);
                    environment.extend(setup.secrets.clone());
                    Self::greet(run(name, command, args, setup, &environment)?).await
                }
                McpServer::Http { url, .. } => {
                    Self::greet(Link::Web(Web::new(url, &setup.secrets)?)).await
                }
            }
        };
        tokio::time::timeout(STARTING, starting)
            .await
            .unwrap_or_else(|_| Err("it took too long".to_owned()))
    }

    async fn greet(link: Link) -> Result<Self, String> {
        let hello = json!({
            "protocolVersion": PROTOCOL,
            "capabilities": {"extensions": {APPS: {"mimeTypes": [PAGE]}}},
            "clientInfo": {"name": "meh", "version": env!("CARGO_PKG_VERSION")},
        });
        let mut hello = link.request("initialize", hello).await?;
        if let Link::Web(web) = &link {
            *web.protocol.lock().unwrap() = hello["protocolVersion"].as_str().map(str::to_owned);
        }
        link.notify("notifications/initialized").await?;
        // The agent only ever asks. It would wait for news that can't reach it.
        for part in ["tools", "resources", "prompts"] {
            if hello["capabilities"][part].is_object() {
                hello["capabilities"][part] = json!({});
            }
        }
        Ok(Self {
            link,
            hello,
            tools: Mutex::default(),
            pages: Default::default(),
        })
    }

    async fn tools(&self) -> Result<Vec<Value>, String> {
        if let Some(tools) = self
            .tools
            .lock()
            .unwrap()
            .clone()
            .filter(|_| !self.link.tools_changed())
        {
            return Ok(tools);
        }
        let (mut tools, mut cursor) = (vec![], Value::Null);
        // A server that never stops saying there's more shouldn't hang the agent.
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
        Ok(tools)
    }

    async fn tool(&self, params: &Value, whom: &str) -> Result<Value, String> {
        let tools = self.tools().await?;
        let found = tools
            .into_iter()
            .find(|tool| tool["name"] == params["name"] && is_for(tool, whom));
        found.ok_or_else(|| {
            format!(
                "there's no tool called {}",
                params["name"].as_str().unwrap_or("that")
            )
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
) -> Result<Link, String> {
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
            std::io::ErrorKind::NotFound => format!("{command} isn't installed on this computer"),
            _ => error.to_string(),
        })?;
    let pipes = child.stdout.take().zip(child.stdin.take());
    let (stdout, stdin) = pipes.ok_or("it has no pipes")?;
    rpc::log_errors(name, &mut child);
    let (peer, mut incoming) = rpc::connect(stdout, stdin);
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
                        rpc::RpcError::Closed => {
                            "it stopped. Its last words are in mehd's log".into()
                        }
                        rpc::RpcError::Refused(code, message) => Refusal { code, message },
                    })
            }
            Self::Web(web) => web.request(method, params).await,
        }
    }

    async fn notify(&self, method: &str) -> Result<(), String> {
        match self {
            Self::Program { peer, .. } => peer
                .notify(method, json!({}))
                .map_err(|error| error.to_string()),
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

    fn tools_changed(&self) -> bool {
        match self {
            Self::Program { peer, .. } => peer.news().swap(false, Ordering::Relaxed),
            Self::Web(_) => false,
        }
    }
}

/// A server somewhere else, over MCP's streamable HTTP.
struct Web {
    http: reqwest::Client,
    url: String,
    session: Mutex<Option<HeaderValue>>,
    protocol: Mutex<Option<String>>,
    next: AtomicU64,
    /// It forgot this session, so the next request needs a new one.
    lost: AtomicBool,
}

impl Web {
    fn new(url: &str, secrets: &BTreeMap<String, String>) -> Result<Self, String> {
        let mut headers = HeaderMap::new();
        for (name, value) in secrets {
            let name = HeaderName::try_from(name)
                .map_err(|_| format!("{name} can't be a header's name"))?;
            let mut value = HeaderValue::try_from(value)
                .map_err(|_| format!("the secret for {name} can't be sent"))?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        // Following one elsewhere would hand the secrets to whoever is there.
        let stay = reqwest::redirect::Policy::custom(|attempt| {
            let same = attempt
                .previous()
                .first()
                .is_some_and(|from| from.origin() == attempt.url().origin());
            if same && attempt.previous().len() < 5 {
                attempt.follow()
            } else {
                attempt.stop()
            }
        });
        let http = meh_link::tls::internet()
            .default_headers(headers)
            .redirect(stay)
            .build();
        Ok(Self {
            http: http.map_err(|error| error.to_string())?,
            url: url.to_owned(),
            session: Mutex::default(),
            protocol: Mutex::default(),
            next: AtomicU64::new(1),
            lost: AtomicBool::new(false),
        })
    }

    async fn post(&self, message: Value) -> Result<reqwest::Response, String> {
        let mut request = self
            .http
            .post(&self.url)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .body(message.to_string());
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
            // The first ones only say that something went wrong.
            let mut why: &dyn std::error::Error = &error;
            while let Some(deeper) = why.source() {
                why = deeper;
            }
            why.to_string()
        })?;
        match response.status().as_u16() {
            200..300 => Ok(response),
            401 | 403 => Err(
                "it says you aren't allowed in. Set its secret in the project's settings"
                    .to_owned(),
            ),
            404 if self.session.lock().unwrap().is_some() => {
                self.lost.store(true, Ordering::Relaxed);
                Err("it forgot this session. Try again".to_owned())
            }
            status => Err(format!("it answered with an error, {status}")),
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
        return Some(Err(Refusal {
            code,
            message: why.to_owned(),
        }));
    }
    Some(Ok(reply["result"].take()))
}

/// Server-sent events, as they come in.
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
            message: "Method not found".to_owned(),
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
