use super::{skills::SKILLS, *};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use std::{process::Command, sync::Arc, time::Duration};

fn is_running(pid: &str) -> bool {
    let asked = Command::new("ps").args(["-o", "stat=", "-p", pid]).output();
    let state = asked.map(|asked| String::from_utf8_lossy(&asked.stdout).trim().to_owned());
    state.is_ok_and(|state| !state.is_empty() && !state.starts_with('Z'))
}

const NEWEST: &str = "2026-07-28";
const PRETEND: &str = include_str!("../../tests/data/mcp.sh");
const META: &str = "io.modelcontextprotocol";

struct Program {
    folder: meh_testing::TestDir,
    place: Place,
}

impl Program {
    fn that(speaks: &str) -> Self {
        let folder = meh_testing::TestDir::new();
        let heard = folder.join("heard").display().to_string();
        let place = Place::Program(Start {
            name: "pretend".into(),
            command: "sh".into(),
            args: vec![
                "-c".into(),
                PRETEND.into(),
                "sh".into(),
                speaks.into(),
                heard,
            ],
            folder: folder.to_path_buf(),
            opens: None,
            run: Default::default(),
            environment: Default::default(),
        });
        Self { folder, place }
    }

    async fn connect(&self, known: Option<Era>) -> Client {
        Client::connect(&self.place, Hidden::default(), known)
            .await
            .unwrap()
    }

    fn in_a_wrapper(speaks: &str) -> Self {
        let mut program = Self::that(speaks);
        if let Place::Program(start) = &mut program.place {
            let runs_it = "env -u MEH_THREAD sh -c \"$0\" \"$@\"; echo done >&2";
            start.args.insert(1, runs_it.into());
        }
        program
    }

    fn times_started(&self) -> usize {
        let starts = std::fs::read_to_string(self.folder.join("heard.starts"));
        starts.unwrap_or_default().lines().count()
    }

    fn is_there(&self) -> bool {
        let pid = std::fs::read_to_string(self.folder.join("heard.port")).unwrap();
        is_running(pid.trim())
    }

    async fn connect_after(&self, waits: impl Future<Output = ()>) -> Client {
        let (client, ()) = tokio::join!(self.connect(None), waits);
        client
    }

