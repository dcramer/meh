use crate::{
    connectors::{Learned, Serving, Source},
    desk::Desk,
    desk::extensions::FOR,
    log_error,
    mcp::{self, Answer, Cause, Client, Hidden, Place, Refusal, Run, Words},
    processes, rpc,
    screens::{Listening, SCREEN},
    search_path,
    words::say,
};
use calls::{Calling, LOOK_IN_SETTINGS};
use checks::Checks;
use meh_link::{api::ConnectorUse, seen, shared::McpServer};
use meh_proto::{
    content::{Block, Data},
    event::EventKind,
    id::{DeviceId, ThreadId},
};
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
    task::{AbortHandle, JoinSet},
    time::timeout,
};
use tracing::Instrument;

mod agents_side;
mod as_objects;
mod calls;
mod checks;

pub use crate::mcp::same_place_only;

const LOOKING_AGAIN: Duration = Duration::from_secs(5);
const LARGEST_PAGE: usize = 8 * 1024 * 1024;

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
    looking: Mutex<Vec<(ThreadId, AbortHandle)>>,
    checks: Checks,
}

#[derive(PartialEq)]
struct Shown {
    hello: Value,
    tools: Vec<Value>,
}

struct Server {
    serving: Serving,
    client: Client,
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
        let looked = desk.look_at_what_is_tried(thread).await;
        log_error("couldn't look at what's being tried", looked);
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
                    let text = format!("{}.", seen::on_one_line(&error));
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
        let key = SlotKey::of(&setup.serving, thread);
        let slot = self.slots.lock().unwrap().entry(key).or_default().clone();
        let mut slot = slot.lock().await;
        let is_an_extension = matches!(setup.serving.source, Source::Extension { .. });
        if is_an_extension && !desk.serves(thread, &setup.serving) {
            return Err("it was turned off or replaced".into());
        }
        if let Some((was, server)) = slot.as_ref()
            && was.still_fits(&setup)
            && !server.client.is_closed()
        {
            server.client.use_token(setup.token);
            return Ok(server.clone());
        }
        if let Some((_, before)) = slot.take() {
            let is_unused = Arc::strong_count(&before) == 1;
            if is_unused || is_an_extension || before.client.is_closed() {
                before.client.end().await;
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
        (was.still_fits(setup) && !server.client.is_closed()).then(|| server.clone())
    }

    fn known(&self, desk: &Desk, thread: ThreadId, name: &str) -> Option<(Learned, bool)> {
        let setup = desk.mcp_server(thread, name).ok()?;
        let learned = desk.connectors().learned(&setup.serving)?;
        let changed = self
            .running(&setup, thread)
            .is_some_and(|server| server.client.tools_changed());
        let never_changes = matches!(setup.serving.source, Source::Extension { .. });
        let is_old = learned.is_old() || desk.connectors().has_to_describe(&setup.serving);
        let is_current = !changed && (never_changes || !is_old);
        Some((learned, is_current))
    }

    async fn look_up(desk: Desk, thread: ThreadId, name: String) -> Result<Learned, String> {
        let server = desk.proxy().server(&desk, thread, &name).await?;
        let learned = server.learn(&desk).await;
        desk.proxy().end_if_unused(thread, server).await;
        Ok(learned?)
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
            server.client.end().await;
        }
    }

    async fn learned(&self, desk: &Desk, thread: ThreadId, name: &str) -> Result<Learned, String> {
        let known = self.known(desk, thread, name);
        if let Some((learned, true)) = known {
            return Ok(learned);
        }
        let looking = Self::look_up(desk.clone(), thread, name.to_owned());
        let carries_on_without_us = tokio::spawn(looking.in_current_span());
        self.stop_looking(|_, looking| looking.is_finished());
        let handle = carries_on_without_us.abort_handle();
        self.looking.lock().unwrap().push((thread, handle));
        let Some((learned, _)) = known else {
            let looked = carries_on_without_us.await;
            return looked.map_err(|_| "it was stopped".to_owned())?;
        };
        let looked = timeout(LOOKING_AGAIN, carries_on_without_us).await;
        let looked = looked.ok().and_then(Result::ok).and_then(Result::ok);
        Ok(looked.unwrap_or(learned))
    }

