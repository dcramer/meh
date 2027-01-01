mod elicitation;
mod legacy_connectors;
mod skills;

use super::{
    Asks, Net, Remote, change, files_with, load, mehs, now_ms, remote_in, sets_key, setup_of, until,
};
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use meh_link::{
    api::{
        Index, News,
        connectors::{AddConnector, AddFrom, GetConnector, Next, TryConnector},
        mcp::AskConnector,
        settings::{Change, ChangeSettings, Named},
        sign_ins::SignInTo,
        todos::What,
    },
    client::{Client, Stream},
    pairing::DeviceKind,
    shared::{Connector, LegacyScope, McpServer, ProjectScope},
};
use meh_proto::{
    event::{Archived, EventKind},
    id::{ConnectorId, ProjectId, ThreadId},
};
use mehd::{
    local_device::LocalDevice,
    runner::{LocalServerSpec, ServerInventory},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

const PRETEND: &str = meh_daemon_common::mcp::TEST_MCP_SERVER_SCRIPT;
const KEY: &str = "ntn-secret-4f2a";

#[derive(Clone, Default)]
struct Service {
    port: u16,
    heard: Arc<Mutex<Vec<Value>>>,
    skill: Arc<Mutex<BTreeMap<String, String>>>,
    is_down: Arc<AtomicBool>,
    has_a_sign_in: Arc<AtomicBool>,
    lets_everybody_in: Arc<AtomicBool>,
    refuses: Arc<Mutex<Vec<String>>>,
    forms: elicitation::Forms,
}

impl Service {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let service = Self {
            port: listener.local_addr().unwrap().port(),
            ..Self::default()
        };
        let its = service.clone();
        let answers = async move |headers: HeaderMap, Json(asked): Json<Value>| match headers
            .get("authorization")
            .is_some_and(|it| it == KEY)
        {
            _ if its.is_down.load(Relaxed) => Err(StatusCode::SERVICE_UNAVAILABLE),
            _ if its.refuses(&asked) => Err(StatusCode::UNAUTHORIZED),
            _ if its.lets_everybody_in.load(Relaxed) => Ok(its.respond(headers, asked).await),
            true => Ok(its.respond(headers, asked).await),
            false => Err(StatusCode::UNAUTHORIZED),
        };
        let at = format!("http://0.0.0.0:{}", service.port);
        let has_a_sign_in = service.has_a_sign_in.clone();
        let (says_so, its_issuer) = (has_a_sign_in.clone(), at.clone());
        let resource = async move || match says_so.load(Relaxed) {
            true => Ok(Json(json!({"authorization_servers": [its_issuer]}))),
            false => Err(StatusCode::NOT_FOUND),
        };
        let issuer = async move || match has_a_sign_in.load(Relaxed) {
            true => Ok(Json(json!({
                "issuer": at, "authorization_endpoint": format!("{at}/authorize"),
                "token_endpoint": format!("{at}/token"),
                "registration_endpoint": format!("{at}/register"),
                "code_challenge_methods_supported": ["S256"],
            }))),
            false => Err(StatusCode::NOT_FOUND),
        };
        let router = Router::new()
            .route("/mcp", post(answers))
            .route("/.well-known/oauth-protected-resource/mcp", get(resource))
            .route("/.well-known/oauth-authorization-server", get(issuer));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        service
    }

    fn refuses(&self, asked: &Value) -> bool {
        let refused = self.refuses.lock().unwrap();
        refused.iter().any(|tool| asked["params"]["name"] == **tool)
    }

    async fn answers(&self, asked: Value) -> Value {
        self.heard.lock().unwrap().push(asked.clone());
        let draws = json!({"ui": {"resourceUri": "ui://chart"}});
        let tool = |name: &str| json!({"name": name, "inputSchema": {"type": "object"}});
        let mut chart = tool("chart");
        chart["_meta"] = draws;
        let address = |uri: &str| json!({"uri": uri, "name": "one"});
        if self.lacks_a_skill(&asked) {
            let error = json!({"code": -32602, "message": "no such skill"});
            return json!({"jsonrpc": "2.0", "id": asked["id"], "error": error});
        }
        if let Some(result) = self.has_skills(&asked) {
            return json!({"jsonrpc": "2.0", "id": asked["id"], "result": result});
        }
        let result = match asked["method"].as_str().unwrap() {
            "initialize" => json!({"protocolVersion": "2025-06-18",
                "capabilities": {"tools": {}, "resources": {}, "prompts": {}},
                "instructions": "Ask for a board.",
                "serverInfo": {"name": "tracker", "version": "1"}}),
            "tools/list" => json!({"tools": [tool("find"), chart, tool("slow")]}),
            "tools/call" if asked["params"]["name"] == "slow" => std::future::pending().await,
            "tools/call" => json!({"content": [{"type": "text", "text": "through the gateway"},
                {"type": "resource_link", "uri": "a://b", "name": "one"}]}),
            "resources/list" => json!({"resources": [address("a://b")]}),
            "resources/read" if asked["params"]["uri"] == "ui://chart" => {
                json!({"contents": [{"uri": "ui://chart",
                "mimeType": "text/html;profile=mcp-app", "text": "<p>A chart</p>"}]})
            }
            "resources/read" => {
                json!({"contents": [{"uri": asked["params"]["uri"], "text": "its"}]})
            }
            "prompts/list" => json!({"prompts": [{"name": "plan"}]}),
            "prompts/get" => json!({"messages": [{"role": "user",
                "content": {"type": "text", "text": asked["params"]["name"]}}]}),
            _ => json!({}),
        };
        json!({"jsonrpc": "2.0", "id": asked["id"], "result": result})
    }

    fn server(&self) -> McpServer {
        let secrets = [("Authorization".to_owned(), "KEY".to_owned())];
        McpServer::Http {
            url: format!("http://0.0.0.0:{}/mcp", self.port),
            secrets: secrets.into(),
            sign_in: false,
        }
    }

    fn slow(&self) -> Vec<Value> {
        let heard = self.heard.lock().unwrap();
        let slow = heard.iter().filter(|it| it["params"]["name"] == "slow");
        slow.map(|it| it["id"].clone()).collect()
    }

    fn given_up(&self) -> Vec<Value> {
        let heard = self.heard.lock().unwrap();
        let ids = heard.iter().map(|it| it["params"]["requestId"].clone());
        ids.filter(|id| !id.is_null()).collect()
    }

    fn times(&self, method: &str) -> usize {
        let heard = self.heard.lock().unwrap();
        heard.iter().filter(|it| it["method"] == method).count()
    }
}