    fn heard(&self) -> Vec<Value> {
        let heard = std::fs::read_to_string(self.folder.join("heard")).unwrap_or_default();
        let heard = heard.lines().map(serde_json::from_str);
        heard.collect::<Result<_, _>>().unwrap()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Speaking {
    Old,
    New,
    Both,
    Later,
}

struct Web {
    speaks: Speaking,
    heard: Vec<(HeaderMap, Value)>,
    region: &'static str,
    slow: Duration,
    sends_streams: bool,
    page: Option<Value>,
    refuses_calls_with: Option<Value>,
    began: usize,
    hung_up_on: usize,
    ended: Vec<HeaderMap>,
}

#[derive(Clone)]
struct Site {
    web: Arc<Mutex<Web>>,
    url: String,
}

impl Site {
    async fn that_speaks(speaks: Speaking) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let site = Self {
            url: format!("http://{}", listener.local_addr().unwrap()),
            web: Arc::new(Mutex::new(Web {
                speaks,
                heard: vec![],
                region: "Region",
                slow: Duration::ZERO,
                sends_streams: false,
                page: None,
                refuses_calls_with: None,
                began: 0,
                hung_up_on: 0,
                ended: vec![],
            })),
        };
        let router = Router::new()
            .route("/", post(answer).delete(ends))
            .with_state(site.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        site
    }

    fn set(&self, change: impl FnOnce(&mut Web)) {
        change(&mut self.web.lock().unwrap());
    }

    async fn connect(&self, known: Option<Era>) -> Result<Client, Refusal> {
        self.connect_with(&[("X-Key", "hush")], known).await
    }

    async fn connect_with(
        &self,
        secrets: &[(&str, &str)],
        known: Option<Era>,
    ) -> Result<Client, Refusal> {
        let secrets = secrets.iter();
        let secrets = secrets.map(|(name, value)| ((*name).to_owned(), (*value).to_owned()));
        let place = Place::Web(Address {
            hears: None,
            room: None,
            through: None,
            url: self.url.clone(),
            secrets: secrets.collect(),
            token: None,
            settings: "Settings",
        });
        Client::connect(&place, Hidden::default(), known).await
    }

    fn methods(&self) -> Vec<String> {
        let web = self.web.lock().unwrap();
        let methods = web.heard.iter().map(|(_, asked)| asked["method"].as_str());
        methods.map(|method| method.unwrap().to_owned()).collect()
    }
}

struct Answering(Site, bool);

impl Drop for Answering {
    fn drop(&mut self) {
        if !self.1 {
            self.0.set(|web| web.hung_up_on += 1);
        }
    }
}

async fn ends(State(site): State<Site>, headers: HeaderMap) {
    site.set(|web| web.ended.push(headers));
}

async fn answer(
    State(site): State<Site>,
    headers: HeaderMap,
    Json(asked): Json<Value>,
) -> Response {
    let slow = site.web.lock().unwrap().slow;
    if asked["method"] != "notifications/cancelled" {
        site.set(|web| web.began += 1);
        let mut answering = Answering(site.clone(), false);
        meh_testing::pretend_it_takes(slow).await;
        answering.1 = true;
    }
    let mut web = site.web.lock().unwrap();
    web.heard.push((headers.clone(), asked.clone()));
    let header = |name: &str| headers.get(name).map(|value| value.to_str().unwrap());
    let method = asked["method"].as_str().unwrap();
    let key = header("X-Key").unwrap();
    let refuse = |status: u16, code: i64, data: Value| {
        let error =
            json!({"code": code, "message": format!("refused {code}, {key}"), "data": data});
        let reply = json!({"jsonrpc": "2.0", "id": asked["id"], "error": error});
        (StatusCode::from_u16(status).unwrap(), Json(reply)).into_response()
    };
    let meta = &asked["params"]["_meta"];
    let version = meta[format!("{META}/protocolVersion")].as_str();
    let is_new = version == Some(NEWEST);
    match web.speaks {
        Speaking::Later => return refuse(400, -32022, json!({"supported": ["2030-01-01", key]})),
        Speaking::New if !is_new => {
            return refuse(400, -32022, json!({"supported": [NEWEST]}));
        }
        Speaking::Old if header("MCP-Protocol-Version") == Some(NEWEST) => {
            return (StatusCode::BAD_REQUEST, "Bad Request: no session").into_response();
        }
        _ => {}
    }
    let region = format!("Mcp-Param-{}", web.region);
    if is_new {
        let subject = asked["params"]["name"]
            .as_str()
            .or(asked["params"]["uri"].as_str());
        let region_differs = method == "tools/call"
            && header(&region) != asked["params"]["arguments"]["region"].as_str();
        if header("MCP-Protocol-Version") != version
            || header("Mcp-Method") != Some(method)
            || header("Mcp-Name") != subject
            || region_differs
            || !meta[format!("{META}/clientCapabilities")].is_object()
        {
            return refuse(400, -32020, Value::Null);
        }
    } else if method != "initialize" && header("Mcp-Session-Id") != Some("s1") {
        return refuse(400, -32000, Value::Null);
    }
    if method == "tools/call"
        && let Some(data) = web.refuses_calls_with.clone()
    {
        return refuse(400, -32602, data);
    }
    let mut result = match method {
        "server/discover" => json!({
            "supportedVersions": [NEWEST], "capabilities": {"tools": {}}, "ttlMs": 0,
        }),
        "initialize" => json!({
            "protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
            "serverInfo": {"name": "site", "version": "1"},
        }),
        "tools/list" if web.page.is_some() => json!({"nextCursor": "more", "tools": [
            {"name": "large", "description": web.page},
        ]}),
        "tools/list" => json!({"ttlMs": 700, "tools": [
            {"name": "find", "inputSchema": {"type": "object", "properties": {
                "region": {"type": "string", "x-mcp-header": web.region},
            }}},
            {"name": "broken", "inputSchema": {"type": "object", "properties": {
                "size": {"type": "number", "x-mcp-header": "Size"},
            }}},
        ]}),
        "tools/call" => json!({"content": [{"type": "text", "text": version}]}),
        "resources/read" => json!({"contents": []}),
        _ => return StatusCode::ACCEPTED.into_response(),
    };
    if is_new {
        result["resultType"] = json!("complete");
        result["_meta"][format!("{META}/serverInfo")] = json!({"name": "site", "version": "1"});
    }
    let reply = json!({"jsonrpc": "2.0", "id": asked["id"], "result": result});
    let session = [("Mcp-Session-Id", "s1")];
    if web.sends_streams {
        let noted = json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {}});
        let events = format!(": hello\n\ndata: {noted}\n\ndata: {reply}\n\n");
        return ([("Content-Type", "text/event-stream")], events).into_response();
    }
    (session, Json(reply)).into_response()
}

fn text(answer: &Value) -> &Value {
    &answer["content"][0]["text"]
}

fn find() -> Value {
    json!({"name": "find", "arguments": {"region": "us-west1"}})
}

