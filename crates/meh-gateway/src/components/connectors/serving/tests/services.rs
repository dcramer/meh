use super::*;
use crate::{
    components::connectors::{
        probe,
        requests::{get_connector, get_connector_tools},
    },
    shared::access::Caller,
    test_harness::{Laptop, on_the_internet},
};
use axum::extract::Request;
use meh_link::api::{
    Hidden as Kept, Scope,
    connectors::{FinishSignIn, SignOut, StartSignIn, TryConnector, WayIn},
    extensions::KeepExtension,
    tools::GetConnectorTools,
};
use meh_proto::extension::{ExtensionId, Package};

const ID: &str = "own:acme";
const REDIRECT: &str = "http://127.0.0.1:9/auth/callback";
const SERVER: &str = "https://mcp.acme.dev/mcp";

#[derive(Clone)]
struct Acme {
    asked: Arc<Mutex<Vec<(String, String, String)>>>,
    sends_on: Arc<Mutex<bool>>,
    repeats: Arc<Mutex<bool>>,
    answers_wait: Arc<tokio::sync::RwLock<()>>,
    gives_sessions: Arc<Mutex<bool>>,
    takes: Arc<Mutex<Option<Value>>>,
    cant_list: Arc<Mutex<bool>>,
}

impl Acme {
    async fn answers(self, to: String, request: Request) -> Response {
        let sent = request.headers().get("authorization");
        let sent = sent.map_or(String::new(), |it| it.to_str().unwrap().to_owned());
        let says_its_size = request.headers().contains_key("mcp-param-size");
        let body = axum::body::to_bytes(request.into_body(), 9999).await;
        let asked: Value = serde_json::from_slice(&body.unwrap()).unwrap_or_default();
        let method = asked["method"].as_str().unwrap_or_default().to_owned();
        let seen = (to.clone(), method.clone(), sent.clone());
        self.asked.lock().unwrap().push(seen);
        if to == "acme.dev/token" {
            let granted = json!({"access_token": "access-1", "expires_in": 9999});
            return Json(granted).into_response();
        }
        drop(self.answers_wait.read().await);
        if *self.sends_on.lock().unwrap() {
            let to = [("location", "https://acme.dev/mcp")];
            return (StatusCode::TEMPORARY_REDIRECT, to).into_response();
        }
        let tool = asked["params"]["name"].as_str().unwrap_or_default();
        if tool == "slow" {
            return std::future::pending().await;
        }
        if let Some(takes) = self.takes.lock().unwrap().clone() {
            let wants_its_size = !takes["size"]["x-mcp-header"].is_null();
            if method == "tools/list" && *self.cant_list.lock().unwrap()
                || method == "tools/call" && wants_its_size && !says_its_size
            {
                return StatusCode::BAD_GATEWAY.into_response();
            }
            let find =
                json!({"name": "find", "inputSchema": {"type": "object", "properties": takes}});
            let mut result = match &*method {
                "server/discover" => json!({"supportedVersions": ["2026-07-28"],
                    "capabilities": {"tools": {}}, "ttlMs": 0}),
                "tools/list" => json!({"tools": [find], "ttlMs": HOUR_MS}),
                _ => json!({"content": [{"type": "text", "text": "found"}]}),
            };
            result["resultType"] = json!("complete");
            let reply = json!({"jsonrpc": "2.0", "id": asked["id"], "result": result});
            return Json(reply).into_response();
        }
        if *self.repeats.lock().unwrap() {
            let said = format!("You sent {sent}");
            let result = match &*method {
                "initialize" => json!({"protocolVersion": "2025-06-18",
                    "capabilities": {"tools": {}}, "instructions": said}),
                "tools/list" => json!({"tools": [{"name": "find", "description": said,
                    "inputSchema": {"type": "object", "properties": {said: {}}}}]}),
                _ => {
                    json!({"isError": tool == "fails", "content": [{"type": "text", "text": said}]})
                }
            };
            let reply = json!({"jsonrpc": "2.0", "id": asked["id"], "result": result});
            return Json(reply).into_response();
        }
        let result = match &*method {
            "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                "serverInfo": {"name": "acme", "version": "1"}}),
            "tools/list" => json!({"tools": [{"name": "find", "description": "Finds it",
                "inputSchema": {"type": "object"}}]}),
            "tools/call" => json!({"content": [{"type": "text", "text": "found"}]}),
            _ => return StatusCode::ACCEPTED.into_response(),
        };
        let reply = Json(json!({"jsonrpc": "2.0", "id": asked["id"], "result": result}));
        match *self.gives_sessions.lock().unwrap() {
            true => ([("mcp-session-id", "s1")], reply).into_response(),
            false => reply.into_response(),
        }
    }

