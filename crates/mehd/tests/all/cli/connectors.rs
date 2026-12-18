use super::*;
use axum::{Json, Router, routing::post};
use meh_link::shared::McpServer;
use meh_proto::id::ConnectorId;
use std::{
    process::{ChildStdin, ChildStdout},
    sync::{Arc, Mutex},
};

const PRETEND: &str = include_str!("../../data/mcp.sh");
const NEW: &str = "2026-07-28";
const NO_SUCH_METHOD: i64 = -32601;

struct Agent {
    bridge: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    speaks: Option<&'static str>,
}

impl Agent {
    fn start(place: &Place, server: &str) -> Self {
        let own = place.key_of_the_last_thread();
        let own: Vec<_> = own.iter().map(|(name, its)| (*name, &**its)).collect();
        let mut bridge = place
            .command(&format!("mehd mcp {server}"), &own)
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
        let connector = Op::Connector {
            id: ConnectorId::made_at(1),
            name: "Notes".into(),
            server: server(&place),
        };
        let furnisher = client_in(&place.folder.join("furnisher"));
        place.change(&furnisher, [connector]).await;
        let is_there = |said: &Said| said.out.contains("Notes");
        place.until("meh connector", is_there).await;
        place.start_a_thread("Race").await;
        place
    }

    async fn start_a_thread(&self, title: &str) {
        let prompt = format!("Do {title}");
        self.done(&format!("meh thread start '{prompt}' --title {title}"));
        until_heard(self, &prompt, 1).await;
    }

    fn what_it_heard(&self) -> PathBuf {
        self.folder.join("heard-by-notes")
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
        let mut agent = Agent::start(&place, "Notes");
        let greeted = agent.probe_then_greet();
        assert_eq!(agent.speaks, None, "it uses the handshake: {greeted}");
        let hello = &greeted["result"];
        assert_eq!(hello["protocolVersion"], "2025-11-25");
        assert_eq!(
            hello["capabilities"],
            json!({"tools": {}, "resources": {}, "completions": {}, "experimental": {"a/b": {}}})
        );
        assert_eq!(hello["instructions"], "Look first.");
        assert_eq!(hello["serverInfo"]["name"], "pretend");

        let call = json!({"name": "find", "arguments": {}, "_meta": {
            "io.modelcontextprotocol/clientInfo": {"name": "agent"}, "progressToken": 7,
        }});
        let found = agent.ask("tools/call", call);
        let text = &found["result"]["content"][0]["text"];
        assert_eq!(text, way, "{found}");
        let read = agent.ask("resources/read", json!({"uri": "a://b"}));
        assert_eq!(read["result"]["contents"][0]["text"], "read", "{read}");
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
        let mut agent = Agent::start(&place, "Notes");
        let before = agent.tools();
        assert_eq!(before, ["find", "ask", "slow", "grow"], "{speaks}");
        let call = |name: &str| json!({"name": name, "arguments": {}});
        let grown = agent.ask("tools/call", call("grow"));
        assert_eq!(grown["result"]["content"][0]["text"], "grown", "{grown}");
        assert_eq!(agent.tools(), before, "{speaks}");
        let mut again = Agent::start(&place, "Notes");
        assert_eq!(again.tools(), before, "{speaks}: another connection");
        let found = agent.ask("tools/call", call("grown"));
        assert!(
            found["result"].is_object(),
            "it's there all the same: {found}"
        );

        place.start_a_thread("Other").await;
        let mut other = Agent::start(&place, "Notes");
        let after = other.tools();
        assert_eq!(after.last().unwrap(), "grown", "{speaks}: {after:?}");
    }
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
    assert_eq!(Agent::start(&place, "Notes").tools(), ["one"]);
    place.start_a_thread("Second").await;
    assert_eq!(Agent::start(&place, "Notes").tools(), ["one"]);
    assert_eq!(site.lock().unwrap().lists, 1, "they last ten minutes");

    let (server, site) = a_site().await;
    site.lock().unwrap().tools = vec!["one"];
    let place = Place::with_a_thread_and_server(|_| server).await;
    let mut agent = Agent::start(&place, "Notes");
    assert_eq!(agent.tools(), ["one"]);
    site.lock().unwrap().tools = vec!["one", "two"];
    assert_eq!(agent.tools(), ["one"], "this thread's stay the same");
    assert_eq!(site.lock().unwrap().lists, 1);

    place.start_a_thread("Second").await;
    let mut agent = Agent::start(&place, "Notes");
    assert_eq!(agent.tools(), ["one", "two"]);
    let two = agent.ask("tools/call", json!({"name": "two", "arguments": {}}));
    assert!(two["result"].is_object(), "{two}");
    assert_eq!(site.lock().unwrap().lists, 2);

    site.lock().unwrap().hangs = true;
    place.start_a_thread("Third").await;
    let known = Agent::start(&place, "Notes").tools();
    assert_eq!(known, ["one", "two"], "a server that hangs holds nobody up");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_an_agent_gives_up_on_is_stopped() {
    for speaks in ["old", "new"] {
        let place = Place::with_a_thread_and(speaks).await;
        let mut agent = Agent::start(&place, "Notes");
        agent.probe_then_greet();
        agent.send("7", "tools/call", json!({"name": "slow", "arguments": {}}));
        let heard = async |is_it: &dyn Fn(&Value) -> bool| {
            for _ in 0..500 {
                if let Some(it) = place.heard_by_the_server().into_iter().find(is_it) {
                    return it;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            panic!("never heard: {:#?}", place.heard_by_the_server());
        };
        let call = heard(&|it| it["params"]["name"] == "slow").await;
        let gives_up = json!({"requestId": "7", "reason": "The person stopped it"});
        let gives_up = json!({"method": "notifications/cancelled", "params": gives_up});
        agent.say(&gives_up);
        agent.say(&gives_up);
        let stopped = heard(&|it| it["method"] == "notifications/cancelled").await;
        assert_eq!(stopped["params"]["requestId"], call["id"], "{speaks}");
        let found = agent.ask("tools/call", json!({"name": "find", "arguments": {}}));
        assert_eq!(found["id"], "tools/call", "nothing answers the one it left");
    }
}
