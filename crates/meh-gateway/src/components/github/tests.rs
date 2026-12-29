mod looked_for;

use super::*;
use crate::bench::{Adds, Bench, Worker, hello, on_the_internet, project, summary};
use crate::components::extensions::App;
use crate::shared::github::whose;
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Request, State as Shared},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{AppendHeaders, IntoResponse, Response},
    routing::post,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_core::Stream;
use meh_daemon_common::{git_request::GitRequest, internet::Internet};
use meh_link::api::{
    GatewayRequest, Report, WorkerInfo, members::RemoveDevice, projects::RemoveProject,
};
use meh_proto::{
    event::{Archived, Awaited, Checks, PrState, PrStatus, PullRequest, Wait},
    id::{ProfileId, ProjectId, ThreadId, WaitId},
    pr::{NewPr, PrId},
    thread::{Summary, Went},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    future::poll_fn,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};
use tokio::{net::TcpListener, sync::Semaphore, task::JoinHandle};

#[derive(Clone)]
pub(super) struct Pretend {
    at: String,
    internet: Internet,
    pub(super) seen: Arc<Mutex<Seen>>,
    pub(super) may_answer: Arc<Semaphore>,
}

pub(super) struct Open {
    pub(super) number: u64,
    pub(super) into: &'static str,
    pub(super) from: &'static str,
    pub(super) branch: &'static str,
    pub(super) created: &'static str,
}

