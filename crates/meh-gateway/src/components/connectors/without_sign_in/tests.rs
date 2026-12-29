use super::*;
use crate::{
    components::{
        connectors::{probe, requests::sign_out, skills::has_skills},
        skills::tests::{comes, given, reads, turns},
    },
    test_harness::{Adds, Bench, Laptop, Worker, connector, project},
};
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use meh_daemon_common::mcp::skills::tests::resource;
use meh_link::{
    api::{
        Scope,
        connectors::{SignOut, WayIn},
        gateway_rpc::{GatewayRequest, GivenSkill},
        skill_sources::{Review, SkillIsNow, SourceSkill},
    },
    shared::SkillOrigin,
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
    let mut listed_uris = vec![REFUNDS];
    listed_uris.extend((is_signed_in || says.lists_billing).then_some(BILLING));
    let error = json!({"code": -32602, "message": "there's no such skill"});
    let is_listed = listed_uris.contains(&uri);
    let result = match method {
        "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {
            "tools": {}, "resources": {}, "extensions": {"io.modelcontextprotocol/skills": {}}},
            "serverInfo": {"name": "shop", "version": "1"}}),
        "tools/list" => json!({"tools": []}),
        "skills/list" => {
            let all = listed_uris.iter().map(|uri| entry(uri, is_signed_in));
            json!({"skills": all.collect::<Vec<_>>()})
        }
        "skills/get" if uri == BILLING && !is_signed_in && says.has_a_live_billing => {
            let mut live = entry(uri, false);
            live["resources"] = "dynamic".into();
            json!({"skill": live})
        }
        "skills/get" if is_listed => json!({"skill": entry(uri, is_signed_in)}),
        "resources/read" if is_listed => {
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
    worker: Worker,
    says: Shared,
    url: String,
    project: ProjectId,
}

fn names(told: &[GivenSkill]) -> Vec<&str> {
    told.iter().map(|its| &*its.name).collect()
}

fn whose() -> ToolOwner {
    connector().into()
}