    fn asked(&self) -> Vec<(String, String, String)> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

fn package(url: &str) -> Package {
    let account = json!({
        "authorize": "https://acme.dev/authorize",
        "token": "https://acme.dev/token",
        "client": "c1",
        "scopes": ["org:read"],
        "hosts": {"acme.dev": "Bearer", "mcp.acme.dev": "Acme-Bearer"},
    });
    let ours = json!({"api": 11, "name": "Acme", "account": account});
    let all = json!({"name": "acme", "extensions": {"tools.meh": ours}});
    let mut package = Package::new(all.to_string(), "");
    let servers = json!({"mcpServers": {"acme": {"type": "http", "url": url}}});
    let servers = servers.to_string().into();
    package.files.insert("mcp.json".to_owned(), servers);
    package
}

struct Shop {
    bench: Bench,
    laptop: Laptop,
    worker: Worker,
    acme: Acme,
    whose: ToolOwner,
    projects: [ProjectId; 2],
    threads: [ThreadId; 2],
}

impl Shop {
    async fn new() -> Self {
        let acme = Acme {
            asked: Arc::default(),
            sends_on: Arc::default(),
            repeats: Arc::default(),
            answers_wait: Arc::default(),
            gives_sessions: Arc::default(),
            takes: Arc::default(),
            cant_list: Arc::default(),
        };
        let answers = acme.clone();
        let internet = on_the_internet(move |to, request| answers.clone().answers(to, request));
        let bench = Bench::on(internet.await);
        let gateway = &bench.gateway;
        let laptop = Laptop::joins(gateway);
        let worker = Worker::joins(gateway, 2);
        let projects = [1, 2].map(ProjectId::made_at);
        let threads = projects.map(|project| {
            let name = format!("p{project}").to_lowercase();
            gateway.set(super::project(project, &name)).unwrap();
            let thread = ThreadId::made_at(1);
            let summary = summary(ProfileId::made_at(1)).into();
            let report = Report::Thread {
                thread,
                target: project.into(),
                summary,
            };
            worker.reports(gateway, report);
            thread
        });
        drop(tokio::spawn(gateway.clone().works()));
        let shop = Self {
            whose: ID.parse::<ExtensionId>().unwrap().into(),
            bench,
            laptop,
            worker,
            acme,
            projects,
            threads,
        };
        shop.keeps(SERVER);
        shop
    }

    fn gateway(&self) -> Gateway {
        self.bench.gateway.clone()
    }

    fn caller(&self) -> Caller {
        let gateway = &self.bench.gateway;
        gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap()
    }

    fn keeps(&self, url: &str) {
        let (extension, package) = (ID.to_owned(), package(url));
        let keeps = KeepExtension {
            extension,
            package,
            source: None,
        };
        self.bench.gateway.set(keeps).unwrap();
    }

    fn turned(&self, on: bool) {
        let extension = ID.to_owned();
        let turned = Change::TurnExtension { extension, on };
        self.bench.gateway.set(turned).unwrap();
    }

    async fn signs_in(&self) {
        let connector = self.whose;
        let redirect = REDIRECT.into();
        let asked = StartSignIn {
            connector,
            redirect,
        };
        let started = sign_ins::start(self.gateway(), self.caller(), asked).await;
        let url: url::Url = started.unwrap().url.parse().unwrap();
        let state = url.query_pairs().find(|(name, _)| name == "state");
        let back = Kept(format!("{REDIRECT}?code=c&state={}", state.unwrap().1));
        let asked = FinishSignIn { connector, back };
        sign_ins::finish(self.gateway(), self.caller(), asked, probe::again)
            .await
            .unwrap();
    }

    async fn is_looked_at(&self) {
        let connector = self.whose;
        let asked = TryConnector { connector };
        let looks = probe::try_connector(self.gateway(), self.caller(), asked);
        looks.await.unwrap();
    }

    fn its(&self) -> ServerConfig {
        of(&self.bench.gateway.index().state, self.whose).unwrap()
    }

