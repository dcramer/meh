use crate::asks::{Asks, change, sets_key};
use crate::place::{Place, until_heard};
use axum::{Json, Router, routing::post};
use meh_link::{
    api::{
        Index,
        calls::{Call, ConnectorCalls, GetConnectorCalls, MOST},
        threads::{CallInlineApp, DeleteThread},
    },
    client::Client,
    shared::McpServer,
};
use meh_proto::{
    event::{Event, EventKind},
    id::{ConnectorId, ThreadId},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{Arc, Mutex},
};

const NAMED: [&str; 4] = ["notes_find", "notes_ask", "notes_slow", "notes_grow"];
const PRETEND: &str = include_str!("../data/mcp.sh");
const NEW: &str = "2026-07-28";
const NO_SUCH_METHOD: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

struct Agent {
    bridge: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    speaks: Option<&'static str>,
}

impl Agent {
    fn start(place: &Place) -> Self {
        let own = place.key_of_the_last_thread();
        let own: Vec<_> = own.iter().map(|(name, its)| (*name, &**its)).collect();
        let mut bridge = place
            .command("mehd mcp connectors", &own)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: bridge.stdin.take().unwrap(),
            output: BufReader::new(bridge.stdout.take().unwrap()),
            bridge,
            speaks: None,
        }
    }

    fn say(&mut self, message: &Value) {
        writeln!(self.input, "{message}").unwrap();
    }

    fn send(&mut self, id: &str, method: &str, mut params: Value) {
        if self.speaks == Some(NEW) {
            params["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!(NEW);
            params["_meta"]["io.modelcontextprotocol/clientCapabilities"] =
                json!({"elicitation": {"form": {}}});
        }
        self.say(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
    }

    fn hear(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.send(method, method, params);
        self.hear()
    }

    fn probe_then_greet(&mut self) -> Value {
        self.speaks = Some(NEW);
        let probed = self.ask("server/discover", json!({}));
        if probed["result"]["supportedVersions"].is_array() {
            return probed;
        }
        self.speaks = None;
        let hello = json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {}});
        let greeted = self.ask("initialize", hello);
        self.say(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        greeted
    }

    fn tools(&mut self) -> Vec<String> {
        self.probe_then_greet();
        let listed = self.ask("tools/list", json!({}));
        let tools = listed["result"]["tools"].as_array().unwrap().iter();
        let names = tools.map(|tool| tool["name"].as_str().unwrap().to_owned());
        names.collect()
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.bridge.kill();
        let _ = self.bridge.wait();
    }
}

struct Page {
    client: Client,
    thread: ThreadId,
    seq: u64,
    shows: Value,
}

impl Page {
    async fn ask(&self, method: &str, params: Value) -> Result<Value, String> {
        let call = CallInlineApp {
            thread: self.thread,
            seq: self.seq,
            index: 0,
            method: method.into(),
            params,
        };
        let answer = self.client.ask(call).await;
        answer.map_err(|error| error.to_string())
    }
}

impl Place {
    async fn with_a_thread_and(speaks: &str) -> Self {
        Self::with_a_thread_and_server(|place| {
            let program = place.folder.join("bin/pretend");
            std::fs::write(&program, PRETEND).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            McpServer::Command {
                command: program.display().to_string(),
                args: vec![speaks.into(), place.what_it_heard().display().to_string()],
                secrets: vec![],
            }
        })
        .await
    }

    async fn with_a_thread_and_server(server: impl FnOnce(&Self) -> McpServer) -> Self {
        let place = Self::with_a_gateway().await.with_a_project().await;
        let connector = Asks::Connector {
            id: ConnectorId::made_at(1),
            name: "Notes".into(),
            server: server(&place),
        };
        change(place.person(), [connector]).await;
        place.start_and_be_heard("Race").await;
        place
    }

    async fn start_and_be_heard(&self, title: &str) {
        let prompt = format!("Do {title}");
        self.start_a_thread(&prompt, title).await;
        until_heard(self, &prompt, 1).await;
    }

    async fn a_page_that_was_shown(&self) -> Page {
        let (&thread, _) = self.index().await.threads.iter().next().unwrap();
        let log = self.events(thread).await;
        let shown = log.into_iter().find_map(|event| match event.kind {
            EventKind::Shown { content, .. } => Some((event.seq, content)),
            _ => None,
        });
        let (seq, content) = shown.expect("an app is shown");
        Page {
            client: self.person().clone(),
            thread,
            seq,
            shows: serde_json::to_value(&content[0]).unwrap(),
        }
    }