fn from() -> SkillOrigin {
    SkillOrigin::Connector(whose())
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
        let worker = Worker::joins(&bench.gateway, 2);
        let shop = Self {
            bench,
            laptop,
            worker,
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
        shop.approves_all().await;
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

    async fn approves_all(&self) {
        let has_both = |all: &Vec<SourceSkill>| all.len() == 2;
        let all = meh_testing::until(async || self.shown(), has_both).await;
        let from = from();
        for its in all {
            let approved = turns(&self.bench.gateway, &from, &its.id, its.sum.as_deref());
            approved.await.unwrap();
        }
        self.gives(BOTH).await;
    }

    async fn gives(&self, wanted: &[&str]) {
        meh_testing::until(async || self.offered(), |names| *names == wanted).await;
    }

    async fn signs_out(&self) {
        let gateway = &self.bench.gateway;
        let caller = gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap();
        let asked = SignOut { connector: whose() };
        sign_out(gateway.clone(), caller, asked).await.unwrap();
        self.until_asked().await;
    }

    async fn tells(&mut self, wanted: &[&str]) {
        loop {
            if let GatewayRequest::Skills(told) = self.worker.next_order().await.what
                && names(&told.skills) == wanted
            {
                return;
            }
        }
    }

    async fn until_asked(&self) {
        let gateway = &self.bench.gateway;
        let caller = gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap();
        let asking = gateway.with(|core| probe::now(&mut core.view(), &caller, whose()));
        let _ = asking.ends().await;
    }

    fn offered(&self) -> Vec<String> {
        given(&self.bench.gateway, self.worker.id)
    }

    fn way_in(&self) -> WayIn {
        let index = self.bench.gateway.index();
        index.connectors[&connector()].way_in.clone()
    }

    fn shown(&self) -> Vec<SourceSkill> {
        let index = self.bench.gateway.index();
        let source = index.skill_source(&from()).cloned();
        source.map(|its| its.skills).unwrap_or_default()
    }

    fn skill(&self, name: &str) -> SourceSkill {
        let mut all = self.shown().into_iter();
        all.find(|its| its.name == name).unwrap()
    }

    fn mark(&self) -> Option<String> {
        let gateway = &self.bench.gateway;
        gateway.with(|core| has_skills(&core.view(), whose()).unwrap().mark)
    }
}

const NOTHING: &[&str] = &[];
const BOTH: &[&str] = &["billing", "refunds"];

#[tokio::test]
async fn requires_sign_in_withholds_skills_until_signed_in_again() {
    let mut shop = Shop::signed_in().await;
    shop.tells(BOTH).await;
    shop.says.lock().unwrap().lets_nobody_in = true;
    shop.signs_out().await;
    shop.tells(NOTHING).await;
    assert!(shop.says.lock().unwrap().asked > 0);
    assert_eq!(shop.way_in(), WayIn::SignedOut);
    assert_eq!(shop.offered(), NOTHING);
    let trouble = &shop.bench.gateway.index().connectors[&connector()].trouble;
    assert!(trouble.is_empty(), "{trouble:?}");
    shop.signs_in().await;
    shop.tells(BOTH).await;
}

#[tokio::test]
async fn server_allowing_access_without_sign_in_continues_with_its_skills() {
    let shop = Shop::signed_in().await;
    shop.signs_out().await;
    assert_eq!(shop.way_in(), WayIn::Nothing);
    shop.gives(&["refunds"]).await;
    let looked = serving::look_again(&shop.bench.gateway, whose());
    looked.await.unwrap();
    shop.gives(&["refunds"]).await;

    shop.signs_in().await;
    shop.gives(BOTH).await;
    shop.signs_out().await;
    shop.gives(&["refunds"]).await;
}

#[tokio::test]
async fn new_sign_in_restores_skills_when_files_match() {
    let shop = Shop::signed_in().await;
    shop.signs_out().await;
    shop.gives(&["refunds"]).await;
    shop.has_a_session_with(u64::MAX, Some("refresh"), 2);
    let looked = serving::look_again(&shop.bench.gateway, whose());
    looked.await.unwrap();
    shop.gives(BOTH).await;
}

#[tokio::test]
async fn skill_changed_without_sign_in_is_disabled_until_signed_in() {
    let shop = Shop::signed_in().await;
    shop.says.lock().unwrap().lists_billing = true;
    shop.signs_out().await;
    shop.gives(&["refunds"]).await;
    let billing = async || shop.skill("billing");
    let is_off = |its: &SourceSkill| {
        its.is == SkillIsNow::Off && matches!(its.review, Some(Review::Again { .. }))
    };
    meh_testing::until(billing, is_off).await;
    shop.signs_in().await;
    shop.gives(BOTH).await;
}

#[tokio::test]
async fn uncheckable_skill_does_not_block_other_skills_without_sign_in() {
    let shop = Shop::signed_in().await;
    shop.says.lock().unwrap().has_a_live_billing = true;
    shop.signs_out().await;
    assert_eq!(shop.way_in(), WayIn::Nothing);
    shop.gives(&["refunds"]).await;
}

#[tokio::test]
async fn listed_but_unauthorized_skill_without_sign_in_is_not_offered() {
    let shop = Shop::signed_in().await;
    shop.says.lock().unwrap().refuses = Some("resources/read");
    shop.signs_out().await;
    assert_eq!(shop.way_in(), WayIn::Nothing);
    let refunds = async || shop.skill("refunds");
    meh_testing::until(refunds, |its| its.is != SkillIsNow::On).await;
    let read = reads(&shop.bench.gateway, &from(), REFUNDS).await;
    assert!(read.is_err(), "a copy from the account is of no use now");
    assert_eq!(shop.offered(), NOTHING);
    shop.signs_in().await;
    shop.gives(BOTH).await;
}

#[tokio::test]
async fn skills_remain_while_sign_in_can_renew() {
    let mut shop = Shop::signed_in().await;
    shop.tells(BOTH).await;
    shop.has_a_session(1);
    assert!(shop.mark().is_some());
    assert_eq!(shop.offered(), BOTH);
    shop.has_a_session_with(1, None, 1);
    shop.tells(NOTHING).await;
    assert_eq!(shop.mark(), None, "nothing brings that sign-in back");
    assert_eq!(shop.offered(), NOTHING);
}

#[tokio::test]
async fn approval_mark_is_scoped_to_sign_in_session() {
    let shop = Shop::signed_in().await;
    let yours = shop.mark();
    shop.has_a_session(2);
    assert_eq!(shop.mark(), yours, "it was only renewed");
    shop.has_a_session_with(u64::MAX, Some("refresh"), 2);
    let anothers = shop.mark();
    assert_ne!(anothers, yours);
    shop.has_a_session_with(u64::MAX, Some("refresh"), None);
    let undated = shop.mark();
    shop.signs_out().await;
    let nobodys = shop.mark();
    assert!(nobodys.is_some());
    assert!(![yours, anothers, undated].contains(&nobodys));
}

#[tokio::test]
async fn probe_failure_without_sign_in_keeps_connector_signed_out() {
    for method in ["initialize", "tools/list", "skills/list"] {
        let shop = Shop::signed_in().await;
        shop.says.lock().unwrap().fails = Some(method);
        shop.signs_out().await;
        assert_eq!(shop.way_in(), WayIn::SignedOut, "{method}");
        assert_eq!(shop.offered(), NOTHING, "{method}");
        shop.says.lock().unwrap().fails = None;
        shop.until_asked().await;
        assert_eq!(shop.way_in(), WayIn::Nothing, "it can be checked again");
        shop.gives(&["refunds"]).await;
    }
}

#[tokio::test]
async fn transient_skill_fetch_failure_without_sign_in_stays_pending() {
    for (method, cant_be_had, given) in [
        ("skills/get", "billing", &["refunds"][..]),
        ("resources/read", "refunds", NOTHING),
    ] {
        let shop = Shop::signed_in().await;
        shop.says.lock().unwrap().fails = Some(method);
        shop.signs_out().await;
        assert_eq!(shop.way_in(), WayIn::Nothing, "{method}");
        shop.gives(given).await;
        comes(&shop.bench.gateway, &from()).await;
        let its = shop.skill(cant_be_had);
        assert_eq!((its.is, its.review), (SkillIsNow::Coming, None), "{method}");
        shop.says.lock().unwrap().fails = None;
        serving::look_again(&shop.bench.gateway, whose())
            .await
            .unwrap();
        comes(&shop.bench.gateway, &from()).await;
        shop.gives(&["refunds"]).await;
    }
}

#[tokio::test]
async fn signed_out_connector_is_probed_on_startup() {
    let shop = Shop::signed_in().await;
    shop.says.lock().unwrap().lets_nobody_in = true;
    shop.signs_out().await;
    let before = {
        let mut says = shop.says.lock().unwrap();
        says.lets_nobody_in = false;
        says.asked
    };
    probe::whats_unknown(&mut shop.bench.gateway.core().view());
    let asked = async || shop.says.lock().unwrap().asked;
    meh_testing::until(asked, |asked| *asked > before).await;
    shop.until_asked().await;
    shop.gives(&["refunds"]).await;
}

#[tokio::test]
async fn concurrent_sign_in_wins_over_without_sign_in_probe() {
    let shop = Shop::signed_in().await;
    shop.says.lock().unwrap().lets_nobody_in = true;
    shop.signs_out().await;
    shop.says.lock().unwrap().lets_nobody_in = false;
    let gateway = &shop.bench.gateway;
    let request = gateway.with(|core| build_probe(&core.view(), connector()));
    let request = request.unwrap();
    let result = run_probe(gateway, connector(), &request)
        .await
        .map_err(|why| why.message)
        .unwrap();
    shop.signs_in().await;
    save_if_still_signed_out(gateway, connector(), request, result).unwrap();
    assert!(matches!(shop.way_in(), WayIn::SignedIn { .. }));
    shop.gives(BOTH).await;
}