#[tokio::test]
async fn a_program_is_spoken_to_in_the_newest_way_it_knows() {
    for (speaks, era, way) in [
        ("old", Era::Handshake, "found, the old way"),
        ("new", Era::Stateless, "found, the new way"),
        ("both", Era::Stateless, "found, the new way"),
        ("exits", Era::Handshake, "found, the old way"),
    ] {
        let program = Program::that(speaks);
        let client = program.connect(None).await;
        assert_eq!(client.era(), era, "{speaks}");
        assert_eq!(client.hello()["serverInfo"]["name"], "pretend", "{speaks}");
        assert_eq!(client.hello()["instructions"], "Look first.", "{speaks}");
        assert_eq!(
            client.list_tools().await.unwrap().tools.len(),
            4,
            "{speaks}"
        );
        let found = client.request("tools/call", find()).await.unwrap();
        assert_eq!(text(&found), way, "{speaks}");
        assert!(found.get("resultType").is_none() && found.get("_meta").is_none());
        let greeted = program
            .heard()
            .iter()
            .any(|it| it["method"] == "initialize");
        assert_eq!(greeted, era == Era::Handshake, "{speaks}");
    }
}

#[tokio::test]
async fn every_request_to_a_newer_program_says_who_asks() {
    let program = Program::that("new");
    let client = program.connect(None).await;
    client.list_tools().await.unwrap();
    client.request("tools/call", find()).await.unwrap();
    let heard = program.heard();
    let methods: Vec<_> = heard.iter().map(|asked| &asked["method"]).collect();
    let expected = [
        "server/discover",
        "subscriptions/listen",
        "tools/list",
        "tools/call",
    ];
    assert_eq!(methods, expected);
    for asked in heard {
        let meta = &asked["params"]["_meta"];
        assert_eq!(meta[format!("{META}/protocolVersion")], NEWEST, "{asked}");
        assert_eq!(meta[format!("{META}/clientInfo")]["name"], "meh");
        assert_eq!(
            meta[format!("{META}/clientCapabilities")],
            json!({"elicitation": {"form": {}}, "extensions": {
                APPS: {"mimeTypes": [PAGE]}, SKILLS: {},
                "tools.meh/card": {"largestFile": 20 * 1024 * 1024},
            }})
        );
    }
}

#[tokio::test]
async fn a_program_that_never_answers_the_question_is_greeted_the_old_way() {
    let program = Program::that("silent");
    let client = program.connect(None).await;
    assert_eq!(client.era(), Era::Handshake);
    let found = client.request("tools/call", find()).await.unwrap();
    assert_eq!(text(&found), "found, the old way");
}

#[tokio::test]
async fn a_program_that_the_question_breaks_starts_afresh_and_isnt_asked() {
    let connected = async |speaks: &str| {
        let program = Program::that(speaks);
        let client = program.connect(None).await;
        assert_eq!(client.era(), Era::Handshake, "{speaks}");
        let found = client.request("tools/call", find()).await.unwrap();
        assert_eq!(text(&found), "found, the old way", "{speaks}");
        assert_eq!(program.times_started(), 2, "{speaks}");
    };
    tokio::join!(connected("sulks"), connected("leaves"), connected("exits"));
}

async fn passes_once_the_client_waits(time: Duration) {
    meh_testing::comes_to_rest().await;
    meh_testing::passes(time).await;
}

#[tokio::test]
async fn a_program_that_is_only_slow_is_started_once() {
    for (speaks, era) in [
        ("holding-waiting-old", Era::Handshake),
        ("holding-waiting-silent", Era::Handshake),
        ("holding-waiting-new", Era::Stateless),
    ] {
        for program in [Program::that(speaks), Program::in_a_wrapper(speaks)] {
            let client = program.connect_after(async {
                soon(|| program.times_started() == 1).await;
                passes_once_the_client_waits(Duration::from_secs(6)).await;
                passes_once_the_client_waits(Duration::from_secs(90)).await;
                std::fs::write(program.folder.join("heard.go"), "").unwrap();
            });
            let client = client.await;
            assert_eq!(client.era(), era, "{speaks}");
            assert_eq!(program.times_started(), 1, "{speaks}");
            client.request("tools/call", find()).await.unwrap();
        }
    }
}

#[tokio::test]
async fn a_program_that_the_question_hangs_for_good_starts_afresh_in_the_end() {
    let program = Program::in_a_wrapper("holding-hangs");
    let client = program.connect_after(async {
        soon(|| !program.heard().is_empty()).await;
        passes_once_the_client_waits(Duration::from_secs(6)).await;
        soon(|| program.heard().len() == 2).await;
        assert_eq!(program.times_started(), 1);
        passes_once_the_client_waits(era::GREETING).await;
    });
    let client = client.await;
    assert_eq!(client.era(), Era::Handshake);
    assert_eq!(program.times_started(), 2);
    let found = client.request("tools/call", find()).await.unwrap();
    assert_eq!(text(&found), "found, the old way");
}

