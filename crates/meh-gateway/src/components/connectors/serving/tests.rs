mod services;

use super::*;
use crate::{
    base::secrets::SecretId,
    components::spaces::tests::{keep_space, owned_by},
    test_harness::{Adds, Bench, Worker, connector, project, summary},
};
use axum::{
    Json, Router,
    body::Body,
    http::{HeaderMap, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
    routing::post,
};
use meh_link::api::{
    Report, SpaceSummary, WorkerInfo,
    connectors::{Act, ConnectorState, GetConnector, RemoveConnector},
    settings::{Change, Grouped},
};
use meh_link::shared::{LegacyScope, ProjectScope};
use meh_proto::id::{ConnectorId, ProfileId, ProjectId, SpaceId};
use std::{
    pin::Pin,
    task::{Context, Poll},
};
use tokio::{net::TcpListener, task::JoinHandle};

const KEY: &str = "ntn-secret-4f2a";
const HOUR_MS: u64 = 60 * 60 * 1000;

struct Leaves;

impl futures_core::Stream for Leaves {
    type Item = std::io::Result<Vec<u8>>;

    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(Some(Err(std::io::Error::other("it left"))))
    }
}

#[derive(Default)]
struct Seen {
    calls: Vec<(String, String)>,
    forgets_once: bool,
    greets: usize,
    sessions: Vec<String>,
    baggage: Vec<String>,
    ended: Vec<String>,
    renewals: usize,
    turns_away: bool,
    cant_renew: bool,
    refuses: Option<&'static str>,
    forbids: bool,
}

#[derive(Clone)]
struct Service {
    port: u16,
    seen: Arc<Mutex<Seen>>,
    lets_go: Arc<Semaphore>,
    greets: Arc<Semaphore>,
}