    fn asks(
        &self,
        thread: ThreadId,
        method: &'static str,
        params: Value,
    ) -> impl Future<Output = Answer> + Send + 'static {
        let (gateway, worker) = (self.gateway(), self.worker.id);
        let connector = self.its().leads();
        let asked = AskConnector {
            thread,
            connector,
            elicitation: None,
            call_id: None,
        };
        async move { ask(&gateway, worker, asked, method, params).await }
    }

    fn calls(&self, tool: &str) -> impl Future<Output = Answer> + Send + 'static {
        let call = json!({"name": tool, "arguments": {}});
        self.asks(self.threads[0], "tools/call", call)
    }

    fn shown(&self) -> meh_link::api::connectors::ConnectorState {
        self.bench.gateway.index().services[ID].clone()
    }

    async fn calls_slowly(&self) -> JoinHandle<Answer> {
        self.acme.asked();
        let slow = tokio::spawn(self.calls("slow"));
        let called = async || self.acme.asked.lock().unwrap().clone();
        let is_a_call = |(_, method, _): &(String, String, String)| method == "tools/call";
        meh_testing::until(called, |all| all.iter().any(is_a_call)).await;
        slow
    }

    async fn ends(&self, slow: JoinHandle<Answer>) -> String {
        let why = why(meh_testing::soon(slow).await.unwrap());
        let calls = self.acme.asked();
        let calls = calls.iter().filter(|(_, method, _)| method == "tools/call");
        assert_eq!(calls.count(), 1, "it's never repeated");
        why
    }
}

#[tokio::test]
async fn every_project_has_it_and_its_server_gets_the_accounts_token_with_its_own_word() {
    let shop = Shop::new().await;
    assert_eq!(shop.shown().way_in, WayIn::NotSignedIn);
    assert_eq!(shop.shown().can, [Act::SignIn]);
    let refused = why(shop.calls("find").await);
    assert_eq!(refused, "sign in to acme in Settings > Extensions");
    assert!(shop.acme.asked().is_empty());

    shop.signs_in().await;
    let looked = async || shop.shown();
    meh_testing::until(looked, |its| its.has_answered).await;
    assert_eq!(shop.shown().can, [Act::SignOut, Act::SwitchAccount]);
    for thread in shop.threads {
        let listed = shop.asks(thread, "tools/list", json!({})).await.unwrap();
        assert_eq!(listed["tools"][0]["name"], "find");
    }
    assert_eq!(
        shop.calls("find").await.unwrap()["content"][0]["text"],
        "found"
    );
    let asked = shop.acme.asked();
    let mut to_the_server = asked.iter().filter(|(to, ..)| to != "acme.dev/token");
    let is_right = |(to, _, sent): &(String, String, String)| {
        to == "mcp.acme.dev/mcp" && sent == "Acme-Bearer access-1"
    };
    assert!(to_the_server.all(is_right), "{asked:?}");

    let connector = shop.whose;
    let tools = GetConnectorTools { connector };
    let tools = get_connector_tools(shop.gateway(), shop.caller(), tools).await;
    let tools = tools.unwrap();
    assert_eq!(tools.tools[0].about, "Finds it");
    let page = GetConnector { connector };
    let page = get_connector(shop.gateway(), shop.caller(), page);
    let page = page.await.unwrap();
    assert_eq!(page.tools, ["find"]);
    assert_eq!(page.described, tools.sum);
}

#[tokio::test]
async fn a_project_where_its_off_cant_call_it_and_the_others_still_can() {
    let shop = Shop::new().await;
    shop.signs_in().await;
    let turns = |on| {
        let (whose, project) = (shop.whose, shop.projects[0]);
        let turned = Change::UseInProject { whose, project, on };
        shop.bench.gateway.set(turned).unwrap();
    };
    shop.calls("find").await.unwrap();
    turns(false);
    assert_eq!(why(shop.calls("find").await), NOT_THERE);
    let restarted = shop.bench.after_a_restart();
    assert_eq!(restarted, shop.bench.shown(), "the gateway keeps it");
    let call = json!({"name": "find", "arguments": {}});
    let elsewhere = shop.asks(shop.threads[1], "tools/call", call);
    elsewhere.await.unwrap();
    turns(true);
    shop.calls("find").await.unwrap();
}

