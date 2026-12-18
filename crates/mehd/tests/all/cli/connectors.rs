use super::*;
use meh_link::shared::McpServer;
use meh_proto::id::ConnectorId;
use std::process::{ChildStdin, ChildStdout};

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
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.bridge.kill();
        let _ = self.bridge.wait();
    }
}

impl Place {
    async fn with_a_thread_and(speaks: &str) -> Self {
        let place = Self::with_a_gateway().await.with_a_project().await;
        let program = place.folder.join("bin/pretend");
        std::fs::write(&program, PRETEND).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let connector = Op::Connector {
            id: ConnectorId::made_at(1),
            name: "Notes".into(),
            server: McpServer::Command {
                command: program.display().to_string(),
                args: vec![speaks.into(), place.what_it_heard().display().to_string()],
                secrets: vec![],
            },
        };
        let furnisher = client_in(&place.folder.join("furnisher"));
        place.change(&furnisher, [connector]).await;
        let is_there = |said: &Said| said.out.contains("Notes");
        place.until("meh connector", is_there).await;
        place.done("meh thread start 'Fix the race' --title Race");
        let is_running = |said: &Said| said.out.contains("\nRunning\n  race");
        place.until("meh", is_running).await;
        place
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
        ("both", &["server/discover"], "found, the new way"),
        ("new", &["server/discover"], "found, the new way"),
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