impl Service {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let service = Self {
            port: listener.local_addr().unwrap().port(),
            seen: Arc::default(),
            lets_go: Arc::new(Semaphore::new(0)),
            greets: Arc::new(Semaphore::new(1000)),
        };
        let (answers, renews, ends) = (service.clone(), service.clone(), service.clone());
        let router = Router::new()
            .route(
                "/mcp",
                post(async move |headers: HeaderMap, Json(asked): Json<Value>| {
                    answers.answers(&headers, &asked).await
                })
                .delete(async move |headers: HeaderMap| ends.ends(&headers)),
            )
            .route("/token", post(async move || renews.renews()));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        service
    }

    fn at(&self) -> String {
        format!("http://0.0.0.0:{}/mcp", self.port)
    }

    fn ends(&self, headers: &HeaderMap) {
        let session = headers["mcp-session-id"].to_str().unwrap().to_owned();
        self.seen.lock().unwrap().ended.push(session);
    }

    async fn answers(&self, headers: &HeaderMap, asked: &Value) -> Response {
        let key = headers.get("authorization").and_then(|it| it.to_str().ok());
        let key = key.unwrap_or_default().to_owned();
        let method = asked["method"].as_str().unwrap();
        let tool = asked["params"]["name"].as_str().unwrap_or_default();
        {
            let mut seen = self.seen.lock().unwrap();
            if seen.turns_away {
                return StatusCode::UNAUTHORIZED.into_response();
            }
            if method == "tools/call" && Some(&*key) == seen.refuses {
                seen.calls.push((tool.to_owned(), key));
                return StatusCode::UNAUTHORIZED.into_response();
            }
            if method == "tools/call" && seen.forbids {
                return StatusCode::FORBIDDEN.into_response();
            }
            match method {
                "tools/call" => {
                    seen.calls.push((tool.to_owned(), key.clone()));
                    let told = asked["params"]["_meta"]["baggage"].as_str();
                    seen.baggage.push(told.unwrap().to_owned());
                    let session = headers["mcp-session-id"].to_str().unwrap();
                    seen.sessions.push(session.to_owned());
                }
                "initialize" => seen.greets += 1,
                _ => {}
            }
            if tool == "forgotten" && std::mem::take(&mut seen.forgets_once) {
                return StatusCode::NOT_FOUND.into_response();
            }
        }
        let session = format!("s{}", self.seen.lock().unwrap().greets);
        if method == "initialize" {
            self.greets.acquire().await.unwrap().forget();
        }
        if tool == "leaves-later" {
            self.lets_go.acquire().await.unwrap().forget();
        }
        let tools = ["find", "slow", "leaves"];
        let tools = tools.map(|name| json!({"name": name, "inputSchema": {"type": "object"}}));
        let result = match (method, tool) {
            ("initialize", _) => json!({"protocolVersion": "2025-06-18",
                "capabilities": {"tools": {}, "resources": {}}, "instructions": "Look first.",
                "serverInfo": {"name": "tracker", "version": "1"}}),
            ("tools/list", _) => json!({"tools": tools}),
            ("tools/call", "slow") => std::future::pending().await,
            ("tools/call", "breaks-off") => return "{\"jsonrpc\": ".into_response(),
            ("tools/call", "is-cut-off") => {
                return (StatusCode::BAD_GATEWAY, "no answer").into_response();
            }
            ("tools/call", "leaves" | "leaves-later") => {
                let kind = [(CONTENT_TYPE, "application/json")];
                return (kind, Body::from_stream(Leaves)).into_response();
            }
            ("tools/call", _) => json!({"content": [{"type": "text", "text": "found"}]}),
            ("resources/read", _) => json!({"contents": [{"uri": "a://b", "text": "read"}]}),
            _ => return StatusCode::ACCEPTED.into_response(),
        };
        let session = [("mcp-session-id", session)];
        let answer = json!({"jsonrpc": "2.0", "id": asked["id"], "result": result});
        (session, Json(answer)).into_response()
    }

    fn renews(&self) -> Response {
        let mut seen = self.seen.lock().unwrap();
        seen.renewals += 1;
        if seen.cant_renew {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        Json(
            json!({"access_token": "access-new", "refresh_token": "refresh-new",
            "expires_in": 3600}),
        )
        .into_response()
    }

    fn called(&self) -> Vec<String> {
        let seen = self.seen.lock().unwrap();
        seen.calls.iter().map(|(tool, _)| tool.clone()).collect()
    }
}

struct Office {
    bench: Bench,
    workers: [Worker; 2],
    service: Service,
    thread: ThreadId,
    elsewhere: ThreadId,
}

impl Office {
    async fn with(sign_in: bool) -> Self {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let workers = [2, 3].map(|at| Worker::joins(gateway, at));
        let service = Service::start().await;
        let [api, private] = [1, 2].map(ProjectId::made_at);
        gateway.set(project(api, "api")).unwrap();
        gateway.set(project(private, "private")).unwrap();
        let secrets = [("Authorization".to_owned(), "KEY".to_owned())];
        let server = McpServer::Http {
            url: service.at(),
            secrets: secrets.into_iter().filter(|_| !sign_in).collect(),
            sign_in,
        };
        let (id, name) = (connector(), "Tracker".to_owned());
        gateway.set(Adds::Connector { id, name, server }).unwrap();
        let work = || Some("Work".to_owned());
        gateway
            .set(Change::UseIn {
                whose: connector().into(),
                from: ProjectScope::default(),
                used_in: LegacyScope::Group("Work".to_owned()).into(),
            })
            .unwrap();
        let (id, group) = (api, work());
        gateway
            .set(Change::Group {
                of: Grouped::Project(id),
                group,
            })
            .unwrap();
        drop(tokio::spawn(gateway.clone().works()));
        let [thread, elsewhere] = [1, 2].map(ThreadId::made_at);
        for (thread, project) in [(thread, api), (elsewhere, private)] {
            let summary = summary(ProfileId::made_at(1)).into();
            let report = Report::Thread {
                thread,
                target: project.into(),
                summary,
            };
            workers[0].reports(gateway, report);
        }
        let office = Self {
            bench,
            workers,
            service,
            thread,
            elsewhere,
        };
        if !sign_in {
            let name = "KEY".to_owned();
            let connector = connector();
            let id = SecretId::Connector { connector, name };
            office.bench.is_given(&id, KEY).unwrap();
        }
        office
    }