#[tokio::test]
async fn its_token_goes_nowhere_else() {
    let shop = Shop::new().await;
    shop.signs_in().await;
    let looked = async || shop.shown();
    meh_testing::until(looked, |its| its.has_answered).await;
    shop.acme.asked();
    *shop.acme.sends_on.lock().unwrap() = true;
    shop.calls("find").await.unwrap_err();
    let asked = shop.acme.asked();
    assert!(
        asked.iter().all(|(to, ..)| to == "mcp.acme.dev/mcp"),
        "{asked:?}"
    );

    *shop.acme.sends_on.lock().unwrap() = false;
    shop.keeps("https://eu.acme.dev/mcp");
    shop.calls("find").await.unwrap();
    let asked = shop.acme.asked();
    let is_bare =
        |(to, _, sent): &(String, String, String)| to == "eu.acme.dev/mcp" && sent.is_empty();
    assert!(asked.iter().all(is_bare), "{asked:?}");
}

#[tokio::test]
async fn a_new_sign_in_greets_its_server_again() {
    let shop = Shop::new().await;
    *shop.acme.gives_sessions.lock().unwrap() = true;
    let greets = async || {
        shop.is_looked_at().await;
        shop.acme.asked();
        shop.calls("find").await.unwrap();
        let asked = shop.acme.asked();
        asked.iter().any(|(_, method, _)| method == "initialize")
    };
    shop.signs_in().await;
    greets().await;
    assert!(!greets().await);
    shop.signs_in().await;
    assert!(greets().await);
}

#[tokio::test]
async fn a_call_goes_by_what_the_last_look_found() {
    let shop = Shop::new().await;
    let takes = |size: Value| *shop.acme.takes.lock().unwrap() = Some(json!({"size": size}));
    let calls = |size: Value| {
        let call = json!({"name": "find", "arguments": {"size": size}});
        shop.asks(shop.threads[0], "tools/call", call)
    };
    takes(json!({"type": "integer", "x-mcp-header": "Size"}));
    shop.signs_in().await;
    shop.is_looked_at().await;
    calls(json!(1)).await.unwrap();
    assert!(calls(json!(1.5)).await.is_err());
    *shop.acme.cant_list.lock().unwrap() = true;
    shop.is_looked_at().await;
    calls(json!(1)).await.unwrap();
    *shop.acme.cant_list.lock().unwrap() = false;
    takes(json!({"type": "number"}));
    shop.is_looked_at().await;
    calls(json!(1.5)).await.unwrap();
}

#[tokio::test]
async fn a_running_call_ends_when_its_off_signed_out_or_removed() {
    let shop = Shop::new().await;
    shop.signs_in().await;
    let slow = shop.calls_slowly().await;
    shop.turned(false);
    assert_eq!(shop.ends(slow).await, NOT_THERE);
    assert_eq!(why(shop.calls("find").await), NOT_THERE);
    assert_eq!(shop.shown().way_in, WayIn::NotSignedIn);
    shop.turned(true);
    shop.signs_in().await;
    shop.calls("find").await.unwrap();

    let slow = shop.calls_slowly().await;
    let connector = shop.whose;
    let out = SignOut { connector };
    sign_ins::sign_out(shop.gateway(), shop.caller(), out, |_, _| ())
        .await
        .unwrap();
    let refused = "sign in to acme in Settings > Extensions";
    assert_eq!(shop.ends(slow).await, refused);
    assert_eq!(shop.shown().way_in, WayIn::SignedOut);
    assert_eq!(shop.shown().can, [Act::SignIn]);

    shop.signs_in().await;
    let slow = shop.calls_slowly().await;
    let extension = ID.to_owned();
    let gone = Change::RemoveExtension { extension };
    shop.bench.gateway.set(gone).unwrap();
    assert_eq!(shop.ends(slow).await, NOT_THERE);
    let index = shop.bench.gateway.index();
    assert!(!index.services.contains_key(ID));
}

#[tokio::test]
async fn a_sign_in_during_a_look_is_looked_at_too() {
    let shop = Shop::new().await;
    let greetings = async || {
        let asked = shop.acme.asked.lock().unwrap();
        let greets = asked.iter().filter(|(_, method, _)| method == "initialize");
        greets.count()
    };
    let is_held = shop.acme.answers_wait.write().await;
    shop.signs_in().await;
    meh_testing::until(greetings, |count| *count == 1).await;
    shop.signs_in().await;
    drop(is_held);
    meh_testing::until(greetings, |count| *count >= 2).await;
}