#[tokio::test]
async fn what_a_wrapper_started_ends_before_it_starts_again_and_with_its_client() {
    let program = Program::in_a_wrapper("holding-sulks");
    let client = program.connect(None).await;
    assert_eq!(program.times_started(), 2, "the port was free again");
    assert!(program.is_there());
    client.end().await;
    assert!(!program.is_there());
    let client = program.connect(Some(Era::Handshake)).await;
    assert!(program.is_there());
    drop(client);
    soon(|| !program.is_there()).await;
}

#[tokio::test]
async fn parameters_that_arent_an_object_are_refused() {
    for speaks in ["old", "new"] {
        let program = Program::that(speaks);
        let client = program.connect(None).await;
        for (params, what) in [
            (json!([]), "params"),
            (json!("text"), "params"),
            (json!({"name": "find", "_meta": "text"}), "_meta"),
            (json!({"name": "find", "_meta": []}), "_meta"),
        ] {
            let refused = client.request("tools/call", params).await.unwrap_err();
            assert_eq!(refused.message, format!("{what} has to be an object"));
            assert_eq!(refused.code, rpc::INVALID_PARAMS);
        }
        for params in [Value::Null, json!({"_meta": null})] {
            let read = client.request("resources/read", params).await;
            assert!(read.is_ok(), "{speaks}: {read:?}");
        }
    }
}

#[tokio::test]
async fn what_a_program_spoke_before_is_tried_first() {
    let program = Program::that("exits");
    program.connect(Some(Era::Handshake)).await;
    let first = program.heard().remove(0);
    assert_eq!(first["method"], "initialize", "the question would stop it");
    let updated = Program::that("new");
    let client = updated.connect(Some(Era::Handshake)).await;
    assert_eq!(client.era(), Era::Stateless);
}

#[tokio::test]
async fn a_server_from_the_future_is_an_error_that_says_so() {
    let expected = "it only speaks MCP 2030-01-01, which meh doesn't";
    let program = Program::that("later");
    let refused = Client::connect(&program.place, Hidden::default(), None).await;
    assert_eq!(refused.err().unwrap().message, expected);
    let site = Site::that_speaks(Speaking::Later).await;
    assert_eq!(site.connect(None).await.err().unwrap().message, expected);
    assert_eq!(site.methods(), ["server/discover"], "and no handshake");
}

#[tokio::test]
async fn elicitation_during_discovery_is_declined() {
    let program = Program::that("probing");
    let client = program.connect(Some(Era::Handshake)).await;
    meh_testing::soon(client.list_tools()).await.unwrap();
    let heard = program.heard();
    assert_eq!(
        heard[0]["params"]["capabilities"]["elicitation"],
        json!({"form": {}})
    );
    assert_eq!(heard.last().unwrap()["result"], json!({"action":"decline"}));
}

#[tokio::test]
async fn a_session_error_after_elicitation_never_replays_the_call() {
    let program = Program::that("stale");
    let client = program.connect(Some(Era::Handshake)).await;
    let handler = Elicitation::new(|_| async { json!({"action":"decline"}) });
    let error = client
        .request_with("tools/call", json!({"name":"confirm"}), handler)
        .await
        .unwrap_err();
    assert!(!error.wants_a_new_greeting);
    assert_eq!(
        program
            .heard()
            .iter()
            .filter(|v| v["method"] == "tools/call")
            .count(),
        1
    );
}

#[tokio::test]
async fn declining_by_default_does_not_replay_a_stale_session() {
    let program = Program::that("stale");
    let client = program.connect(Some(Era::Handshake)).await;
    let error = client
        .request("tools/call", json!({"name":"confirm"}))
        .await
        .unwrap_err();
    assert!(!error.wants_a_new_greeting);
    assert_eq!(
        program
            .heard()
            .iter()
            .filter(|v| v["method"] == "tools/call")
            .count(),
        1
    );
}

#[tokio::test]
async fn stdio_withdraws_one_request_without_stopping_the_tool() {
    let program = Program::that("withdraw");
    let client = program.connect(Some(Era::Handshake)).await;
    let handler = Elicitation::new(|params| async move {
        if params["message"] == "obsolete" {
            std::future::pending::<()>().await;
        }
        json!({"action":"accept","content":{"question":params["message"]}})
    });
    let result = client.request_with("tools/call", json!({"name":"confirm"}), handler);
    assert_eq!(
        meh_testing::soon(result).await.unwrap()["reply"]["result"]["content"],
        json!({"question":"Continue?"})
    );
    assert!(
        !program
            .heard()
            .iter()
            .any(|v| v["id"] == 5 && v.get("result").is_some())
    );
}

