mod accounts;
mod heard;
mod users;

use super::service::PUBLISHED_AT;
use super::*;
use crate::gateway::bench::{Adds, Bench, Laptop, allow, connector};
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use meh_link::api::{Hidden, connectors as api, members::RemoveDevice};
use meh_proto::id::ConnectorId;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::{net::TcpListener, sync::Semaphore};

const REDIRECT: &str = "http://127.0.0.1:5000/auth/callback";

#[derive(Clone, Copy, Default, PartialEq)]
enum Grants {
    #[default]
    Another,
    TheSame,
    Refuses(&'static str),
}

struct Seen {
    codes: usize,
    renewals: Vec<String>,
    revoked: Vec<String>,
    lasts: u64,
    is_down: bool,
    grants: Grants,
    cant_end: bool,
    only_reads: bool,
}

#[derive(Clone)]
struct Service {
    at: String,
    seen: Arc<Mutex<Seen>>,
    may_answer: Arc<Semaphore>,
}

fn fields(body: &str) -> BTreeMap<String, String> {
    let all = url::form_urlencoded::parse(body.as_bytes());
    all.into_owned().collect()
}

impl Service {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let service = Self {
            at: format!("http://{}", listener.local_addr().unwrap()),
            seen: Arc::new(Mutex::new(Seen {
                codes: 0,
                renewals: vec![],
                revoked: vec![],
                lasts: 60,
                is_down: false,
                grants: Grants::Another,
                cant_end: false,
                only_reads: false,
            })),
            may_answer: Arc::new(Semaphore::new(1000)),
        };
        let at = service.at.clone();
        let resource = json!({"resource": format!("{at}/mcp"), "authorization_servers": [at]});
        let mut issuer = json!({
            "issuer": at,
            "authorization_endpoint": format!("{at}/authorize"),
            "token_endpoint": format!("{at}/token"),
            "registration_endpoint": format!("{at}/register"),
            "revocation_endpoint": format!("{at}/revoke"),
            "code_challenge_methods_supported": ["S256"],
        });
        let (grants, ends, says) = (service.clone(), service.clone(), service.clone());
        let issuer = get(async move || {
            if says.seen.lock().unwrap().only_reads {
                issuer["registration_endpoint"].take();
                issuer["client_id_metadata_document_supported"] = true.into();
            }
            Json(issuer)
        });
        let is_the_same = |it: Value| get(async move || Json(it.clone()));
        let router = Router::new()
            .route("/mcp", post(async |_: HeaderMap| StatusCode::UNAUTHORIZED))
            .route(
                "/.well-known/oauth-protected-resource/mcp",
                is_the_same(resource),
            )
            .route("/.well-known/oauth-authorization-server", issuer)
            .route(
                "/register",
                post(async || (StatusCode::CREATED, Json(json!({"client_id": "meh"})))),
            )
            .route(
                "/token",
                post(async move |body: String| grants.grants(&fields(&body)).await),
            )
            .route(
                "/revoke",
                post(async move |body: String| ends.revokes(&fields(&body))),
            );
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        service
    }

    async fn grants(&self, asked: &BTreeMap<String, String>) -> (StatusCode, Json<Value>) {
        let number = {
            let mut seen = self.seen.lock().unwrap();
            match asked.get("refresh_token") {
                Some(token) => seen.renewals.push(token.clone()),
                None => seen.codes += 1,
            }
            seen.codes + seen.renewals.len()
        };
        self.may_answer.acquire().await.unwrap().forget();
        let seen = self.seen.lock().unwrap();
        if seen.is_down {
            return (StatusCode::SERVICE_UNAVAILABLE, Json(Value::Null));
        }
        let number = match seen.grants {
            Grants::Another => number,
            Grants::TheSame => 3,
            Grants::Refuses(why) => {
                return (StatusCode::BAD_REQUEST, Json(json!({"error": why})));
            }
        };
        let granted = json!({"access_token": format!("access-{number}"),
            "refresh_token": format!("refresh-{number}"), "expires_in": seen.lasts});
        (StatusCode::OK, Json(granted))
    }

    fn revokes(&self, asked: &BTreeMap<String, String>) -> StatusCode {
        let mut seen = self.seen.lock().unwrap();
        if seen.is_down || seen.cant_end {
            return StatusCode::SERVICE_UNAVAILABLE;
        }
        seen.revoked.push(asked["token"].clone());
        StatusCode::OK
    }