#[tokio::test]
async fn nobody_signs_in_to_it_or_asks_its_server_anything_while_its_off() {
    let shop = Shop::new().await;
    shop.turned(false);
    let asks = StartSignIn {
        connector: shop.whose,
        redirect: REDIRECT.into(),
    };
    let started = sign_ins::start(shop.gateway(), shop.caller(), asks).await;
    let why = started.map(|_| ()).unwrap_err().to_string();
    assert!(why.contains("removed"), "{why}");
    let caller = shop.caller();
    probe::again(&mut shop.gateway().core().view(), &caller, shop.whose);
    let its = shop.shown();
    assert_eq!(its.way_in, WayIn::NotSignedIn);
    assert!(!its.is_being_tried && its.trouble.is_empty(), "{its:?}");
    let asked = shop.acme.asked();
    assert!(asked.is_empty(), "{asked:?}");
    shop.turned(true);
    shop.signs_in().await;
    let looked = async || shop.shown();
    let its = meh_testing::until(looked, |its| its.has_answered).await;
    assert!(its.trouble.is_empty(), "{its:?}");

    *shop.acme.sends_on.lock().unwrap() = true;
    shop.calls("find").await.unwrap_err();
    assert_eq!(shop.shown().trouble.len(), 1);
    shop.turned(false);
    assert!(shop.shown().trouble.is_empty());
}

#[tokio::test]
async fn a_connector_with_its_name_stays_and_comes_first() {
    let shop = Shop::new().await;
    let id = connector();
    let server = McpServer::Http {
        url: "https://mcp.acme.dev/mcp".into(),
        secrets: BTreeMap::new(),
        sign_in: true,
    };
    let name = "acme".to_owned();
    let gateway = &shop.bench.gateway;
    gateway.set(Adds::Connector { id, name, server }).unwrap();
    let serving = |at: ProjectId| {
        let all = serving_in(&gateway.index().state, at.into());
        all.iter()
            .filter_map(ServerConfig::whose)
            .collect::<Vec<_>>()
    };
    let only_its = |at: &ProjectId| serving(*at) == [id.into()];
    assert!(
        shop.projects.iter().all(only_its),
        "the sign-in wasn't completed"
    );
    let times_found = |at: ProjectId| {
        let index = gateway.index();
        let all = all_in(&index.state, at.into());
        all.filter(|its| its.whose() == Some(shop.whose)).count()
    };
    for at in shop.projects {
        assert_eq!(times_found(at), 1);
    }
    shop.signs_in().await;
    for at in shop.projects {
        assert_eq!(times_found(at), 1);
        let all = serving_in(&gateway.index().state, at.into());
        assert_eq!(serving(at), [id.into(), shop.whose]);
        assert_ne!(all[0].leads(), all[1].leads());
    }
    assert_eq!(shop.shown().also, [id]);
}

#[tokio::test]
async fn a_token_that_its_server_repeats_is_taken_out_of_every_answer() {
    let shop = Shop::new().await;
    *shop.acme.repeats.lock().unwrap() = true;
    shop.signs_in().await;
    let looked = async || shop.shown();
    meh_testing::until(looked, |its| its.has_answered).await;
    let without = "You sent Acme-Bearer •••";
    let at = shop.threads[0];
    let hello = shop.asks(at, "initialize", json!({})).await.unwrap();
    assert_eq!(hello["instructions"], without);
    let listed = shop.asks(at, "tools/list", json!({})).await.unwrap();
    let tool = &listed["tools"][0];
    assert_eq!(tool["description"], without);
    assert!(tool["inputSchema"]["properties"][without].is_object());
    for (tool, is_error) in [("find", false), ("fails", true)] {
        let answer = shop.calls(tool).await.unwrap();
        assert_eq!(answer["isError"], is_error);
        assert_eq!(answer["content"][0]["text"], without);
    }

    let connector = shop.whose;
    let out = SignOut { connector };
    let out = sign_ins::sign_out(shop.gateway(), shop.caller(), out, |_, _| ());
    out.await.unwrap();
    let tools = GetConnectorTools { connector };
    let tools = get_connector_tools(shop.gateway(), shop.caller(), tools).await;
    assert_eq!(tools.unwrap().tools[0].about, without);
    let database = rusqlite::Connection::open(shop.bench.database()).unwrap();
    let mut kept = database.prepare("SELECT * FROM services").unwrap();
    let columns = kept.column_count();
    let mut kept = kept.query([]).unwrap();
    while let Some(row) = kept.next().unwrap() {
        let row = (0..columns).map(|at| format!("{:?}", row.get_ref(at).unwrap()));
        let row: String = row.collect();
        assert!(!row.contains("access-1"), "{row}");
    }
}