    async fn new() -> Self {
        Self::with(false).await
    }

    fn holds_a_session(&self, ends_ms: u64, refresh: Option<&str>) {
        self.holds_a_session_at(self.service.at(), ends_ms, refresh);
    }

    fn holds_a_session_at(&self, server: String, ends_ms: u64, refresh: Option<&str>) {
        let at = format!("http://127.0.0.1:{}", self.service.port);
        let session = json!({
            "server": server, "who": null,
            "client": {"id": "meh", "secret": null, "sends_secret_in_body": true,
                "token_endpoint": format!("{at}/token"), "revocation_endpoint": null},
            "tokens": {"access": "access-old", "refresh": refresh, "ends_ms": ends_ms},
        });
        let connector = connector();
        let id = SecretId::SignIn {
            whose: connector.into(),
        };
        let mut core = self.bench.gateway.core();
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            Ok(step.secrets().set(&id, session.to_string(), None)?)
        })
        .unwrap();
    }

    fn leads(&self) -> String {
        let settings = self.bench.gateway.index().state;
        of(&settings, connector().into()).unwrap().leads()
    }

    async fn asks(&self, by: usize, thread: ThreadId, method: &str, params: Value) -> Answer {
        let worker = self.workers[by].id;
        let connector = self.leads();
        let asked = AskConnector {
            thread,
            connector,
            elicitation: None,
            call_id: None,
        };
        ask(&self.bench.gateway, worker, asked, method, params).await
    }

    async fn calls(&self, tool: &str) -> Answer {
        let call = json!({"name": tool, "arguments": {}});
        self.asks(0, self.thread, "tools/call", call).await
    }

    fn shown(&self) -> ConnectorState {
        self.bench.gateway.index().connectors[&connector()].clone()
    }

    fn told(&self) -> ConnectorUse {
        let core = self.bench.gateway.core();
        let index = &core.index;
        let serving = of(&index.state, connector().into()).unwrap();
        let services = &core.parts.connectors.services;
        services.use_of(&serving)
    }

    fn calls_in_the_background(&self, tool: &str) -> JoinHandle<Answer> {
        let (gateway, worker) = (self.bench.gateway.clone(), self.workers[0].id);
        let (thread, connector) = (self.thread, self.leads());
        let asked = AskConnector {
            thread,
            connector,
            elicitation: None,
            call_id: None,
        };
        let params = json!({"name": tool, "arguments": {}});
        tokio::spawn(async move { ask(&gateway, worker, asked, "tools/call", params).await })
    }

    async fn until_called(&self, tool: &str) {
        let called = async || self.service.called();
        meh_testing::until(called, |all| all.iter().any(|it| it == tool)).await;
    }
}

pub fn one_that_turns_you_away(serving: &ServerConfig) -> Services {
    let refused = Refusal {
        cause: mcp::Cause::NotLetIn,
        ..Refusal::from("it says no")
    };
    let mut its = Known::default();
    its.tried.failed(9, &refused);
    Services {
        known: [(serving.key(), its)].into(),
        ..Services::default()
    }
}