    fn server(&self, header: Option<&str>) -> McpServer {
        let secrets = header.map(|header| (header.to_owned(), "its key".to_owned()));
        McpServer::Http {
            url: format!("{}/mcp", self.at),
            secrets: secrets.into_iter().collect(),
            sign_in: header.is_none(),
        }
    }

    fn session(&self, number: usize, ends_ms: u64, refreshes: bool) -> String {
        self.session_of("meh", number, ends_ms, refreshes)
    }

    fn session_of(&self, client: &str, number: usize, ends_ms: u64, refreshes: bool) -> String {
        let at = &self.at;
        let refresh = refreshes.then(|| format!("refresh-{number}"));
        let session = json!({
            "server": format!("{at}/mcp"),
            "who": null,
            "client": {"id": client, "secret": null, "sends_secret_in_body": true,
                "token_endpoint": format!("{at}/token"),
                "revocation_endpoint": format!("{at}/revoke")},
            "tokens": {"access": format!("access-{number}"), "refresh": refresh,
                "ends_ms": ends_ms},
        });
        session.to_string()
    }

    async fn until_revoked(&self, tokens: &[&str]) {
        let revoked = async || {
            let mut revoked = self.seen.lock().unwrap().revoked.clone();
            revoked.sort_unstable();
            revoked
        };
        meh_testing::until(revoked, |all| all == tokens).await;
    }
}

struct Office {
    bench: Bench,
    laptop: Laptop,
    service: Service,
}

fn its() -> SecretId {
    let connector = connector();
    SecretId::SignIn {
        whose: connector.into(),
    }
}

impl Office {
    async fn with(header: Option<&str>) -> Self {
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let service = Service::start().await;
        let (id, name) = (connector(), "Tracker".to_owned());
        let server = service.server(header);
        bench
            .gateway
            .set(Adds::Connector { id, name, server })
            .unwrap();
        Self {
            bench,
            laptop,
            service,
        }
    }

    async fn new() -> Self {
        Self::with(None).await
    }

    fn works(&self) -> tokio::task::JoinHandle<()> {
        tokio::spawn(self.bench.gateway.clone().works())
    }

    fn caller(&self) -> Caller {
        let gateway = &self.bench.gateway;
        gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap()
    }

    async fn opens(&self) -> url::Url {
        let asked = StartSignIn {
            connector: connector().into(),
            redirect: REDIRECT.into(),
        };
        let started = start(self.bench.gateway.clone(), self.caller(), asked).await;
        url::Url::parse(&started.unwrap().url).unwrap()
    }

    async fn starts(&self) -> String {
        back_from(&self.opens().await, "code=the-code")
    }

    fn finishes(&self, back: &str) -> tokio::task::JoinHandle<Result<()>> {
        let asked = FinishSignIn {
            connector: connector().into(),
            back: Hidden(back.to_owned()),
        };
        tokio::spawn(finish(
            self.bench.gateway.clone(),
            self.caller(),
            asked,
            |_, _, _| (),
        ))
    }

    async fn signs_in(&self) {
        let back = self.starts().await;
        meh_testing::soon(self.finishes(&back))
            .await
            .unwrap()
            .unwrap();
    }

    async fn signs_out(&self) -> bool {
        let asked = SignOut {
            connector: connector().into(),
        };
        let out = sign_out(self.bench.gateway.clone(), self.caller(), asked, |_, _| ());
        meh_testing::soon(out).await.unwrap().may_still_be_live
    }

    fn holds(&self, session: String) {
        self.holds_as(&its(), session);
    }

    fn holds_as(&self, its: &SecretId, session: String) {
        let mut core = self.bench.gateway.core();
        let given = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            Ok(step.secrets().set(its, session, None)?)
        });
        given.unwrap();
    }

    fn lent(&self) -> Option<String> {
        let mut core = self.bench.gateway.core();
        let view = core.view();
        to_lend(view.index(), view.secrets(), &its().to_string())
    }

    fn way_in(&self) -> api::WayIn {
        self.bench.gateway.index().connectors[&connector()]
            .way_in
            .clone()
    }

    fn may_still_be_live(&self) -> bool {
        self.bench.gateway.index().connectors[&connector()].may_still_be_live
    }

    fn to_end(&self) -> usize {
        self.bench.gateway.core().secrets.to_end().len()
    }

    fn renewals(&self) -> Vec<String> {
        self.service.seen.lock().unwrap().renewals.clone()
    }
}