impl Open {
    pub(super) fn usual(number: u64) -> Self {
        Self {
            number,
            into: "acme/api",
            from: "acme/api",
            branch: "meh/fix-it",
            created: "2026-12-01T00:00:00Z",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum LaterPages {
    #[default]
    None,
    Lost,
    Endless,
}

#[derive(Default)]
pub(super) struct Seen {
    pub(super) open: Vec<Open>,
    pub(super) parent: Option<&'static str>,
    pub(super) is_merged_meanwhile: bool,
    pub(super) codes: u32,
    pub(super) renewals: Vec<String>,
    pub(super) revoked: Vec<String>,
    granted: Vec<String>,
    renewed: Vec<String>,
    pub(super) is_down: bool,
    pub(super) cant_end: bool,
    pub(super) refuses: Option<&'static str>,
    pub(super) forgets_who: bool,
    title: String,
    asked: Vec<Vec<u64>>,
    queries: Vec<String>,
    holds: Option<&'static str>,
    pub(super) why: Option<&'static str>,
    is_open_already: bool,
    pub(super) most_at_once: Option<usize>,
    pub(super) points_left: Option<u64>,
    pub(super) later_pages: LaterPages,
    pub(super) rest: BTreeMap<String, Value>,
    pub(super) commits: BTreeMap<String, Value>,
}

impl Pretend {
    pub(super) async fn starts() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut github = Self {
            at: format!("http://{}", listener.local_addr().unwrap()),
            internet: Internet::nowhere(),
            seen: Arc::default(),
            may_answer: Arc::new(Semaphore::new(1000)),
        };
        let its = github.clone();
        let answers_there = move |to: String, asked| its.clone().signs_in(to, asked);
        github.internet = on_the_internet(answers_there).await;
        let router = Router::new()
            .route("/graphql", post(answers))
            .fallback(git)
            .with_state(github.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        github
    }

    pub(super) fn bench(&self) -> Bench {
        self.bench_with(App::read("meh-app its-secret"))
    }

    pub(super) fn bench_with(&self, app: Option<App>) -> Bench {
        let bench = Bench::with_github_and(&self.at, self.internet.clone(), app);
        tokio::spawn(bench.gateway.clone().works());
        bench
    }

    pub(super) fn set(&self, change: impl FnOnce(&mut Seen)) {
        change(&mut self.seen.lock().unwrap());
    }

    pub(super) fn times(&self, what: &str) -> usize {
        let seen = self.seen.lock().unwrap();
        seen.queries.iter().filter(|its| its.contains(what)).count()
    }

    pub(super) fn holds_back(&self, what: &'static str) {
        self.answers_nothing_yet();
        self.set(|seen| seen.holds = Some(what));
    }

    pub(super) async fn is_asked(&self, what: &str) {
        let times = async || self.times(what);
        meh_testing::until(times, |times| *times > 0).await;
    }

    fn asked(&self) -> Vec<Vec<u64>> {
        self.seen.lock().unwrap().asked.clone()
    }

    pub(super) fn answers_nothing_yet(&self) {
        self.may_answer.forget_permits(usize::MAX);
    }
}

type Fields = BTreeMap<String, String>;

fn says_no(why: &str) -> Response {
    let said = json!({"error": why, "error_description": "It's in GitHub's docs."});
    Json(said).into_response()
}

impl Pretend {
    async fn signs_in(self, to: String, asked: Request) -> Response {
        let (about, body) = asked.into_parts();
        let body = to_bytes(body, 64 * 1024).await.unwrap();
        let sent = |name: &str| Some(about.headers.get(name)?.to_str().unwrap().to_owned());
        assert!(sent("user-agent").is_some(), "GitHub refuses who has none");
        if to == "github.com/login/oauth/access_token" {
            assert_eq!(about.method, Method::POST);
            assert_eq!(sent("accept").as_deref(), Some("application/json"));
            assert_eq!(sent("authorization"), None, "its secret is in the form");
            let fields = url::form_urlencoded::parse(&body).into_owned().collect();
            return self.grants(&fields).await;
        }
        let authorization = sent("authorization").unwrap();
        if to == "api.github.com/user" {
            assert_eq!(about.method, Method::GET);
            let seen = self.seen.lock().unwrap();
            if seen.forgets_who {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            let last = seen.granted.last().unwrap();
            assert_eq!(authorization, format!("Bearer {last}"));
            return Json(json!({"login": "dana", "email": null})).into_response();
        }
        let what = to.strip_prefix("api.github.com/applications/meh-app/");
        assert_eq!(about.method, Method::DELETE);
        let app = STANDARD.encode("meh-app:its-secret");
        assert_eq!(authorization, format!("Basic {app}"));
        let sent: Value = serde_json::from_slice(&body).unwrap();
        let token = sent["access_token"].as_str().unwrap();
        self.revokes(what.unwrap(), token).into_response()
    }

    async fn grants(&self, asked: &Fields) -> Response {
        if asked["client_id"] != "meh-app" || asked["client_secret"] != "its-secret" {
            return says_no("incorrect_client_credentials");
        }
        let number = {
            let mut seen = self.seen.lock().unwrap();
            match asked.get("refresh_token") {
                Some(token) => {
                    assert_eq!(asked["grant_type"], "refresh_token");
                    assert!(!asked.contains_key("scope"));
                    seen.renewals.push(token.clone());
                }
                None => {
                    assert!(asked.contains_key("code_verifier"));
                    assert!(asked["redirect_uri"].starts_with("http://127.0.0.1:"));
                    seen.codes += 1;
                }
            }
            1 + seen.renewals.len()
        };
        self.may_answer.acquire().await.unwrap().forget();
        let mut seen = self.seen.lock().unwrap();
        if seen.is_down {
            return StatusCode::BAD_GATEWAY.into_response();
        }
        if let Some(why) = seen.refuses {
            return says_no(why);
        }
        if let Some(token) = asked.get("refresh_token") {
            if seen.renewed.contains(token) {
                return says_no("bad_refresh_token");
            }
            seen.renewed.push(token.clone());
        }
        let access = format!("gho-{number}");
        seen.granted.push(access.clone());
        let granted = json!({
            "access_token": access, "refresh_token": format!("ghr-{number}"),
            "expires_in": 28800, "refresh_token_expires_in": 15897600, "token_type": "bearer",
            "scope": if asked.contains_key("code") { "repo,workflow" } else { "" },
        });
        Json(granted).into_response()
    }

    fn revokes(&self, what: &str, token: &str) -> StatusCode {
        assert!(["grant", "token"].contains(&what));
        let mut seen = self.seen.lock().unwrap();
        if seen.is_down || seen.cant_end {
            return StatusCode::BAD_GATEWAY;
        }
        if seen.renewed.contains(&token.replace("gho-", "ghr-")) {
            return StatusCode::NOT_FOUND;
        }
        seen.revoked.push(format!("{what} {token}"));
        StatusCode::NO_CONTENT
    }
}

async fn git(Shared(github): Shared<Pretend>, uri: Uri) -> Response {
    let asks = format!("git {uri}");
    let holds = {
        let mut seen = github.seen.lock().unwrap();
        seen.queries.push(asks.clone());
        seen.holds
    };
    if holds.is_some_and(|holds| asks.contains(holds)) {
        github.may_answer.acquire().await.unwrap().forget();
    }
    let said = github.seen.lock().unwrap().rest.get(uri.path()).cloned();
    match said {
        Some(said) => Json(said).into_response(),
        None if uri.path().contains("/actions/") => StatusCode::NOT_FOUND.into_response(),
        None if holds == Some("half of it") => {
            let half = Slow(Some(Box::new(|| "half of it".to_owned())));
            Body::from_stream(StaysOpen(half)).into_response()
        }
        None => "refs".into_response(),
    }
}

fn about_opening(query: &str, is_open_already: bool) -> Option<Value> {
    let is = |what: &str| query.contains(what);
    let its = json!({"id": "R1", "defaultBranchRef": {"name": "main"}});
    if is("into: repository") {
        return Some(json!({"data": {"into": its, "from": its}}));
    }
    if is("createPullRequest") && is_open_already {
        let message = "A pull request already exists for acme:meh/fix-it.";
        return Some(json!({"data": null, "errors": [{"message": message}]}));
    }
    if is("createPullRequest") {
        let opened = json!({"pullRequest": {"number": 7}});
        return Some(json!({"data": {"createPullRequest": opened}}));
    }
    None
}

fn about_branches(query: &str, seen: &Seen) -> Value {
    let quoted = |text: &str, after: &str| {
        let rest = text.split(after).nth(1).unwrap();
        rest.split('"').nth(1).unwrap().to_owned()
    };
    let each = query.split(": repository(").skip(1).enumerate();
    let each = each.map(|(at, asked)| {
        let own = format!("{}/{}", quoted(asked, "owner: "), quoted(asked, "name: "));
        let branch = quoted(asked, "headRefName: ");
        let into = |repository: &str| {
            let its = seen.open.iter();
            let its = its.filter(|its| its.into == repository && its.branch == branch);
            let nodes = its.map(|its| {
                let url = format!("https://github.com/{}/pull/{}", its.into, its.number);
                json!({"url": url, "createdAt": its.created, "headRepository": {"id": its.from}})
            });
            json!({"id": repository, "pullRequests": {"nodes": nodes.collect::<Vec<_>>()}})
        };
        let mut its = into(&own);
        its["parent"] = seen.parent.map_or(Value::Null, into);
        (format!("b{at}"), its)
    });
    json!({"data": each.collect::<serde_json::Map<_, _>>()})
}

async fn answers(github: Shared<Pretend>, asked: Json<Value>) -> Response {
    let left = github.seen.lock().unwrap().points_left;
    let said = says(github, asked).await;
    let points = left.map(|left| {
        [
            ("x-ratelimit-remaining", left.to_string()),
            ("x-ratelimit-limit", "5000".to_owned()),
            ("x-ratelimit-reset", "99999999999".to_owned()),
        ]
    });
    match points {
        Some(points) => (AppendHeaders(points), said).into_response(),
        None => said,
    }
}

async fn says(Shared(github): Shared<Pretend>, Json(asked): Json<Value>) -> Response {
    let query = asked["query"].as_str().unwrap();
    let (holds, why, is_open_already) = {
        let mut seen = github.seen.lock().unwrap();
        seen.queries.push(query.to_owned());
        (seen.holds, seen.why, seen.is_open_already)
    };
    let numbers = query.split("pullRequest(number: ").skip(1);
    let numbers = numbers.map(|rest| rest.split(')').next().unwrap().parse().unwrap());
    let numbers: Vec<u64> = numbers.collect();
    let title = {
        let mut seen = github.seen.lock().unwrap();
        if !numbers.is_empty() && !query.contains("headRefName") {
            seen.asked.push(numbers.clone());
        }
        seen.title.clone()
    };
    if holds.is_none_or(|holds| query.contains(holds)) {
        github.may_answer.acquire().await.unwrap().forget();
    }
    if let Some(message) = why {
        let errors = json!([{"message": message, "path": ["p0"]}]);
        return Json(json!({"data": null, "errors": errors})).into_response();
    }
    let most = github.seen.lock().unwrap().most_at_once;
    let repositories = query.matches(": repository(").count();
    if most.is_some_and(|most| repositories > most) {
        let error = json!({
            "type": "RESOURCE_LIMITS_EXCEEDED", "path": ["p1", "pullRequest", "reviewThreads"],
            "message": "Resource limits for this query exceeded.",
        });
        let some = json!({"p0": {"pullRequest": {"number": numbers.first()}}});
        return Json(json!({"data": some, "errors": [error]})).into_response();
    }
    if let Some(said) = about_opening(query, is_open_already) {
        return Json(said).into_response();
    }
    let later_pages = github.seen.lock().unwrap().later_pages;
    let has_more = later_pages != LaterPages::None;
    if later_pages == LaterPages::Lost && query.contains("after: ") {
        let letter = if query.contains(" c0: ") { "c0" } else { "p0" };
        let error = json!({"message": "Something went wrong", "path": [letter]});
        return Json(json!({"data": {letter: null}, "errors": [error]})).into_response();
    }
    if query.contains(" b0: ") {
        let said = about_branches(query, &github.seen.lock().unwrap());
        return Json(said).into_response();
    }
    if query.contains(" c0: ") {
        let seen = github.seen.lock().unwrap();
        let each = query.split(": repository(").skip(1).enumerate();
        let each = each.map(|(at, asked)| {
            let its = seen
                .commits
                .iter()
                .find(|(commit, _)| asked.contains(*commit));
            let its = its.map_or(Value::Null, |(commit, contexts)| {
                let info = json!({"hasNextPage": has_more, "endCursor": "1"});
                let rollup = json!({"contexts": {"nodes": contexts, "pageInfo": info}});
                json!({"oid": commit, "statusCheckRollup": rollup})
            });
            let its = match asked.contains("pullRequest(number") {
                true => json!({"pullRequest": {"commits": {"nodes": [{"commit": its}]}}}),
                false => json!({"object": its}),
            };
            (format!("c{at}"), its)
        });
        let data: serde_json::Map<_, _> = each.collect();
        return Json(json!({"data": data})).into_response();
    }
    if query.contains(" r0: ") {
        let now = json!({"r0": {"nameWithOwner": "acme/api"}});
        return Json(json!({"data": now})).into_response();
    }
    let is_merged = github.seen.lock().unwrap().is_merged_meanwhile;
    let state = if is_merged { "MERGED" } else { "OPEN" };
    let into = |number: &str| {
        let seen = github.seen.lock().unwrap();
        let its = seen
            .open
            .iter()
            .find(|its| number == its.number.to_string());
        its.map_or("acme/api", |its| its.into)
    };
    let each = numbers.iter().enumerate().map(|(at, number)| {
        let info = json!({"hasNextPage": has_more, "endCursor": "1"});
        let rollup = json!({"contexts": {"nodes": [], "pageInfo": info}});
        let pr = json!({
            "commits": {"nodes": [{"commit": {"statusCheckRollup": rollup}}]},
            "id": format!("PR_{number}"), "number": number, "title": title, "state": state,
            "url": format!("https://github.com/{}/pull/{number}", into(&number.to_string())), "isDraft": false,
            "headRefName": "meh/fix-it", "headRefOid": "a".repeat(40),
            "headRepository": {"nameWithOwner": "acme/api"}, "mergeable": "MERGEABLE",
            "mergeStateStatus": "CLEAN", "viewerDidAuthor": true,
        });
        let found = json!({"viewerDefaultMergeMethod": "SQUASH", "pullRequest": pr});
        (format!("p{at}"), found)
    });
    let data: serde_json::Map<_, _> = each.collect();
    Json(json!({"data": data})).into_response()
}

pub(super) const HOUR: u64 = 60 * 60 * 1000;

pub(super) fn is_signed_in(bench: &Bench, ends_ms: u64) {
    bench.is_in_github("dana", 1, ends_ms);
}

pub(super) fn shows_no_token(bench: &Bench) {
    let shown = bench.gateway.with(|core| {
        let view = core.view();
        let its = (view.mine::<State>(), view.secrets(), view.index());
        format!("{its:?}")
    });
    assert!(shown.contains("dana"), "it shows something");
    assert!(!shown.contains("gho-") && !shown.contains("ghr-"));
}

fn id(number: u64) -> PrId {
    PrId::new("acme/api", number).unwrap()
}

pub fn with(number: u64, waits_for: Option<Awaited>) -> Summary {
    let mut summary = summary(ProfileId::made_at(1));
    summary.pr = Some(PullRequest {
        node: String::new(),
        title: String::new(),
        number,
        url: format!("https://github.com/acme/api/pull/{number}"),
        state: PrState::Open,
        checks: Checks::None,
        changes_requested: false,
        status: PrStatus::of(PrState::Open, Checks::None, false),
    });
    let wait = |what| Wait {
        id: WaitId::made_at(1),
        what,
        text: String::new(),
        until_ms: u64::MAX,
        has_deadline: false,
        is_automatic: false,
        auto_track: Default::default(),
    };
    summary.waits = waits_for.into_iter().map(wait).collect();
    summary
}

pub(super) fn has_a_project(bench: &Bench) -> ProjectId {
    has_a_project_at(bench, "acme/api")
}

pub(super) fn has_a_project_at(bench: &Bench, repository: &str) -> ProjectId {
    let api = ProjectId::made_at(1);
    bench.gateway.set(project(api, "api")).unwrap();
    let remote = Some(format!("https://github.com/{repository}"));
    let op = Adds::Remote { id: api, remote };
    bench.gateway.set(op).unwrap();
    api
}

fn lists(bench: &Bench, worker: &Worker, all: Vec<(ThreadId, Summary)>) {
    lists_as(bench, worker, WorkerInfo::default(), all);
}

fn lists_as(bench: &Bench, worker: &Worker, info: WorkerInfo, all: Vec<(ThreadId, Summary)>) {
    let api = ProjectId::made_at(1);
    let threads = all.into_iter();
    let threads: BTreeMap<_, _> = threads.map(|(id, its)| (id, (api, its))).collect();
    worker.reports(&bench.gateway, hello(info, threads));
}

fn is_told_of(what: &GatewayRequest, title: &str) -> bool {
    let Ok(told) = serde_json::to_value(what) else {
        return false;
    };
    told.to_string().contains(title)
}

fn all_are_due(bench: &Bench) {
    bench.gateway.with(|core| {
        let mut view = core.view();
        let long_ago = now_ms() - HOUR;
        let looked = &mut view.mine_mut::<State>().pulls.looked;
        looked.values_mut().for_each(|at| *at = long_ago);
        plan(&mut view);
    });
}

fn title(bench: &Bench, number: u64) -> Option<String> {
    let index = bench.gateway.index();
    index.prs.get(&id(number)).map(|card| card.title.clone())
}

async fn is_shown(bench: &Bench, number: u64, wanted: &str) {
    let title = async || title(bench, number);
    meh_testing::until(title, |it| it.as_deref() == Some(wanted)).await;
}

#[tokio::test]
async fn one_look_is_for_all_threads_and_each_device_hears_what_changed_once() {
    let github = Pretend::starts().await;
    github.set(|seen| seen.title = "it was so".into());
    let bench = github.bench();
    has_a_project(&bench);
    let [mut one, mut two] = [2, 3].map(|at| Worker::joins(&bench.gateway, at));
    let [a, b, c] = [1, 2, 3].map(ThreadId::made_at);
    lists(&bench, &one, vec![(a, with(1, None)), (b, with(1, None))]);
    lists(
        &bench,
        &two,
        vec![(c, with(2, Some(Awaited::Checks { pr: None })))],
    );
    assert_eq!(github.asked(), Vec::<Vec<u64>>::new(), "nobody signed in");
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    for number in [1, 2] {
        is_shown(&bench, number, "it was so").await;
    }
    assert_eq!(github.asked(), [[1, 2]]);
    one.is_asked(|what| is_told_of(what, "it was so")).await;
    two.is_asked(|what| is_told_of(what, "it was so")).await;

    all_are_due(&bench);
    let looks = async || github.asked().len();
    meh_testing::until(looks, |looks| *looks == 2).await;
    github.set(|seen| seen.title = "it came later".into());
    let ended = async || {
        let key = JobKey::new(meh_link::api::background_jobs::JobKind::PullRequests, "");
        bench
            .gateway
            .with(|core| core.view().work(|work| work.joins(&key)))
            .is_none()
    };
    meh_testing::until(ended, |ended| *ended).await;
    all_are_due(&bench);
    one.is_asked(|what| is_told_of(what, "it came later")).await;
    two.is_asked(|what| is_told_of(what, "it came later")).await;
    meh_testing::until(ended, |ended| *ended).await;
    assert!(
        one.wasnt_asked(|what| is_told_of(what, "it came later")),
        "once is enough"
    );
    assert_eq!(github.asked(), [[1, 2], [1, 2], [1, 2]]);
}

#[tokio::test]
async fn whats_seen_of_several_comes_as_one_order_or_one_each_for_an_older_device() {
    let github = Pretend::starts().await;
    github.set(|seen| seen.title = "it was so".into());
    let bench = github.bench();
    has_a_project(&bench);
    let [mut new, mut older] = [2, 3].map(|at| Worker::joins(&bench.gateway, at));
    let mut both = with(1, None);
    both.has_pull_requests([1, 2].map(|at| with(at, None).pr.unwrap()).into());
    let mut knows_several = WorkerInfo::default();
    knows_several.threads.follows_several_prs = true;
    let thread = ThreadId::made_at(1);
    lists_as(&bench, &new, knows_several, vec![(thread, both.clone())]);
    let olders = ThreadId::made_at(2);
    let mut as_it_says = both;
    std::mem::swap(
        as_it_says.pr.as_mut().unwrap(),
        &mut as_it_says.other_prs[0],
    );
    lists(&bench, &older, vec![(olders, as_it_says)]);
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    let ids = |what: &GatewayRequest| match what {
        GatewayRequest::Prs(prs) => prs.each.iter().map(|its| its.pr.is.number).collect(),
        GatewayRequest::Pr(its) => vec![its.pr.is.number],
        _ => vec![],
    };
    new.is_asked(|what| ids(what) == [1, 2]).await;
    for number in [1, 2] {
        older.is_asked(|what| ids(what) == [number]).await;
    }
    for (thread, leading) in [(thread, 2), (olders, 1)] {
        let titles = async || {
            let listed = bench.gateway.index().threads[&thread].clone();
            let its = listed.summary.pull_requests();
            its.map(|pr| (pr.number, pr.title.clone()))
                .collect::<Vec<_>>()
        };
        let is_known = |its: &Vec<(u64, String)>| its.iter().all(|(_, title)| title == "it was so");
        meh_testing::until(titles, is_known).await;
        assert_eq!(
            titles().await[0].0,
            leading,
            "an older device shows its own"
        );
    }
}

#[tokio::test]
async fn a_thread_goes_by_the_pull_request_the_gateway_knows_also_while_its_device_is_off() {
    let github = Pretend::starts().await;
    github.set(|seen| seen.is_merged_meanwhile = true);
    let mut bench = github.bench();
    has_a_project(&bench);
    let worker = Worker::joins(&bench.gateway, 2);
    let thread = ThreadId::made_at(1);
    let as_its_device_says = vec![(thread, with(1, None))];
    lists(&bench, &worker, as_its_device_says.clone());
    let how_it_is = |bench: &Bench| {
        let listed = bench.gateway.index().threads[&thread].clone();
        let pr = listed.summary.pr.unwrap();
        (pr.state, pr.status, listed.status.went)
    };
    let is_open = (PrState::Open, PrStatus::Open, Went::Fine);
    assert_eq!(how_it_is(&bench), is_open);
    bench.gateway.unlink(worker.id, worker.link);
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    let is_merged = (PrState::Merged, PrStatus::Merged, Went::Merged);
    let now = async || how_it_is(&bench);
    meh_testing::until(now, |now| *now == is_merged).await;
    bench.gateway = bench.opened_again();
    assert_eq!(how_it_is(&bench), is_merged);
    let mut worker = worker;
    worker.comes_back(&bench.gateway);
    lists(&bench, &worker, as_its_device_says);
    assert_eq!(how_it_is(&bench), is_merged, "it hasn't heard yet");
}

#[tokio::test]
async fn whats_too_much_for_github_is_asked_in_parts() {
    let github = Pretend::starts().await;
    github.set(|seen| (seen.title, seen.most_at_once) = ("it was so".into(), Some(2)));
    let bench = github.bench();
    has_a_project(&bench);
    let worker = Worker::joins(&bench.gateway, 2);
    let threads = (1..=5).map(|at| (ThreadId::made_at(at), with(at, None)));
    lists(&bench, &worker, threads.collect());
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    for number in 1..=5 {
        is_shown(&bench, number, "it was so").await;
    }
    let asked: Vec<_> = github.asked().iter().map(Vec::len).collect();
    assert_eq!(asked, [5, 2, 3, 1, 2]);
}

#[tokio::test]
async fn a_quiet_thread_that_does_something_is_looked_at_soon() {
    let github = Pretend::starts().await;
    github.set(|seen| seen.title = "it was so".into());
    let bench = github.bench();
    has_a_project(&bench);
    let worker = Worker::joins(&bench.gateway, 2);
    let thread = ThreadId::made_at(1);
    let quiet = with(1, Some(Awaited::Review { pr: None }));
    lists(&bench, &worker, vec![(thread, quiet.clone())]);
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    is_shown(&bench, 1, "it was so").await;
    let ago = 2 * 60 * 1000;
    bench.gateway.with(|core| {
        let mut view = core.view();
        let pulls = &mut view.mine_mut::<State>().pulls;
        pulls.is_quiet(&id(1));
        pulls.looked.insert(id(1), now_ms() - ago);
        plan(&mut view);
    });
    assert_eq!(github.asked().len(), 1, "nothing happens there");
    let mut active = quiet;
    active.last_active_ms = now_ms();
    lists(&bench, &worker, vec![(thread, active)]);
    let looks = async || github.asked().len();
    meh_testing::until(looks, |looks| *looks == 2).await;
}

#[tokio::test]
async fn whats_waited_for_is_looked_at_right_after_a_restart() {
    let github = Pretend::starts().await;
    github.set(|seen| seen.title = "it was so".into());
    let mut bench = github.bench();
    has_a_project(&bench);
    let worker = Worker::joins(&bench.gateway, 2);
    let thread = (
        ThreadId::made_at(1),
        with(1, Some(Awaited::Review { pr: None })),
    );
    lists(&bench, &worker, vec![thread]);
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    is_shown(&bench, 1, "it was so").await;
    github.set(|seen| seen.title = "it came later".into());
    bench.gateway = bench.opened_again();
    assert_eq!(title(&bench, 1).as_deref(), Some("it was so"), "it's kept");
    let mut worker = worker;
    worker.comes_back(&bench.gateway);
    tokio::spawn(bench.gateway.clone().works());
    worker
        .is_asked(|what| is_told_of(what, "it came later"))
        .await;
    assert_eq!(github.asked().len(), 2);
}

#[tokio::test]
async fn an_answer_for_an_account_thats_gone_isnt_kept() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    github.answers_nothing_yet();
    let looks = tokio::spawn({
        let gateway = bench.gateway.clone();
        async move { get(&gateway, &id(1), Duration::ZERO).await }
    });
    let asked = async || github.asked().len();
    meh_testing::until(asked, |asked| *asked == 1).await;
    bench.is_in_github("robin", 2, now_ms() + 8 * HOUR);
    github.may_answer.add_permits(1);
    let refused = looks.await.unwrap().unwrap_err().to_string();
    assert!(refused.contains("isn't signed in"), "{refused}");
    assert_eq!(title(&bench, 1), None);
}

#[tokio::test]
async fn a_full_disk_costs_no_news_and_what_nobody_uses_is_forgotten() {
    let github = Pretend::starts().await;
    github.set(|seen| seen.title = "one".into());
    let bench = github.bench();
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    let database = bench.refuse("INSERT ON kept");
    let known = get(&bench.gateway, &id(1), Duration::ZERO).await.unwrap();
    assert_eq!(known.is.title, "one");
    assert_eq!(title(&bench, 1).as_deref(), Some("one"));
    assert_eq!(bench.opened_again().index().prs.get(&id(1)), None);
    crate::bench::allow(&database);
    github.set(|seen| seen.title = "two".into());
    get(&bench.gateway, &id(1), Duration::ZERO).await.unwrap();
    assert!(bench.opened_again().index().prs.contains_key(&id(1)));

    bench.gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().pulls.is_from_long_ago(&id(1));
        plan(&mut view);
    });
    let title = async || title(&bench, 1);
    meh_testing::until(title, Option::is_none).await;
    assert_eq!(bench.opened_again().index().prs.get(&id(1)), None);
    assert_eq!(github.asked().len(), 2);
}

#[tokio::test]
async fn a_pull_request_is_forgotten_once_no_app_lists_a_thread_that_names_it() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    has_a_project(&bench);
    let worker = Worker::joins(&bench.gateway, 2);
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    get(&bench.gateway, &id(1), Duration::ZERO).await.unwrap();
    bench.gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().pulls.is_from_long_ago(&id(1));
    });
    let mut put_away = with(1, None);
    (put_away.archived, put_away.archived_at_ms) = (Some(Archived::ByHand), Some(1));
    put_away.parent = Some(ThreadId::made_at(9));
    let all = [put_away, with(2, None)];
    let threads = (1..).map(ThreadId::made_at).zip(all).collect();
    lists(&bench, &worker, threads);
    let kept = |gateway: &Gateway| {
        let index = gateway.index();
        [1, 2].map(|number| index.prs.contains_key(&id(number)))
    };
    let shown = async || kept(&bench.gateway);
    meh_testing::until(shown, |shown| *shown == [false, true]).await;
    assert_eq!(kept(&bench.opened_again()), [false, true]);
}

