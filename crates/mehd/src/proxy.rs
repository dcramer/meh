use crate::{
    connectors::{
        Learned, Serving, Source,
        calling::{Calling, LOOK_IN_SETTINGS},
    },
    desk::Desk,
    desk::extensions::FOR,
    log_error,
    mcp::{self, Answer, Cause, Client, Hidden, Listed, Place, Refusal, Run, Words},
    processes, rpc,
    screens::{Listening, SCREEN},
    search_path,
    words::say,
};
use checks::Checks;
use meh_link::{
    api::{ConnectorUse, calls::Call},
    seen,
    shared::McpServer,
};
use meh_proto::{
    content::{Block, Data},
    event::EventKind,
    id::{DeviceId, ThreadId},
};
use reach::Reach;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    task::{AbortHandle, JoinHandle, JoinSet},
    time::timeout,
};
use tracing::Instrument;

mod agents_side;
mod as_objects;
mod checks;
mod instructions;
mod names;
mod reach;
mod together;

pub use crate::mcp::same_place_only;
pub use together::CONNECTORS;

const LOOKING_AGAIN: Duration = Duration::from_secs(5);
const LARGEST_PAGE: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct At {
    pub name: String,
    pub leads: Option<String>,
}

impl At {
    pub fn called(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            leads: None,
        }
    }

    pub fn of(serving: &Serving) -> Self {
        let is_one_of_several = !matches!(serving.source, Source::Extension { .. });
        Self {
            name: serving.name.clone(),
            leads: is_one_of_several.then(|| serving.leads()),
        }
    }

    pub fn is(&self, serving: &Serving) -> bool {
        match &self.leads {
            Some(leads) => serving.leads() == *leads,
            None => serving.name == self.name,
        }
    }

    fn leads(&self) -> &str {
        self.leads.as_deref().unwrap_or(&self.name)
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
    async fn place(
        &self,
        desk: &Desk,
        thread: ThreadId,
        run: &Run,
    ) -> Result<(Place, Option<Listening>), String> {
        Ok(match &self.serving.server {
            McpServer::Command { command, args, .. } => {
                let path = search_path::to_start(thread).await;
                let mut environment = processes::environment(thread, self.port);
                environment.extend(path);
                environment.extend(self.secrets.clone());
                let mut start = mcp::Start {
                    name: self.serving.name.clone(),
                    command: command.clone(),
                    args: args.clone(),
                    folder: self.folder.clone(),
                    environment,
                    run: run.clone(),
                };
                let screen = match &self.serving.source {
                    Source::Extension { id, mark } => {
                        let ready = desk.get_ready(thread, id, mark).await?;
                        let screen = desk.screens().listen(thread, id).map_err(say)?;
                        ready.fill(&mut start);
                        let at = screen.at.display().to_string();
                        let its = [(SCREEN, at), (FOR, "run".to_owned())];
                        let its = its.map(|(name, value)| (name.to_owned(), value));
                        start.environment.extend(its);
                        Some(screen)
                    }
                    _ => None,
                };
                (Place::Program(start), screen)
            }
            McpServer::Http { url, .. } => {
                let address = mcp::Address {
                    url: url.clone(),
                    secrets: self.secrets.clone(),
                    token: self.token.clone(),
                    settings: self.serving.settings(),
                    room: None,
                };
                (Place::Web(address), None)
            }
        })
    }

    fn run(&self) -> Run {
        let hidden = Hidden::new(self.secrets.values(), self.token.as_ref());
        Run {
            words: Words::without(hidden),
            ..Run::default()
        }
    }

    fn still_fits(&self, new: &Self) -> bool {
        let same_place =
            self.serving.is_remote() || (&self.folder, self.port) == (&new.folder, new.port);
        same_place && self.serving == new.serving && self.secrets == new.secrets
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum SlotKey {
    ForAll(Source, String),
    ForOne(ThreadId, Source, String),
    Extension(ThreadId, Arc<str>),
}

impl SlotKey {
    fn of(serving: &Serving, thread: ThreadId) -> Self {
        let (source, name) = (serving.source.clone(), serving.name.clone());
        match source {
            Source::Extension { id, .. } => Self::Extension(thread, id),
            source if serving.is_remote() => Self::ForAll(source, name),
            source => Self::ForOne(thread, source, name),
        }
    }

    fn thread(&self) -> Option<ThreadId> {
        match self {
            Self::ForAll(..) => None,
            Self::ForOne(thread, ..) | Self::Extension(thread, _) => Some(*thread),
        }
    }
}

type Shared = Arc<tokio::sync::Mutex<Option<(Setup, Arc<Server>)>>>;

#[derive(Default)]
pub struct Proxy {
    slots: Mutex<HashMap<SlotKey, Shared>>,
    said: Mutex<HashMap<(ThreadId, String), String>>,
    locked_out: Mutex<HashSet<(ThreadId, String)>>,
    shown: Mutex<HashMap<(ThreadId, String), Arc<Shown>>>,
    together: Mutex<HashMap<ThreadId, together::Started>>,
    working: Mutex<Vec<(ThreadId, AbortHandle)>>,
    checks: Checks,
}

#[derive(PartialEq)]
struct Shown {
    hello: Value,
    tools: Vec<Value>,
}

struct Server {
    serving: Serving,
    reach: Reach,
    words: Words,
    pages: tokio::sync::Mutex<HashMap<String, Page>>,
    was_used: AtomicBool,
    _screen: Option<Listening>,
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
    match &*name {
        "meh" | CONNECTORS => format!("{name}-server"),
        _ => name,
    }
}

impl Proxy {
    async fn server(&self, desk: &Desk, thread: ThreadId, at: &At) -> Result<Arc<Server>, Refusal> {
        let looked = desk.look_at_what_is_tried(thread).await;
        log_error("couldn't look at what's being tried", looked);
        let started = match desk.mcp_server(thread, at) {
            Ok(setup) => self.start(desk, thread, setup).await,
            Err(error) => Err(error.into()),
        };
        match started {
            Ok(server) => {
                let told = (thread, at.name.clone());
                self.said.lock().unwrap().remove(&told);
                Ok(server)
            }
            Err(why) => Err(self.didnt_start(desk, thread, &at.name, &why).await),
        }
    }

    async fn didnt_start(
        &self,
        desk: &Desk,
        thread: ThreadId,
        name: &str,
        why: &Refusal,
    ) -> Refusal {
        let start = format!("{name} didn't start: ");
        let why = why.message.strip_prefix(&start).unwrap_or(&why.message);
        let error = format!("{start}{why}");
        let told = (thread, name.to_owned());
        let before = self.said.lock().unwrap().insert(told, error.clone());
        if before.as_ref() != Some(&error) {
            let text = format!("{}.", seen::on_one_line(&error));
            let _ = desk.worker().record(thread, EventKind::note(text)).await;
        }
        error.into()
    }

    async fn start(
        &self,
        desk: &Desk,
        thread: ThreadId,
        setup: Setup,
    ) -> Result<Arc<Server>, Refusal> {
        let key = SlotKey::of(&setup.serving, thread);
        let slot = self.slots.lock().unwrap().entry(key).or_default().clone();
        let mut slot = slot.lock().await;
        let is_an_extension = matches!(setup.serving.source, Source::Extension { .. });
        if is_an_extension && !desk.serves(thread, &setup.serving) {
            return Err("it was turned off or replaced".into());
        }
        if let Some((was, server)) = slot.as_ref()
            && was.still_fits(&setup)
            && !server.reach.is_closed()
        {
            server.reach.use_token(setup.token);
            return Ok(server.clone());
        }
        if let Some((_, before)) = slot.take() {
            let is_unused = Arc::strong_count(&before) == 1;
            if is_unused || is_an_extension || before.reach.is_closed() {
                before.reach.end().await;
            }
        }
        let run = setup.run();
        let server = Arc::new(Server::start(desk, thread, &setup, &run).await?);
        *slot = Some((setup, server.clone()));
        Ok(server)
    }

    fn running(&self, setup: &Setup, thread: ThreadId) -> Option<Arc<Server>> {
        let key = SlotKey::of(&setup.serving, thread);
        let slot = self.slots.lock().unwrap().get(&key)?.clone();
        let slot = slot.try_lock().ok()?;
        let (was, server) = slot.as_ref()?;
        (was.still_fits(setup) && !server.reach.is_closed()).then(|| server.clone())
    }

    fn known(&self, desk: &Desk, thread: ThreadId, at: &At) -> Option<(Learned, bool)> {
        let setup = desk.mcp_server(thread, at).ok()?;
        let learned = desk.connectors().learned(&setup.serving)?;
        let changed = self
            .running(&setup, thread)
            .is_some_and(|server| server.reach.tools_changed());
        let never_changes = matches!(setup.serving.source, Source::Extension { .. });
        let is_old = learned.is_old() || desk.connectors().has_to_describe(&setup.serving);
        let is_current = !changed && (never_changes || !is_old);
        Some((learned, is_current))
    }

    async fn look_up(desk: Desk, thread: ThreadId, at: At) -> Result<Learned, Refusal> {
        let server = desk.proxy().server(&desk, thread, &at).await?;
        let learned = server.learn(&desk, thread).await;
        desk.proxy().end_if_unused(thread, server).await;
        learned
    }

    async fn end_if_unused(&self, thread: ThreadId, server: Arc<Server>) {
        let key = SlotKey::of(&server.serving, thread);
        let SlotKey::Extension(..) = key else { return };
        let slot = self.slots.lock().unwrap().get(&key).cloned();
        let Some(slot) = slot else { return };
        let mut slot = slot.lock().await;
        let is_it = |(_, held): &(Setup, Arc<Server>)| Arc::ptr_eq(held, &server);
        let only_ours_and_its = Arc::strong_count(&server) == 2;
        let was_used = server.was_used.load(Ordering::Relaxed);
        if slot.as_ref().is_some_and(is_it) && only_ours_and_its && !was_used {
            *slot = None;
            server.reach.end().await;
        }
    }

    async fn learned(&self, desk: &Desk, thread: ThreadId, at: &At) -> Result<Learned, Refusal> {
        let known = self.known(desk, thread, at);
        if let Some((learned, true)) = known {
            return Ok(learned);
        }
        let looking = Self::look_up(desk.clone(), thread, at.clone());
        let carries_on_without_us = self.works(thread, looking);
        let Some((learned, _)) = known else {
            let looked = carries_on_without_us.await;
            return looked.map_err(|_| Refusal::from("it was stopped"))?;
        };
        let looked = timeout(LOOKING_AGAIN, carries_on_without_us).await;
        let looked = looked.ok().and_then(Result::ok).and_then(Result::ok);
        Ok(looked.unwrap_or(learned))
    }

    async fn shown(&self, desk: &Desk, thread: ThreadId, at: &At) -> Result<Arc<Shown>, Refusal> {
        let key = (thread, at.name.clone());
        if let Some(shown) = self.shown.lock().unwrap().get(&key) {
            return Ok(shown.clone());
        }
        let Learned { hello, tools, .. } = self.learned(desk, thread, at).await?;
        let tools = tools.iter().map(as_objects::tool).collect();
        let new = Shown { hello, tools };
        let mut shown = self.shown.lock().unwrap();
        let same = shown.values().find(|other| ***other == new).cloned();
        let new = same.unwrap_or_else(|| Arc::new(new));
        Ok(shown.entry(key).or_insert(new).clone())
    }

    pub fn agent_starts(&self, thread: ThreadId) {
        self.together.lock().unwrap().remove(&thread);
        self.shown
            .lock()
            .unwrap()
            .retain(|(its, _), _| *its != thread);
    }

    pub async fn look(&self, desk: &Desk, setup: &Setup) -> Result<ConnectorUse, String> {
        self.checks.check(desk, setup).await
    }

    fn works<T: Send + 'static>(
        &self,
        thread: ThreadId,
        work: impl Future<Output = T> + Send + 'static,
    ) -> JoinHandle<T> {
        let working = tokio::spawn(work.in_current_span());
        self.stop_working(|_, working| working.is_finished());
        let handle = working.abort_handle();
        self.working.lock().unwrap().push((thread, handle));
        working
    }

    fn stop_working(&self, is_over: impl Fn(ThreadId, &AbortHandle) -> bool) {
        self.working.lock().unwrap().retain(|(its, looking)| {
            let is_over = is_over(*its, looking);
            if is_over {
                looking.abort();
            }
            !is_over
        });
    }

    pub fn forget(&self, thread: ThreadId) {
        self.stop_working(|its, _| its == thread);
        self.agent_starts(thread);
        self.slots
            .lock()
            .unwrap()
            .retain(|key, _| key.thread() != Some(thread));
        self.said
            .lock()
            .unwrap()
            .retain(|(its, _), _| *its != thread);
        self.locked_out
            .lock()
            .unwrap()
            .retain(|(its, _)| *its != thread);
    }

    pub fn end_replaced_extensions(&self, desk: &Desk) {
        let slots = self.slots.lock().unwrap();
        let its_own = slots.iter().filter_map(|(key, slot)| match key {
            SlotKey::Extension(thread, _) => Some((*thread, slot.clone())),
            _ => None,
        });
        for (thread, slot) in its_own {
            let desk = desk.clone();
            tokio::spawn(async move {
                let mut slot = slot.lock().await;
                let still_serves =
                    |(setup, _): &mut (Setup, _)| desk.serves(thread, &setup.serving);
                if let Some((_, server)) = slot.take_if(|held| !still_serves(held)) {
                    server.reach.end().await;
                }
            });
        }
    }

    pub async fn stop(&self) {
        self.stop_working(|_, _| true);
        self.checks.stop().await;
        let slots: Vec<_> = std::mem::take(&mut *self.slots.lock().unwrap())
            .into_values()
            .collect();
        let mut ending = JoinSet::new();
        for slot in slots {
            if let Ok(mut slot) = slot.try_lock_owned()
                && let Some((_, server)) = slot.take()
            {
                ending.spawn(async move { server.reach.end().await });
            }
        }
        ending.join_all().await;
    }

    async fn request(
        &self,
        desk: &Desk,
        thread: ThreadId,
        at: &At,
        method: &str,
        params: Value,
    ) -> Answer {
        let params = agents_side::without_its_protocol(params);
        let server = self.server(desk, thread, at).await?;
        server.was_used.store(true, Ordering::Relaxed);
        let asked = server
            .reach
            .request(desk, thread, at, method, params.clone());
        let first = asked.await;
        if !first.as_ref().is_err_and(|why| why.wants_a_new_greeting) {
            return server.heard(desk, first);
        }
        let server = self.server(desk, thread, at).await?;
        let second = server.reach.request(desk, thread, at, method, params).await;
        server.heard(desk, second)
    }

    pub async fn agent(
        &self,
        desk: &Desk,
        thread: ThreadId,
        name: &str,
        method: &str,
        params: Value,
    ) -> Answer {
        mcp::check(&params)?;
        if name == CONNECTORS {
            return self.connectors(desk, thread, method, params).await;
        }
        let at = &At::called(name);
        let serving = desk.serves_as(thread, at);
        if serving.is_some_and(|its| At::of(&its).leads.is_some()) {
            return Err(format!("{name} is one of the {CONNECTORS}").into());
        }
        match method {
            "initialize" => {
                let shown = self.shown(desk, thread, at).await?;
                Ok(agents_side::greeting(&params, &shown.hello, name))
            }
            "ping" => Ok(json!({})),
            "tools/list" => {
                let shown = self.shown(desk, thread, at).await?;
                let tools = shown.tools.iter().filter(|tool| is_for(tool, "model"));
                let tools: Vec<_> = tools.collect();
                Ok(json!({"tools": tools}))
            }
            "tools/call" => self.call_tool(desk, thread, at, params, None).await,
            method if mcp::is_passed_on(method) => {
                self.request(desk, thread, at, method, params).await
            }
            _ => Err(unsupported(method)),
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
            let text = format!("{name}: {}.", seen::on_one_line(&refused.message));
            let _ = desk.worker().record(thread, EventKind::note(text)).await;
        }
    }

    async fn call_tool(
        &self,
        desk: &Desk,
        thread: ThreadId,
        at: &At,
        params: Value,
        tool: Option<&Value>,
    ) -> Answer {
        let serving = desk.serves_as(thread, at);
        let serving = serving.filter(|its| !its.is_a_service());
        let connector = serving.and_then(|its| Some((its.connector_id()?, its)));
        let mut calling = connector.map(|(id, serving)| {
            let keeps = move |call: &Call| {
                desk.connectors().called(id, call);
                desk.tell_connectors();
            };
            Calling::begins(thread, &params, desk.hidden_for(&serving), keeps)
        });
        let hides = calling.as_mut().map(|its| &mut its.hidden);
        let answer = self
            .calls_tool(desk, thread, at, params, (tool, hides))
            .await;
        if let Some(calling) = calling {
            calling.ends(&answer);
        }
        self.tell_if_locked_out(desk, thread, &at.name, &answer)
            .await;
        answer
    }

    async fn calls_tool(
        &self,
        desk: &Desk,
        thread: ThreadId,
        at: &At,
        params: Value,
        (tool, hides): (Option<&Value>, Option<&mut Hidden>),
    ) -> Answer {
        let server = self.server(desk, thread, at).await?;
        if let Some(hides) = hides {
            *hides = server.words.hidden().clone();
        }
        let tool = match tool {
            Some(tool) => tool.clone(),
            None => server.tool(desk, thread, &params, "model").await?,
        };
        let result = self
            .request(desk, thread, at, "tools/call", params.clone())
            .await;
        let mut result = as_objects::result(result?, &tool);
        let page = page_of(&tool).filter(|_| result["isError"] != true);
        if let Some(uri) = page {
            match show(desk, thread, at, &server, uri, &params, &result).await {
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
                    let error = seen::on_one_line(&error);
                    let text = format!("Couldn't show {}'s app: {error}", at.name);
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
        at: (u64, usize),
        method: &str,
        params: Value,
        device: Option<DeviceId>,
    ) -> Result<Value, String> {
        let (desk, method) = (desk.clone(), method.to_owned());
        let asks = async move {
            let proxy = desk.proxy();
            proxy
                .app_asks(&desk, thread, at, &method, params, device)
                .await
        };
        let asked = self.works(thread, asks).await;
        asked.unwrap_or_else(|_| Err("it was stopped".to_owned()))
    }

    async fn app_asks(
        &self,
        desk: &Desk,
        thread: ThreadId,
        (seq, index): (u64, usize),
        method: &str,
        params: Value,
        device: Option<DeviceId>,
    ) -> Result<Value, String> {
        mcp::check(&params)?;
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
        let Some(Block::App {
            server: name,
            leads,
            ..
        }) = block
        else {
            return Err("there's no app there".to_owned());
        };
        let at = At { name, leads };
        let at = &match desk.serves_as(thread, &at) {
            Some(serving) => At::of(&serving),
            None => at,
        };
        if worker.summary(thread).map_err(say)?.archived.is_some() {
            return Err("this thread is archived. Restore it to use its apps".to_owned());
        }
        match method {
            "tools/call" => {
                let server = self.server(desk, thread, at).await?;
                let tool = server.tool(desk, thread, &params, "app").await?;
                let result = self.request(desk, thread, at, method, params).await;
                let result = result.map_err(Refusal::for_whoever_called)?;
                Ok(as_objects::result(result, &tool))
            }
            "resources/read" => Ok(self.request(desk, thread, at, method, params).await?),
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
                let from = format!("{}/{seq}/{index}", at.name);
                worker
                    .set_context(thread, from, at.name.clone(), text)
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
    at: &At,
    server: &Server,
    uri: &str,
    params: &Value,
    result: &Value,
) -> Result<(), String> {
    let Page { html, domains } = server.page(desk, thread, at, uri).await?;
    let (uri, input, result) = (uri.to_owned(), params["arguments"].clone(), result.clone());
    let app = Block::App {
        server: at.name.clone(),
        leads: at.leads.clone(),
        uri,
        html: Data::Text(html),
        domains,
        input,
        result,
    };
    let shown = EventKind::Shown {
        content: vec![app],
        by: at.name.clone(),
    };
    desk.worker()
        .record(thread, shown)
        .await
        .map_err(|error| error.to_string())
}

fn unsupported(method: &str) -> Refusal {
    Refusal {
        code: rpc::NO_METHOD,
        ..format!("meh doesn't support {method}").into()
    }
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
    async fn start(
        desk: &Desk,
        thread: ThreadId,
        setup: &Setup,
        run: &Run,
    ) -> Result<Self, Refusal> {
        if setup.serving.is_a_service() {
            return Ok(Self::at(setup, Reach::Gateways, run, None));
        }
        let known = desk.connectors().era(&setup.serving);
        let started = async {
            let hidden = run.words.hidden();
            let place = setup.place(desk, thread, run).await;
            let (place, screen) = place.map_err(|why| hidden.out_of(&why))?;
            let client = Client::connect(&place, hidden.clone(), known).await?;
            Ok((client, screen))
        };
        let started = started.await;
        let (client, screen) = started.map_err(|why| didnt_work(desk, &setup.serving, why))?;
        desk.connectors().speaks(&setup.serving, client.era());
        Ok(Self::at(setup, Reach::Ours(Box::new(client)), run, screen))
    }

    fn at(setup: &Setup, reach: Reach, run: &Run, screen: Option<Listening>) -> Self {
        Self {
            serving: setup.serving.clone(),
            reach,
            words: run.words.clone(),
            pages: Default::default(),
            was_used: AtomicBool::new(false),
            _screen: screen,
        }
    }

    fn heard(&self, desk: &Desk, answer: Answer) -> Answer {
        if self.serving.is_a_service() {
            return answer;
        }
        let works = match &answer {
            Ok(_) => Some(true),
            Err(why) => why.cause.says_it_works(),
        };
        match works {
            Some(true) if desk.connectors().worked(&self.serving) => desk.tell_connectors(),
            Some(false) => return answer.map_err(|why| self.didnt_work(desk, why)),
            _ => {}
        }
        answer
    }

    fn didnt_work(&self, desk: &Desk, why: Refusal) -> Refusal {
        didnt_work(desk, &self.serving, why)
    }

    async fn learn(&self, desk: &Desk, thread: ThreadId) -> Result<Learned, Refusal> {
        let client = match &self.reach {
            Reach::Ours(client) => client,
            Reach::Gateways => {
                let (hello, tools) = reach::learn(desk, thread, &At::of(&self.serving)).await?;
                let fresh_for_ms = None;
                let listed = Listed {
                    tools,
                    fresh_for_ms,
                };
                return Ok(Learned::new(&self.serving, &hello, listed));
            }
        };
        let listed = timeout(checks::LONGEST, client.list_tools()).await;
        let too_long = |_| Err(Refusal::took_too_long(self.words.so_far()));
        let listed = listed.unwrap_or_else(too_long);
        let listed = listed.map_err(|why| self.didnt_work(desk, why))?;
        let hello = client.hello();
        let learned = desk
            .connectors()
            .learn(&self.serving, hello, listed, self.words.hidden());
        desk.tell_connectors();
        Ok(learned)
    }

    async fn tool(
        &self,
        desk: &Desk,
        thread: ThreadId,
        params: &Value,
        whom: &str,
    ) -> Result<Value, Refusal> {
        let named = |tools: Vec<Value>| {
            let mut tools = tools.into_iter();
            tools.find(|tool| tool["name"] == params["name"])
        };
        let known = self.reach.known_tools().and_then(named);
        let found = match known {
            Some(tool) => Some(tool),
            None => named(self.learn(desk, thread).await?.tools),
        };
        found.filter(|tool| is_for(tool, whom)).ok_or_else(|| {
            let name = params["name"].as_str().unwrap_or("that");
            format!("there's no tool called {name}").into()
        })
    }

    async fn page(
        &self,
        desk: &Desk,
        thread: ThreadId,
        at: &At,
        uri: &str,
    ) -> Result<Page, String> {
        let mut pages = self.pages.lock().await;
        if let Some(page) = pages.get(uri) {
            return Ok(page.clone());
        }
        let asked = json!({"uri": uri});
        let asked = self
            .reach
            .request(desk, thread, at, "resources/read", asked);
        let answer = asked.await;
        let page = read_page(&self.heard(desk, answer)?)?;
        pages.insert(uri.to_owned(), page.clone());
        Ok(page)
    }
}

fn didnt_work(desk: &Desk, serving: &Serving, why: Refusal) -> Refusal {
    if why.cause == Cause::Ended {
        return why;
    }
    if desk.connectors().failed(serving, &why) {
        desk.tell_connectors();
    }
    if why.printed.is_empty() {
        return why;
    }
    let look_there = match serving.source {
        Source::Connector(_) => LOOK_IN_SETTINGS,
        _ => ". What it printed is in mehd's log",
    };
    Refusal {
        message: format!("{}{look_there}", why.message),
        ..why
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::PAGE;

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
    fn names_are_ones_agents_take() {
        assert_eq!(plain_name("Acme bench.tools"), "Acme-bench-tools");
        assert_eq!(plain_name("meh"), "meh-server");
    }
}
