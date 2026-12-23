use super::*;
use crate::{
    gateway::{
        bench::{Adds, Bench, Laptop, Worker, connector, project},
        components::connectors::{
            copies,
            requests::sign_out,
            skills::{get_connector_skill, turn_connector_skill},
            trying,
        },
    },
    mcp::skills::tests::resource,
};
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use meh_link::{
    api::{
        Scope,
        connector_skills::{
            Difference, FileToReview, GetConnectorSkill, Standing, TurnConnectorSkill,
        },
        connectors::{SignOut, WayIn},
        order::What,
    },
    shared::State as Settings,
};
use meh_proto::id::ProjectId;
use serde_json::Value;
use std::sync::Mutex;
use tokio::net::TcpListener;

const REFUNDS: &str = "skill://refunds/SKILL.md";
const BILLING: &str = "skill://billing/SKILL.md";

#[derive(Default)]
struct Says {
    lets_nobody_in: bool,
    lists_billing: bool,
    refuses: Option<&'static str>,
    fails: Option<&'static str>,
    has_a_live_billing: bool,
    asked: usize,
}

type Shared = Arc<Mutex<Says>>;

fn sheet(uri: &str, is_signed_in: bool) -> String {
    let name = uri.split('/').nth(2).unwrap();
    let who = if is_signed_in { "you" } else { "anybody" };
    let who = if uri == REFUNDS { "all" } else { who };
    format!("---\nname: {name}\ndescription: For {who}\n---\nFor {who}.")
}

fn entry(uri: &str, is_signed_in: bool) -> Value {
    let sheet = sheet(uri, is_signed_in);
    let about = sheet.rsplit("---\n").next().unwrap().trim_end_matches('.');
    json!({"uri": uri, "resources": [resource(uri, &sheet)],
        "frontmatter": {"name": uri.split('/').nth(2), "description": about}})
}

fn answers(says: &Shared, headers: &HeaderMap, asked: &Value) -> Response {
    let mut says = says.lock().unwrap();
    let is_signed_in = headers.contains_key("authorization");
    let method = asked["method"].as_str().unwrap();
    says.asked += usize::from(method == "initialize" && !is_signed_in);
    if !is_signed_in && (says.lets_nobody_in || says.refuses == Some(method)) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if !is_signed_in && says.fails == Some(method) {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let uri = asked["params"]["uri"].as_str().unwrap_or_default();
    let mut there = vec![REFUNDS];
    there.extend((is_signed_in || says.lists_billing).then_some(BILLING));
    let error = json!({"code": -32602, "message": "there's no such skill"});
    let is_there = there.contains(&uri);
    let result = match method {
        "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {
            "tools": {}, "resources": {}, "extensions": {"io.modelcontextprotocol/skills": {}}},
            "serverInfo": {"name": "shop", "version": "1"}}),
        "tools/list" => json!({"tools": []}),
        "skills/list" => {
            let all = there.iter().map(|uri| entry(uri, is_signed_in));
            json!({"skills": all.collect::<Vec<_>>()})
        }
        "skills/get" if uri == BILLING && !is_signed_in && says.has_a_live_billing => {
            let mut live = entry(uri, false);
            live["resources"] = "dynamic".into();
            json!({"skill": live})
        }
        "skills/get" if is_there => json!({"skill": entry(uri, is_signed_in)}),
        "resources/read" if is_there => {
            json!({"contents": [{"uri": uri, "text": sheet(uri, is_signed_in)}]})
        }
        "skills/get" | "resources/read" => {
            return Json(json!({"jsonrpc": "2.0", "id": asked["id"], "error": error}))
                .into_response();
        }
        _ => return StatusCode::ACCEPTED.into_response(),
    };
    Json(json!({"jsonrpc": "2.0", "id": asked["id"], "result": result})).into_response()
}

struct Shop {
    bench: Bench,
    laptop: Laptop,
    says: Shared,
    url: String,
    project: ProjectId,
}

fn names_on(told: &Settings) -> Vec<String> {
    let all = told.agreed_skills.get(&whose()).into_iter().flatten();
    let on = all.filter(|(_, its)| its.is_on());
    on.map(|(_, its)| its.name.clone()).collect()
}

fn whose() -> Whose {
    connector().into()
}