#[test]
fn nothing_shows_a_token_or_how_a_sign_in_comes_back() {
    let bench = Bench::with_github("http://127.0.0.1:1");
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    shows_no_token(&bench);
}

#[tokio::test]
async fn nobody_waits_for_a_gateway_that_moved() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    bench.gateway.freeze("desk").unwrap();
    let refused = get(&bench.gateway, &id(1), Duration::ZERO).await;
    let why = refused.unwrap_err().to_string();
    assert!(why.contains("desk is taking over"), "{why}");
    assert_eq!(github.asked().len(), 0);
}

pub struct Desk {
    github: Pretend,
    pub(crate) bench: Bench,
    pub(crate) worker: Worker,
}

impl Desk {
    pub async fn for_a_project_at(repository: &str) -> Self {
        let github = Pretend::starts().await;
        github.set(|seen| seen.title = "it was so".into());
        let bench = github.bench();
        has_a_project_at(&bench, repository);
        is_signed_in(&bench, now_ms() + 8 * HOUR);
        let worker = Worker::joins(&bench.gateway, 2);
        Self {
            github,
            bench,
            worker,
        }
    }

    fn opens(&self) -> impl Future<Output = Result<Cached<meh_proto::pr::PrDetail>>> {
        let new = NewPr {
            repository: "acme/api".into(),
            from: "acme/api".into(),
            branch: "meh/fix-it".into(),
            title: "Fix it".into(),
            body: String::new(),
            draft: false,
        };
        let (gateway, worker) = (self.bench.gateway.clone(), self.worker.id);
        async move { open(&gateway, worker, new).await }
    }