#[tokio::test]
async fn a_second_stdio_call_can_release_the_first_and_ask_its_own_question() {
    let program = Program::that("ordered");
    let client = program.connect(Some(Era::Handshake)).await;
    let first = client.request("tools/call", json!({"name":"wait"}));
    let handler = Elicitation::new(|_| async { json!({"action":"accept","content":{"ok":true}}) });
    let second = client.request_with("tools/call", json!({"name":"confirm"}), handler);
    let (one, two) = meh_testing::soon(async { tokio::join!(biased; first, second) }).await;
    assert_eq!(one.unwrap()["content"], json!([]));
    assert_eq!(two.unwrap()["reply"]["result"]["action"], "accept");
}

#[tokio::test]
async fn a_late_unattributed_stdio_question_cannot_reach_the_next_caller() {
    let program = Program::that("old");
    let client = program.connect(Some(Era::Handshake)).await;
    let slow = client.request("tools/call", json!({"name":"slow"}));
    tokio::select! {
        result = slow => panic!("{result:?}"),
        _ = soon(|| program.heard().iter().any(|m| m["params"]["name"] == "slow")) => {}
    }
    assert!(client.is_closed());
    let handler = Elicitation::new(|_| async { panic!("ambiguous request was routed") });
    let second = client
        .request_with("tools/call", json!({"name":"confirm"}), handler)
        .await
        .unwrap();
    assert_eq!(second["reply"]["result"]["action"], "decline");
}

#[tokio::test]
async fn cancellation_during_stateless_continuation_warns_about_side_effects() {
    let program = Program::that("new");
    let client = program.connect(None).await;
    let handler = Elicitation::new(|_| async { json!({"action":"cancel"}) });
    let error = client
        .request_with("tools/call", json!({"name":"rounds"}), handler)
        .await
        .unwrap_err();
    assert!(error.may_have_happened);
    assert_eq!(
        program
            .heard()
            .iter()
            .filter(|v| v["method"] == "tools/call")
            .count(),
        1
    );
}

#[tokio::test]
async fn dropping_a_stdio_call_cancels_its_elicitation_once() {
    let program = Program::that("old");
    let client = program.connect(None).await;
    let started = Arc::new(tokio::sync::Notify::new());
    let asking = started.clone();
    let handler = Elicitation::new(move |_| {
        asking.notify_one();
        std::future::pending()
    });
    tokio::select! {
        result = client.request_with("tools/call", json!({"name":"form"}), handler) => panic!("{result:?}"),
        () = started.notified() => {}
    }
    client.request("tools/call", find()).await.unwrap();
    let replies: Vec<_> = program
        .heard()
        .into_iter()
        .filter(|msg| msg["id"] == "form-1")
        .collect();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["result"], json!({"action":"cancel"}));
}

#[tokio::test]
async fn stateless_elicitation_echoes_only_the_latest_inputs_and_opaque_state() {
    let program = Program::that("new");
    let client = program.connect(None).await;
    let handler = Elicitation::new(|form| async move {
        if form["mode"] == "form" {
            json!({"action":"accept","content":{"answer":form["message"]}})
        } else {
            json!({"action":"decline"})
        }
    });
    let original = json!({"name":"rounds","arguments":{"a":1}});
    let result = client
        .request_with("tools/call", original, handler)
        .await
        .unwrap();
    assert_eq!(text(&result), "done");
    let calls: Vec<_> = program
        .heard()
        .into_iter()
        .filter(|msg| msg["method"] == "tools/call")
        .collect();
    assert_eq!(calls.len(), 3);
    assert_ne!(calls[0]["id"], calls[1]["id"]);
    assert_ne!(calls[1]["id"], calls[2]["id"]);
    assert_eq!(calls[1]["params"]["requestState"], "opaque");
    assert_eq!(
        calls[1]["params"]["inputResponses"],
        json!({
            "first":{"action":"accept","content":{"answer":"First"}},
            "second":{"action":"accept","content":{"answer":"Second"}}
        })
    );
    assert_eq!(calls[2]["params"]["arguments"], json!({"a":1}));
    assert!(calls[2]["params"].get("requestState").is_none());
    assert_eq!(
        calls[2]["params"]["inputResponses"],
        json!({"again":{"action":"decline"}})
    );
}

#[tokio::test]
async fn repeated_input_requests_after_decline_are_bounded() {
    let program = Program::that("new");
    let client = program.connect(None).await;
    let asked = client.request("tools/call", json!({"name": "ask"})).await;
    assert_eq!(
        asked.unwrap_err().message,
        "it asked for input too many times"
    );
    let heard = program.heard();
    assert_eq!(
        heard.last().unwrap()["params"]["inputResponses"]["who"],
        json!({"action":"decline"})
    );
}