fn typed(connector: ConnectorId, service: &Service) -> AddConnector {
    let words = format!("http://0.0.0.0:{}/mcp", service.port);
    AddConnector {
        connector,
        from: AddFrom::Typed { words },
        used_in: ProjectScope::default(),
        key: None,
        agreed: false,
    }
}

struct Bench {
    remote: Remote,
    service: Service,
    tracker: ConnectorId,
    notes: ConnectorId,
    news: Stream<News>,
    index: Index,
}

impl Bench {
    async fn new() -> Self {
        let remote = remote_in(Net::new().await).await;
        remote.net.works();
        let (news, index) = remote.ready().await;
        let service = Service::start().await;
        let [tracker, notes] = [1, 2].map(ConnectorId::made_at);
        let add = |id, name: &str, server| Asks::Connector {
            id,
            name: name.to_owned(),
            server,
        };
        let command = McpServer::Command {
            command: "sh".into(),
            args: ["-c", PRETEND, "sh", "old", "heard"]
                .map(str::to_owned)
                .into(),
            secrets: vec![],
        };
        let both = [
            add(tracker, "Tracker", service.server()),
            add(notes, "Notes", command),
        ];
        change(&remote.app, both).await;
        let bench = Self {
            remote,
            service,
            tracker,
            notes,
            news,
            index,
        };
        bench.sets_the_key_of(tracker).await;
        bench
    }

    async fn sets_the_key_of(&self, connector: ConnectorId) {
        sets_key(&self.remote.app, connector, "KEY", KEY).await;
    }

    async fn uses(&self, connector: ConnectorId, used_in: ProjectScope) {
        let whose = connector.into();
        let state = &self.remote.net.gateway.index().state;
        let from = state.used_in(whose).unwrap().clone();
        let change = Change::UseIn {
            whose,
            from,
            used_in,
        };
        self.sets([change]).await;
    }

