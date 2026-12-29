use crate::asks::{Asks, change, sets_key};
use crate::place::{Place, until_heard};
use crate::runner_updates::pid_is_alive;
use axum::{Json, Router, routing::post};
use meh_link::{api::threads::CallInlineApp, client::Client, shared::McpServer};
use meh_proto::{
    event::{Event, EventKind},
    id::{ConnectorId, ThreadId},
};
use meh_testing::media;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, ChildStdin, ChildStdout, Stdio},
    sync::{Arc, Mutex},
};

const NAMED: [&str; 4] = ["notes_find", "notes_ask", "notes_slow", "notes_grow"];
const PRETEND: &str = meh_daemon_common::mcp::TEST_MCP_SERVER_SCRIPT;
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
            .command("mehd mcp meh_connectors", &own)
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
        let instructions = "notes_: each tool's name starts with its connector's. Notes: Look first.\n\n\
                            # Notes\nLook first.";
        assert_eq!(hello["instructions"], instructions);
        assert_eq!(hello["serverInfo"]["name"], meh_link::servers::CONNECTORS);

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
    assert_eq!(who["name"], meh_link::servers::CONNECTORS, "{greeted}");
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
        pid_is_alive(pid.trim().parse().unwrap())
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
async fn a_command_without_its_key_isnt_started_and_the_thread_says_why() {
    let place = Place::with_a_thread_and_server(|place| {
        let heard = place.what_it_heard().display().to_string();
        McpServer::Command {
            command: "sh".into(),
            args: ["-c", PRETEND, "sh", NEW, &heard].map(str::to_owned).into(),
            secrets: vec!["NOTES_KEY".into()],
        }
    })
    .await;
    let find = json!({"name": "notes_find", "arguments": {}});
    let keyless = Agent::start(&place).ask("tools/call", find.clone());
    assert!(keyless["error"].is_object(), "{keyless}");
    let (&race, _) = place.index().await.threads.iter().next().unwrap();
    let notes_say = |event: &Event| match &event.kind {
        EventKind::Note { text, .. } => text.contains("Notes didn't start: NOTES_KEY isn't set"),
        _ => false,
    };
    assert!(place.events(race).await.iter().any(notes_say));

    sets_key(place.person(), place.notes().await, "NOTES_KEY", "ntn-1").await;
    place.start_and_be_heard("Other").await;
    let found = Agent::start(&place).ask("tools/call", find);
    assert!(found["result"].is_object(), "{found}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tools_card_is_kept_with_all_its_files_and_the_agent_only_gets_the_words() {
    let place = Place::with_a_thread_and("draws").await;
    let mut agent = Agent::start(&place);
    agent.probe_then_greet();
    let mut draws = |tool: &str, card: Value| {
        let call = json!({"name": format!("notes_{tool}"), "arguments": {"card": card}});
        let drew = agent.ask("tools/call", call)["result"].take();
        let is_plain = drew.get("_meta").is_none() && drew.get("structuredContent").is_none();
        assert!(is_plain, "{drew}");
        let said = drew["content"].as_array().unwrap().iter();
        let said = said.map(|it| it["text"].as_str().unwrap().to_owned());
        said.collect::<Vec<_>>()
    };
    let table = json!({"name": "Rows.xlsx", "file": "file://rows", "preview": "file://gone",
        "original": "file://rows.xlsx"});
    assert_eq!(draws("draw", table), ["drew it"]);
    let board = json!({"name": "Board", "file": "file://layers", "preview": "file://still",
        "original": "file://gone"});
    let without = "Its card has no original: its original couldn't be read: no such file.";
    assert_eq!(draws("board", board), ["drew it", without]);
    for (tool, card, why) in [
        (
            "draw",
            json!({"name": "a"}),
            "it has no file, and its tool names no page",
        ),
        ("draw", json!({"file": "file://rows"}), "it has no name"),
        (
            "torn",
            json!({"name": "a"}),
            "its page couldn't be read: no such file",
        ),
        (
            "draw",
            json!({"name": "a", "file": "file://page"}),
            "its file is HTML. Name a page for it in the tool, as MCP Apps does",
        ),
        (
            "board",
            json!({"name": "a", "preview": "file://rows"}),
            "its preview isn't a PNG, JPEG, WebP or GIF",
        ),
        (
            "board",
            json!({"name": "a", "file": "file://gone"}),
            "its file couldn't be read: no such file",
        ),
    ] {
        assert_eq!(
            draws(tool, card),
            [
                "drew it".to_owned(),
                format!("Its card wasn't shown: {why}.")
            ]
        );
    }

    let (&thread, _) = place.index().await.threads.iter().next().unwrap();
    let log = place.events(thread).await.into_iter();
    let shown = log.filter_map(|event| match event.kind {
        EventKind::Shown { content, by, .. } => Some((serde_json::to_value(content).unwrap(), by)),
        _ => None,
    });
    let [(table, by), (board, _)] = &shown.collect::<Vec<_>>()[..] else {
        panic!("only two were shown");
    };
    assert_eq!(by, "Notes");
    let rows = json!({"mime": "text/csv", "data": {"text": "a,b"}});
    let expected = json!([{
        "type": "resource", "uri": "file://rows", "mime": "text/csv", "data": {"text": "a,b"},
        "card": {"name": "Rows.xlsx", "original": rows},
    }]);
    assert_eq!(*table, expected);
    assert_eq!(board[0]["html"]["text"], "<p>A chart</p>");
    assert_eq!(
        board[0]["result"]["_meta"]["tools.meh/card"]["file"],
        "file://layers"
    );
    let card = &board[0]["card"];
    assert_eq!(card["drawn"]["uri"], "file://layers");
    assert_eq!(card["preview"]["mime"], "image/gif");
    assert_eq!(card["preview"]["size"], json!({"width": 1, "height": 1}));
    assert_eq!(card.get("original"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_guides_program_shows_its_card() {
    let guide = include_str!("../../../../web/site/src/content/docs/docs/extensions/building.mdx");
    let still = media::file(&media::picture(4, 2), image::ImageFormat::Png);
    let node = crate::runner_updates::real_node();
    let place = Place::with_a_thread_and_server(|place| {
        let folder = place.folder.join("board");
        std::fs::create_dir(&folder).unwrap();
        for (name, begins) in [
            ("server.mjs", "```js\n"),
            ("view.html", "```html\n<!doctype html>"),
        ] {
            let (_, code) = guide[guide.find(begins).unwrap()..]
                .split_once('\n')
                .unwrap();
            let (code, _) = code.split_once("```").unwrap();
            std::fs::write(folder.join(name), code).unwrap();
        }
        for (name, bytes) in [
            ("still.png", still),
            ("layers.json", br#"["Front", "Back"]"#.to_vec()),
            ("hub.kicad_pcb", b"(kicad_pcb)".to_vec()),
        ] {
            std::fs::write(folder.join(name), bytes).unwrap();
        }
        let run = format!(
            "cd {} && exec {} server.mjs view.html",
            folder.display(),
            node.display()
        );
        McpServer::Command {
            command: "sh".into(),
            args: vec!["-c".into(), run],
            secrets: vec![],
        }
    })
    .await;
    let mut agent = Agent::start(&place);
    agent.probe_then_greet();
    let call = json!({"name": "notes_show_board", "arguments": {}});
    let drew = agent.ask("tools/call", call);
    let said = json!([{"type": "text", "text": "Shown."}]);
    assert_eq!(drew["result"]["content"], said, "{drew}");
    let page = place.a_page_that_was_shown().await.shows;
    assert!(
        page["html"]["text"]
            .as_str()
            .unwrap()
            .contains("tools.meh/shown")
    );
    let card = &page["card"];
    assert_eq!(card["name"], "hub.kicad_pcb");
    assert_eq!(card["preview"]["size"], json!({"width": 4, "height": 2}));
    assert_eq!(card["drawn"]["uri"], "board://layers.json");
    assert_eq!(card["original"]["data"]["base64"], "KGtpY2FkX3BjYik=");
}