impl Shop {
    async fn signed_in() -> Self {
        let says = Shared::default();
        let theirs = says.clone();
        let asked = post(async move |headers: HeaderMap, Json(asked): Json<Value>| {
            answers(&theirs, &headers, &asked)
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let router = Router::new().route("/mcp", asked);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let shop = Self {
            bench,
            laptop,
            says,
            url: format!("http://0.0.0.0:{port}/mcp"),
            project: ProjectId::made_at(1),
        };
        let gateway = &shop.bench.gateway;
        gateway.set(project(shop.project, "api")).unwrap();
        let server = McpServer::Http {
            url: shop.url.clone(),
            secrets: BTreeMap::new(),
            sign_in: true,
        };
        let (id, name) = (connector(), "Shop".into());
        gateway.set(Adds::Connector { id, name, server }).unwrap();
        drop(tokio::spawn(gateway.clone().works()));
        shop.signs_in().await;
        shop.agrees_to_all();
        shop
    }

    async fn signs_in(&self) {
        self.has_a_session(u64::MAX);
        serving::look_again(&self.bench.gateway, whose())
            .await
            .unwrap();
    }

    fn has_a_session(&self, ends_ms: u64) {
        self.has_a_session_with(ends_ms, Some("refresh"), 1);
    }

    fn has_a_session_with(
        &self,
        ends_ms: u64,
        refresh: Option<&str>,
        since_ms: impl Into<Option<u64>>,
    ) {
        let session = json!({
            "server": self.url, "who": null, "since_ms": since_ms.into(),
            "client": {"id": "meh", "secret": null, "sends_secret_in_body": true,
                "token_endpoint": "http://127.0.0.1:1/token", "revocation_endpoint": null},
            "tokens": {"access": "access", "refresh": refresh, "ends_ms": ends_ms},
        });
        let id = SecretId::SignIn { whose: whose() };
        let gateway = &self.bench.gateway;
        gateway
            .with(|core| {
                core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                    step.edit(|state| {
                        let its = state.connectors.get_mut(&connector()).unwrap();
                        if let McpServer::Http { sign_in, .. } = &mut its.server {
                            *sign_in = true;
                        }
                        Ok(())
                    })?;
                    Ok(step.secrets().set(&id, session.to_string(), None)?)
                })
            })
            .unwrap();
    }

    fn agrees_to_all(&self) {
        let gateway = &self.bench.gateway;
        let all = gateway.index().connectors[&connector()].skills.clone();
        assert_eq!(all.len(), 2);
        gateway
            .with(|core| {
                core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                    step.edit(|state| {
                        for its in all {
                            let agreed = AgreedSkill {
                                name: its.name,
                                sums: its.sum.into_iter().collect(),
                                ..AgreedSkill::default()
                            };
                            let mine = state.agreed_skills.entry(whose()).or_default();
                            mine.insert(its.uri, agreed);
                        }
                        Ok(())
                    })
                })
            })
            .unwrap();
        assert_eq!(self.offered(), ["billing", "refunds"]);
    }

    async fn signs_out(&self) {
        let gateway = &self.bench.gateway;
        let caller = gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap();
        let asked = SignOut { connector: whose() };
        sign_out(gateway.clone(), caller, asked).await.unwrap();
        self.until_asked().await;
    }

    async fn tells(&self, worker: &mut Worker, wanted: &[&str]) {
        loop {
            if let What::State(told) = worker.next_order().await.what
                && names_on(&told.state) == wanted
            {
                return;
            }
        }
    }

    async fn until_asked(&self) {
        let gateway = &self.bench.gateway;
        let caller = gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap();
        let asking = gateway.with(|core| trying::now(&mut core.view(), &caller, whose()));
        let _ = asking.ends().await;
    }

    fn told(&self) -> Settings {
        let mut state = self.bench.gateway.index().state;
        self.bench.gateway.with(|core| {
            let view = core.view();
            state.leave_out_skills_unless(|whose| serving::is_let_in(&view, whose));
        });
        state
    }

    fn offered(&self) -> Vec<String> {
        names_on(&self.told())
    }

    fn way_in(&self) -> WayIn {
        let index = self.bench.gateway.index();
        index.connectors[&connector()].way_in.clone()
    }

    fn shown(&self) -> Vec<(String, Standing)> {
        let index = self.bench.gateway.index();
        let all = index.connectors[&connector()].skills.iter();
        all.map(|its| (its.name.clone(), its.standing)).collect()
    }
}

const NOTHING: [&str; 0] = [];

#[tokio::test]
async fn one_that_wants_a_sign_in_gives_no_skills_until_you_are_signed_in_again() {
    let shop = Shop::signed_in().await;
    let mut worker = Worker::joins(&shop.bench.gateway, 2);
    let all = ["billing", "refunds"];
    shop.tells(&mut worker, &all).await;
    shop.says.lock().unwrap().lets_nobody_in = true;
    shop.signs_out().await;
    shop.tells(&mut worker, &[]).await;
    assert!(shop.says.lock().unwrap().asked > 0);
    assert_eq!(shop.way_in(), WayIn::SignedOut);
    assert_eq!(shop.offered(), NOTHING);
    let trouble = &shop.bench.gateway.index().connectors[&connector()].trouble;
    assert!(trouble.is_empty(), "{trouble:?}");
    shop.signs_in().await;
    assert_eq!(shop.offered(), all);
    shop.tells(&mut worker, &all).await;
}