    fn says_it_opened(&self) -> bool {
        let log = self.bench.audited();
        log.contains(&"opened pull request acme/api#7".to_owned())
    }
}

#[tokio::test]
async fn whats_opened_is_logged_though_its_device_was_suspended_meanwhile() {
    let desk = Desk::for_a_project_at("acme/api").await;
    desk.github.holds_back("createPullRequest");
    let meanwhile = async {
        desk.github.is_asked("createPullRequest").await;
        let suspends = |state: &mut meh_link::shared::State| {
            let device = state.devices.get_mut(&desk.worker.id).unwrap();
            device.suspended = Some(device.suspended_at(now_ms()));
        };
        desk.bench.edits(suspends).unwrap();
        desk.github.may_answer.add_permits(1);
    };
    let (opened, ()) = tokio::join!(desk.opens(), meanwhile);
    assert_eq!(opened.unwrap().is.number, 7);
    assert!(desk.says_it_opened());
    desk.opens().await.unwrap_err();
}

#[tokio::test]
async fn whats_opened_is_logged_and_answered_though_a_move_begins() {
    let desk = Desk::for_a_project_at("acme/api").await;
    let gateway = &desk.bench.gateway;
    desk.github.holds_back("createPullRequest");
    let meanwhile = async {
        desk.github.is_asked("createPullRequest").await;
        let still = gateway.pause_work().await.unwrap();
        gateway.freeze("desk").unwrap();
        desk.github.may_answer.add_permits(1);
        still
    };
    let (opened, still) = tokio::join!(desk.opens(), meanwhile);
    assert_eq!(opened.unwrap().is.number, 7);
    gateway.unfreeze();
    drop(still);
    assert!(desk.says_it_opened());
}

