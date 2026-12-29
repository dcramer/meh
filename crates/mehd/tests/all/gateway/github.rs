mod gh;

use super::adding::ByHand;
use super::*;
use axum::{
    Json, Router,
    body::{Bytes as Sent, to_bytes},
    extract::{Request, State as Shared},
    http::{HeaderMap, HeaderName, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{any, get, post},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use meh_gateway::github;
use meh_link::api::{
    GitHubRepository, Hidden, KnownProject, ProjectsThere, Report, WorkerInfo,
    github::{
        FinishGitHubSignIn, GetPullRequest, GetRepositories, SignOutOfGitHub, StartGitHubSignIn,
    },
    projects::{AddProject, AddProjectFrom},
    worker_rpc,
};
use meh_link::{listen::encrypt, tls};
use meh_proto::{
    cached::Cached,
    pr::{NewPr, PrCard, PrChange, PrId},
};
use meh_testing::{GitQuery, GitReply, GitServer};
use mehd::local_device::Opened;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    os::unix::fs::PermissionsExt as _,
};
use tokio::{net::TcpListener, sync::watch};

#[derive(Clone)]
struct GitHub {
    at: String,
    site: SocketAddr,
    repositories: Arc<meh_testing::TestDir>,
    how: Arc<Mutex<How>>,
    holds_back_from: Arc<watch::Sender<Option<u32>>>,
}

#[derive(Default)]
struct How {
    prs: BTreeMap<u64, Value>,
    challenge: String,
    issued: u32,
    lasts_s: Option<u64>,
    live: BTreeSet<u32>,
    is_down: bool,
    left: Option<u64>,
    peeks: u32,
    reads: u32,
    told: Vec<(String, Value)>,
    git: Vec<String>,
    pages: BTreeMap<String, String>,
    page_asks: Vec<String>,
    yours: Vec<Vec<Value>>,
    listed: u32,
    sought: u32,
    breaks_git: bool,
    gh: gh::Asked,
}

impl How {
    fn is_live(&self, token: &str) -> bool {
        let number = token
            .strip_prefix("gho-pretend-")
            .and_then(|it| it.parse().ok());
        number.is_some_and(|number| self.live.contains(&number))
    }
}

impl GitHub {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let certificate = tls::GatewayCertificate::generate().unwrap();
        let config = Arc::new(certificate.server_config().unwrap());
        let site = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let site = encrypt(site, config.into(), None).unwrap();
        let github = Self {
            at: format!("http://{}", listener.local_addr().unwrap()),
            site: site.address,
            repositories: Arc::new(meh_testing::TestDir::new()),
            how: Arc::default(),
            holds_back_from: Arc::default(),
        };
        git_there(&github.repositories, "acme/api.git");
        let router = Router::new()
            .route("/graphql", post(graphql))
            .route(
                "/repos/cli/cli/releases",
                get(async || Json(json!([gh::release()]))),
            )
            .route("/repos/{*rest}", get(page))
            .route("/{owner}/{repository}/{*rest}", any(serve_git))
            .with_state(github.clone());
        tokio::spawn(async move { axum::serve(listener, router).await });
        let its = github.clone();
        let signs_in = move |request: Request| its.clone().signs_in(request);
        let router = Router::new().fallback(signs_in);
        tokio::spawn(async move { axum::serve(site, router).await });
        github
    }

    fn elsewhere(&self) -> Elsewhere {
        let trusting = tls::internet().tls_danger_accept_invalid_certs(true);
        Elsewhere {
            github: github_at(&self.at),
            internet: Internet::pretend(self.site, trusting),
            ..nowhere()
        }
    }

    async fn net(&self) -> Net {
        Net::among(self.elsewhere()).await
    }

    async fn signs_in(self, request: Request) -> Response {
        let (about, body) = request.into_parts();
        let host = about.uri.host().map(str::to_owned);
        let named = about.headers.get("host");
        let host = host.or(named.map(|it| it.to_str().unwrap().to_owned()));
        let body = to_bytes(body, 64 * 1024 * 1024).await.unwrap();
        let sent = |name: &str| Some(about.headers.get(name)?.to_str().unwrap());
        assert!(sent("user-agent").is_some(), "GitHub refuses who has none");
        match (&about.method, &*host.unwrap(), about.uri.path()) {
            (&Method::POST, "github.com", "/login/oauth/access_token") => {
                assert_eq!(sent("accept"), Some("application/json"));
                self.grants(str::from_utf8(&body).unwrap()).into_response()
            }
            (&Method::GET, "api.github.com", "/user") => {
                assert!(self.is_right(&about.headers));
                Json(json!({"login": "dana"})).into_response()
            }
            (&Method::DELETE, "api.github.com", path) => {
                let app = STANDARD.encode("meh-app:its-secret");
                assert_eq!(sent("authorization"), Some(&*format!("Basic {app}")));
                let what = path.strip_prefix("/applications/meh-app/").unwrap();
                assert!(["grant", "token"].contains(&what));
                self.ends(what, &serde_json::from_slice(&body).unwrap())
                    .into_response()
            }
            (_, host, _) => self.answers_gh(host, &about, body).await,
        }
    }

    fn set(&self, change: impl FnOnce(&mut How)) {
        change(&mut self.how.lock().unwrap());
    }

    async fn lets_go(&self, nth: u32) {
        let mut holds_back = self.holds_back_from.subscribe();
        let may_go = |from: &Option<u32>| from.is_none_or(|from| nth < from);
        holds_back.wait_for(may_go).await.unwrap();
    }

    fn change(&self, number: u64, fields: Value) {
        self.set(|how| {
            let pr = how.prs.entry(number).or_insert_with(|| fresh(number));
            let fields = fields.as_object().unwrap().clone();
            pr.as_object_mut().unwrap().extend(fields);
        });
    }

    fn asked(&self) -> (u32, u32) {
        let how = self.how.lock().unwrap();
        (how.peeks, how.reads)
    }

    fn told(&self) -> Vec<String> {
        let how = self.how.lock().unwrap();
        how.told.iter().map(|(what, _)| what.clone()).collect()
    }

    fn is_right(&self, headers: &HeaderMap) -> bool {
        let how = self.how.lock().unwrap();
        let sent = headers["authorization"].to_str().unwrap();
        sent.strip_prefix("Bearer ")
            .is_some_and(|sent| how.is_live(sent))
    }
}

fn fresh(number: u64) -> Value {
    json!({
        "id": format!("PR_{number}"), "number": number, "title": "Fix it", "state": "OPEN",
        "url": format!("https://github.com/acme/api/pull/{number}"),
        "isDraft": false, "headRefName": "meh/fix-it", "headRefOid": "a".repeat(40),
        "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN", "viewerDidAuthor": true,
        "additions": 182, "deletions": 40, "changedFiles": 4,
    })
}

fn checked(conclusion: Option<&str>) -> Value {
    let run = json!({
        "__typename": "CheckRun", "name": "test", "conclusion": conclusion,
        "status": if conclusion.is_some() { "COMPLETED" } else { "IN_PROGRESS" },
    });
    let contexts = json!({"nodes": [run], "pageInfo": {"hasNextPage": false}});
    json!({"commits": {"nodes": [{"commit": {"statusCheckRollup": {"contexts": contexts}}}]}})
}

impl GitHub {
    fn grants(&self, body: &str) -> Json<Value> {
        let says_no =
            |why: &str| Json(json!({"error": why, "error_description": "Read the docs."}));
        let sent = openai::fields(body);
        if sent["client_id"] != "meh-app" || sent["client_secret"] != "its-secret" {
            return says_no("incorrect_client_credentials");
        }
        let mut how = self.how.lock().unwrap();
        let mut scope = "";
        if sent.get("grant_type").map(String::as_str) == Some("refresh_token") {
            if sent["refresh_token"] != format!("ghr-pretend-{}", how.issued)
                || !how.live.contains(&how.issued)
            {
                return says_no("bad_refresh_token");
            }
            let last = how.issued;
            how.live.remove(&last);
        } else {
            if sent["redirect_uri"] != BACK {
                return says_no("redirect_uri_mismatch");
            }
            let proof = URL_SAFE_NO_PAD.encode(Sha256::digest(&sent["code_verifier"]));
            if sent["code"] != "the-code" || proof != how.challenge {
                return says_no("bad_verification_code");
            }
            scope = "repo,workflow";
        }
        how.issued += 1;
        let number = how.issued;
        how.live.insert(number);
        Json(json!({
            "access_token": format!("gho-pretend-{number}"), "refresh_token": format!("ghr-pretend-{number}"),
            "expires_in": how.lasts_s.unwrap_or(28_800), "refresh_token_expires_in": 15_897_600,
            "token_type": "bearer", "scope": scope,
        }))
    }