#[tokio::test]
async fn one_that_lets_anybody_in_goes_on_with_what_it_gives_them() {
    let shop = Shop::signed_in().await;
    shop.signs_out().await;
    assert_eq!(shop.way_in(), WayIn::Nothing);
    assert_eq!(shop.offered(), ["refunds"]);
    assert_eq!(shop.shown(), [("refunds".to_owned(), Standing::On)]);
    serving::look_again(&shop.bench.gateway, whose())
        .await
        .unwrap();
    assert_eq!(shop.offered(), ["refunds"]);

    shop.signs_in().await;
    assert_eq!(
        shop.offered(),
        ["billing", "refunds"],
        "nobody has to look again"
    );
    shop.signs_out().await;
    assert_eq!(shop.offered(), ["refunds"]);
}

#[tokio::test]
async fn a_skill_that_says_something_else_to_anybody_is_off_and_the_approved_one_is_kept() {
    let shop = Shop::signed_in().await;
    shop.says.lock().unwrap().lists_billing = true;
    shop.signs_out().await;
    assert_eq!(shop.offered(), ["refunds"]);
    let shown = [("billing", Standing::Off), ("refunds", Standing::On)];
    assert_eq!(shop.shown(), shown.map(|(name, is)| (name.to_owned(), is)));
    shop.signs_in().await;
    assert_eq!(shop.offered(), ["billing", "refunds"]);
}

#[tokio::test]
async fn one_skill_that_cant_be_checked_doesnt_keep_the_others_from_anybody() {
    let shop = Shop::signed_in().await;
    shop.says.lock().unwrap().has_a_live_billing = true;
    shop.signs_out().await;
    assert_eq!(shop.way_in(), WayIn::Nothing);
    assert_eq!(shop.offered(), ["refunds"]);
}

#[tokio::test]
async fn saying_no_to_what_anybody_gets_keeps_the_yes_from_before() {
    let shop = Shop::signed_in().await;
    shop.says.lock().unwrap().lists_billing = true;
    shop.signs_out().await;
    let gateway = &shop.bench.gateway;
    let caller = || gateway.lets_in(shop.laptop.id, &[Scope::Admin]).unwrap();
    let asked = GetConnectorSkill {
        connector: whose(),
        uri: BILLING.into(),
    };
    let its = get_connector_skill(gateway.clone(), caller(), asked).await;
    let its = its.unwrap();
    let is_plain = |file: &FileToReview| file.since_last_time == Difference::Nothing;
    assert!(
        its.files.iter().all(is_plain),
        "nobody said yes to this one"
    );
    for agreed_to in [Some(its.sum), None] {
        let asked = TurnConnectorSkill {
            connector: whose(),
            uri: BILLING.into(),
            agreed_to,
        };
        let turned = turn_connector_skill(gateway.clone(), caller(), asked);
        turned.await.unwrap();
    }
    assert_eq!(shop.offered(), ["refunds"]);
    shop.signs_in().await;
    assert_eq!(shop.offered(), ["billing", "refunds"]);
}

#[tokio::test]
async fn one_that_lists_a_skill_but_doesnt_give_it_to_anybody_doesnt_offer_it() {
    for method in ["skills/get", "resources/read"] {
        let shop = Shop::signed_in().await;
        shop.says.lock().unwrap().refuses = Some(method);
        shop.signs_out().await;
        assert_eq!(shop.way_in(), WayIn::Nothing, "{method}");
        assert_eq!(shop.offered(), NOTHING, "{method}");
        shop.signs_in().await;
        assert_eq!(shop.offered(), ["billing", "refunds"], "{method}");
    }
}