#[test]
fn one_that_turned_you_away_is_looked_at_when_the_gateway_starts_in_case_it_has_a_sign_in() {
    let bench = Bench::new();
    let server = McpServer::Http {
        url: "http://0.0.0.0:1/mcp".to_owned(),
        secrets: BTreeMap::new(),
        sign_in: false,
    };
    let (id, name) = (connector(), "mild".to_owned());
    bench
        .gateway
        .set(Adds::Connector { id, name, server })
        .unwrap();
    let serving = of(&bench.gateway.index().state, id.into()).unwrap();
    let mut core = bench.gateway.core();
    core.parts.connectors.services = one_that_turns_you_away(&serving);
    crate::components::connectors::show(&mut core.view());
    assert!(core.view().index().connectors[&id].is_being_tried);
}

fn why(answer: Answer) -> String {
    answer.unwrap_err().for_whoever_called().message
}

#[tokio::test]
async fn the_gateway_calls_a_service_with_its_key_and_keeps_how_it_went() {
    let office = Office::new().await;
    let hello = office.asks(0, office.thread, "initialize", json!({})).await;
    assert_eq!(hello.unwrap()["instructions"], "Look first.");
    let listed = office.asks(0, office.thread, "tools/list", json!({})).await;
    assert_eq!(listed.unwrap()["tools"][0]["name"], "find");
    let found = office.calls("find").await.unwrap();
    assert_eq!(found["content"][0]["text"], "found");
    let read = json!({"uri": "a://b"});
    let read = office.asks(0, office.thread, "resources/read", read).await;
    assert_eq!(read.unwrap()["contents"][0]["text"], "read");
    let called = office.service.seen.lock().unwrap().calls.clone();
    assert_eq!(called, [("find".to_owned(), KEY.to_owned())]);

    let told = office.told();
    assert_eq!(told.tools, ["find", "slow", "leaves"]);
    assert_eq!(told.problem, None);
    assert!(office.bench.gateway.index().connectors[&connector()].has_answered);

    let again = office.bench.opened_again();
    let services = again.core().parts.connectors.services.clone();
    let before = &office.bench.gateway.core().parts.connectors.services;
    assert_eq!(services, *before, "a restart forgets none of it");
}

#[tokio::test]
async fn a_service_can_tell_the_threads_of_one_connection_apart() {
    let office = Office::new().await;
    office.calls("find").await.unwrap();
    let call = json!({"name": "find", "arguments": {}});
    let other = ThreadId::made_at(77);
    let mut child = summary(ProfileId::made_at(1));
    child.parent = Some(office.thread);
    let report = Report::Thread {
        thread: other,
        target: office.bench.gateway.index().threads[&office.thread].target,
        summary: child.into(),
    };
    office.workers[0].reports(&office.bench.gateway, report);
    office.asks(0, other, "tools/call", call).await.unwrap();
    office.calls("find").await.unwrap();
    let seen = office.service.seen.lock().unwrap();
    assert!(seen.sessions.iter().all(|one| *one == seen.sessions[0]));
    assert_eq!(seen.baggage[0], seen.baggage[2]);
    assert_ne!(seen.baggage[0], seen.baggage[1]);
    let parent = seen.baggage[0].strip_prefix("gen_ai.conversation.id=");
    let parent = format!(",gen_ai.conversation.parent_id={}", parent.unwrap());
    assert!(seen.baggage[1].ends_with(&parent));
}

#[tokio::test]
async fn a_call_that_works_doesnt_write_again_what_the_service_can_do() {
    let office = Office::new().await;
    let hello = office.asks(0, office.thread, "initialize", json!({})).await;
    let listed = office.asks(0, office.thread, "tools/list", json!({})).await;
    assert!(hello.is_ok() && listed.is_ok());
    let database = office.bench.refuse("INSERT ON learned");
    office.bench.gateway.with(|core| {
        let services = &mut core.parts.connectors.services;
        services
            .known
            .values_mut()
            .for_each(|its| its.tried = ConnectionStatus::default());
    });
    let forget = "UPDATE services SET tried = '{}'";
    database.execute(forget, []).unwrap();
    office.calls("find").await.unwrap();
    let one = "SELECT tried, learned FROM services JOIN learned ON service = key";
    let kept = database.query_row(one, [], |row| <(String, String)>::try_from(row));
    let (tried, learned) = kept.unwrap();
    assert!(tried.contains("worked_ms"), "{tried}");
    assert!(learned.contains("Look first."), "{learned}");
}