#[tokio::test]
async fn an_address_is_spoken_to_in_the_newest_way_it_knows() {
    for (speaks, era) in [
        (Speaking::Old, Era::Handshake),
        (Speaking::New, Era::Stateless),
        (Speaking::Both, Era::Stateless),
    ] {
        let site = Site::that_speaks(speaks).await;
        for sends_streams in [false, true] {
            if era == Era::Stateless {
                site.set(|web| web.sends_streams = sends_streams);
            }
            let client = site.connect(None).await.unwrap();
            assert_eq!(client.era(), era, "{speaks:?}");
            assert_eq!(client.hello()["serverInfo"]["name"], "site", "{speaks:?}");
            client.list_tools().await.unwrap();
            let found = client.request("tools/call", find()).await.unwrap();
            let expected = (era == Era::Stateless).then_some(NEWEST);
            assert_eq!(*text(&found), json!(expected), "{speaks:?}");
            let asked = json!({"uri": "ui://a/ü"});
            if era == Era::Handshake {
                client.request("resources/read", asked).await.unwrap();
            }
        }
        let web = site.web.lock().unwrap();
        for (headers, asked) in &web.heard {
            assert_eq!(headers["x-key"], "hush");
            if era == Era::Stateless {
                assert!(!headers.contains_key("mcp-session-id"), "{asked}");
            } else {
                assert!(asked["method"] == "server/discover" || asked["params"]["_meta"].is_null());
            }
        }
    }
}

#[tokio::test]
async fn a_newer_address_that_wakes_slowly_is_still_understood() {
    let site = Site::that_speaks(Speaking::New).await;
    site.set(|web| web.slow = Duration::from_secs(6));
    let client = site.connect(None).await.unwrap();
    assert_eq!(client.era(), Era::Stateless);
}

#[tokio::test]
async fn a_tool_that_breaks_the_rules_for_headers_is_left_out_of_an_address() {
    let names = async |speaks| {
        let site = Site::that_speaks(speaks).await;
        let tools = site.connect(None).await.unwrap().list_tools().await;
        let tools = tools.unwrap().tools.into_iter();
        tools.map(|tool| tool["name"].clone()).collect::<Vec<_>>()
    };
    assert_eq!(names(Speaking::New).await, ["find"]);
    assert_eq!(names(Speaking::Old).await, ["find", "broken"]);
}

#[tokio::test]
async fn a_tool_whose_headers_changed_is_looked_up_and_called_again() {
    let site = Site::that_speaks(Speaking::New).await;
    let client = site.connect(None).await.unwrap();
    client.list_tools().await.unwrap();
    site.set(|web| web.region = "Where");
    let found = client.request("tools/call", find()).await.unwrap();
    assert_eq!(text(&found), NEWEST);
    let expected = [
        "server/discover",
        "tools/list",
        "tools/call",
        "tools/list",
        "tools/call",
    ];
    assert_eq!(site.methods(), expected);
}

#[tokio::test]
async fn a_server_that_changed_its_version_is_greeted_again() {
    for (before, after) in [
        (Speaking::Old, Speaking::New),
        (Speaking::New, Speaking::Old),
    ] {
        let site = Site::that_speaks(before).await;
        let client = site.connect(None).await.unwrap();
        client.list_tools().await.unwrap();
        assert!(!client.should_greet_again());
        site.set(|web| web.speaks = after);
        let refused = client.request("tools/call", find()).await.unwrap_err();
        assert!(client.should_greet_again(), "{before:?} to {after:?}");
        assert_eq!(refused.code, rpc::INTERNAL, "an agent mustn't act on it");
        let without_its_words = "it answered with an error, 400";
        assert_eq!(refused.message, without_its_words, "they can repeat a key");
        let client = site.connect(Some(client.era())).await.unwrap();
        client.list_tools().await.unwrap();
        client.request("tools/call", find()).await.unwrap();
    }
}

#[tokio::test]
async fn a_program_says_when_its_tools_changed_in_every_version() {
    for speaks in ["old", "new"] {
        let program = Program::that(speaks);
        let client = program.connect(None).await;
        assert_eq!(client.list_tools().await.unwrap().tools.len(), 4);
        assert!(client.known_tools().is_some());
        let grow = json!({"name": "grow"});
        client.request("tools/call", grow).await.unwrap();
        assert!(client.tools_changed(), "{speaks}");
        assert!(client.known_tools().is_none(), "{speaks}");
        assert!(poll_once(client.list_tools()).await.is_none());
        assert!(client.tools_changed(), "nobody has seen them yet");
        assert_eq!(client.list_tools().await.unwrap().tools.len(), 5);
        assert!(!client.tools_changed() && client.known_tools().is_some());
    }
}