fn back_from(page: &url::Url, with: &str) -> String {
    let state = page.query_pairs().find(|(name, _)| name == "state");
    format!("{REDIRECT}?{with}&state={}", state.unwrap().1)
}

fn in_an_hour() -> u64 {
    now_ms() + 60 * 60 * 1000
}

#[tokio::test]
async fn finishing_twice_says_that_it_worked_and_uses_the_code_once() {
    let office = Office::new().await;
    let _works = office.works();
    let back = office.starts().await;
    let both = [office.finishes(&back), office.finishes(&back)];
    for finished in both {
        meh_testing::soon(finished).await.unwrap().unwrap();
    }
    office.finishes(&back).await.unwrap().unwrap();
    assert_eq!(office.service.seen.lock().unwrap().codes, 1);
    let other = format!("{back}&other=1");
    let refused = office.finishes(&other).await.unwrap().unwrap_err();
    assert!(refused.to_string().contains("isn't open any more"));
    assert_eq!(office.lent().as_deref(), Some("access-1"));

    office.signs_out().await;
    let refused = office.finishes(&back).await.unwrap().unwrap_err();
    assert!(refused.to_string().contains("isn't open any more"));
}

#[tokio::test]
async fn signing_in_over_one_asks_which_account_and_keeps_the_old_one_until_the_new_one_is_here() {
    let office = Office::new().await;
    let _works = office.works();
    let asks_which = |page: &url::Url| {
        let all: BTreeMap<_, _> = page.query_pairs().into_owned().collect();
        let get = |name: &str| all.get(name).map(String::as_str);
        (get("prompt"), get("force_prompt")) == (Some("select_account"), Some("true"))
    };
    assert!(!asks_which(&office.opens().await));
    office.signs_in().await;

    let page = office.opens().await;
    assert!(asks_which(&page));
    let said_no = back_from(&page, "error=access_denied");
    office.finishes(&said_no).await.unwrap().unwrap_err();
    assert_eq!(office.lent().as_deref(), Some("access-1"));

    office.signs_in().await;
    assert_eq!(office.lent().as_deref(), Some("access-2"));
    office.service.until_revoked(&["refresh-1"]).await;
}