#[tokio::test]
async fn only_a_thread_there_whose_project_has_it_gets_to_a_service() {
    let office = Office::new().await;
    let find = || json!({"name": "find", "arguments": {}});
    for (method, params) in [("tools/list", json!({})), ("tools/call", find())] {
        let another_device = office.asks(1, office.thread, method, params.clone()).await;
        let refused = why(another_device);
        assert_eq!(refused, "this device doesn't run that thread", "{method}");
        let another_project = office.asks(0, office.elsewhere, method, params).await;
        assert_eq!(why(another_project), NOT_THERE, "{method}");
    }
    let refused = office.asks(0, office.thread, "logging/setLevel", json!({}));
    assert_eq!(refused.await.unwrap_err().code, rpc::NO_METHOD);
    assert!(office.service.called().is_empty());
}

#[tokio::test]
async fn a_space_calls_a_connector_only_while_a_linked_project_of_its_group_has_it() {
    let office = Office::new().await;
    let gateway = &office.bench.gateway;
    let index = gateway.index();
    let project_of = |thread| index.threads[&thread].target.project().unwrap();
    let [api, private] = [office.thread, office.elsewhere].map(project_of);
    let uses = |state: &mut Settings, used_in: LegacyScope| {
        state.connectors.get_mut(&connector()).unwrap().used_in = used_in.into();
    };
    office
        .bench
        .edits(|state| uses(state, LegacyScope::Project(api)))
        .unwrap();
    let (space, thread) = (SpaceId::made_at(1), ThreadId::made_at(3));
    let links = |group: Option<&str>, linked: &[ProjectId]| {
        let its = SpaceSummary {
            thread_id: thread,
            group: group.map(str::to_owned),
            linked_projects: linked.iter().copied().collect(),
            ..owned_by(office.workers[0].id)
        };
        keep_space(gateway, space, &its);
    };
    links(Some("Work"), &[]);
    let report = Report::Thread {
        thread,
        target: space.into(),
        summary: summary(ProfileId::made_at(1)).into(),
    };
    office.workers[0].reports(gateway, report);
    let find = || json!({"name": "find", "arguments": {}});
    let calls = async |by| office.asks(by, thread, "tools/call", find()).await;
    assert_eq!(why(calls(0).await), NOT_THERE, "nothing is linked");

    links(Some("Work"), &[api]);
    calls(0).await.unwrap();
    let another_device = why(calls(1).await);
    assert_eq!(another_device, "this device doesn't run that thread");
    links(Some("Work"), &[]);
    assert_eq!(why(calls(0).await), NOT_THERE, "it was unlinked");

    links(None, &[private]);
    office
        .bench
        .edits(|state| uses(state, LegacyScope::Project(private)))
        .unwrap();
    calls(0).await.unwrap();
    office
        .bench
        .edits(|state| state.projects.get_mut(&private).unwrap().group = Some("Work".into()))
        .unwrap();
    assert_eq!(why(calls(0).await), NOT_THERE, "its project left the group");
    let kept = gateway.index().spaces[&space].linked_projects.clone();
    assert!(kept.is_empty(), "the link went too");
    assert_eq!(office.service.called(), ["find", "find"]);
}