    async fn shown(&self, desk: &Desk, thread: ThreadId, name: &str) -> Result<Arc<Shown>, String> {
        let key = (thread, name.to_owned());
        if let Some(shown) = self.shown.lock().unwrap().get(&key) {
            return Ok(shown.clone());
        }
        let Learned { hello, tools, .. } = self.learned(desk, thread, name).await?;
        let tools = tools.iter().map(as_objects::tool).collect();
        let new = Shown { hello, tools };
        let mut shown = self.shown.lock().unwrap();
        let same = shown.values().find(|other| ***other == new).cloned();
        let new = same.unwrap_or_else(|| Arc::new(new));
        Ok(shown.entry(key).or_insert(new).clone())
    }

    pub fn agent_starts(&self, thread: ThreadId) {
        self.shown
            .lock()
            .unwrap()
            .retain(|(its, _), _| *its != thread);
    }

    pub async fn look(&self, desk: &Desk, setup: &Setup) -> Result<ConnectorUse, String> {
        self.checks.check(desk, setup).await
    }

    fn stop_looking(&self, is_over: impl Fn(ThreadId, &AbortHandle) -> bool) {
        self.looking.lock().unwrap().retain(|(its, looking)| {
            let is_over = is_over(*its, looking);
            if is_over {
                looking.abort();
            }
            !is_over
        });
    }