#[tokio::test]
async fn one_thats_open_already_is_read_and_nobody_is_said_to_have_opened_it() {
    let desk = Desk::for_a_project_at("acme/api").await;
    let there = vec![Open::usual(7)];
    desk.github
        .set(|seen| (seen.is_open_already, seen.open) = (true, there));
    assert_eq!(desk.opens().await.unwrap().is.number, 7);
    assert!(!desk.says_it_opened());
}

#[tokio::test]
async fn github_is_never_asked_about_the_same_path_at_another_host() {
    let desk = Desk::for_a_project_at("acme/api").await;
    let gateway = &desk.bench.gateway;
    desk.github.set(|seen| seen.open = vec![Open::usual(7)]);
    let asks = |id: &str| {
        let (gateway, worker) = (gateway.clone(), desk.worker.id);
        let id = id.parse().unwrap();
        async move { that_a_device_asks_for(&gateway, worker, &id, Duration::ZERO).await }
    };
    let refused = asks("git.acme.dev/acme/api#7").await.unwrap_err();
    assert!(refused.to_string().contains("isn't on GitHub"), "{refused}");
    let elsewhere = "git.acme.dev/acme/api";
    for (repository, from) in [(elsewhere, "acme/api"), ("acme/api", elsewhere)] {
        let new = NewPr {
            repository: repository.into(),
            from: from.into(),
            branch: "meh/fix-it".into(),
            title: "Fix it".into(),
            body: String::new(),
            draft: false,
        };
        let refused = open(gateway, desk.worker.id, new).await.unwrap_err();
        assert!(refused.to_string().contains("isn't on GitHub"), "{refused}");
    }
    assert_eq!(desk.github.times("repository("), 0);
    assert_eq!(asks("acme/api#7").await.unwrap().is.number, 7);
}