#[tokio::test]
async fn a_call_never_goes_to_another_connector_with_the_same_name() {
    let office = Office::new().await;
    office.calls("find").await.unwrap();
    let began_with = office.leads();
    let asks = async |office: &Office| {
        let (thread, connector) = (office.thread, began_with.clone());
        let asked = AskConnector {
            thread,
            connector,
            elicitation: None,
            call_id: None,
        };
        let (gateway, worker) = (&office.bench.gateway, office.workers[0].id);
        let find = json!({"name": "find", "arguments": {}});
        why(ask(gateway, worker, asked, "tools/call", find).await)
    };
    let add = |id: ConnectorId, at: String| Adds::Connector {
        id,
        name: "Tracker".to_owned(),
        server: McpServer::Http {
            url: at,
            secrets: BTreeMap::new(),
            sign_in: false,
        },
    };
    let gateway = office.bench.gateway.clone();
    let moved = add(connector(), format!("{}?moved", office.service.at()));
    gateway.set(moved).unwrap();
    assert_eq!(asks(&office).await, NOT_THERE, "it leads elsewhere");
    let gone = RemoveConnector {
        connector: connector(),
    };
    gateway.set(gone).unwrap();
    assert_eq!(asks(&office).await, NOT_THERE);
    let another = add(ConnectorId::made_at(9), office.service.at());
    gateway.set(another).unwrap();
    assert_eq!(asks(&office).await, NOT_THERE, "another took its name");
    assert_eq!(office.service.called(), ["find"]);
}

#[tokio::test]
async fn an_expired_token_is_renewed_first_and_one_that_cant_be_asks_for_a_sign_in() {
    let office = Office::with(true).await;
    office.holds_a_session(now_ms() - 1, Some("refresh-old"));
    office.calls("find").await.unwrap();
    let paid = {
        let seen = office.service.seen.lock().unwrap();
        assert_eq!(seen.renewals, 1);
        seen.calls[0].1.clone()
    };
    assert_eq!(paid, "Bearer access-new");

    office.holds_a_session(now_ms() - 1, None);
    let refused = why(office.calls("find").await);
    assert_eq!(refused, "sign in to Tracker in Settings, under Connectors");
    office.holds_a_session(now_ms() + HOUR_MS, None);
    office.service.seen.lock().unwrap().turns_away = true;
    let refused = why(office.calls("find").await);
    assert!(refused.contains("you aren't allowed in"), "{refused}");
    assert_eq!(office.told().problem, None, "it's about the sign-in");
    assert!(office.shown().can.contains(&Act::SignIn));
}

#[tokio::test]
async fn a_check_that_isnt_let_in_asks_for_a_sign_in_and_tells_of_no_other_trouble() {
    let office = Office::with(true).await;
    office.holds_a_session(now_ms() + HOUR_MS, Some("refresh-old"));
    office.service.seen.lock().unwrap().turns_away = true;
    let looked = look_again(&office.bench.gateway, connector().into());
    assert!(looked.await.is_ok());
    let shown = office.shown();
    assert!(shown.can.contains(&Act::SignIn));
    assert_eq!(shown.trouble, []);
    assert_eq!(office.service.seen.lock().unwrap().renewals, 1);
    office.service.seen.lock().unwrap().turns_away = false;
    let looked = look_again(&office.bench.gateway, connector().into());
    assert!(looked.await.is_ok());
    assert!(!office.shown().can.contains(&Act::SignIn));
}

#[tokio::test]
async fn a_refused_token_is_renewed_for_the_next_call_which_greets_again() {
    let office = Office::with(true).await;
    office.holds_a_session(now_ms() + HOUR_MS, Some("refresh-old"));
    office.service.seen.lock().unwrap().refuses = Some("Bearer access-old");
    let refused = why(office.calls("find").await);
    assert!(refused.contains("you aren't allowed in"), "{refused}");
    office.calls("find").await.unwrap();
    let seen = office.service.seen.lock().unwrap();
    let sent = ["Bearer access-old", "Bearer access-new"];
    let sent = sent.map(|sent| ("find".to_owned(), sent.to_owned()));
    assert_eq!(seen.calls, sent, "neither is sent twice");
    assert_eq!((seen.greets, seen.renewals), (2, 1));
    drop(seen);
    assert!(!office.shown().can.contains(&Act::SignIn));
}