    pub fn forget(&self, thread: ThreadId) {
        self.stop_looking(|its, _| its == thread);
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
                    server.client.end().await;
                }
            });
        }
    }

    pub async fn stop(&self) {
        self.stop_looking(|_, _| true);
        self.checks.stop().await;
        let slots: Vec<_> = std::mem::take(&mut *self.slots.lock().unwrap())
            .into_values()
            .collect();
        let mut ending = JoinSet::new();
        for slot in slots {
            if let Ok(mut slot) = slot.try_lock_owned()
                && let Some((_, server)) = slot.take()
            {
                ending.spawn(async move { server.client.end().await });
            }
        }
        ending.join_all().await;
    }

    async fn request(
        &self,
        desk: &Desk,
        thread: ThreadId,
        name: &str,
        method: &str,
        params: Value,
    ) -> Answer {
        let params = agents_side::without_its_protocol(params);
        let server = self.server(desk, thread, name).await?;
        server.was_used.store(true, Ordering::Relaxed);
        let first = server.client.request(method, params.clone()).await;
        if first.is_ok() || !server.client.should_greet_again() {
            return server.heard(desk, first);
        }
        let server = self.server(desk, thread, name).await?;
        let second = server.client.request(method, params).await;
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
        match method {
            "initialize" => {
                let shown = self.shown(desk, thread, name).await?;
                Ok(agents_side::greeting(&params, &shown.hello, name))
            }
            "ping" => Ok(json!({})),
            "tools/list" => {
                let shown = self.shown(desk, thread, name).await?;
                let tools = shown.tools.iter().filter(|tool| is_for(tool, "model"));
                let tools: Vec<_> = tools.collect();
                Ok(json!({"tools": tools}))
            }
            "tools/call" => {
                let answer = self.call_tool(desk, thread, name, params).await;
                self.tell_if_locked_out(desk, thread, name, &answer).await;
                answer
            }
            method if agents_side::is_passed_on(method) => {
                self.request(desk, thread, name, method, params).await
            }
            _ => Err(Refusal {
                code: rpc::NO_METHOD,
                ..Refusal::from(format!("meh doesn't support {method}"))
            }),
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

    async fn call_tool(&self, desk: &Desk, thread: ThreadId, name: &str, params: Value) -> Answer {
        let mut calling = Calling::begins(desk, thread, name, &params);
        let answer = self
            .calls_tool(desk, thread, name, params, calling.as_mut())
            .await;
        if let Some(calling) = calling {
            calling.ends(&answer);
        }
        answer
    }

    async fn calls_tool(
        &self,
        desk: &Desk,
        thread: ThreadId,
        name: &str,
        params: Value,
        calling: Option<&mut Calling<'_>>,
    ) -> Answer {
        let server = self.server(desk, thread, name).await?;
        if let Some(calling) = calling {
            calling.its_server_hides = Some(server.words.hidden().clone());
        }
        let tool = server.tool(desk, &params, "model").await;
        let tool = tool.map_err(|refusal| Refusal {
            code: rpc::INTERNAL,
            ..refusal
        })?;
        let result = self
            .request(desk, thread, name, "tools/call", params.clone())
            .await;
        let mut result = as_objects::result(result?, &tool);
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
                    let error = seen::on_one_line(&error);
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
        let Some(Block::App { server: name, .. }) = block else {
            return Err("there's no app there".to_owned());
        };
        if worker.summary(thread).map_err(say)?.archived.is_some() {
            return Err("this thread is archived. Restore it to use its apps".to_owned());
        }
        match method {
            "tools/call" => {
                let server = self.server(desk, thread, &name).await?;
                let tool = server.tool(desk, &params, "app").await?;
                let result = self.request(desk, thread, &name, method, params).await?;
                Ok(as_objects::result(result, &tool))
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
                let from = format!("{name}/{seq}/{index}");
                worker
                    .set_context(thread, from, name, text)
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
    let Page { html, domains } = server.page(desk, uri).await?;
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
    async fn start(
        desk: &Desk,
        thread: ThreadId,
        setup: &Setup,
        run: &Run,
    ) -> Result<Self, Refusal> {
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
        Ok(Self {
            serving: setup.serving.clone(),
            client,
            words: run.words.clone(),
            pages: Default::default(),
            was_used: AtomicBool::new(false),
            _screen: screen,
        })
    }

    fn heard(&self, desk: &Desk, answer: Answer) -> Answer {
        let it_works = match &answer {
            Ok(_) => true,
            Err(why) => match why.cause {
                Cause::Answered => true,
                Cause::NotLetIn | Cause::NoProgram | Cause::Down => {
                    return answer.map_err(|why| self.didnt_work(desk, why));
                }
                Cause::Ended | Cause::Other => false,
            },
        };
        if it_works && desk.connectors().worked(&self.serving) {
            desk.tell_connectors();
        }
        answer
    }

    fn didnt_work(&self, desk: &Desk, why: Refusal) -> Refusal {
        didnt_work(desk, &self.serving, why)
    }

    async fn learn(&self, desk: &Desk) -> Result<Learned, Refusal> {
        let listed = timeout(checks::LONGEST, self.client.list_tools()).await;
        let too_long = |_| Err(Refusal::took_too_long(self.words.so_far()));
        let listed = listed.unwrap_or_else(too_long);
        let listed = listed.map_err(|why| self.didnt_work(desk, why))?;
        let hello = self.client.hello();
        let learned = desk
            .connectors()
            .learn(&self.serving, hello, listed, self.words.hidden());
        desk.tell_connectors();
        Ok(learned)
    }

    async fn tool(&self, desk: &Desk, params: &Value, whom: &str) -> Result<Value, Refusal> {
        let named = |tools: Vec<Value>| {
            let mut tools = tools.into_iter();
            tools.find(|tool| tool["name"] == params["name"])
        };
        let known = self.client.known_tools().and_then(named);
        let found = match known {
            Some(tool) => Some(tool),
            None => named(self.learn(desk).await?.tools),
        };
        found.filter(|tool| is_for(tool, whom)).ok_or_else(|| {
            let name = params["name"].as_str().unwrap_or("that");
            format!("there's no tool called {name}").into()
        })
    }

    async fn page(&self, desk: &Desk, uri: &str) -> Result<Page, String> {
        let mut pages = self.pages.lock().await;
        if let Some(page) = pages.get(uri) {
            return Ok(page.clone());
        }
        let asked = json!({"uri": uri});
        let answer = self.client.request("resources/read", asked).await;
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