#[tokio::test]
async fn the_gateway_before_this_one_changes_nothing_until_its_settled() {
    let desk = Desk::for_a_project_at("acme/api").await;
    let gateway = &desk.bench.gateway;
    gateway.accept_only(desk.worker.id);
    desk.opens().await.unwrap_err();
    let request = GitRequest {
        method: Method::GET,
        repository: "acme/api".into(),
        path: "info/refs".into(),
        query: Some("service=git-receive-pack".into()),
        headers: HeaderMap::new(),
        body: Body::empty(),
    };
    let gateway = gateway.clone();
    let refused = carry(gateway, desk.worker.id, None, request).await;
    refused.unwrap_err();
    let asked = desk.github.times("createPullRequest") + desk.github.times("git ");
    assert_eq!(asked, 0);
}

#[tokio::test]
async fn a_device_hears_of_a_renamed_repository_also_when_a_move_was_called_off() {
    for moves in [false, true] {
        let mut desk = Desk::for_a_project_at("acme/before").await;
        let gateway = desk.bench.gateway.clone();
        desk.github.holds_back("r0: repository");
        let thread = (ThreadId::made_at(1), with(1, None));
        lists(&desk.bench, &desk.worker, vec![thread]);
        desk.github.is_asked("r0: repository").await;
        if moves {
            let still = gateway.pause_work().await.unwrap();
            gateway.freeze("desk").unwrap();
            gateway.unfreeze();
            drop(still);
        }
        desk.github.may_answer.add_permits(10);
        let hears = desk.worker.is_asked(|what| is_told_of(what, "it was so"));
        hears.await;
    }
}