#[tokio::test]
async fn a_look_has_a_session_of_its_own_and_ends_it() {
    let office = Office::with(false).await;
    office.calls("find").await.unwrap();
    for _ in 0..2 {
        let looks = look_again(&office.bench.gateway, connector().into());
        looks.await.unwrap();
    }
    office.calls("find").await.unwrap();
    let ended = async || office.service.seen.lock().unwrap().ended.len();
    meh_testing::until(ended, |ended| *ended == 2).await;
    let seen = office.service.seen.lock().unwrap();
    assert_eq!(seen.sessions[0], seen.sessions[1]);
    assert!(!seen.ended.contains(&seen.sessions[0]), "{:?}", seen.ended);
}

#[tokio::test]
async fn an_account_that_may_not_do_something_isnt_asked_to_sign_in_again() {
    let office = Office::with(true).await;
    office.holds_a_session(now_ms() + HOUR_MS, Some("refresh-old"));
    office.service.seen.lock().unwrap().forbids = true;
    let refused = why(office.calls("find").await);
    assert_eq!(refused, "it says your account isn't allowed to do that");
    let told = office.told();
    assert_eq!((told.problem, told.was_refused), (Some(refused), false));
    assert!(!office.shown().can.contains(&Act::SignIn));
    assert_eq!(office.service.seen.lock().unwrap().renewals, 0);
}

#[tokio::test]
async fn a_call_whose_answer_is_lost_isnt_made_again_and_may_have_happened() {
    let office = Office::new().await;
    let ways = ["leaves", "breaks-off", "is-cut-off"];
    for way in ways {
        let lost = why(office.calls(way).await);
        assert!(lost.contains("It may have happened anyway"), "{lost}");
    }
    assert_eq!(office.service.called(), ways);
}

#[tokio::test]
async fn a_lost_call_isnt_made_again_when_another_had_to_greet_again() {
    let office = Office::new().await;
    let leaves = office.calls_in_the_background("leaves-later");
    office.until_called("leaves-later").await;
    office.service.seen.lock().unwrap().forgets_once = true;
    office.calls("forgotten").await.unwrap();
    office.service.lets_go.add_permits(2);
    let lost = why(leaves.await.unwrap());
    assert!(lost.contains("It may have happened anyway"), "{lost}");
    let called = office.service.called();
    assert_eq!(called, ["leaves-later", "forgotten", "forgotten"]);
}

#[tokio::test]
async fn a_connector_thats_removed_while_its_greeted_isnt_called() {
    let office = Office::new().await;
    let greets = office.service.greets.clone();
    greets.forget_permits(1000);
    let find = office.calls_in_the_background("find");
    let greeted = async || office.service.seen.lock().unwrap().greets;
    meh_testing::until(greeted, |times| *times == 1).await;
    let gone = RemoveConnector {
        connector: connector(),
    };
    office.bench.gateway.clone().set(gone).unwrap();
    greets.add_permits(1);
    assert_eq!(why(find.await.unwrap()), NOT_THERE);
    assert!(office.service.called().is_empty());
}

#[tokio::test]
async fn a_check_that_failed_is_forgotten_once_a_call_works() {
    let office = Office::new().await;
    let gateway = &office.bench.gateway;
    let trouble = || gateway.index().connectors[&connector()].trouble.len();
    let couldnt = super::super::state::couldnt_try;
    gateway.with(|core| couldnt(&mut core.view(), connector().into(), "it's down"));
    assert_eq!(trouble(), 1);
    office.calls("find").await.unwrap();
    assert_eq!(trouble(), 0);
}