    async fn sets(&self, changes: impl Into<Vec<Change>>) {
        let changes = changes.into();
        let asked = self.remote.app.ask(ChangeSettings { changes });
        asked.await.unwrap();
    }

    async fn adds_its_own(&self, name: &str) -> (ConnectorId, Service) {
        let (service, connector) = (Service::start().await, ConnectorId::made_at(9));
        let add = Asks::Connector {
            id: connector,
            name: "Its own".into(),
            server: service.server(),
        };
        change(&self.remote.app, [add]).await;
        let only_here = LegacyScope::Project(self.remote.project).into();
        self.uses(connector, only_here).await;
        let (of, name) = (Named::Connector(connector), name.to_owned());
        self.sets([Change::Name { of, name }]).await;
        (connector, service)
    }

    async fn thread_has(&self, thread: ThreadId, connector: ConnectorId, has_it: bool) {
        let local_device = &self.remote.local_device;
        let has = async || {
            let mut all = local_device.servers(thread).into_iter();
            all.any(|its| its.connector_id() == Some(connector))
        };
        meh_testing::until(has, |has| *has == has_it).await;
    }

    async fn ask(
        &self,
        thread: ThreadId,
        server: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        let local_device = &self.remote.local_device;
        Box::pin(asks(local_device, thread, server, method, params)).await
    }

    async fn calls(&self, thread: ThreadId, server: &str, tool: &str) -> Result<Value, String> {
        self.ask(thread, server, "tools/call", call(tool)).await
    }

    async fn tools(&self, thread: ThreadId, server: &str) -> Vec<String> {
        let listed = self.ask(thread, server, "tools/list", json!({})).await;
        let listed = listed.unwrap();
        let tools = listed["tools"].as_array().unwrap().iter();
        let names = tools.map(|tool| tool["name"].as_str().unwrap().to_owned());
        names.collect()
    }

    fn notes_in(&self, thread: ThreadId) -> Vec<String> {
        let events = self
            .remote
            .local_device
            .worker()
            .after(thread, 0, 100)
            .unwrap();
        let notes = events.into_iter().filter_map(|event| match event.kind {
            EventKind::Note { text, .. } => Some(text),
            _ => None,
        });
        notes.collect()
    }
}

pub(super) async fn asks(
    local_device: &LocalDevice,
    thread: ThreadId,
    server: &str,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    local_device.mcp_servers(thread);
    let asked =
        local_device
            .mcp_proxy()
            .handle_agent_request(local_device, thread, server, method, params);
    asked.await.map_err(|why| why.message)
}

pub(super) fn call(name: &str) -> Value {
    json!({"name": name, "arguments": {}})
}