    fn what_it_heard(&self) -> PathBuf {
        self.folder.join("heard-by-notes")
    }

    async fn notes(&self) -> ConnectorId {
        *self.index().await.state.connectors.keys().next().unwrap()
    }

    async fn calls(&self) -> ConnectorCalls {
        let (connector, most) = (self.notes().await, MOST);
        let asked = GetConnectorCalls {
            connector: connector.into(),
            most,
        };
        self.person().ask(asked).await.unwrap()
    }

    async fn until_called(&self, times: usize) -> Vec<Call> {
        let all = meh_testing::until(async || self.calls().await, |all| all.calls.len() == times);
        all.await.calls.into_iter().map(|its| its.call).collect()
    }

    fn heard_by_the_server(&self) -> Vec<Value> {
        let heard = std::fs::read_to_string(self.what_it_heard()).unwrap_or_default();
        let heard = heard.lines().map(serde_json::from_str);
        heard.collect::<Result<_, _>>().unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_an_agent_speaks_is_between_it_and_meh() {
    for (speaks, greeted_with, way) in [
        (
            "old",
            &["server/discover", "initialize", "notifications/initialized"][..],
            "found, the old way",
        ),
        (
            "both",
            &["server/discover", "subscriptions/listen"],
            "found, the new way",
        ),
        (
            "new",
            &["server/discover", "subscriptions/listen"],
            "found, the new way",
        ),
    ] {
        let place = Place::with_a_thread_and(speaks).await;
        let mut agent = Agent::start(&place);
        let greeted = agent.probe_then_greet();
        assert_eq!(agent.speaks, None, "it uses the handshake: {greeted}");
        let hello = &greeted["result"];
        assert_eq!(hello["protocolVersion"], "2025-11-25");
        assert_eq!(
            hello["capabilities"],
            json!({"tools": {}, "resources": {}, "completions": {}, "experimental": {"a/b": {}}})
        );
        let instructions =
            "notes_: each tool's name starts with its connector's.\n\n# Notes\nLook first.";
        assert_eq!(hello["instructions"], instructions);
        assert_eq!(hello["serverInfo"]["name"], "connectors");

        let call = json!({"name": "notes_find", "arguments": {}, "_meta": {
            "io.modelcontextprotocol/clientInfo": {"name": "agent"}, "progressToken": 7,
        }});
        let found = agent.ask("tools/call", call);
        let text = &found["result"]["content"][0]["text"];
        assert_eq!(text, way, "{found}");
        let read = agent.ask("resources/read", json!({"uri": "notes+a://b"}));
        let read = &read["result"]["contents"][0];
        assert_eq!(*read, json!({"uri": "notes+a://b", "text": "read"}));
        for own in ["subscriptions/listen", "logging/setLevel", "tasks/list"] {
            let refused = agent.ask(own, json!({}));
            assert_eq!(refused["error"]["code"], NO_SUCH_METHOD, "{refused}");
        }

        let heard = place.heard_by_the_server();
        let methods = heard.iter().map(|it| it["method"].as_str().unwrap());
        let expected = [
            greeted_with,
            &["tools/list", "tools/call", "resources/read"],
        ]
        .concat();
        assert_eq!(methods.collect::<Vec<_>>(), expected, "{speaks}");
        let call = heard
            .iter()
            .find(|it| it["method"] == "tools/call")
            .unwrap();
        let meta = &call["params"]["_meta"];
        assert_eq!(meta["progressToken"], 7);
        let who = meta.get("io.modelcontextprotocol/clientInfo");
        let who = who.map(|who| who["name"].as_str().unwrap());
        assert_eq!(who, (speaks != "old").then_some("meh"), "{speaks}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_threads_tools_stay_the_same_until_its_agent_starts_again() {
    for speaks in ["old", "new"] {
        let place = Place::with_a_thread_and(speaks).await;
        let mut agent = Agent::start(&place);
        let before = agent.tools();
        assert_eq!(before, NAMED, "{speaks}");
        let call = |name: &str| json!({"name": format!("notes_{name}"), "arguments": {}});
        let grown = agent.ask("tools/call", call("grow"));
        assert_eq!(grown["result"]["content"][0]["text"], "grown", "{grown}");
        assert_eq!(agent.tools(), before, "{speaks}");
        let mut again = Agent::start(&place);
        assert_eq!(again.tools(), before, "{speaks}: another connection");
        let found = agent.ask("tools/call", call("grown"));
        assert!(
            found["result"].is_object(),
            "it's there all the same: {found}"
        );

        place.start_and_be_heard("Other").await;
        let mut other = Agent::start(&place);
        let after = other.tools();
        assert_eq!(after.last().unwrap(), "notes_grown", "{speaks}: {after:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_gets_what_only_newer_versions_allow_in_a_form_it_knows() {
    let place = Place::with_a_thread_and("odd").await;
    let mut agent = Agent::start(&place);
    let greeted = agent.probe_then_greet();
    let who = &greeted["result"]["serverInfo"];
    assert_eq!(who["name"], "connectors", "{greeted}");
    assert!(who["version"].is_string(), "{greeted}");
    let listed = agent.ask("tools/list", json!({}));
    let schema = json!({
        "type": "object",
        "properties": {"result": {
            "type": "array",
            "items": {"$ref": "#/properties/result/$defs/one"},
            "$defs": {"one": {"type": "integer"}},
        }},
        "required": ["result"],
    });
    assert_eq!(listed["result"]["tools"][0]["outputSchema"], schema);
    let call = json!({"name": "list", "arguments": {}});
    let its = json!({"name": "notes_list", "arguments": {}});
    let found = agent.ask("tools/call", its);
    let wrapped = json!({"result": [1, 2]});
    assert_eq!(found["result"]["structuredContent"], wrapped, "{found}");

    for (params, what) in [
        (json!([]), "params"),
        (json!({"name": "list", "_meta": "text"}), "_meta"),
    ] {
        let refused = agent.ask("tools/call", params);
        let expected =
            json!({"code": INVALID_PARAMS, "message": format!("{what} has to be an object")});
        assert_eq!(refused["error"], expected, "{refused}");
    }
    agent.say(&json!([{"jsonrpc": "2.0", "id": 1, "method": "ping"}]));
    let pong = agent.ask("ping", json!({}));
    assert!(pong["result"].is_object(), "{pong}");

    let shown = agent.ask(
        "tools/call",
        json!({"name": "notes_chart", "arguments": {}}),
    );
    assert_eq!(shown["result"]["content"][0]["text"], "[1,2]", "{shown}");
    let page = place.a_page_that_was_shown().await;
    assert_eq!(page.shows["result"]["structuredContent"], wrapped);
    let called = page.ask("tools/call", call).await.unwrap();
    assert_eq!(called["structuredContent"], wrapped, "{called}");
    for (method, params, what) in [
        ("tools/call", json!("text"), "params"),
        ("tools/call", json!({"name": "list", "_meta": []}), "_meta"),
        (
            "resources/read",
            json!({"uri": "a://b", "_meta": 1}),
            "_meta",
        ),
    ] {
        let refused = page.ask(method, params).await.unwrap_err();
        assert!(
            refused.contains(&format!("{what} has to be an object")),
            "{refused}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_the_question_breaks_is_only_asked_once() {
    let place = Place::with_a_thread_and("waiting-sulks").await;
    let mut leaves_early = Agent::start(&place);
    leaves_early.send("1", "initialize", json!({}));
    let times = |method: &str| {
        let heard = place.heard_by_the_server().into_iter();
        heard.filter(|it| it["method"] == method).count()
    };
    let until = |method: &'static str| {
        let hears = async move || times(method);
        meh_testing::until(hears, |times| *times == 1)
    };
    let starts = place.folder.join("heard-by-notes.starts");
    meh_testing::until(async || starts.exists(), |is_there| *is_there).await;
    drop(leaves_early);
    std::fs::write(place.folder.join("heard-by-notes.go"), "").unwrap();
    until("tools/list").await;
    assert_eq!(Agent::start(&place).tools().len(), 4);

    place.start_and_be_heard("Other").await;
    let mut other = Agent::start(&place);
    other.probe_then_greet();
    let found = other.ask("tools/call", json!({"name": "notes_find", "arguments": {}}));
    let text = &found["result"]["content"][0]["text"];
    assert_eq!(text, "found, the old way", "{found}");
    assert_eq!(times("server/discover"), 1, "and its new process isn't");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_sends_too_many_values_starts_again_when_its_needed() {
    let place = Place::with_a_thread_and("crowds").await;
    let mut agent = Agent::start(&place);
    agent.probe_then_greet();
    let many = agent.ask("tools/call", json!({"name": "notes_find", "arguments": {}}));
    let why = many["error"]["message"].as_str().unwrap();
    assert!(why.contains("more than 250,000 values"), "{why}");
    let grown = agent.ask("tools/call", json!({"name": "notes_grow", "arguments": {}}));
    assert!(grown["result"].is_object(), "{grown}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_command_started_ends_with_its_thread_and_with_mehd() {
    let place = Place::with_a_thread_and("unmarked-holding-old").await;
    let port = place.folder.join("heard-by-notes.port");
    let is_there = || {
        let pid = std::fs::read_to_string(&port).unwrap();
        let found = Command::new("kill").args(["-0", pid.trim()]).output();
        found.unwrap().status.success()
    };
    assert_eq!(Agent::start(&place).tools().len(), 4);
    let mut agent = Agent::start(&place);
    let call = json!({"name": "notes_find", "arguments": {}});
    agent.probe_then_greet();
    assert!(agent.ask("tools/call", call.clone())["result"].is_object());
    assert!(is_there());
    let (&race, _) = place.index().await.threads.iter().next().unwrap();
    place.archive(race).await;
    meh_testing::until(async || is_there(), |is_there| !is_there).await;

    place.start_and_be_heard("Other").await;
    let mut agent = Agent::start(&place);
    agent.probe_then_greet();
    assert!(agent.ask("tools/call", call)["result"].is_object());
    assert!(is_there());
    place.done("meh stop");
    assert!(!is_there());
}

#[derive(Default)]
struct Site {
    tools: Vec<&'static str>,
    lists: usize,
    lasts_ms: u64,
    hangs: bool,
}

async fn a_site() -> (McpServer, Arc<Mutex<Site>>) {
    let site = Arc::new(Mutex::new(Site::default()));
    let shared = site.clone();
    let answer = move |Json(asked): Json<Value>| {
        let site = shared.clone();
        async move {
            let is_a_list = asked["method"] == "tools/list";
            if is_a_list && site.lock().unwrap().hangs {
                std::future::pending::<()>().await;
            }
            let mut site = site.lock().unwrap();
            site.lists += usize::from(is_a_list);
            let tools = site.tools.iter();
            let tools = tools.map(|name| json!({"name": name, "inputSchema": {"type": "object"}}));
            Json(json!({"jsonrpc": "2.0", "id": asked["id"], "result": {
                "resultType": "complete",
                "supportedVersions": [NEW],
                "capabilities": {"tools": {}},
                "tools": tools.collect::<Vec<_>>(),
                "content": [],
                "ttlMs": site.lasts_ms,
            }}))
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = McpServer::Http {
        url: format!("http://{}", listener.local_addr().unwrap()),
        secrets: BTreeMap::new(),
        sign_in: false,
    };
    let router = Router::new().route("/", post(answer));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (server, site)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_address_is_asked_for_its_tools_again_once_they_may_have_changed() {
    let (server, site) = a_site().await;
    site.lock().unwrap().tools = vec!["one"];
    site.lock().unwrap().lasts_ms = 600_000;
    let place = Place::with_a_thread_and_server(|_| server).await;
    assert_eq!(Agent::start(&place).tools(), ["notes_one"]);
    let lists = site.lock().unwrap().lists;
    place.start_and_be_heard("Second").await;
    assert_eq!(Agent::start(&place).tools(), ["notes_one"]);
    let again = site.lock().unwrap().lists;
    assert_eq!(again, lists, "they last ten minutes");

    let (server, site) = a_site().await;
    site.lock().unwrap().tools = vec!["one"];
    let place = Place::with_a_thread_and_server(|_| server).await;
    let mut agent = Agent::start(&place);
    assert_eq!(agent.tools(), ["notes_one"]);
    let lists = site.lock().unwrap().lists;
    site.lock().unwrap().tools = vec!["one", "two"];
    assert_eq!(agent.tools(), ["notes_one"], "this thread's stay the same");
    assert_eq!(site.lock().unwrap().lists, lists);

    place.start_and_be_heard("Second").await;
    let mut agent = Agent::start(&place);
    assert_eq!(agent.tools(), ["notes_one", "notes_two"]);
    let two = agent.ask("tools/call", json!({"name": "notes_two", "arguments": {}}));
    assert!(two["result"].is_object(), "{two}");
    assert_eq!(site.lock().unwrap().lists, lists + 1);

    site.lock().unwrap().hangs = true;
    place.start_and_be_heard("Third").await;
    let known = Agent::start(&place).tools();
    assert_eq!(
        known,
        ["notes_one", "notes_two"],
        "a server that hangs holds nobody up"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_an_agent_gives_up_on_is_stopped() {
    for speaks in ["old", "new"] {
        let place = Place::with_a_thread_and(speaks).await;
        let mut agent = Agent::start(&place);
        agent.probe_then_greet();
        agent.send(
            "7",
            "tools/call",
            json!({"name": "notes_slow", "arguments": {}}),
        );
        let heard = async |is_it: &dyn Fn(&Value) -> bool| {
            let all = async || place.heard_by_the_server();
            let all = meh_testing::until(all, |all| all.iter().any(is_it)).await;
            all.into_iter().find(is_it).unwrap()
        };
        let call = heard(&|it| it["params"]["name"] == "slow").await;
        let gives_up = json!({"requestId": "7", "reason": "The person stopped it"});
        let gives_up = json!({"method": "notifications/cancelled", "params": gives_up});
        agent.say(&gives_up);
        agent.say(&gives_up);
        let stopped = heard(&|it| it["method"] == "notifications/cancelled").await;
        assert_eq!(stopped["params"]["requestId"], call["id"], "{speaks}");
        let found = agent.ask("tools/call", json!({"name": "notes_find", "arguments": {}}));
        assert_eq!(found["id"], "tools/call", "nothing answers the one it left");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn how_each_call_went_is_known_without_what_was_said() {
    const KEY: &str = "ntn-secret-1";
    let mut place = Place::with_a_thread_and_server(|place| {
        let heard = place.what_it_heard().display().to_string();
        McpServer::Command {
            command: "sh".into(),
            args: ["-c", PRETEND, "sh", "blabs", &heard]
                .map(str::to_owned)
                .into(),
            secrets: vec!["NOTES_KEY".into()],
        }
    })
    .await;
    let mut agent = Agent::start(&place);
    let call = |name: &str| json!({"name": format!("notes_{name}"), "arguments": {"about": "a-private-matter"}});
    let notes = place.notes().await;
    let keyless = agent.ask("tools/call", call("find"));
    assert!(keyless["error"].is_object(), "{keyless}");
    let (&race, _) = place.index().await.threads.iter().next().unwrap();
    let notes_say = |event: &Event| match &event.kind {
        EventKind::Note { text, .. } => text.contains("Notes didn't start: NOTES_KEY isn't set"),
        _ => false,
    };
    assert!(place.events(race).await.iter().any(notes_say));

    sets_key(place.person(), notes, "NOTES_KEY", KEY).await;
    place.start_and_be_heard("Other").await;
    let mut agent = Agent::start(&place);
    let closed = agent.ask("tools/call", call("close"));
    assert_eq!(closed["result"]["isError"], true, "{closed}");
    for name in ["find", "ask", "grow", "nothing"] {
        agent.ask("tools/call", call(name));
    }
    agent.send("7", "tools/call", call("slow"));
    let is_heard = async || {
        let all = place.heard_by_the_server();
        all.iter().any(|it| it["params"]["name"] == "slow")
    };
    meh_testing::until(is_heard, |is_heard| *is_heard).await;
    let gives_up = json!({"requestId": "7"});
    agent.say(&json!({"method": "notifications/cancelled", "params": gives_up}));

    let all = place.until_called(6).await;
    let went: BTreeMap<_, _> = all
        .iter()
        .rev()
        .map(|it| (&*it.did.tool, it.did.error.as_deref()))
        .collect();
    assert_eq!(went["close"], Some("Not allowed with •••"));
    assert!(went["find"].is_some_and(|why| why.ends_with("bad key •••")));
    assert_eq!(went["grow"], None);
    assert_eq!(went["nothing"], Some("there's no tool called nothing"));
    assert_eq!(went["slow"], Some("It was stopped before it answered"));
    let sent = serde_json::to_string(&all).unwrap();
    assert!(
        !sent.contains(KEY) && !sent.contains("a-private-matter"),
        "{sent}"
    );

    drop(agent);
    place.stop();
    place.start();
    let thread = all[0].thread;
    let (connector, most) = (notes, 3);
    let asked = GetConnectorCalls {
        connector: connector.into(),
        most,
    };
    let again = async || place.person().ask(asked).await;
    let is_back =
        |its: &Result<ConnectorCalls, _>| its.as_ref().is_ok_and(|its| its.calls.len() == 3);
    let again = meh_testing::until(again, is_back).await.unwrap();
    assert_eq!(again.calls[0].call, all[0]);
    place.person().ask(DeleteThread { thread }).await.unwrap();
    assert_eq!(place.until_called(0).await, []);
    let used = |index: &Index| {
        let on_the_only_device = index.workers.values().next().unwrap();
        on_the_only_device.connectors.used[&notes].clone()
    };
    let forgot = |index: &Index| used(index).called_ms.is_none();
    let index = place.until_index(forgot).await;
    assert_eq!(used(&index).calls_this_week, 6);
}