#[tokio::test]
async fn pages_of_tools_have_a_limit_together() {
    let site = Site::that_speaks(Speaking::New).await;
    let large = json!("a".repeat(LARGEST_ANSWER / 3));
    let many = json!(vec![json!({"a": 1}); values::MOST / 2 / 3]);
    for (page, why) in [(large, TOO_LARGE), (many, values::TOO_MANY)] {
        let client = site.connect(None).await.unwrap();
        site.set(|web| {
            web.page = Some(page);
            web.heard.clear();
        });
        let refused = client.list_tools().await.err().unwrap();
        assert_eq!(refused.message, why);
        assert_eq!(site.methods(), ["tools/list"; 3]);
        assert!(client.known_tools().is_none());
        site.set(|web| web.page = None);
        assert!(client.list_tools().await.is_ok(), "and it carries on");
    }
}

#[tokio::test]
async fn a_call_refused_with_too_many_values_isnt_made_again() {
    let site = Site::that_speaks(Speaking::New).await;
    let client = site.connect(None).await.unwrap();
    client.list_tools().await.unwrap();
    site.set(|web| web.refuses_calls_with = Some(json!(vec![0; values::MOST])));
    let refused = client.request("tools/call", find()).await.unwrap_err();
    assert_eq!(refused.message, values::TOO_MANY);
    assert!(!client.should_greet_again());
    site.set(|web| web.refuses_calls_with = None);
    client.request("tools/call", find()).await.unwrap();
}

#[tokio::test]
async fn a_program_that_stops_saying_what_changed_is_asked_to_again() {
    let program = Program::that("new");
    let client = program.connect(None).await;
    client.list_tools().await.unwrap();
    let listens = || {
        let heard = program.heard().into_iter();
        let asked = heard.filter(|it| it["method"] == "subscriptions/listen");
        asked.count()
    };
    let hush = json!({"name": "hush"});
    client.request("tools/call", hush).await.unwrap();
    let almost = Duration::from_secs(1);
    passes_once_the_client_waits(stdio::LISTENING_AGAIN - almost).await;
    client.request("tools/call", find()).await.unwrap();
    assert_eq!(listens(), 1, "not right away");
    assert!(!client.tools_changed());
    passes_once_the_client_waits(almost).await;
    soon(|| listens() == 2).await;
    assert!(client.tools_changed(), "it may have missed some");
    client.list_tools().await.unwrap();
    let grow = json!({"name": "grow"});
    client.request("tools/call", grow).await.unwrap();
    assert!(client.tools_changed());
}

#[tokio::test]
async fn only_newer_servers_say_how_long_their_tools_stay_the_same() {
    for (speaks, expected) in [(Speaking::Old, None), (Speaking::New, Some(700))] {
        let site = Site::that_speaks(speaks).await;
        let client = site.connect(None).await.unwrap();
        let listed = client.list_tools().await.unwrap();
        assert_eq!(listed.fresh_for_ms, expected, "{speaks:?}");
    }
}

async fn poll_once<T>(asked: impl Future<Output = T>) -> Option<T> {
    tokio::select! {
        biased;
        answer = asked => Some(answer),
        () = std::future::ready(()) => None,
    }
}

#[track_caller]
fn soon(is_so: impl Fn() -> bool) -> impl Future<Output = bool> {
    meh_testing::until(async move || is_so(), |is_so| *is_so)
}

#[tokio::test]
async fn a_program_is_told_when_nobody_waits_any_more() {
    for speaks in ["old", "new"] {
        let program = Program::that(speaks);
        let client = program.connect(None).await;
        let slow = || {
            let heard = program.heard().into_iter();
            heard.last().filter(|it| it["params"]["name"] == "slow")
        };
        tokio::select! {
            answer = client.request("tools/call", json!({"name": "slow"})) => panic!("{answer:?}"),
            _ = soon(|| slow().is_some()) => {}
        }
        let id = program.heard().last().unwrap()["id"].clone();
        let told = || program.heard().last().unwrap()["method"] == "notifications/cancelled";
        soon(told).await;
        let expected = json!({"requestId": id});
        assert_eq!(program.heard().last().unwrap()["params"], expected);
        client.request("tools/call", find()).await.unwrap();
        let heard = program.heard().into_iter();
        let cancels = heard.filter(|it| it["method"] == "notifications/cancelled");
        assert_eq!(
            cancels.count(),
            1,
            "{speaks}: what was answered isn't cancelled"
        );
    }
}