fn loses_its_project(bench: &Bench) {
    let projects = bench.gateway.index().state.projects.clone();
    for project in projects.into_keys() {
        bench.gateway.set(RemoveProject { project }).unwrap();
    }
}

#[tokio::test]
async fn nothing_is_opened_for_a_project_that_goes_while_its_name_is_asked_for() {
    let desk = Desk::for_a_project_at("acme/before").await;
    desk.github.holds_back("r0: repository");
    let meanwhile = async {
        desk.github.is_asked("r0: repository").await;
        loses_its_project(&desk.bench);
        desk.github.may_answer.add_permits(10);
    };
    let (opened, ()) = tokio::join!(desk.opens(), meanwhile);
    let why = opened.unwrap_err().to_string();
    assert!(why.contains("isn't one of this device's projects"), "{why}");
    assert_eq!(desk.github.times("createPullRequest"), 0);
}

struct Never;

impl Stream for Never {
    type Item = std::io::Result<String>;

    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Pending
    }
}

struct StaysOpen(Slow);

impl Stream for StaysOpen {
    type Item = std::io::Result<String>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match Pin::new(&mut self.0).poll_next(cx) {
            Poll::Ready(None) => Poll::Pending,
            its => its,
        }
    }
}

struct Slow(Option<Box<dyn FnOnce() -> String + Send>>);

impl Stream for Slow {
    type Item = std::io::Result<String>;

    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(self.0.take().map(|says| Ok(says())))
    }
}

#[tokio::test]
async fn nothing_is_pushed_for_a_project_that_goes_while_the_push_comes_in() {
    let desk = Arc::new(Desk::for_a_project_at("acme/api").await);
    let its = desk.clone();
    let comes_in = move || {
        loses_its_project(&its.bench);
        "0000".to_owned()
    };
    let request = GitRequest {
        method: Method::POST,
        repository: "acme/api".into(),
        path: "git-receive-pack".into(),
        query: None,
        headers: HeaderMap::new(),
        body: Body::from_stream(Slow(Some(Box::new(comes_in)))),
    };
    let answer = carry(desk.bench.gateway.clone(), desk.worker.id, None, request).await;
    let said = to_bytes(answer.unwrap().into_body(), 1024).await.unwrap();
    assert_eq!(said, "no project here has that repository\n");
    assert_eq!(desk.github.times("git "), 0);
}