#[tokio::test]
async fn a_service_that_holds_every_call_it_may_have_doesnt_hold_up_another() {
    let office = Office::new().await;
    let calls: Vec<_> = (0..CALLS_AT_ONCE)
        .map(|_| office.calls_in_the_background("slow"))
        .collect();
    let called = async || office.service.called().len();
    meh_testing::until(called, |times| *times == CALLS_AT_ONCE).await;
    let waits = office.calls_in_the_background("find");
    office
        .asks(0, office.thread, "tools/list", json!({}))
        .await
        .unwrap();

    let another = ConnectorId::made_at(9);
    let add = Adds::Connector {
        id: another,
        name: "Other".to_owned(),
        server: McpServer::Http {
            url: format!("{}?another", office.service.at()),
            secrets: BTreeMap::new(),
            sign_in: false,
        },
    };
    office.bench.gateway.clone().set(add).unwrap();
    let settings = office.bench.gateway.index().state;
    let connector = of(&settings, another.into()).unwrap().leads();
    let asked = AskConnector {
        thread: office.thread,
        connector,
        elicitation: None,
        call_id: None,
    };
    let find = json!({"name": "find", "arguments": {}});
    let (gateway, worker) = (&office.bench.gateway, office.workers[0].id);
    let found = ask(gateway, worker, asked, "tools/call", find);
    meh_testing::soon(found).await.unwrap();
    assert!(!waits.is_finished());
    calls.into_iter().for_each(|call| call.abort());
    meh_testing::soon(waits).await.unwrap().unwrap();
}

#[tokio::test]
async fn devices_no_longer_say_how_a_service_does() {
    let office = Office::new().await;
    let listed = office.asks(0, office.thread, "tools/list", json!({})).await;
    listed.unwrap();
    office.calls("find").await.unwrap();
    let its = ConnectorUse {
        problem: Some("it says no".into()),
        ..ConnectorUse::default()
    };
    let mut info = WorkerInfo::default();
    info.connectors.used.insert(connector(), its);
    let gateway = &office.bench.gateway;
    office.workers[0].reports(gateway, Report::Info { info });
    let index = gateway.index();
    let said = &index.workers[&office.workers[0].id].connectors.used;
    assert!(said.is_empty());
    assert_eq!(index.connectors[&connector()].trouble, []);
    let caller = || gateway.lets_in(gateway.id(), &[meh_link::api::Scope::Admin]);
    let connector = connector().into();
    let asked = GetConnector { connector };
    let page = super::super::requests::get_connector(gateway.clone(), caller().unwrap(), asked);
    let page = page.await.unwrap();
    assert!(page.devices.is_empty());
    assert_eq!(page.tools.len(), 3);
}

#[tokio::test]
async fn a_renewal_that_couldnt_be_made_says_why_and_not_to_sign_in_again() {
    let office = Office::with(true).await;
    office.service.seen.lock().unwrap().cant_renew = true;
    office.holds_a_session(1, Some("refresh-old"));
    let why = office.calls("find").await.unwrap_err();
    assert_eq!(why.message, "couldn't reach 127.0.0.1. Try again");
    assert_eq!(why.cause, Cause::Other);
    assert!(office.service.called().is_empty());
}

#[tokio::test]
async fn whats_found_at_one_address_never_gets_the_sign_in_of_another() {
    let office = Office::with(true).await;
    office.holds_a_session(now_ms() + HOUR_MS, None);
    let gateway = &office.bench.gateway;
    let finds = |view: &View| finds_for_itself(view, connector().into());
    let reached = Reached::with(gateway, &finds).await.unwrap();
    assert!(reached.lets_in().is_ok());
    let another = format!("{}?moved", office.service.at());
    let moved = Adds::Connector {
        id: connector(),
        name: "Tracker".to_owned(),
        server: McpServer::Http {
            url: another.clone(),
            secrets: BTreeMap::new(),
            sign_in: true,
        },
    };
    gateway.set(moved).unwrap();
    office.holds_a_session_at(another, now_ms() + HOUR_MS, None);
    let refused = reached.client().await.err();
    assert_eq!(office.service.seen.lock().unwrap().greets, 0);
    assert_eq!(refused.unwrap().message, NOT_THERE);
}