fn text(answer: &Value) -> &str {
    answer["content"][0]["text"].as_str().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_has_each_service_and_each_command_as_a_server_of_its_own() {
    let bench = Bench::new().await;
    let thread = bench.remote.start("One").await;
    let local_device = &bench.remote.local_device;
    assert_eq!(
        local_device.mcp_servers(thread),
        [meh_link::servers::ARTIFACTS, "tracker", "notes"]
    );
    for (server, said, tools) in [
        (
            "tracker",
            "Ask for a board.",
            &["find", "chart", "slow"][..],
        ),
        ("notes", "Look first.", &["find", "ask", "slow", "grow"]),
    ] {
        let hello = bench.ask(thread, server, "initialize", json!({})).await;
        assert_eq!(hello.unwrap()["instructions"], said);
        assert_eq!(bench.tools(thread, server).await, tools);
    }
    let asks = async |method: &str, params| {
        let asked = bench.ask(thread, "tracker", method, params).await;
        asked.unwrap()
    };
    let lists = bench.service.times("tools/list");
    let found = asks("tools/call", call("find")).await;
    assert_eq!(text(&found), "through the gateway");
    assert_eq!(found["content"][1]["uri"], "a://b");
    assert_eq!(bench.service.times("tools/list"), lists, "its list is kept");
    let read = asks("resources/read", json!({"uri": "a://b"})).await;
    assert_eq!(read["contents"][0]["uri"], "a://b");
    let listed = asks("resources/list", json!({})).await;
    assert_eq!(listed["resources"][0]["uri"], "a://b");
    let prompts = asks("prompts/list", json!({})).await;
    assert_eq!(prompts["prompts"][0]["name"], "plan");
    let plan = asks("prompts/get", json!({"name": "plan"})).await;
    assert_eq!(plan["messages"][0]["content"]["text"], "plan");
    let here = bench.calls(thread, "notes", "find").await;
    assert_eq!(text(&here.unwrap()), "found, the old way");

    let connector = bench.tracker.into();
    let page = bench.remote.app.ask(GetConnector { connector }).await;
    let page = page.unwrap();
    assert_eq!(page.devices.len(), 0);
    assert_eq!(page.tools, ["find", "chart", "slow"]);
    let written = files_with(&bench.remote.net.dir.join("gpu-01"), KEY);
    assert!(written.is_empty(), "{written:?}");
    let setup = setup_of(local_device, thread, "Tracker").unwrap();
    assert!(setup.secrets.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_a_service_shows_goes_on_asking_that_service() {
    let bench = Bench::new().await;
    let thread = bench.remote.start("One").await;
    let shown = bench.calls(thread, "tracker", "chart").await;
    shown.unwrap();
    let local_device = &bench.remote.local_device;
    let events = local_device.worker().after(thread, 0, 100).unwrap();
    let mut shown = events.iter();
    let shown = shown.find(|event| matches!(event.kind, EventKind::Shown { .. }));
    let at = (shown.expect("it's shown").seq, 0);
    let asks = local_device.mcp_proxy().handle_app_request(
        local_device,
        thread,
        at,
        "tools/call",
        call("find"),
        None,
    );
    assert_eq!(text(&asks.await.unwrap()), "through the gateway");
    let gone = Asks::RemoveConnector(bench.tracker);
    change(&bench.remote.app, [gone]).await;
    let refused = async || {
        let asks = local_device.mcp_proxy().handle_app_request(
            local_device,
            thread,
            at,
            "tools/call",
            call("find"),
            None,
        );
        asks.await.is_err()
    };
    meh_testing::until(refused, |is_refused| *is_refused).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_keeps_the_connectors_it_began_with_and_one_thats_removed_fails() {
    let mut bench = Bench::new().await;
    let thread = bench.remote.start("One").await;
    let before = bench.tools(thread, "tracker").await;
    let gone = Asks::RemoveConnector(bench.tracker);
    let other = ConnectorId::made_at(9);
    let another = Asks::Connector {
        id: other,
        name: "Tracker".into(),
        server: bench.service.server(),
    };
    change(&bench.remote.app, [gone, another]).await;
    bench.sets_the_key_of(other).await;
    let id = bench.tracker;
    until(&mut bench.news, &mut bench.index, |index| {
        !index.state.connectors.contains_key(&id)
    })
    .await;
    let has = async || bench.remote.local_device.state().connectors;
    let is_there = |all: &BTreeMap<ConnectorId, Connector>| {
        let is_named = all.get(&other).is_some_and(|its| its.name == "Tracker");
        is_named && !all.contains_key(&id)
    };
    meh_testing::until(has, is_there).await;
    let called = bench.service.times("tools/call");
    for _ in 0..2 {
        let refused = bench.calls(thread, "tracker", "find").await;
        let refused = refused.unwrap_err();
        assert!(refused.contains("it was removed or changed"), "{refused}");
    }
    assert_eq!(bench.tools(thread, "tracker").await, before);

    bench.remote.local_device.mcp_proxy().on_agent_start(thread);
    let servers = bench.remote.local_device.mcp_servers(thread);
    assert!(servers.contains(&"tracker2".to_owned()), "{servers:?}");
    assert!(!servers.contains(&"tracker".to_owned()), "{servers:?}");
    let refused = bench.calls(thread, "tracker", "find").await.unwrap_err();
    assert!(refused.contains("it was removed or changed"), "{refused}");
    assert_eq!(bench.service.times("tools/call"), called);
    let own = bench.calls(thread, "tracker2", "find").await;
    assert_eq!(text(&own.unwrap()), "through the gateway");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_program_of_a_removed_connector_ends_in_threads_that_go_on() {
    let bench = Bench::new().await;
    let kept = ConnectorId::made_at(9);
    let args = |heard: &str| ["-c", PRETEND, "sh", "old", heard].map(str::to_owned);
    let server = McpServer::Command {
        command: "sh".into(),
        args: args("heard-by-kept").into(),
        secrets: vec![],
    };
    let add = Asks::Connector {
        id: kept,
        name: "Kept".into(),
        server,
    };
    change(&bench.remote.app, [add]).await;
    let used = bench.remote.start("Used").await;
    let attached = bench.remote.start("Attached").await;
    bench.thread_has(used, kept, true).await;
    for server in ["notes", "kept"] {
        bench.calls(used, server, "find").await.unwrap();
    }
    let local_device = &bench.remote.local_device;
    let folder = meh_testing::TestDir::new();
    let slot = |thread, id, name| format!("c:{thread}:{id}:{name}");
    for (id, name) in [(bench.notes, "Notes"), (kept, "Kept")] {
        let spec = LocalServerSpec {
            slot: slot(attached, id, name),
            thread: attached,
            config_hash: String::new(),
            name: name.to_owned(),
            command: "sh".to_owned(),
            args: args("heard").into(),
            folder: folder.to_path_buf(),
            environment: BTreeMap::new(),
            opens: None,
            secret_values: vec![],
            era: None,
            screen_by: None,
            screen_works_only: false,
        };
        let inventory = ServerInventory {
            slot: spec.slot.clone(),
            thread: Some(attached),
            config_hash: String::new(),
            era: String::new(),
            hello: Value::Null,
            tools_changed: false,
            is_closed: false,
            has_screen: false,
        };
        local_device
            .runtime()
            .start_local_server(spec)
            .await
            .unwrap();
        local_device.attach_servers(vec![inventory]);
    }
    let run = |id, name| {
        let runs = |thread| {
            let slot = slot(thread, id, name);
            !local_device.runtime().local_server_is_closed(&slot)
        };
        [used, attached].map(runs)
    };
    assert_eq!(run(bench.notes, "Notes"), [true, true]);
    change(&bench.remote.app, [Asks::RemoveConnector(bench.notes)]).await;
    let removed = async || run(bench.notes, "Notes");
    meh_testing::until(removed, |run| *run == [false, false]).await;
    assert_eq!(run(kept, "Kept"), [true, true]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connector_that_needs_a_sign_in_is_in_the_bell_and_its_agent_knows_but_the_thread_is_quiet()
 {
    let mut bench = Bench::new().await;
    let signs_in = Service::start().await;
    signs_in.has_a_sign_in.store(true, Relaxed);
    let bare = |service: &Service| McpServer::Http {
        url: format!("http://0.0.0.0:{}/mcp", service.port),
        secrets: BTreeMap::new(),
        sign_in: false,
    };
    let [mild, before, keyed, bare_one] = [9, 10, 11, 12].map(ConnectorId::made_at);
    let added = bench.remote.app.ask(typed(mild, &signs_in)).await.unwrap();
    assert_eq!(added.next, Next::SignIn, "you sign in as you add it");
    let of = Named::Connector(mild);
    let name = "mild".to_owned();
    bench.sets([Change::Name { of, name }]).await;

    let add = |id, name: &str, server| Asks::Connector {
        id,
        name: name.to_owned(),
        server,
    };
    let all = [
        add(before, "Older", bare(&signs_in)),
        add(keyed, "Keyed", bench.service.server()),
        add(bare_one, "Bare", bare(&bench.service)),
    ];
    change(&bench.remote.app, all).await;
    sets_key(&bench.remote.app, keyed, "KEY", "a wrong one").await;
    for connector in [before, keyed, bare_one] {
        let connector = connector.into();
        let _ = bench.remote.app.ask(TryConnector { connector }).await;
    }
    until(&mut bench.news, &mut bench.index, |index| {
        let listed = |id| is_in_the_bell(index, id);
        listed(mild) && listed(before) && !listed(keyed) && !listed(bare_one)
    })
    .await;

    let thread = bench.remote.start("One").await;
    for connector in [mild, before, keyed, bare_one] {
        bench.thread_has(thread, connector, true).await;
    }
    for (server, name) in [("older", "Older"), ("mild", "mild")] {
        let hello = bench.ask(thread, server, "initialize", json!({})).await;
        let why =
            format!("This server has no tools now: the person has to sign in to {name} in meh.");
        assert_eq!(hello.unwrap()["instructions"], why);
        let listed = bench.ask(thread, server, "tools/list", json!({})).await;
        let listed = &listed.unwrap()["tools"];
        assert_eq!(listed.as_array().unwrap().len(), 1, "{listed}");
        assert_eq!(listed[0]["name"], "instructions");
        let described = listed[0]["description"].as_str().unwrap();
        assert!(described.contains("has to sign in"), "{described}");
        let told = bench.calls(thread, server, "instructions").await;
        assert_eq!(text(&told.unwrap()), why);
    }
    for server in ["keyed", "bare"] {
        assert_eq!(bench.tools(thread, server).await, ["instructions"]);
    }
    let refused = |name: &str, what: &str| {
        format!("{name}: it says you aren't allowed in. {what} in Settings, under Connectors.")
    };
    let notes: BTreeSet<_> = bench.notes_in(thread).into_iter().collect();
    assert_eq!(
        notes,
        [
            refused("Bare", "Sign in or add a key"),
            refused("Keyed", "Set its secret")
        ]
        .into()
    );
}

fn is_in_the_bell(index: &Index, id: ConnectorId) -> bool {
    let what = What::SignIn(SignInTo::Connector {
        connector: id.into(),
    });
    index.todos.iter().any(|its| its.what == what)
}

async fn has_one_that_lets_everybody_in(bench: &Bench, id: ConnectorId) -> (ThreadId, Service) {
    let service = Service::start().await;
    service.has_a_sign_in.store(true, Relaxed);
    service.lets_everybody_in.store(true, Relaxed);
    let added = bench.remote.app.ask(typed(id, &service)).await.unwrap();
    assert_eq!(added.next, Next::Nothing, "it works without one");
    let of = Named::Connector(id);
    let name = "mild".to_owned();
    bench.sets([Change::Name { of, name }]).await;
    let thread = bench.remote.start("One").await;
    bench.thread_has(thread, id, true).await;
    bench.tools(thread, "mild").await;
    (thread, service)
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_starts_to_want_a_sign_in_while_its_used_is_in_the_bell() {
    let mut bench = Bench::new().await;
    let id = ConnectorId::made_at(9);
    let (thread, service) = has_one_that_lets_everybody_in(&bench, id).await;
    let finds = async || bench.calls(thread, "mild", "find").await;
    finds().await.unwrap();
    service.lets_everybody_in.store(false, Relaxed);
    finds().await.unwrap_err();
    until(&mut bench.news, &mut bench.index, |index| {
        is_in_the_bell(index, id)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_refuses_a_call_keeps_the_tools_that_work_without_a_sign_in() {
    let bench = Bench::new().await;
    let id = ConnectorId::made_at(9);
    let (thread, service) = has_one_that_lets_everybody_in(&bench, id).await;
    let calls = async |tool: &str| bench.calls(thread, "mild", tool).await;
    service.refuses.lock().unwrap().push("find".to_owned());
    let refused = calls("find").await.unwrap_err();
    let why = "it says you aren't allowed in. Sign in or add a key in Settings, under Connectors";
    assert_eq!(refused, why);
    let connector = id.into();
    let tried = bench.remote.app.ask(TryConnector { connector }).await;
    assert_eq!(tried.unwrap().trouble, []);
    calls("chart").await.unwrap();
    assert!(!is_in_the_bell(&bench.remote.net.gateway.index(), id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_only_has_what_its_project_has() {
    let bench = Bench::new().await;
    let thread = bench.remote.start("One").await;
    let work = LegacyScope::Group("Work".to_owned()).into();
    bench.uses(bench.tracker, work).await;
    let local_device = &bench.remote.local_device;
    let names = async || {
        let all = local_device.servers(thread).into_iter().map(|its| its.name);
        all.collect::<Vec<_>>()
    };
    meh_testing::until(names, |all| *all == ["Notes"]).await;
    let servers = local_device.mcp_servers(thread);
    assert!(!servers.contains(&"tracker".to_owned()), "{servers:?}");
    assert!(bench.notes_in(thread).is_empty());
    let refused = bench.calls(thread, "tracker", "find").await;
    assert_eq!(
        refused.unwrap_err(),
        "this project has no server called tracker"
    );
    assert_eq!(bench.service.times("tools/call"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_uses_its_own_instead_of_everyones_also_before_its_signed_in() {
    let bench = Bench::new().await;
    let (own, service) = bench.adds_its_own("tracker").await;
    let thread = bench.remote.start("One").await;
    bench.thread_has(thread, own, true).await;
    bench.thread_has(thread, bench.tracker, false).await;
    let keyless = bench.tools(thread, "tracker").await;
    assert_eq!(keyless, ["instructions"], "it says why it has no others");

    bench.sets_the_key_of(own).await;
    bench.remote.local_device.mcp_proxy().on_agent_start(thread);
    let found = bench.calls(thread, "tracker", "find").await;
    assert_eq!(text(&found.unwrap()), "through the gateway");
    assert_eq!(service.times("tools/call"), 1);
    assert_eq!(bench.service.times("tools/call"), 0, "it's another account");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_moves_to_every_project_and_back_stays_in_a_thread_that_has_it() {
    let bench = Bench::new().await;
    let (own, service) = bench.adds_its_own("Board").await;
    bench.sets_the_key_of(own).await;
    let other = ProjectId::made_at(9);
    let name = "other".to_owned();
    change(&bench.remote.app, [Asks::Project { id: other, name }]).await;
    let thread = bench.remote.start("One").await;
    bench.thread_has(thread, own, true).await;
    let before = bench.tools(thread, "board").await;
    assert!(before.contains(&"find".to_owned()), "{before:?}");
    let project = bench.remote.project;
    for others_have_it in [true, false] {
        let used_in = match others_have_it {
            true => LegacyScope::Every,
            false => LegacyScope::Project(project),
        };
        bench.uses(own, used_in.into()).await;
        let state = async || bench.remote.local_device.state();
        let is_told = |state: &meh_link::shared::State| {
            state.projects[&other].connectors.contains(&own) == others_have_it
        };
        meh_testing::until(state, is_told).await;
        let found = bench.calls(thread, "board", "find").await;
        assert_eq!(text(&found.unwrap()), "through the gateway");
        assert_eq!(bench.tools(thread, "board").await, before);
    }
    assert_eq!(service.times("tools/call"), 2);

    bench.uses(own, LegacyScope::Project(other).into()).await;
    bench.thread_has(thread, own, false).await;
    let refused = bench.calls(thread, "board", "find").await;
    let refused = refused.unwrap_err();
    assert!(refused.contains("it was removed or changed"), "{refused}");
    assert_eq!(service.times("tools/call"), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_call_ends_it_at_the_service() {
    let bench = Bench::new().await;
    let thread = bench.remote.start("One").await;
    bench.tools(thread, "tracker").await;
    let local_device = bench.remote.local_device.clone();
    let slow = tokio::spawn(async move {
        asks(&local_device, thread, "tracker", "tools/call", call("slow")).await
    });
    let times = |method: &'static str| {
        let service = bench.service.clone();
        async move || service.times(method)
    };
    meh_testing::until(times("tools/call"), |times| *times == 1).await;
    slow.abort();
    let given_up = times("notifications/cancelled");
    meh_testing::until(given_up, |times| *times == 1).await;
    assert_eq!(bench.service.given_up(), bench.service.slow());

    let shown = bench.calls(thread, "tracker", "chart").await;
    shown.unwrap();
    let local_device = bench.remote.local_device.clone();
    let events = local_device.worker().after(thread, 0, 100).unwrap();
    let mut shown = events.iter();
    let shown = shown.find(|event| matches!(event.kind, EventKind::Shown { .. }));
    let at = (shown.unwrap().seq, 0);
    let asks = local_device.clone();
    let slow = tokio::spawn(async move {
        let asks = asks.mcp_proxy().handle_app_request(
            &asks,
            thread,
            at,
            "tools/call",
            call("slow"),
            None,
        );
        asks.await
    });
    meh_testing::until(times("tools/call"), |times| *times == 3).await;
    local_device
        .archive(thread, Archived::ByHand)
        .await
        .unwrap();
    assert!(slow.await.unwrap().is_err());
    let given_up = times("notifications/cancelled");
    meh_testing::until(given_up, |times| *times == 2).await;
    assert_eq!(bench.service.given_up(), bench.service.slow());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_is_tried_by_the_gateway_and_a_command_on_each_device() {
    let mut bench = Bench::new().await;
    let connector = bench.tracker;
    let its = bench
        .remote
        .app
        .ask(TryConnector {
            connector: connector.into(),
        })
        .await;
    let its = its.unwrap();
    assert!(its.has_answered && its.trouble.is_empty() && !its.is_being_tried);
    let described = |index: &Index| index.connector_tools.contains_key(&connector);
    until(&mut bench.news, &mut bench.index, described).await;
    let notes = bench.notes;
    let its = TryConnector {
        connector: notes.into(),
    };
    let its = bench.remote.app.ask(its).await.unwrap();
    assert!(its.has_answered && its.trouble.is_empty(), "{its:?}");
    let worker = bench.remote.worker;
    let used = |index: &Index| index.workers[&worker].connectors.used.clone();
    let is_told = |index: &Index| used(index).contains_key(&notes);
    until(&mut bench.news, &mut bench.index, is_told).await;
    assert!(!used(&bench.index).contains_key(&connector));
}

#[tokio::test(flavor = "multi_thread")]
async fn orders_carry_no_keys_and_a_device_only_asks_for_its_own_threads() {
    let bench = Bench::new().await;
    let thread = bench.remote.start("One").await;
    let old = bench.remote.net.join("old-01", DeviceKind::Computer).await;
    let given = async |path: &str| {
        let mut orders = old.stream::<Value>(path).await.unwrap();
        let mut connectors = Value::Null;
        loop {
            let order = orders.next().await.unwrap();
            assert!(!order.to_string().contains(KEY), "{order}");
            match order["what"].as_str() {
                Some("state") => connectors = order["state"]["connectors"].clone(),
                Some("lend") => return connectors,
                _ => {}
            }
        }
    };
    let names = |connectors: Value| {
        let all = connectors.as_object().unwrap().values().cloned();
        all.map(|its| its["name"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let updated = "/link/orders?asks_for_tools=true";
    assert_eq!(names(given(updated).await), ["Tracker", "Notes"]);

    let its = bench.remote.local_device.servers(thread);
    let connector = its[0].leads();
    let path = AskConnector {
        thread,
        connector,
        elicitation: None,
        call_id: None,
    }
    .path();
    let asked = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let asked = serde_json::to_vec(&asked).unwrap();
    let answers = async |device: &Client| {
        let answered = device.message(&path, asked.clone()).await.unwrap();
        answered.text().await.unwrap()
    };
    let refused = answers(&old).await;
    assert!(refused.contains("\"error\""), "{refused}");
    let its_own = answers(&bench.remote.client).await;
    assert!(its_own.contains("\"find\""), "{its_own}");
}

#[tokio::test]
async fn servers_that_dont_answer_hold_up_an_agent_only_once() {
    let bench = Bench::new().await;
    let slow = ["one", "two", "three"].map(|name| (ConnectorId::made_at(9), name));
    let add = |(id, name): (ConnectorId, &str)| Asks::Connector {
        id,
        name: format!("Slow {name}"),
        server: McpServer::Command {
            command: "sleep".into(),
            args: vec!["600".into()],
            secrets: vec![],
        },
    };
    change(&bench.remote.app, slow.map(add)).await;
    let thread = bench.remote.start("One").await;
    for (id, _) in slow {
        bench.thread_has(thread, id, true).await;
    }
    let took = meh_testing::quickly(async {
        let began = tokio::time::Instant::now();
        for (_, name) in slow {
            let server = format!("slow_{name}");
            let hello = bench.ask(thread, &server, "initialize", json!({})).await;
            let said = hello.unwrap()["instructions"].to_string();
            assert!(said.contains("it took too long"), "{said}");
        }
        began.elapsed()
    });
    let took = took.await;
    assert!(took < std::time::Duration::from_secs(50), "{took:?}");
}