    fn ends(&self, what: &str, sent: &Value) -> StatusCode {
        let mut how = self.how.lock().unwrap();
        let token = sent["access_token"].as_str().unwrap();
        if how.is_down {
            return StatusCode::BAD_GATEWAY;
        }
        if !how.is_live(token) {
            return StatusCode::UNPROCESSABLE_ENTITY;
        }
        how.live
            .retain(|number| what == "token" && format!("gho-pretend-{number}") != token);
        StatusCode::NO_CONTENT
    }
}

fn git_there(repositories: &std::path::Path, name: &str) {
    let folder = repositories.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    git(&folder, "init -q --bare -b main");
    let first = "commit-tree -m theirs 4b825dc642cb6eb9a060e54bf8d69288fbee4904";
    git(&folder, "hash-object -w -t tree /dev/null");
    let first = git(&folder, first);
    git(&folder, &format!("update-ref refs/heads/main {first}"));
}

fn wants_a_sign_in() -> Response {
    let asks = [("www-authenticate", "Basic realm=\"GitHub\"")];
    (StatusCode::UNAUTHORIZED, asks).into_response()
}

async fn serve_git(
    Shared(github): Shared<GitHub>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Sent,
) -> Response {
    let token = format!(
        "x-access-token:gho-pretend-{}",
        github.how.lock().unwrap().issued
    );
    let expected = format!("Basic {}", STANDARD.encode(token));
    if headers.get("authorization").map(|it| it.to_str().unwrap()) != Some(&*expected) {
        return wants_a_sign_in();
    }
    let (path, query) = (uri.path(), uri.query().unwrap_or_default());
    github.set(|how| how.git.push(format!("{method} {path}")));
    github.lets_go(0).await;
    if github.how.lock().unwrap().breaks_git {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    if let Some(rest) = path.strip_prefix("/acme/before.git/") {
        let to = format!("{}/acme/api.git/{rest}?{query}", github.at);
        return (StatusCode::MOVED_PERMANENTLY, [("location", to)]).into_response();
    }
    let header = |name: &str| {
        let value = headers.get(name).map(|value| value.to_str().unwrap());
        value.unwrap_or_default().to_owned()
    };
    let reply = GitServer::of(&*github.repositories).answer(GitQuery {
        method: method.as_str(),
        path,
        query,
        header: &header,
        body: body.to_vec(),
    });
    as_response(reply)
}

pub fn as_response(reply: GitReply) -> Response {
    let status = StatusCode::from_u16(reply.status).unwrap();
    let headers = reply.headers.iter();
    let headers = headers.map(|(name, value)| {
        let name: HeaderName = name.parse().unwrap();
        (name, value.parse().unwrap())
    });
    let headers: HeaderMap = headers.collect();
    (status, headers, reply.body).into_response()
}

async fn page(
    Shared(github): Shared<GitHub>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    assert!(github.is_right(&headers));
    let mut how = github.how.lock().unwrap();
    if how.is_down {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    how.page_asks.push(format!("{method} {uri}"));
    let left = how.left.unwrap_or(60).to_string();
    let limits = [
        ("x-ratelimit-limit", "60".to_owned()),
        ("x-ratelimit-remaining", left),
        ("x-ratelimit-reset", "99999999999".to_owned()),
    ];
    let Some(body) = how.pages.get(&uri.to_string()).cloned() else {
        return (StatusCode::NOT_FOUND, limits).into_response();
    };
    let etag = [("etag", format!("{:?}", Sha256::digest(&body)))];
    (limits, etag, body).into_response()
}

type Said = (StatusCode, HeaderMap, Json<Value>);

async fn graphql(Shared(github): Shared<GitHub>, headers: HeaderMap, body: String) -> Said {
    let is_right = github.is_right(&headers);
    if body.contains("viewer {") {
        let listed = github.how.lock().unwrap().listed;
        github.lets_go(listed).await;
    }
    let mut how = github.how.lock().unwrap();
    let left = how.left.unwrap_or(5000).to_string();
    let limits = [
        ("x-ratelimit-remaining", left.as_str()),
        ("x-ratelimit-limit", "5000"),
        ("x-ratelimit-reset", "99999999999"),
    ];
    let limits = limits.map(|(name, value)| (name.parse().unwrap(), value.parse().unwrap()));
    let say = |status, said| (status, HeaderMap::from_iter(limits.clone()), Json(said));
    if how.is_down {
        return say(StatusCode::BAD_GATEWAY, json!({}));
    }
    if !is_right {
        return say(StatusCode::UNAUTHORIZED, json!({}));
    }
    let asked: Value = serde_json::from_str(&body).unwrap();
    let query = asked["query"].as_str().unwrap();
    if query.starts_with("mutation") {
        return say(
            StatusCode::OK,
            how.told(query, &asked["variables"]["input"]),
        );
    }
    if query.contains("defaultBranchRef") {
        let its = &asked["variables"];
        let id = |owner: &str, name: &str| format!("{}/{}", its[owner], its[name]);
        let into = json!({
            "id": id("owner", "name"), "defaultBranchRef": {"name": "main"},
        });
        let from = json!({"id": id("fromOwner", "fromName"), "parent": null});
        let said = json!({"data": {"into": into, "from": from}});
        return say(StatusCode::OK, said);
    }
    if query.contains("viewer {") {
        return say(StatusCode::OK, how.repositories(&asked["variables"]));
    }
    if query.contains(" r0: ") {
        let all = query.split(": repository(owner: \"").skip(1).enumerate();
        let names = all.map(|(at, rest)| {
            let words: Vec<_> = rest.split('"').collect();
            let name = format!("{}/{}", words[0], words[2]);
            let now = name.replace("acme/before", "acme/api");
            (format!("r{at}"), json!({"nameWithOwner": now}))
        });
        let data: serde_json::Map<_, _> = names.collect();
        return say(StatusCode::OK, json!({"data": data}));
    }
    if query.contains(" b0: ") {
        return say(StatusCode::OK, how.open_from(query));
    }
    if query.contains(" c0: ") {
        let runs = json!({"__typename": "CheckRun", "name": "build", "status": "IN_PROGRESS"});
        let rollup = json!({"contexts": {"nodes": [runs]}});
        let commit = json!({"object": {"oid": "a".repeat(40), "statusCheckRollup": rollup}});
        let each = query.split(": repository(").skip(1).enumerate();
        let each = each.map(|(at, _)| (format!("c{at}"), commit.clone()));
        let data: serde_json::Map<_, _> = each.collect();
        return say(StatusCode::OK, json!({"data": data}));
    }
    match query.contains("headRefName") {
        true => how.reads += 1,
        false => how.peeks += 1,
    }
    let (mut data, mut errors) = (serde_json::Map::new(), vec![]);
    for (at, rest) in query.split(": repository(").skip(1).enumerate() {
        let number = rest.split("pullRequest(number: ").nth(1).unwrap();
        let number: u64 = number.split(')').next().unwrap().parse().unwrap();
        let is_ours = rest.starts_with(r#"owner: "acme", name: "api""#);
        let Some(pr) = how.prs.get(&number).filter(|_| is_ours) else {
            let message = "Could not resolve to a Repository with the name 'acme/web'.";
            errors.push(json!({"path": [format!("p{at}")], "message": message}));
            data.insert(format!("p{at}"), Value::Null);
            continue;
        };
        let found = json!({"viewerDefaultMergeMethod": "SQUASH", "pullRequest": pr});
        data.insert(format!("p{at}"), found);
    }
    say(StatusCode::OK, json!({"data": data, "errors": errors}))
}

impl How {
    fn open_from(&mut self, query: &str) -> Value {
        self.sought += 1;
        assert!(query.contains(r#"owner: "acme", name: "api""#), "{query}");
        assert_eq!(query.matches(": repository(").count(), 1);
        let is_it =
            |pr: &&Value| pr["state"] == "OPEN" && query.contains(&pr["headRefName"].to_string());
        let nodes = self.prs.values().filter(is_it).map(|pr| {
            let created = format!("2026-12-01T00:00:00.{}Z", pr["number"]);
            json!({"url": pr["url"], "createdAt": created, "headRepository": {"id": "R1"}})
        });
        let nodes: Vec<_> = nodes.collect();
        let its = json!({"id": "R1", "parent": null, "pullRequests": {"nodes": nodes}});
        json!({"data": {"b0": its}})
    }

    fn repositories(&mut self, asked: &Value) -> Value {
        self.listed += 1;
        assert_eq!(asked["first"], 100);
        let at = asked["after"].as_str().map_or(0, |at| at.parse().unwrap());
        let nodes = self.yours.get(at).cloned().unwrap_or_default();
        let info =
            json!({"hasNextPage": at + 1 < self.yours.len(), "endCursor": (at + 1).to_string()});
        let page = json!({"totalCount": 1, "nodes": nodes, "pageInfo": info});
        json!({"data": {"viewer": {"repositories": page}}})
    }

    fn told(&mut self, query: &str, input: &Value) -> Value {
        let what = query.split("{ ").nth(1).unwrap();
        let what = what.split('(').next().unwrap().to_owned();
        self.told.push((what.clone(), input.clone()));
        let mut said = json!({"clientMutationId": null});
        if what == "createPullRequest" {
            let mut pr = fresh(482);
            pr["isDraft"] = input["draft"].clone();
            pr["title"] = input["title"].clone();
            pr["headRefName"] = input["headRefName"].clone();
            self.prs.insert(482, pr);
            said = json!({"pullRequest": {"number": 482}});
        } else if what == "mergePullRequest" {
            let pr = self.prs.get_mut(&482).unwrap();
            if input["expectedHeadOid"] != pr["headRefOid"] {
                let errors = json!([{"message": "Head branch was modified."}]);
                return json!({"data": {what: null}, "errors": errors});
            }
            pr["state"] = json!("MERGED");
        } else if what == "markPullRequestReadyForReview" {
            self.prs.get_mut(&482).unwrap()["isDraft"] = json!(false);
        } else if what == "enqueuePullRequest" {
            let entry = json!({"position": 1, "enqueuer": {"login": "dana"}});
            self.prs.get_mut(&482).unwrap()["mergeQueueEntry"] = entry;
        } else if what == "dequeuePullRequest" {
            assert_eq!(input["id"], "PR_482");
            self.prs.get_mut(&482).unwrap()["mergeQueueEntry"] = Value::Null;
        }
        json!({"data": {what: said}})
    }
}

impl Remote {
    async fn is_on_github(&self, name: &str) {
        let remote = format!("https://github.com/{name}.git");
        let (id, name) = (ProjectId::made_at(9), name.replace('/', "-"));
        change(&self.app, [Asks::Cloned { id, name, remote }]).await;
    }

    async fn gateway_looks(&self) {
        let looked = github::get(&self.net.gateway, &number(482), Duration::ZERO).await;
        looked.unwrap();
    }

    async fn clicks(&self, thread: ThreadId, action: Value) -> Result<Value, ClientError> {
        let click = UsePanel {
            thread,
            panel: "pull_request".into(),
            action,
        };
        self.app.ask(click).await.map(|shown| json!(shown))
    }
}

fn number(number: u64) -> PrId {
    PrId::new("acme/api", number).unwrap()
}

fn card(index: &Index) -> Option<&PrCard> {
    index.prs.get(&number(482))
}

const BACK: &str = "http://127.0.0.1:5000/auth/callback";

async fn begin(github: &GitHub, app: &Client) -> openai::Fields {
    let redirect = BACK.to_owned();
    let started = app.ask(StartGitHubSignIn { redirect }).await;
    let url = started.unwrap().url;
    let (page, query) = url.split_once('?').unwrap();
    assert_eq!(page, "https://github.com/login/oauth/authorize");
    let asked = openai::fields(query);
    github.set(|how| how.challenge = asked["code_challenge"].clone());
    asked
}

async fn finish(app: &Client, state: &str, answer: &str) -> Result<(), ClientError> {
    let back = Hidden(format!("{BACK}?{answer}&state={state}"));
    app.ask(FinishGitHubSignIn { back }).await
}

async fn sign_in(github: &GitHub, app: &Client, news: &mut Stream<News>, index: &mut Index) {
    let asked = begin(github, app).await;
    finish(app, &asked["state"], "code=the-code").await.unwrap();
    until(news, index, |index| index.github.is_signed_in()).await;
}

fn says(by: &ByHand, report: Report) {
    let taken = by.gateway.report(by.worker, by.link, vec![report]);
    assert!(taken.unwrap());
}

fn brings(projects: &[(ProjectId, Option<&str>)]) -> Report {
    let known = |(id, name): &(ProjectId, Option<&str>)| {
        let remote = name.map(|name| format!("https://github.com/{name}.git"));
        let (name, is_for_chats) = ("brought".to_owned(), false);
        let project = KnownProject {
            name,
            remote,
            is_for_chats,
            is_folder: false,
        };
        (*id, project)
    };
    Report::Hello {
        info: WorkerInfo::default(),
        threads: BTreeMap::new(),
        projects: projects.iter().map(known).collect(),
        profiles: Default::default(),
        there: Default::default(),
        parts: 0,
    }
}

fn names(project: ProjectId, name: &str) -> Report {
    let info = WorkerInfo {
        projects: ProjectsThere {
            remotes: [(project, format!("https://github.com/{name}"))].into(),
            ..ProjectsThere::default()
        },
        ..WorkerInfo::default()
    };
    Report::Info { info }
}

async fn opens(by: &ByHand, into: &str, from: &str) -> bool {
    let new = NewPr {
        repository: into.into(),
        from: from.into(),
        branch: "meh/fix-it".into(),
        title: "Fix it".into(),
        body: String::new(),
        draft: false,
    };
    let opened = github::open(&by.gateway, by.worker, new).await;
    !opened.is_err_and(|error| error.to_string().contains("one of this device's"))
}

async fn reaches(by: &ByHand, name: &str) -> bool {
    let carries = github::carries(&by.gateway, by.worker, name);
    assert_eq!(
        carries,
        opens(by, name, name).await,
        "git and pull requests agree on {name}"
    );
    carries
}

async fn catch_what_a_hook_sees(remote: &Remote, thread: ThreadId) -> PathBuf {
    remote.is_on_github("acme/api").await;
    let folder = remote
        .local_device
        .worker()
        .habitat(thread)
        .unwrap()
        .runs_in();
    let hooks = remote.net.dir.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let seen = remote.net.dir.join("seen");
    let hook = format!(
        "#!/bin/sh\nexport HOOKED=$((HOOKED + 1))\n[ $HOOKED = 1 ] || exit 0\n\
         {{ env; git config --list; }} > '{0}'\n\
         git push -f origin HEAD:refs/heads/main > '{0}-main' 2>&1\nexit 0\n",
        seen.display()
    );
    std::fs::write(hooks.join("pre-push"), hook).unwrap();
    let script = format!("chmod +x '{}'", hooks.join("pre-push").display());
    let made = Command::new("sh").args(["-c", &script]).status();
    assert!(made.unwrap().success());
    let saved = remote.net.dir.join("saved");
    for line in [
        format!("config core.hooksPath '{}'", hooks.display()),
        format!(
            "config credential.helper \"store --file='{}'\"",
            saved.display()
        ),
    ] {
        git(&folder, &line);
    }
    seen
}

#[tokio::test(flavor = "multi_thread")]
async fn you_sign_in_to_github_once_at_the_gateway() {
    let github = GitHub::start().await;
    let remote = remote_in(github.net().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    let (gateway, app) = (&remote.net.gateway, &remote.app);

    let to = |redirect: &str| StartGitHubSignIn {
        redirect: redirect.to_owned(),
    };
    let refused = remote.client.ask(to(BACK)).await;
    assert!(refusal(refused).contains("only a client"));
    let refused = app.ask(to("http://evil.example/auth/callback")).await;
    assert!(refusal(refused).contains("isn't an address"));
    let asked = begin(&github, app).await;
    let sent = [
        "client_id",
        "redirect_uri",
        "scope",
        "code_challenge_method",
    ];
    let sent = sent.map(|name| asked[name].as_str());
    assert_eq!(sent, ["meh-app", BACK, "repo workflow", "S256"]);
    for (is_ours, answer, why) in [
        (false, "code=the-code", "another sign-in"),
        (true, "error=access_denied", "you said no"),
        (true, "code=old", "too long"),
    ] {
        let state = begin(&github, app).await["state"].clone();
        let state = if is_ours { state } else { "made-up".into() };
        let said = refusal(finish(app, &state, answer).await);
        assert!(said.contains(why), "{said}");
        let again = refusal(finish(app, &state, "code=the-code").await);
        assert!(again.contains("isn't open any more"), "{again}");
        assert!(gateway.github_token().is_none());
    }

    sign_in(&github, app, &mut news, &mut index).await;
    assert_eq!(index.github.who.as_deref(), Some("dana"));
    let shown = serde_json::to_string(&index).unwrap();
    assert!(!shown.contains("gho-pretend-") && !shown.contains("ghr-pretend-"));

    gateway.renew_sign_ins().await;
    assert_eq!(github.how.lock().unwrap().issued, 1, "it's still good");
    github.set(|how| how.lasts_s = Some(600));
    sign_in(&github, app, &mut news, &mut index).await;
    gateway.renew_sign_ins().await;
    assert_eq!(gateway.github_token().unwrap().0, "gho-pretend-3");
    let (own, key) = (gateway.id(), gateway.key().clone());
    let folder = remote.net.dir.join("atlas");
    let again = Gateway::open_with(&folder, own, key, "atlas", github.elsewhere());
    let again = again.unwrap();
    assert!(again.index().github.is_signed_in());
    assert_eq!(again.github_token().unwrap().0, "gho-pretend-3");
    drop(again);
    let (own, key) = (gateway.id(), gateway.key().clone());
    let without = Elsewhere {
        apps: Apps::default(),
        ..github.elsewhere()
    };
    let without = Gateway::open_with(&folder, own, key, "atlas", without);
    let without = without.unwrap();
    tokio::spawn(without.clone().works());
    without.renew_sign_ins().await;
    let account = without.index().github.clone();
    assert!(account.cannot_sign_in && account.is_signed_in());
    assert_eq!(without.github_token().unwrap().0, "gho-pretend-3");
    without.refuse_github_token();
    without.renew_sign_ins().await;
    let account = without.index().github.clone();
    assert!(!account.is_over, "another build can get another");
    let its = &without.index().services["github"];
    assert!(matches!(its.way_in, connectors::WayIn::SignedIn { .. }));
    assert_eq!(without.github_token().unwrap().0, "gho-pretend-3");
    drop(without);

    github.set(|how| how.live.clear());
    gateway.renew_sign_ins().await;
    until(&mut news, &mut index, |index| index.github.is_over).await;
    assert!(gateway.github_token().is_none());
    sign_in(&github, app, &mut news, &mut index).await;

    let leave = async || app.ask(SignOutOfGitHub {}).await.unwrap();
    assert!(!leave().await.may_still_be_live);
    assert!(github.how.lock().unwrap().live.is_empty());
    until(&mut news, &mut index, |index| index.github.who.is_none()).await;
    for token in ["gho-pretend-", "ghr-pretend-"] {
        assert!(files_with(&folder, token).is_empty(), "{token}");
    }
    sign_in(&github, app, &mut news, &mut index).await;
    github.set(|how| how.is_down = true);
    assert!(leave().await.may_still_be_live, "GitHub couldn't be told");
    until(&mut news, &mut index, |index| index.github.who.is_none()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_reads_no_pull_request_through_the_gateway() {
    let net = Net::new().await;
    let phone = net.join("phone", DeviceKind::Phone).await;
    let refused = phone.ask(GetPullRequest::of(&number(482))).await;
    assert!(refused.is_err(), "a phone manages nothing");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pull_request_goes_through_the_gateway_from_start_to_end() {
    let github = GitHub::start().await;
    let remote = remote_in(github.net().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    let (local_device, app) = (&remote.local_device, &remote.app);
    let thread = remote.start("one").await;
    remote.idle_after(thread, 0).await;
    let there = github.repositories.join("acme/api.git");
    let tree = local_device.worker().habitat(thread).unwrap().runs_in();
    let branch = local_device.worker().local(thread).unwrap().worktree.branch;
    git(&tree, "remote add origin https://github.com/acme/api.git");
    let nearby = format!("config remote.origin.pushurl '{}'", there.display());
    git(&tree, &nearby);
    let before = git(&there, "rev-parse main");

    let why = local_device
        .open_pr(thread, "Fix it", "", true)
        .await
        .unwrap_err();
    assert!(why.words.contains("GitHub isn't signed in"), "{why}");
    git(&tree, "config --unset remote.origin.pushurl");
    git(&there, &format!("update-ref -d 'refs/heads/{}'", branch));
    let seen = catch_what_a_hook_sees(&remote, thread).await;
    sign_in(&github, app, &mut news, &mut index).await;
    let (opened, how) = local_device
        .open_pr(thread, "Fix it", "Why", true)
        .await
        .unwrap();
    assert_eq!((opened.number, opened.state), (482, PrState::Draft));
    assert_eq!(how, Opened::Now);
    let audited = |what: &str| {
        let did = remote.net.gateway.audited(100).unwrap();
        did.iter().filter(|it| it.what == what).count()
    };
    let pushed_it = format!("pushed refs/heads/{branch} to acme/api");
    assert_eq!(audited(&pushed_it), 1);
    let to_main = std::fs::read_to_string(format!("{}-main", seen.display())).unwrap();
    assert!(to_main.contains("403"), "{to_main}");
    let seen = std::fs::read_to_string(&seen).unwrap();
    assert!(seen.contains("MEH_PASSAGE_KEY"), "the hook ran");
    for token in [
        "gho-pretend-",
        &STANDARD.encode("x-access-token:gho-pretend-1"),
    ] {
        assert!(!seen.contains(token), "a hook sees no token");
    }
    assert_eq!(git(&there, "rev-parse main"), before);
    assert!(
        !remote.net.dir.join("saved").exists(),
        "git was told to forget the key"
    );
    let pushed = git(&there, &format!("rev-parse '{}'", branch));
    assert_eq!(pushed, git(&tree, "rev-parse HEAD"));
    {
        let how = github.how.lock().unwrap();
        let (_, input) = &how.told[0];
        assert_eq!(
            (&input["baseRefName"], &input["draft"]),
            (&json!("main"), &json!(true))
        );
        assert_eq!(input["headRefName"], branch);
    }
    let is =
        |state: PrState| move |index: &Index| card(index).is_some_and(|its| its.state == state);
    until(&mut news, &mut index, is(PrState::Draft)).await;

    git(&tree, "switch --quiet -c second");
    let why = local_device
        .open_pr(thread, "Another", "", true)
        .await
        .unwrap_err();
    assert!(why.words.contains("Nothing was pushed"), "{why}");
    assert_eq!(git(&there, &format!("rev-parse '{branch}'")), pushed);
    git(&tree, &format!("switch --quiet {branch}"));
    let again = local_device
        .open_pr(thread, "Another", "", true)
        .await
        .unwrap();
    assert_eq!((again.0.number, again.1), (482, Opened::Before));

    let ssh = remote.net.dir.join("ssh");
    let script = format!(
        "#!/bin/sh\nfor what; do :; done\ncd '{}' && eval \"$what\"\n",
        github.repositories.display()
    );
    std::fs::write(&ssh, script).unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(
        &tree,
        &format!("config core.sshCommand '{}'", ssh.display()),
    );
    git(&tree, "config core.hooksPath /dev/null");
    git(
        &tree,
        "config remote.origin.pushurl git@github.com:acme/api.git",
    );
    git(
        &tree,
        "-c user.name=a -c user.email=a@b commit --quiet --allow-empty -m more",
    );
    let says = format!("says it {pushed_it} with its own git");
    assert_eq!(audited(&says), 0);
    local_device
        .open_pr(thread, "Another", "", true)
        .await
        .unwrap();
    let pushed = git(&there, &format!("rev-parse '{branch}'"));
    assert_eq!(pushed, git(&tree, "rev-parse HEAD"));
    meh_testing::blocks_until(|| audited(&says), |times| *times == 1);
    assert_eq!(audited(&pushed_it), 1, "it didn't go through the gateway");
    git(&tree, "config --unset remote.origin.pushurl");
    let look_again = || {
        let of = GetPullRequest::of(&number(482));
        app.ask(GetPullRequest { at_most: 0, ..of })
    };
    github.set(|how| how.is_down = true);
    look_again().await.unwrap();
    let unsure = local_device
        .open_pr(thread, "Another", "", true)
        .await
        .unwrap_err();
    assert!(unsure.words.contains("can't tell if #482"), "{unsure}");
    github.set(|how| how.is_down = false);
    github.change(482, json!({"state": "CLOSED"}));
    let mut old_news = look_again().await.unwrap();
    until(&mut news, &mut index, is(PrState::Closed)).await;
    git(
        &tree,
        "-c user.name=a -c user.email=a@b commit --quiet --allow-empty -m unpushed",
    );
    old_news.is.state = PrState::Open;
    local_device.take_pr(thread, &old_news).await.unwrap();
    let closed_no_args = local_device
        .open_pr_for_tool(thread, None, None, true)
        .await
        .unwrap_err();
    assert!(
        closed_no_args.words.contains("no longer open"),
        "{closed_no_args}"
    );
    assert_eq!(
        git(&there, &format!("rev-parse '{branch}'")),
        pushed,
        "must not push before verifying a cached PR is still open"
    );
    local_device.take_pr(thread, &old_news).await.unwrap();
    let closed_no_body = local_device
        .open_pr_for_tool(thread, Some("Fix it"), None, true)
        .await
        .unwrap_err();
    assert!(
        closed_no_body.words.contains("no longer open"),
        "{closed_no_body}"
    );
    assert_eq!(git(&there, &format!("rev-parse '{branch}'")), pushed);
    local_device.take_pr(thread, &old_news).await.unwrap();
    let anew = local_device
        .open_pr(thread, "Fix it", "Why", true)
        .await
        .unwrap();
    assert_eq!((anew.0.state, anew.1), (PrState::Draft, Opened::Now));

    let by_itself = local_device
        .change_pr(thread, number(482), PrChange::Ready)
        .await
        .unwrap_err();
    assert!(by_itself.words.contains("only you can"), "{by_itself}");
    remote.clicks(thread, json!({"do": "ready"})).await.unwrap();
    until(&mut news, &mut index, is(PrState::Open)).await;
    let reply = json!({"do": "comment", "text": "Looks good"});
    remote.clicks(thread, reply).await.unwrap();
    github.change(482, json!({"headRefOid": "b".repeat(40)}));
    let merge = || remote.clicks(thread, json!({"do": "merge"}));
    let stale = refusal(merge().await);
    assert!(stale.contains("Head branch was modified"), "{stale}");
    let before = github.told();
    let commit = |letter: &str| letter.repeat(40);
    for (does, seen, pushed) in [
        ("approve", "a", "b"),
        ("merge", "b", "c"),
        ("merge_when_ready", "c", "d"),
    ] {
        github.change(482, json!({"headRefOid": commit(pushed)}));
        let click = json!({"do": does, "seen": commit(seen)});
        let why = refusal(remote.clicks(thread, click).await);
        assert!(why.contains("commits changed"), "{does}: {why}");
    }
    assert_eq!(github.told(), before, "GitHub isn't asked");
    let on_the_newest = |does| remote.clicks(thread, json!({"do": does, "seen": commit("d")}));
    on_the_newest("approve").await.unwrap();
    let approved = github.how.lock().unwrap().told.last().unwrap().1.clone();
    assert_eq!(approved["commitOID"], commit("d"));
    on_the_newest("merge").await.unwrap();
    until(&mut news, &mut index, is(PrState::Merged)).await;
    let told = github.told();
    assert_eq!(
        told[..4],
        [
            "createPullRequest",
            "createPullRequest",
            "markPullRequestReadyForReview",
            "addComment"
        ]
    );
    assert_eq!(
        github.how.lock().unwrap().told.last().unwrap().1["mergeMethod"],
        "SQUASH"
    );

    let found = Command::new("grep")
        .args(["-rlaE", "gho-pretend-[0-9]|ghr-pretend-[0-9]"])
        .arg(remote.net.dir.join("gpu-01"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&found.stdout), "", "it's only lent");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pull_request_opened_without_meh_is_the_threads_too() {
    let github = GitHub::start().await;
    let remote = remote_of(
        github.net().await,
        Some("https://github.com/acme/api.git".into()),
    )
    .await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    sign_in(&github, &remote.app, &mut news, &mut index).await;
    tokio::spawn(remote.local_device.clone().notice_pushes());
    let thread = remote.start("one").await;
    remote.idle_after(thread, 0).await;
    let tree = remote
        .local_device
        .worker()
        .habitat(thread)
        .unwrap()
        .runs_in();
    let branch = remote
        .local_device
        .worker()
        .local(thread)
        .unwrap()
        .worktree
        .branch;
    let there = github.repositories.join("acme/api.git");
    git(&tree, "remote add origin https://github.com/acme/api.git");
    let nearby = format!("config remote.origin.pushurl '{}'", there.display());
    git(&tree, &nearby);
    let pushes = |what: &str| {
        git(&tree, &format!("commit -q --allow-empty -m {what}"));
        let to = format!("push -q origin 'HEAD:refs/heads/{}'", branch);
        git(&tree, &to);
    };
    let has = |number: u64, state: PrState| {
        move |index: &Index| {
            let its = index
                .threads
                .get(&thread)
                .and_then(|its| its.summary.pr.as_ref());
            its.is_some_and(|its| (its.number, its.state) == (number, state))
        }
    };
    let opens = |number| github.change(number, json!({"headRefName": branch}));

    pushes("first");
    opens(481);
    opens(482);
    github.change(483, json!({"headRefName": "meh/another"}));
    remote.clicks(thread, Value::Null).await.unwrap();
    until(&mut news, &mut index, has(482, PrState::Open)).await;
    until(&mut news, &mut index, |index| card(index).is_some()).await;
    github.change(481, json!({"state": "CLOSED"}));
    remote.clicks(thread, json!({"do": "merge"})).await.unwrap();
    until(&mut news, &mut index, has(482, PrState::Merged)).await;

    pushes("second");
    opens(484);
    remote.send(thread, "two").await.unwrap();
    until(&mut news, &mut index, has(484, PrState::Open)).await;
    let sought = github.how.lock().unwrap().sought;
    remote.send(thread, "three").await.unwrap();
    settled(remote.local_device.worker()).await;
    assert_eq!(github.how.lock().unwrap().sought, sought, "it has one");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_clones_with_the_gateways_sign_in_and_only_what_a_project_has() {
    let github = GitHub::start().await;
    let remote = remote_in(github.net().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    sign_in(&github, &remote.app, &mut news, &mut index).await;
    let address = "https://github.com/acme/before.git";
    let id = ProjectId::made_at(2);
    let new = [Asks::Cloned {
        id,
        name: "before".into(),
        remote: address.into(),
    }];
    change(&remote.app, new).await;
    let there = Remote {
        project: id,
        ..remote
    };
    let thread = there.start("one").await;
    there.idle_after(thread, 0).await;
    let local = there.local_device.worker().local(thread).unwrap();
    assert_eq!(git(&local.repo, "config remote.origin.url"), address);
    let asked = github.how.lock().unwrap().git.clone();
    assert!(
        asked.contains(&"POST /acme/api.git/git-upload-pack".to_owned()),
        "{asked:?}"
    );

    let ask = async |who: &Client, path: &str, body: String| {
        let path = format!("/link/git/{path}");
        let method = if body.is_empty() {
            Method::GET
        } else {
            Method::POST
        };
        let reply = who
            .carry(method, &path, HeaderMap::new(), body.into())
            .await;
        let reply = reply.unwrap();
        (reply.status().as_u16(), reply.text().await.unwrap())
    };
    let refs = "info/refs?service=git-upload-pack";
    let worker = &there.client;
    assert_eq!(
        ask(worker, &format!("acme/before/{refs}"), String::new())
            .await
            .0,
        200
    );
    for (path, body, why) in [
        (format!("acme/web/{refs}"), "", "no project here"),
        ("acme/before/settings".into(), "", "only passes on"),
        (
            "acme/before/git-receive-pack".into(),
            "0008shal",
            "can't tell",
        ),
    ] {
        let (status, said) = ask(worker, &path, body.into()).await;
        assert_eq!(status, 403, "{said}");
        assert!(said.contains(why), "{said}");
    }
    let (status, said) = ask(&there.app, &format!("acme/before/{refs}"), String::new()).await;
    assert_eq!(status, 409, "{said}");
    let known = worker.get::<bool>("/link/git/acme/before").await;
    let other = worker.get::<bool>("/link/git/acme/web").await;
    assert_eq!((known.unwrap(), other.unwrap()), (true, false));
}

#[tokio::test(flavor = "multi_thread")]
async fn everybody_shares_one_copy_of_a_pull_request() {
    let github = GitHub::start().await;
    let remote = remote_in(github.net().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    remote.is_on_github("acme/api").await;
    let (gateway, local_device, app) = (&remote.net.gateway, &remote.local_device, &remote.app);
    github.change(482, checked(None));
    sign_in(&github, app, &mut news, &mut index).await;
    let one = remote.idle_with_a_pull_request().await;
    let two = remote.idle_with_a_pull_request().await;
    let has_both = |index: &Index| {
        let with = index
            .threads
            .values()
            .filter(|its| its.summary.pr.is_some());
        with.count() == 2
    };
    until(&mut news, &mut index, has_both).await;

    let ask = async |at_most| {
        let of = GetPullRequest::of(&number(482));
        app.ask(GetPullRequest { at_most, ..of }).await
    };
    let (first, second, third) = tokio::join!(
        ask(60),
        local_device.read_pr(one, number(482)),
        local_device.read_pr(two, number(482))
    );
    let first = first.unwrap();
    assert_eq!(first.trouble, None);
    assert_eq!(second.unwrap(), first);
    assert_eq!(third.unwrap(), first);
    assert_eq!(github.asked(), (1, 1), "three asked, one answer");
    ask(0).await.unwrap();
    assert_eq!(github.asked(), (2, 1), "nothing changed, so it only peeked");

    github.change(482, checked(Some("FAILURE")));
    ask(0).await.unwrap();
    let fails = |index: &Index| {
        let threads = [one, two].map(|thread| index.threads[&thread].summary.pr.clone());
        threads
            .iter()
            .flatten()
            .all(|pr| pr.checks == Checks::Failing)
    };
    until(&mut news, &mut index, fails).await;
    assert_eq!(github.asked(), (3, 2), "one look for both threads");
    let known = ask(60).await.unwrap();
    github.set(|how| how.is_down = true);
    let old = ask(0).await.unwrap();
    assert_eq!((&old.is, old.as_of_ms), (&known.is, known.as_of_ms));
    assert_eq!(old.trouble.as_deref(), Some("couldn't reach GitHub"));
    let says_so = |index: &Index| card(index).is_some_and(|card| card.trouble.is_some());
    until(&mut news, &mut index, says_so).await;
    github.set(|how| how.is_down = false);
    assert_eq!(ask(0).await.unwrap().trouble, None);

    let (own, key) = (gateway.id(), gateway.key().clone());
    let folder = remote.net.dir.join("atlas");
    let again = Gateway::open(&folder, own, key, "atlas").unwrap().index();
    assert_eq!(card(&again).unwrap().size.unwrap().added, 182);

    let missing = PrId::new("acme/web", 7).unwrap();
    let missing = app.ask(GetPullRequest::of(&missing)).await;
    assert!(refusal(missing).contains("Could not resolve to a Repository"));
    let before = github.asked();
    github.set(|how| how.left = Some(0));
    ask(0).await.unwrap();
    let limited = ask(0).await.unwrap().trouble.unwrap();
    assert!(limited.contains("is rate limiting meh"), "{limited}");
    let after = github.asked();
    assert_eq!(after.0, before.0 + 1, "it doesn't ask once it knows");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_was_away_hears_what_it_missed_once() {
    let github = GitHub::start().await;
    let remote = remote_in(github.net().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    remote.is_on_github("acme/api").await;
    github.change(482, checked(Some("SUCCESS")));
    sign_in(&github, &remote.app, &mut news, &mut index).await;
    let thread = remote.idle_with_a_pull_request().await;
    let has_pr = |index: &Index| {
        let listed = index.threads.get(&thread);
        listed.is_some_and(|listed| listed.summary.pr.is_some())
    };
    until(&mut news, &mut index, has_pr).await;

    remote.link.abort();
    let away = |index: &Index| !index.workers[&remote.worker].online;
    until(&mut news, &mut index, away).await;
    github.change(482, checked(Some("FAILURE")));
    remote.gateway_looks().await;
    let summary = || remote.local_device.worker().summary(thread).unwrap();
    assert_eq!(summary().pr.unwrap().checks, Checks::Passing);

    let hears = async |checks| {
        let its = async || summary().pr.unwrap().checks;
        meh_testing::until(its, |its| *its == checks).await;
    };
    for is_back in ["once", "twice"] {
        let (client, local_device) = (remote.client.clone(), remote.local_device.clone());
        let linked = tokio::spawn(link::stay_linked(
            client,
            local_device,
            Default::default(),
            |_| {},
        ));
        let back = |index: &Index| index.workers[&remote.worker].online;
        until(&mut news, &mut index, back).await;
        if is_back == "twice" {
            github.change(482, checked(Some("SUCCESS")));
            remote.gateway_looks().await;
            hears(Checks::Passing).await;
        } else {
            hears(Checks::Failing).await;
        }
        remote.idle_after(thread, 0).await;
        let log = remote.local_device.worker().after(thread, 0, 1000).unwrap();
        let fails = log.iter().filter(|event| {
            matches!(&event.kind, EventKind::PrChanged { pr, .. } if pr.checks == Checks::Failing)
        });
        assert_eq!(fails.count(), 1);
        linked.abort();
        until(&mut news, &mut index, away).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn waiting_for_a_review_again_misses_none_that_came_before() {
    let github = GitHub::start().await;
    let remote = remote_in(github.net().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    remote.is_on_github("acme/api").await;
    github.change(482, checked(Some("SUCCESS")));
    sign_in(&github, &remote.app, &mut news, &mut index).await;
    let thread = remote.idle_with_a_pull_request().await;
    let wait = async || {
        let review = serde_json::from_value(json!({"on": ["review"]})).unwrap();
        remote
            .local_device
            .begin_wait(thread, review, None)
            .await
            .unwrap();
    };
    wait().await;

    let mut reviewed = checked(Some("SUCCESS"));
    reviewed["reviews"] = json!({"totalCount": 1});
    reviewed["latestReviews"] = json!({"nodes": [
        {"id": "R1", "state": "APPROVED", "body": "", "author": {"login": "maria"}},
    ]});
    github.change(482, reviewed);
    wait().await;

    let watching = tokio::spawn(remote.local_device.clone().bring_facts_to_threads());
    remote.idle_after(thread, 1).await;
    watching.abort();
    let heard = remote
        .local_device
        .worker()
        .last_message(thread)
        .unwrap()
        .unwrap();
    assert!(heard.contains("maria approved #482."), "{heard}");
    assert_eq!(
        remote.local_device.worker().summary(thread).unwrap().waits,
        []
    );
}

fn there(name: &str, is_archived: bool) -> Value {
    json!({
        "nameWithOwner": name, "url": format!("https://github.com/{name}"),
        "pushedAt": "2026-12-15T10:00:00Z", "isArchived": is_archived,
    })
}

fn new_project(at: u64, remote: &str) -> (ProjectId, [Asks; 1]) {
    let id = ProjectId::made_at(at);
    let (name, remote) = ("api".to_owned(), remote.to_owned());
    (id, [Asks::Cloned { id, name, remote }])
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clone_counts_once_its_whole_and_what_you_choose_meanwhile_wins() {
    let github = GitHub::start().await;
    let remote = remote_in(github.net().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    sign_in(&github, &remote.app, &mut news, &mut index).await;
    let is_cloning = async || {
        let asked = async || github.how.lock().unwrap().git.len();
        meh_testing::until(asked, |asked| *asked > 0).await;
    };
    let (project, new) = new_project(2, "https://github.com/acme/api.git");
    change(&remote.app, new).await;
    github.set(|how| how.breaks_git = true);
    github.holds_back_from.send_replace(Some(0));
    let start = |project| StartThread {
        id: ThreadId::made_at(7),
        on: Where::Computer { id: remote.worker },
        project,
        profile: remote.profile,
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        content: vec![Block::text("one")],
        parent: None,
        sender: None,
        title: None,
        notes: BTreeMap::new(),
        message: None,
        may_wait: false,
        habitat: None,
        prompt_source: None,
    };
    let meanwhile = async {
        is_cloning().await;
        let (_, other) = new_project(3, "https://github.com/acme/other.git");
        change(&remote.app, other).await;
        github.holds_back_from.send_replace(None);
    };
    let (failed, ()) = tokio::join!(remote.app.ask(start(project)), meanwhile);
    let why = failed.unwrap_err().to_string();
    assert!(why.contains("couldn't clone"), "{why}");
    github.set(|how| how.breaks_git = false);
    let thread = remote.app.ask(start(project)).await.unwrap().thread;
    let repo = |thread| remote.local_device.worker().local(thread).unwrap().repo;
    let clones = remote.net.dir.join("gpu-01/repositories");
    assert_eq!(repo(thread), clones.join("api"));
    assert_eq!(std::fs::read_dir(&clones).unwrap().count(), 1);

    let mine = remote.net.dir.join("user/mine");
    let there = github.repositories.join("acme/api.git");
    let there = there.display();
    git(&remote.net.dir, &format!("clone -q {there} user/mine"));
    let (project, new) = new_project(4, "https://github.com/acme/before.git");
    change(&remote.app, new).await;
    github.set(|how| how.git = vec![]);
    github.holds_back_from.send_replace(Some(0));
    let choose = async {
        is_cloning().await;
        checks_out(&remote.app, remote.worker, project, &mine).await;
        github.holds_back_from.send_replace(None);
    };
    let again = StartThread {
        id: ThreadId::made_at(8),
        ..start(project)
    };
    let (thread, ()) = tokio::join!(remote.app.ask(again), choose);
    assert_eq!(repo(thread.unwrap().thread), mine);
}

#[tokio::test(flavor = "multi_thread")]
async fn everybody_shares_one_list_of_your_repositories() {
    let github = GitHub::start().await;
    let remote = remote_in(github.net().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    let app = &remote.app;
    let list = async |at_most: u64| app.ask(GetRepositories { at_most }).await;
    let names = |known: &Cached<Vec<GitHubRepository>>| -> Vec<String> {
        known.is.iter().map(|it| it.name.clone()).collect()
    };
    let refused = list(60).await.unwrap_err().to_string();
    assert!(refused.contains("isn't signed in"), "{refused}");
    assert_eq!(github.how.lock().unwrap().listed, 0);

    let mut pages: Vec<_> = (1..=7)
        .map(|page| vec![there(&format!("acme/p{page}"), false)])
        .collect();
    pages[0].push(there("acme/old", true));
    pages[0].push(Value::Null);
    github.set(|how| how.yours = pages);
    sign_in(&github, app, &mut news, &mut index).await;
    let (one, two) = tokio::join!(list(60), list(60));
    let first = one.unwrap();
    assert_eq!(first, two.unwrap());
    assert_eq!(
        names(&first),
        ["acme/p1", "acme/p2", "acme/p3", "acme/p4", "acme/p5"]
    );
    let api = &first.is[0];
    assert_eq!(api.remote, "https://github.com/acme/p1.git");
    assert_eq!(api.pushed_ms, 1_797_328_800_000);
    assert_eq!(github.how.lock().unwrap().listed, 5);

    list(0).await.unwrap();
    assert_eq!(github.how.lock().unwrap().listed, 6, "nothing changed");
    github.set(|how| how.yours = vec![vec![there("acme/new", false)]]);
    assert_eq!(names(&list(0).await.unwrap()), ["acme/new"]);

    github.set(|how| how.is_down = true);
    let old = list(0).await.unwrap();
    assert_eq!(names(&old), ["acme/new"]);
    assert_eq!(old.trouble.as_deref(), Some("couldn't reach GitHub"));
    github.set(|how| how.is_down = false);

    let refused = remote.client.ask(GetRepositories::default()).await;
    assert!(refusal(refused).contains("only a client"));

    app.ask(SignOutOfGitHub {}).await.unwrap();
    until(&mut news, &mut index, |index| index.github.who.is_none()).await;
    list(60).await.unwrap_err();
    sign_in(&github, app, &mut news, &mut index).await;
    github.set(|how| how.is_down = true);
    let why = list(60).await.unwrap_err().to_string();
    assert_eq!(why, "couldn't reach GitHub", "it forgot them");

    github.set(|how| how.is_down = false);
    let last = github.how.lock().unwrap().listed;
    github.holds_back_from.send_replace(Some(last));
    let leave = async {
        let held = async || github.holds_back_from.receiver_count();
        meh_testing::until(held, |held| *held > 0).await;
        let left = app.ask(SignOutOfGitHub {}).await;
        github.holds_back_from.send_replace(None);
        left
    };
    let (late, left) = tokio::join!(list(60), leave);
    left.unwrap();
    let why = late.unwrap_err().to_string();
    assert!(why.contains("isn't signed in"), "{why}");
    until(&mut news, &mut index, |index| index.github.who.is_none()).await;
    sign_in(&github, app, &mut news, &mut index).await;
    github.set(|how| how.is_down = true);
    let why = list(60).await.unwrap_err().to_string();
    assert_eq!(why, "couldn't reach GitHub", "nothing came in after");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pull_request_goes_through_the_merge_queue_where_there_is_one() {
    let github = GitHub::start().await;
    let remote = remote_in(github.net().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    sign_in(&github, &remote.app, &mut news, &mut index).await;
    github.change(482, checked(Some("SUCCESS")));
    github.change(482, json!({"isMergeQueueEnabled": true}));
    remote.is_on_github("acme/api").await;
    let thread = remote.idle_with_a_pull_request().await;
    let is = |status: PrStatus| {
        move |index: &Index| card(index).is_some_and(|its| its.status == Some(status))
    };
    until(&mut news, &mut index, is(PrStatus::Ready)).await;
    remote.clicks(thread, json!({"do": "merge"})).await.unwrap();
    until(&mut news, &mut index, is(PrStatus::Queued)).await;
    remote
        .clicks(thread, json!({"do": "dont_merge"}))
        .await
        .unwrap();
    until(&mut news, &mut index, is(PrStatus::Ready)).await;
    assert_eq!(github.told(), ["enqueuePullRequest", "dequeuePullRequest"]);

    let dropped = json!({"nodes": [{"reason": "failed_checks"}]});
    github.change(482, json!({"timelineItems": dropped, "title": "Fix it"}));
    github.change(482, json!({"mergeStateStatus": "UNSTABLE"}));
    remote.gateway_looks().await;
    until(&mut news, &mut index, is(PrStatus::Dropped)).await;
    remote.idle_after(thread, 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_only_sees_and_changes_pull_requests_of_its_projects() {
    let github = GitHub::start().await;
    let remote = remote_in(github.net().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    sign_in(&github, &remote.app, &mut news, &mut index).await;
    github.change(482, checked(Some("SUCCESS")));
    let thread = remote.idle_with_a_pull_request().await;
    let look = || {
        remote
            .local_device
            .pr_at_most(thread, number(482), Duration::ZERO)
    };

    let no_project = "acme/api isn't one of this device's projects";
    let why = look().await.unwrap_err().words;
    assert!(why.contains(no_project), "{why}");
    remote.is_on_github("acme/web").await;
    let why = look().await.unwrap_err().words;
    assert!(why.contains(no_project), "{why}");
    let merge = json!({"do": "merge"});
    let why = refusal(remote.clicks(thread, merge).await);
    assert!(why.contains(no_project), "{why}");
    let new = |from: &str| {
        let new = NewPr {
            repository: "acme/api".into(),
            from: from.into(),
            branch: "meh/fix-it".into(),
            title: "Fix it".into(),
            body: String::new(),
            draft: false,
        };
        worker_rpc::OpenPr { new: Box::new(new) }
    };
    let why = remote
        .local_device
        .ask(new("acme/api"))
        .await
        .unwrap_err()
        .words;
    assert!(why.contains(no_project), "{why}");
    let why = remote
        .local_device
        .ask(new("acme/web"))
        .await
        .unwrap_err()
        .words;
    assert!(why.contains("isn't a fork"), "{why}");
    assert_eq!(github.told(), Vec::<String>::new());

    let fork = json!({"headRepository": {"nameWithOwner": "Acme/Web"}});
    github.change(482, fork);
    remote.gateway_looks().await;
    look().await.expect("it comes from its project");
    github.change(482, json!({"headRepository": null}));
    remote.gateway_looks().await;
    look().await.unwrap_err();
    remote.is_on_github("acme/before").await;
    look().await.expect("its project was renamed on GitHub");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_cant_push_a_branch_meh_didnt_make_whatever_it_says() {
    let github = GitHub::start().await;
    let remote = remote_in(github.net().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    remote.is_on_github("acme/api").await;
    sign_in(&github, &remote.app, &mut news, &mut index).await;
    let thread = remote.start("one").await;
    remote.idle_after(thread, 0).await;
    let its = remote
        .local_device
        .worker()
        .local(thread)
        .unwrap()
        .worktree
        .branch;
    remote.link.abort();
    let says = [Report::There {
        thread,
        there: There {
            branch: Some(its.clone()),
            ..There::default()
        },
    }];
    let mut link = remote.client.stream::<Value>("/link/orders").await.unwrap();
    let linked = link.next().await.unwrap();
    let report = json!({"link": linked["link"], "reports": says});
    remote
        .client
        .post::<Value>("/link/reports", &report)
        .await
        .unwrap();

    let push = async |branch: &str| {
        let (old, new) = ("0".repeat(40), "a".repeat(40));
        let line = format!("{old} {new} refs/heads/{branch}\0 report-status");
        let body = format!("{:04x}{line}0000", line.len() + 4);
        let path = "/link/git/acme/api/git-receive-pack";
        let sent = remote
            .client
            .carry(Method::POST, path, HeaderMap::new(), body.into());
        let reply = sent.await.unwrap();
        (reply.status().as_u16(), reply.text().await.unwrap())
    };
    let (status, said) = push("main").await;
    assert_eq!(status, 403, "{said}");
    assert!(said.contains("own branch"), "{said}");
    assert_ne!(push(&its).await.0, 403);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_in_a_group_reaches_no_repository_by_naming_it() {
    let github = GitHub::start().await;
    let net = github.net().await;
    net.works();
    let app = net.join("laptop", DeviceKind::App).await;
    let mut news = app.follow(FollowNews::OURS).await.unwrap();
    sign_in(&github, &app, &mut news, &mut Index::default()).await;
    let by = ByHand::new(&net).await;
    let work = || Some("Work".to_owned());
    let [theirs, made, brought, bare, added] = [1, 2, 3, 4, 5].map(ProjectId::made_at);
    let (id, harness) = (ProfileId::made_at(1), Harness::Codex);
    let account = Account::Subscription {
        email: None,
        plan: None,
        organization: None,
    };
    let groups = [
        Asks::Set(Change::Group {
            of: Grouped::Device(by.worker),
            group: work(),
        }),
        Asks::Cloned {
            id: theirs,
            name: "theirs".into(),
            remote: "git@github.com:acme/api.git".into(),
        },
        Asks::Set(Change::Group {
            of: Grouped::Project(theirs),
            group: Some("Home".into()),
        }),
    ];
    change(&app, groups).await;
    let (group, from) = (work(), ProfileSource::Found { harness, account });
    app.ask(AddProfile { id, group, from }).await.unwrap();

    says(
        &by,
        brings(&[(brought, Some("acme/web")), (bare, None), (made, None)]),
    );
    let its = net.projects();
    for id in [brought, bare] {
        assert_eq!(its[&id].group, work(), "it's in the device's group only");
    }
    assert!(!reaches(&by, "acme/web").await);
    says(&by, names(bare, "acme/before"));
    assert!(!reaches(&by, "acme/before").await);

    let state = net.gateway.index().state;
    let chats: Vec<_> = state.chats().collect();
    assert_eq!(chats.len(), 1);
    says(&by, names(chats[0], "acme/before"));
    assert_eq!(net.projects()[&chats[0]].remote, None);
    assert!(!reaches(&by, "acme/before").await);
    says(&by, names(made, "acme/api"));
    assert_eq!(net.projects()[&made].remote, None, "another group has it");
    assert!(!reaches(&by, "acme/api").await);

    let remote = "git@github.com:acme/web".to_owned();
    let add = AddProject {
        project: added,
        from: AddProjectFrom::Remote { remote },
    };
    let id = app.ask(add).await.unwrap().project;
    assert_eq!(id, added, "it's not the one the device brought");
    let group = net.projects()[&id].group.clone();
    assert_eq!(group.as_deref(), Some("Home"), "with its owner's others");
    assert!(!reaches(&by, "acme/web").await);
    change(
        &app,
        [Asks::Set(Change::Group {
            of: Grouped::Project(id),
            group: work(),
        })],
    )
    .await;
    assert!(reaches(&by, "acme/web").await, "you put it there");
    assert!(!opens(&by, "acme/web", "acme/api").await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_joins_brings_its_repositories_once() {
    let github = GitHub::start().await;
    let net = github.net().await;
    net.works();
    let app = net.join("laptop", DeviceKind::App).await;
    let mut news = app.follow(FollowNews::OURS).await.unwrap();
    sign_in(&github, &app, &mut news, &mut Index::default()).await;
    let by = ByHand::new(&net).await;
    let [first, later] = [1, 2].map(ProjectId::made_at);
    says(&by, brings(&[(first, Some("acme/api"))]));
    assert!(reaches(&by, "acme/api").await);
    says(
        &by,
        brings(&[(first, Some("acme/api")), (later, Some("acme/web"))]),
    );
    assert!(reaches(&by, "acme/api").await);
    assert!(net.projects().contains_key(&later));
    assert!(!reaches(&by, "acme/web").await);
}

#[tokio::test(flavor = "multi_thread")]
async fn turned_off_nothing_waits_for_github_and_an_agent_hears_that_its_off() {
    let github = GitHub::start().await;
    let remote = remote_in(github.net().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    let (local_device, gateway) = (&remote.local_device, &remote.net.gateway);
    remote.is_on_github("acme/api").await;
    github.change(482, checked(None));
    sign_in(&github, &remote.app, &mut news, &mut index).await;
    let thread = remote.idle_with_a_pull_request().await;
    let tools = Tools::new();
    tools.connect(local_device.clone());
    let uses = async |name: &str, about: Value| tools.run(thread, name, about).await;
    let has_a_panel = async || {
        let tabs = remote.app.ask(ListPanels { thread }).await.unwrap();
        tabs.iter().any(|tab| tab.id == "pull_request")
    };
    let turned = async |on: bool| {
        let extension = "github".to_owned();
        let turn = Asks::Set(Change::TurnExtension { extension, on });
        change(&remote.app, [turn]).await;
        let is_off = async || local_device.uses_github().is_err();
        meh_testing::until(is_off, |is_off| *is_off != on).await;
    };

    tokio::spawn(local_device.clone().bring_facts_to_threads());
    let asked = github.asked();
    uses("wait", json!({"on": ["checks"]})).await.unwrap();
    meh_testing::until(async || github.asked(), |now| *now != asked).await;
    assert!(has_a_panel().await);
    assert!(github::carries(gateway, remote.worker, "acme/api"));
    assert_eq!(
        local_device.worker().summary(thread).unwrap().waits.len(),
        1
    );

    turned(false).await;
    remote.idle_after(thread, 1).await;
    let worker = local_device.worker();
    assert_eq!(worker.summary(thread).unwrap().waits, []);
    let heard = worker.last_message(thread).unwrap().unwrap();
    assert!(heard.contains("GitHub was removed"), "{heard}");
    for (name, about) in [
        ("pr_open", json!({"title": "Fix it", "body": "Why"})),
        ("pr_status", json!({})),
        ("wait", json!({"on": ["checks"]})),
        ("wait", json!({"on": ["review"]})),
    ] {
        let why = uses(name, about).await.unwrap_err().to_string();
        assert!(why.contains("GitHub was removed"), "{name}: {why}");
    }
    uses("wait", json!({"deadline": "5m"})).await.unwrap();
    assert!(!has_a_panel().await);
    assert!(!github::carries(gateway, remote.worker, "acme/api"));
    assert_eq!(github.how.lock().unwrap().git, [""; 0], "nothing is pushed");
    assert_eq!(github.told(), [""; 0]);

    turned(true).await;
    assert!(!github::carries(gateway, remote.worker, "acme/api"));
    sign_in(&github, &remote.app, &mut news, &mut index).await;
    assert!(has_a_panel().await);
    assert!(github::carries(gateway, remote.worker, "acme/api"));
    uses("pr_status", json!({})).await.unwrap();

    let says = async |title: &str| {
        let link = json!({"label": "Sign in", "link": "meh://extension/github", "primary": false});
        let shown = remote.clicks(thread, Value::Null).await.unwrap();
        assert_eq!(shown["view"]["title"], title);
        assert_eq!(shown["view"]["button"], link, "{shown}");
    };
    github.set(|how| how.live.clear());
    gateway.refuse_github_token();
    gateway.renew_sign_ins().await;
    let is_in = async || {
        local_device
            .state()
            .accounts
            .values()
            .any(|its| !its.is_over)
    };
    meh_testing::until(is_in, |is_in| !is_in).await;
    says("GitHub's sign-in expired").await;
    remote.app.ask(SignOutOfGitHub {}).await.unwrap();
    let is_out = async || local_device.state().accounts.is_empty();
    meh_testing::until(is_out, |is_out| *is_out).await;
    says("GitHub isn't signed in").await;
    turned(false).await;
    let why = remote.clicks(thread, Value::Null).await.unwrap_err();
    assert!(why.to_string().contains("GitHub was removed"), "{why}");
}