#[tokio::test]
async fn an_address_that_gave_a_session_is_told_when_its_over() {
    for (speaks, times) in [(Speaking::Old, 1), (Speaking::New, 0)] {
        let site = Site::that_speaks(speaks).await;
        let client = site.connect(None).await.unwrap();
        assert_eq!(client.has_a_session(), times == 1);
        client.end().await;
        let web = site.web.lock().unwrap();
        assert_eq!(web.ended.len(), times);
        for headers in &web.ended {
            assert_eq!(headers["mcp-session-id"], "s1");
            assert_eq!(headers["mcp-protocol-version"], "2025-06-18");
            assert_eq!(headers["x-key"], "hush");
        }
    }
}

#[tokio::test]
async fn an_address_is_hung_up_on_and_an_older_one_is_told_too() {
    for speaks in [Speaking::Old, Speaking::New] {
        let site = Site::that_speaks(speaks).await;
        let client = site.connect(None).await.unwrap();
        client.list_tools().await.unwrap();
        let began = site.web.lock().unwrap().began;
        site.set(|web| web.slow = Duration::from_secs(60));
        tokio::select! {
            answer = client.request("tools/call", find()) => panic!("{answer:?}"),
            _ = soon(|| site.web.lock().unwrap().began > began) => {}
        }
        soon(|| site.web.lock().unwrap().hung_up_on == 1).await;
        if speaks == Speaking::Old {
            let is_told = || site.methods().last().unwrap() == "notifications/cancelled";
            soon(is_told).await;
            let web = site.web.lock().unwrap();
            let (headers, asked) = web.heard.last().unwrap();
            assert_eq!(headers["mcp-session-id"], "s1");
            assert!(asked["params"]["requestId"].is_u64(), "{asked}");
        }
        site.set(|web| web.slow = Duration::ZERO);
        client.request("tools/call", find()).await.unwrap();
        if speaks == Speaking::New {
            assert!(
                !site
                    .methods()
                    .contains(&"notifications/cancelled".to_owned())
            );
        }
    }
}

#[tokio::test]
async fn what_somebody_added_never_replaces_what_mcp_itself_says() {
    let site = Site::that_speaks(Speaking::Old).await;
    let added = [
        ("Accept", "application/json"),
        ("Content-Type", "text/plain"),
        ("mcp-session-id", "stale"),
        ("MCP-Protocol-Version", "1999-01-01"),
        ("X-Key", "hush"),
    ];
    let _client = site.connect_with(&added, None).await.unwrap();
    let web = site.web.lock().unwrap();
    assert!(!web.heard.is_empty());
    for (headers, _) in &web.heard {
        assert_eq!(headers["accept"], "application/json, text/event-stream");
        assert_eq!(headers["content-type"], "application/json");
        assert_eq!(headers["x-key"], "hush");
        assert!(
            headers
                .values()
                .all(|its| its != "stale" && its != "1999-01-01")
        );
    }
}

#[tokio::test]
async fn a_sign_in_that_cant_be_sent_is_an_error_and_not_left_out() {
    let site = Site::that_speaks(Speaking::Old).await;
    let place = Place::Web(Address {
        hears: None,
        room: None,
        through: None,
        url: site.url.clone(),
        secrets: [("X-Key".to_owned(), "hush".to_owned())].into(),
        token: Some(Token {
            word: BEARER.to_owned(),
            value: "two\nlines".to_owned(),
        }),
        settings: "Settings",
    });
    let refused = Client::connect(&place, Hidden::default(), None).await;
    let why = refused.err().unwrap();
    assert_eq!(
        why.message,
        "its sign-in can't be sent. Sign in again in Settings"
    );
    assert_eq!(why.cause, Cause::NotLetIn);
    assert_eq!(site.methods(), [""; 0]);
}

#[test]
fn only_what_lets_you_in_is_taken_out_of_what_a_service_answers() {
    let secrets = [
        ("Authorization", "Bearer ntn-secret-1"),
        ("X-Api-Key", "sk-live-12345"),
        ("X-Workspace", "acme-website"),
        ("X-Token", "dev"),
    ];
    let secrets = secrets.map(|(name, value)| (name.to_owned(), value.to_owned()));
    let place = Place::Web(Address {
        hears: None,
        room: None,
        through: None,
        url: "https://mcp.acme.dev".to_owned(),
        secrets: secrets.into(),
        token: None,
        settings: "Settings",
    });
    let mut answer = json!({
        "text": "acme-website in dev, asked with ntn-secret-1",
        "keys": ["sk-live-12345", 12345, null],
        "sk-live-12345": true,
    });
    place.credentials().leave(&mut answer);
    let without = json!({
        "text": "acme-website in dev, asked with •••",
        "keys": ["•••", 12345, null],
        "•••": true,
    });
    assert_eq!(answer, without);
}