fn signs_out_of_github(bench: &Bench) {
    bench
        .edits(|state| {
            let id = whose().extension().unwrap();
            state.accounts.remove(&id);
        })
        .unwrap();
}

fn fetches() -> GitRequest {
    GitRequest {
        method: Method::POST,
        repository: "acme/api".into(),
        path: "git-upload-pack".into(),
        query: None,
        headers: HeaderMap::new(),
        body: Body::from("0000"),
    }
}

impl Desk {
    fn carries(&self, request: GitRequest) -> JoinHandle<Result<Response>> {
        let gateway = self.bench.gateway.clone();
        tokio::spawn(carry(gateway, self.worker.id, None, request))
    }

    async fn is_refused(&self, waits: JoinHandle<Result<Response>>) -> String {
        let answer = meh_testing::soon(waits).await.unwrap().unwrap();
        assert_eq!(answer.status(), StatusCode::FORBIDDEN);
        let said = to_bytes(answer.into_body(), 1024).await.unwrap();
        String::from_utf8(said.into()).unwrap()
    }
}

#[tokio::test]
async fn git_is_cut_off_as_soon_as_it_may_not() {
    type Ends = fn(&Desk);
    let ends: [(Ends, &str); 5] = [
        (|desk| loses_its_project(&desk.bench), "no project here"),
        (
            |desk| {
                let device = desk.worker.id;
                desk.bench.gateway.set(RemoveDevice { device }).unwrap();
            },
            "no project here",
        ),
        (|desk| signs_out_of_github(&desk.bench), "changed in meh"),
        (
            |desk| desk.bench.is_in_github("robin", 2, now_ms() + 8 * HOUR),
            "changed in meh",
        ),
        (
            |desk| desk.bench.gateway.freeze("laptop").unwrap(),
            "laptop",
        ),
    ];
    for (end, why) in ends {
        let desk = Desk::for_a_project_at("acme/api").await;
        desk.github.holds_back("git-upload-pack");
        let waits = desk.carries(fetches());
        desk.github.is_asked("git-upload-pack").await;
        end(&desk);
        let said = desk.is_refused(waits).await;
        assert!(said.contains(why), "{said}");

        let desk = Desk::for_a_project_at("acme/api").await;
        let push = GitRequest {
            path: "git-receive-pack".into(),
            body: Body::from_stream(Never),
            ..fetches()
        };
        let waits = desk.carries(push);
        meh_testing::comes_to_rest().await;
        assert!(!waits.is_finished());
        end(&desk);
        let said = desk.is_refused(waits).await;
        assert!(said.contains(why), "{said}");
        let asked = desk.github.seen.lock().unwrap().queries.clone();
        let pushed = asked.iter().any(|it| it.contains("receive-pack"));
        assert!(!pushed, "{asked:?}");
    }
}

#[tokio::test]
async fn an_answer_thats_on_its_way_breaks_off_too() {
    let desk = Desk::for_a_project_at("acme/api").await;
    desk.github.holds_back("half of it");
    let answer = meh_testing::soon(desk.carries(fetches())).await;
    let mut body = answer.unwrap().unwrap().into_body().into_data_stream();
    let mut next = async || {
        let next = poll_fn(|cx| Pin::new(&mut body).poll_next(cx));
        meh_testing::soon(next).await.unwrap()
    };
    assert_eq!(next().await.unwrap(), "half of it");
    loses_its_project(&desk.bench);
    assert!(next().await.is_err());
}

#[tokio::test]
async fn everybody_who_asks_hears_the_real_reason() {
    let desk = Desk::for_a_project_at("acme/api").await;
    desk.github.set(|seen| seen.why = Some("the real reason"));
    desk.github.holds_back("pullRequest(number");
    let asks = (0..8).map(|_| {
        let gateway = desk.bench.gateway.clone();
        tokio::spawn(async move { get(&gateway, &id(1), Duration::ZERO).await })
    });
    let asks: Vec<_> = asks.collect();
    desk.github.is_asked("pullRequest(number").await;
    desk.github.may_answer.add_permits(100);
    for asked in asks {
        let why = asked.await.unwrap().unwrap_err().to_string();
        assert!(why.contains("the real reason"), "{why}");
    }
    let times = desk.github.times("pullRequest(number");
    assert!(times <= 2, "asked {times} times");
}

#[tokio::test]
async fn a_push_the_gateway_didnt_see_is_logged_as_its_device_tells_it() {
    let desk = Desk::for_a_project_at("acme/api").await;
    let tells = |repository: &str, branch: &str| {
        has_pushed(&desk.bench.gateway, desk.worker.id, repository, branch)
    };
    tells("acme/api", "meh/fix-it").unwrap();
    let said = "says it pushed refs/heads/meh/fix-it to acme/api with its own git";
    assert!(desk.bench.audited().contains(&said.to_owned()));
    let before = desk.bench.audited();
    for (repository, branch) in [
        ("acme/api", "meh/x\npushed something else"),
        ("acme/api and more", "meh/x"),
        ("acme/api", ""),
        ("acme/api", "meh/x to acme/web"),
        ("acme/api", &*"x".repeat(1000)),
    ] {
        tells(repository, branch).unwrap_err();
    }
    assert_eq!(desk.bench.audited(), before);
}