#[tokio::test]
async fn a_copy_from_the_account_is_of_no_use_once_its_signed_out() {
    let shop = Shop::signed_in().await;
    let gateway = &shop.bench.gateway;
    let sum = gateway.index().state.agreed_skills[&whose()][REFUNDS]
        .sums
        .first()
        .cloned();
    let sum = sum.unwrap();
    let has_a_copy = async || {
        let kept_as = copies::agreed_as(whose(), &sum);
        copies::written(gateway, whose(), (&kept_as, &sum))
            .await
            .is_some()
    };
    meh_testing::until(has_a_copy, |has| *has).await;
    shop.says.lock().unwrap().refuses = Some("resources/read");
    shop.signs_out().await;
    assert!(has_a_copy().await, "it comes back with the sign-in");
    let caller = || gateway.lets_in(shop.laptop.id, &[Scope::Admin]).unwrap();
    let (connector, uri) = (whose(), REFUNDS.to_owned());
    let asked = GetConnectorSkill { connector, uri };
    assert!(
        get_connector_skill(gateway.clone(), caller(), asked)
            .await
            .is_err()
    );
    let asked = TurnConnectorSkill {
        connector,
        uri: REFUNDS.into(),
        agreed_to: Some(sum.clone()),
    };
    assert!(
        turn_connector_skill(gateway.clone(), caller(), asked)
            .await
            .is_err()
    );
    assert_eq!(shop.offered(), NOTHING);
}

#[tokio::test]
async fn skills_stay_while_a_sign_in_waits_to_be_renewed() {
    let shop = Shop::signed_in().await;
    let mut worker = Worker::joins(&shop.bench.gateway, 2);
    shop.tells(&mut worker, &["billing", "refunds"]).await;
    shop.has_a_session(1);
    let gateway = &shop.bench.gateway;
    let gives = || gateway.with(|core| serving::gives_skills(&core.view(), whose()));
    assert!(gives());
    assert_eq!(shop.offered(), ["billing", "refunds"]);
    shop.has_a_session_with(1, None, 1);
    shop.tells(&mut worker, &[]).await;
    assert!(!gives(), "nothing brings that sign-in back");
    assert_eq!(shop.offered(), NOTHING);
}

#[tokio::test]
async fn a_version_that_waits_only_counts_for_the_sign_in_that_fetched_it() {
    let shop = Shop::signed_in().await;
    let kept_as = || {
        let gateway = &shop.bench.gateway;
        gateway.with(|core| copies::pending_as(&core.view(), whose(), "sum"))
    };
    let yours = kept_as();
    shop.has_a_session(2);
    assert_eq!(kept_as(), yours, "it was only renewed");
    shop.has_a_session_with(u64::MAX, Some("refresh"), 2);
    let anothers = kept_as();
    assert_ne!(anothers, yours);
    shop.has_a_session_with(u64::MAX, Some("refresh"), None);
    let undated = kept_as();
    shop.signs_out().await;
    assert!(
        ![yours, anothers, undated].contains(&kept_as()),
        "it's nobody's"
    );
}

#[tokio::test]
async fn one_that_cant_say_what_anybody_gets_stays_signed_out() {
    for method in [
        "initialize",
        "tools/list",
        "skills/list",
        "skills/get",
        "resources/read",
    ] {
        let shop = Shop::signed_in().await;
        shop.says.lock().unwrap().fails = Some(method);
        shop.signs_out().await;
        assert_eq!(shop.way_in(), WayIn::SignedOut, "{method}");
        assert_eq!(shop.offered(), NOTHING, "{method}");
        shop.says.lock().unwrap().fails = None;
        shop.until_asked().await;
        assert_eq!(shop.way_in(), WayIn::Nothing, "it can be checked again");
        assert_eq!(shop.offered(), ["refunds"], "{method}");
    }
}

#[tokio::test]
async fn one_that_was_signed_out_before_is_asked_when_the_gateway_starts() {
    let shop = Shop::signed_in().await;
    shop.says.lock().unwrap().lets_nobody_in = true;
    shop.signs_out().await;
    let before = {
        let mut says = shop.says.lock().unwrap();
        says.lets_nobody_in = false;
        says.asked
    };
    trying::whats_unknown(&mut shop.bench.gateway.core().view());
    let asked = async || shop.says.lock().unwrap().asked;
    meh_testing::until(asked, |asked| *asked > before).await;
    shop.until_asked().await;
    assert_eq!(shop.offered(), ["refunds"]);
}

#[tokio::test]
async fn a_sign_in_that_comes_first_wins() {
    let shop = Shop::signed_in().await;
    shop.says.lock().unwrap().lets_nobody_in = true;
    shop.signs_out().await;
    shop.says.lock().unwrap().lets_nobody_in = false;
    let gateway = &shop.bench.gateway;
    let asked = gateway.with(|core| what_to_ask(&core.view(), connector()));
    let asked = asked.unwrap();
    let found = finds(&asked).await.map_err(|why| why.message).unwrap();
    shop.signs_in().await;
    goes_on(gateway, connector(), asked, found).unwrap();
    assert!(matches!(shop.way_in(), WayIn::SignedIn { .. }));
    assert_eq!(shop.offered(), ["billing", "refunds"]);
}