#[tokio::test]
async fn a_second_sign_in_isnt_answered_with_the_first() {
    let office = Office::new().await;
    let _works = office.works();
    let service = &office.service;
    service.may_answer.forget_permits(usize::MAX);
    let codes = async || service.seen.lock().unwrap().codes;
    let first = office.finishes(&office.starts().await);
    meh_testing::until(codes, |codes| *codes == 1).await;
    let second = office.finishes(&office.starts().await);
    meh_testing::until(codes, |codes| *codes == 2).await;
    service.may_answer.add_permits(1000);
    for finished in [first, second] {
        meh_testing::soon(finished).await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn signing_in_takes_the_place_of_the_key_it_had_or_changes_nothing() {
    let office = Office::with(Some("authorization")).await;
    let _works = office.works();
    let key = SecretId::Connector {
        connector: connector(),
        name: "its key".into(),
    };
    office.bench.is_given(&key, "hush").unwrap();
    let back = office.starts().await;
    let before = (
        office.bench.gateway.index().state,
        office.bench.holds(&key),
        office.bench.audited(),
    );
    let database = office.bench.refuse("INSERT ON audit");
    office.finishes(&back).await.unwrap().unwrap_err();
    allow(&database);
    let after = (
        office.bench.gateway.index().state,
        office.bench.holds(&key),
        office.bench.audited(),
    );
    assert_eq!(after, before);
    office.service.until_revoked(&["refresh-1"]).await;

    office.signs_in().await;
    let server = &office.bench.gateway.index().state.connectors[&connector()].server;
    assert_eq!(*server, office.service.server(None));
    assert_eq!(office.bench.holds(&key), None);
    assert_eq!(office.lent().as_deref(), Some("access-2"));
    assert_eq!(
        office.bench.audited().last().unwrap(),
        "signed in to Tracker"
    );
}

#[tokio::test]
async fn a_sign_in_isnt_for_an_address_it_got_meanwhile() {
    let office = Office::new().await;
    let _works = office.works();
    let back = office.starts().await;
    let server = McpServer::Http {
        url: "https://elsewhere.example/mcp".into(),
        secrets: BTreeMap::new(),
        sign_in: true,
    };
    let (id, name) = (connector(), "Tracker".to_owned());
    let moved = Adds::Connector { id, name, server };
    office.bench.gateway.set(moved).unwrap();
    let refused = office.finishes(&back).await.unwrap().unwrap_err();
    assert!(refused.to_string().contains("address"), "{refused}");
    office.service.until_revoked(&["refresh-1"]).await;
    assert_eq!(office.bench.holds(&its()), None);
}

#[tokio::test]
async fn a_renewed_one_that_cant_be_saved_is_saved_later_and_never_asked_for_again() {
    let office = Office::new().await;
    office.holds(office.service.session(0, now_ms() + 60_000, true));
    let database = office.bench.refuse("INSERT ON secrets");
    let works = office.works();
    let gateway = &office.bench.gateway;
    renew_now(gateway).await;
    assert_eq!(office.lent().as_deref(), Some("access-0"));
    renew_now(gateway).await;
    keep_unsaved(gateway).unwrap_err();
    assert_eq!(office.renewals(), ["refresh-0"]);
    works.abort();

    allow(&database);
    keep_unsaved(gateway).unwrap();
    assert_eq!(office.lent().as_deref(), Some("access-1"));
    let _works = office.works();
    renew_now(gateway).await;
    assert_eq!(office.renewals(), ["refresh-0", "refresh-1"]);
    assert_eq!(office.lent().as_deref(), Some("access-2"));
    assert_eq!(office.to_end(), 0);
}

#[tokio::test]
async fn the_network_a_renewal_used_is_saved_with_what_it_brought() {
    let office = Office::new().await;
    let session = office.service.session(0, now_ms() + 60_000, true);
    let mut session: Value = serde_json::from_str(&session).unwrap();
    session["network"] = "internet".into();
    office.holds(session.to_string());
    let gateway = &office.bench.gateway;
    let url = format!("{}/mcp", office.service.at);
    let network = || {
        gateway.with(|core| {
            core.view()
                .mine::<State>()
                .network(connector().into(), &url)
        })
    };
    let database = office.bench.refuse("INSERT ON secrets");
    let works = office.works();
    renew_now(gateway).await;
    works.abort();
    assert_eq!(network(), None);
    allow(&database);
    keep_unsaved(gateway).unwrap();
    assert_eq!(office.lent().as_deref(), Some("access-1"));
    assert_eq!(network(), Some(Network::Internet));
}

#[tokio::test]
async fn a_new_one_that_can_be_neither_saved_nor_ended_is_ended_later() {
    let office = Office::new().await;
    let _works = office.works();
    let back = office.starts().await;
    let database = office.bench.refuse("INSERT ON ending");
    let accounts = "CREATE TRIGGER also BEFORE INSERT ON secrets
                    BEGIN SELECT RAISE(ABORT, 'disk full'); END";
    database.execute_batch(accounts).unwrap();
    let held = office.service.may_answer.clone();
    let permits = held.available_permits();
    held.forget_permits(permits);
    let finishes = office.finishes(&back);
    let codes = async || office.service.seen.lock().unwrap().codes;
    meh_testing::until(codes, |codes| *codes == 1).await;
    office.service.seen.lock().unwrap().cant_end = true;
    held.add_permits(permits);
    meh_testing::soon(finishes).await.unwrap().unwrap_err();
    assert!(office.may_still_be_live());
    assert_eq!((office.lent(), office.to_end()), (None, 0));

    database.execute_batch("DROP TRIGGER also").unwrap();
    allow(&database);
    office.service.seen.lock().unwrap().cant_end = false;
    keep_unsaved(&office.bench.gateway).unwrap();
    office.service.until_revoked(&["refresh-1"]).await;
    meh_testing::until(async || office.may_still_be_live(), |live| !live).await;
}

#[tokio::test]
async fn one_that_was_ended_isnt_said_to_be_live_after_a_failed_save() {
    let office = Office::new().await;
    let _works = office.works();
    let back = office.starts().await;
    let database = office.bench.refuse("INSERT ON secrets");
    let also = "CREATE TRIGGER also BEFORE INSERT ON ending
                BEGIN SELECT RAISE(ABORT, 'disk full'); END";
    database.execute_batch(also).unwrap();
    office.finishes(&back).await.unwrap().unwrap_err();
    office.service.until_revoked(&["refresh-1"]).await;
    assert!(!office.may_still_be_live());
    database.execute_batch("DROP TRIGGER also").unwrap();
    allow(&database);
    office.signs_in().await;
    assert!(!office.signs_out().await);
    assert!(!office.may_still_be_live());
    let unsaved = &office.bench.gateway.core().parts.sign_ins.unsaved;
    assert!(unsaved.is_empty());
}

#[tokio::test]
async fn several_that_couldnt_be_saved_are_all_ended() {
    let office = Office::new().await;
    office.holds(office.service.session(0, in_an_hour(), true));
    let connector = connector();
    let was = office.bench.gateway.core().secrets.get(&its()).cloned();
    office.bench.gateway.with(|core| {
        let mut view = core.view();
        let mine = view.mine_mut::<State>();
        let sessions = [(was, 1), (None, 2)];
        let all = sessions.map(|(was, number)| Unsaved {
            was,
            is: Some(Secret::new(office.service.session(
                number,
                in_an_hour(),
                true,
            ))),
            exchange: mine.exchanges.begins(connector.into()),
        });
        mine.unsaved.insert(connector.into(), all.into());
    });
    let database = office.bench.refuse("INSERT ON ending");
    let left = keep_unsaved(&office.bench.gateway);
    left.unwrap_err();
    assert_eq!(office.lent().as_deref(), Some("access-1"), "one is saved");
    allow(&database);
    let _works = office.works();
    office.signs_out().await;
    keep_unsaved(&office.bench.gateway).unwrap();
    meh_testing::until(async || office.may_still_be_live(), |live| !live).await;
    assert_eq!(office.to_end(), 0);
}

#[tokio::test]
async fn stopping_saves_what_it_has_though_another_takes_too_long() {
    let office = Office::new().await;
    office.holds(office.service.session(0, now_ms() + 60_000, true));
    let held = office.service.may_answer.clone();
    held.forget_permits(held.available_permits());
    let _works = office.works();
    meh_testing::until(async || office.renewals(), |all| !all.is_empty()).await;
    let gateway = &office.bench.gateway;
    let another = meh_proto::id::ConnectorId::made_at(2);
    gateway.with(|core| {
        let mut view = core.view();
        let mine = view.mine_mut::<State>();
        let unsaved = Unsaved {
            was: None,
            is: Some(Secret::new(office.service.session(5, in_an_hour(), true))),
            exchange: mine.exchanges.begins(another.into()),
        };
        mine.unsaved.insert(another.into(), vec![unsaved]);
    });
    let _begins_nothing = gateway.stops_within(Duration::from_millis(50)).await;
    assert_eq!(office.bench.opened_again().core().secrets.to_end().len(), 1);
}

#[tokio::test]
async fn an_update_also_waits_for_a_sign_in_that_began_meanwhile() {
    let office = Office::new().await;
    let _works = office.works();
    let service = &office.service;
    service.may_answer.forget_permits(usize::MAX);
    let codes = async || service.seen.lock().unwrap().codes;
    let first = office.finishes(&office.starts().await);
    meh_testing::until(codes, |codes| *codes == 1).await;
    let gateway = office.bench.gateway.clone();
    let waits = async move { gateway.finishes_sign_ins(Duration::from_secs(60)).await };
    let mut waits = Box::pin(waits);
    tokio::select! {
        biased;
        () = &mut waits => panic!("one still runs"),
        () = std::future::ready(()) => {}
    }
    let second = office.finishes(&office.starts().await);
    meh_testing::until(codes, |codes| *codes == 2).await;
    service.may_answer.add_permits(1);
    meh_testing::soon(first).await.unwrap().unwrap();
    tokio::select! {
        biased;
        () = &mut waits => panic!("one still runs"),
        () = std::future::ready(()) => {}
    }
    service.may_answer.add_permits(1000);
    meh_testing::soon(waits).await;
    meh_testing::soon(second).await.unwrap().unwrap();
}

#[tokio::test]
async fn one_that_was_renewed_but_not_saved_is_ended_once_you_sign_in_again() {
    let office = Office::new().await;
    office.holds(office.service.session(0, now_ms() + 60_000, true));
    let database = office.bench.refuse("INSERT ON secrets");
    let _works = office.works();
    renew_now(&office.bench.gateway).await;
    assert_eq!(office.renewals(), ["refresh-0"]);
    assert!(!office.may_still_be_live(), "it's the one you have");
    allow(&database);
    office.signs_in().await;
    assert_eq!(office.lent().as_deref(), Some("access-2"));
    office.service.until_revoked(&["refresh-1"]).await;
}

#[tokio::test]
async fn one_for_another_address_is_ended_and_you_can_sign_in_again() {
    let office = Office::new().await;
    office.holds(office.service.session(0, in_an_hour(), true));
    let _works = office.works();
    let changes = |name: &str, path: &str| {
        let McpServer::Http { url, secrets, .. } = office.service.server(None) else {
            panic!("it has an address");
        };
        Adds::Connector {
            id: connector(),
            name: name.to_owned(),
            server: McpServer::Http {
                url: format!("{url}{path}"),
                secrets,
                sign_in: true,
            },
        }
    };
    let (renamed, moved) = (changes("Issues", ""), changes("Issues", "/v2"));
    office.bench.gateway.set(renamed).unwrap();
    assert!(matches!(office.way_in(), api::WayIn::SignedIn { .. }));
    let on_trial = office.bench.gateway.holds_what_cant_go_back();
    office.bench.gateway.set(moved).unwrap();
    assert!(matches!(office.way_in(), api::WayIn::NotSignedIn));
    meh_testing::comes_to_rest().await;
    assert_eq!(office.service.seen.lock().unwrap().revoked.len(), 0);
    assert_eq!(office.to_end(), 1, "the update may still go back");
    drop(on_trial);
    office.service.until_revoked(&["refresh-0"]).await;
    assert_eq!(office.bench.holds(&its()), None);
}

#[tokio::test]
async fn one_that_was_renewed_after_another_took_its_place_is_ended() {
    let office = Office::new().await;
    office.holds(office.service.session(0, now_ms() + 60_000, true));
    let held = office.service.may_answer.clone();
    let permits = held.available_permits();
    held.forget_permits(permits);
    let _works = office.works();
    let gateway = office.bench.gateway.clone();
    let renews = tokio::spawn(async move { renew_now(&gateway).await });
    meh_testing::until(async || office.renewals(), |all| !all.is_empty()).await;
    office.holds(office.service.session(7, in_an_hour(), true));
    held.add_permits(permits);
    meh_testing::soon(renews).await.unwrap();
    assert_eq!(office.lent().as_deref(), Some("access-7"));
    office.service.until_revoked(&["refresh-1"]).await;
    meh_testing::until(async || office.to_end(), |left| *left == 0).await;
}

#[tokio::test]
async fn moving_waits_for_one_thats_being_renewed_and_keeps_it() {
    let office = Office::new().await;
    office.holds(office.service.session(0, now_ms() + 60_000, true));
    let held = office.service.may_answer.clone();
    let permits = held.available_permits();
    held.forget_permits(permits);
    let _works = office.works();
    meh_testing::until(async || office.renewals(), |all| !all.is_empty()).await;
    let gateway = office.bench.gateway.clone();
    let stands = tokio::spawn(async move {
        let _still = gateway.pause_work().await?;
        gateway.freeze("desk")
    });
    meh_testing::comes_to_rest().await;
    assert!(!stands.is_finished());
    held.add_permits(permits);
    meh_testing::soon(stands).await.unwrap().unwrap();
    assert_eq!(office.lent().as_deref(), Some("access-1"));
    let copied = office.bench.opened_again();
    let core = copied.core();
    assert!(
        core.secrets
            .get(&its())
            .unwrap()
            .reveal()
            .contains("refresh-1")
    );
}

#[tokio::test]
async fn none_is_renewed_on_trial_but_you_can_sign_out() {
    let office = Office::new().await;
    office.holds(office.service.session(0, now_ms() + 60_000, true));
    let on_trial = office.bench.gateway.holds_what_cant_go_back();
    let _works = office.works();
    assert!(!office.signs_out().await);
    office.service.until_revoked(&["refresh-0"]).await;
    office.holds(office.service.session(1, now_ms() + 60_000, true));
    meh_testing::comes_to_rest().await;
    assert_eq!(office.renewals(), Vec::<String>::new());
    drop(on_trial);
    meh_testing::until(async || office.renewals(), |all| all == &["refresh-1"]).await;
}

#[tokio::test]
async fn signing_in_waits_until_an_update_is_known_to_work() {
    let office = Office::new().await;
    office.holds(office.service.session(0, in_an_hour(), true));
    let on_trial = office.bench.gateway.holds_what_cant_go_back();
    let _works = office.works();
    let back = office.starts().await;
    let signs_in = office.finishes(&back);
    meh_testing::comes_to_rest().await;
    assert_eq!(office.lent().as_deref(), Some("access-0"));
    assert_eq!(office.to_end(), 0);
    drop(on_trial);
    meh_testing::soon(signs_in).await.unwrap().unwrap();
    assert_eq!(office.lent().as_deref(), Some("access-1"));
    office.service.until_revoked(&["refresh-0"]).await;
}

#[tokio::test]
async fn one_that_cant_be_renewed_is_shown_to_have_run_out_by_itself() {
    let office = Office::new().await;
    let ran_out = |way: &api::WayIn| matches!(way, api::WayIn::Expired { .. });
    let ends = now_ms() + 300;
    office.holds(office.service.session(0, ends, false));
    assert!(!ran_out(&office.way_in()) || now_ms() >= ends);
    let _works = office.works();
    meh_testing::until(async || office.way_in(), ran_out).await;
    assert_eq!(office.lent(), None);
    let work = &office.bench.gateway.core().work;
    let next = work.rests(now_ms());
    let longest = Some(Duration::from_secs(60));
    assert_eq!(next, longest, "nothing's left to look at soon");
}

#[tokio::test]
async fn one_to_end_is_ended_after_a_restart_too() {
    let office = Office::new().await;
    office.service.seen.lock().unwrap().is_down = true;
    office.holds(office.service.session(0, in_an_hour(), true));
    let works = office.works();
    assert!(office.signs_out().await, "it can't be told");
    works.abort();
    assert!(office.may_still_be_live() && office.to_end() == 1);
    assert!(!format!("{:?}", office.bench.gateway.index()).contains("refresh-0"));

    office.service.seen.lock().unwrap().is_down = false;
    let again = office.bench.opened_again();
    let live = |gateway: &Gateway| gateway.index().connectors[&connector()].may_still_be_live;
    assert!(live(&again));
    let _works = tokio::spawn(again.clone().works());
    office.service.until_revoked(&["refresh-0"]).await;
    meh_testing::until(async || live(&again), |live| !live).await;
    assert_eq!(again.core().secrets.to_end().len(), 0);
}

#[tokio::test]
async fn one_that_shares_what_meh_published_with_another_is_only_forgotten_here() {
    let office = Office::new().await;
    let _works = office.works();
    let other = ConnectorId::made_at(7);
    let (name, server) = ("Again".to_owned(), office.service.server(None));
    let add = Adds::Connector {
        id: other,
        name,
        server,
    };
    office.bench.gateway.set(add).unwrap();
    let published = |number| {
        let ends_ms = in_an_hour();
        office
            .service
            .session_of(PUBLISHED_AT, number, ends_ms, true)
    };
    let its_other = SecretId::SignIn {
        whose: other.into(),
    };
    office.holds(published(1));
    office.holds_as(&its_other, published(2));
    assert!(office.signs_out().await, "it may still be live");
    assert_eq!(office.service.seen.lock().unwrap().revoked.len(), 0);

    let caller = office.caller();
    let asked = SignOut {
        connector: other.into(),
    };
    let gateway = office.bench.gateway.clone();
    let out = sign_out(gateway, caller, asked, |_, _| ()).await.unwrap();
    assert!(!out.may_still_be_live);
    office.service.until_revoked(&["refresh-2"]).await;
}

#[tokio::test]
async fn signing_out_waits_for_a_sign_in_that_would_end_with_it() {
    let office = Office::new().await;
    let _works = office.works();
    office.service.seen.lock().unwrap().only_reads = true;
    let other = ConnectorId::made_at(7);
    let (name, server) = ("Again".to_owned(), office.service.server(None));
    let add = Adds::Connector {
        id: other,
        name,
        server,
    };
    office.bench.gateway.set(add).unwrap();
    let session = office
        .service
        .session_of(PUBLISHED_AT, 7, in_an_hour(), true);
    office.holds_as(
        &SecretId::SignIn {
            whose: other.into(),
        },
        session,
    );

    let back = office.starts().await;
    let held = office.service.may_answer.clone();
    held.forget_permits(1000);
    let finishes = office.finishes(&back);
    let codes = async || office.service.seen.lock().unwrap().codes;
    meh_testing::until(codes, |codes| *codes == 1).await;
    let asked = SignOut {
        connector: other.into(),
    };
    let out = tokio::spawn(sign_out(
        office.bench.gateway.clone(),
        office.caller(),
        asked,
        |_, _| (),
    ));
    meh_testing::comes_to_rest().await;
    assert_eq!(office.service.seen.lock().unwrap().revoked.len(), 0);
    held.add_permits(1000);
    meh_testing::soon(finishes).await.unwrap().unwrap();
    let out = meh_testing::soon(out).await.unwrap().unwrap();
    assert!(out.may_still_be_live);
    assert_eq!(office.service.seen.lock().unwrap().revoked.len(), 0);
    assert_eq!(office.lent().as_deref(), Some("access-1"));
}

#[tokio::test]
async fn after_a_day_it_gives_up_and_says_it_may_still_be_live() {
    let office = Office::new().await;
    office.service.seen.lock().unwrap().is_down = true;
    office.holds(office.service.session(0, in_an_hour(), true));
    let database = rusqlite::Connection::open(office.bench.database()).unwrap();
    let two_days_ago = now_ms() - 2 * GIVES_UP_AFTER_MS;
    let add = "INSERT INTO ending (id, name, value, since_ms) VALUES (1, ?1, ?2, ?3)";
    let session = office.service.session(3, 0, true);
    let row = rusqlite::params![its().to_string(), session, two_days_ago as i64];
    database.execute(add, row).unwrap();
    let again = office.bench.opened_again();
    let _works = tokio::spawn(again.clone().works());
    let left = async || again.core().secrets.to_end().len();
    meh_testing::until(left, |left| *left == 0).await;
    assert!(again.index().connectors[&connector()].may_still_be_live);
    assert_eq!(office.service.seen.lock().unwrap().revoked.len(), 0);
    let left = "SELECT count(*) FROM ending";
    let left: i64 = database.query_row(left, [], |row| row.get(0)).unwrap();
    assert_eq!(left, 0);
}

const GIVES_UP_AFTER_MS: u64 = 24 * 60 * 60 * 1000;

#[test]
fn how_long_until_one_is_looked_at_again() {
    let now = 1_000_000_000;
    let minute = 60_000;
    let next = |refreshes: bool, ends_ms: Option<u64>| {
        let refresh = refreshes.then_some("refresh");
        let session = json!({
            "server": "", "who": null,
            "client": {"id": "", "secret": null, "sends_secret_in_body": false,
                "token_endpoint": "", "revocation_endpoint": null},
            "tokens": {"access": "", "refresh": refresh, "ends_ms": ends_ms},
        });
        let session = Session::read(&session.to_string()).unwrap();
        let next = session.next_ms(now)?;
        Some((next - now) / minute)
    };
    assert_eq!(next(true, Some(now + 60 * minute)), Some(40));
    assert_eq!(next(true, Some(now + 10 * minute)), Some(5));
    assert_eq!(next(true, Some(now + minute)), Some(1), "not all the time");
    assert_eq!(next(true, Some(now - minute)), Some(1));
    assert_eq!(next(true, None), None);
    assert_eq!(next(false, Some(now + 9 * minute)), Some(9));
    assert_eq!(next(false, Some(now - minute)), None);
}

#[tokio::test]
async fn a_sign_in_goes_with_the_device_that_began_it() {
    let office = Office::new().await;
    let _works = office.works();
    office.starts().await;
    let other = Laptop::joins(&office.bench.gateway);
    let begun = || {
        let core = office.bench.gateway.core();
        core.parts.sign_ins.begun.len()
    };
    assert_eq!(begun(), 1);
    let gone = |id| RemoveDevice { device: id };
    office.bench.gateway.set(gone(other.id)).unwrap();
    assert_eq!(begun(), 1);
    office.bench.gateway.set(gone(office.laptop.id)).unwrap();
    assert_eq!(begun(), 0);
}

#[test]
fn a_sign_in_is_your_doing_until_its_answer_is_exchanged() {
    let bench = Bench::new();
    let whose = connector().into();
    let mut core = bench.gateway.core();
    let mut view = core.view();
    assert!(!is_your_doing(&view, whose, now_ms()));
    let exchanges = &mut view.mine_mut::<State>().exchanges;
    exchanges.begins(whose);
    assert!(is_your_doing(&view, whose, now_ms()));
}
