use super::*;
use axum::{
    Json, Router,
    extract::State as Shared,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use meh_link::api::GitHubStarted;
use meh_proto::{
    known::Known,
    pr::{PrCard, PrChange, PrId},
};
use std::collections::BTreeMap;

#[derive(Clone)]
struct GitHub {
    at: String,
    how: Arc<Mutex<How>>,
}

#[derive(Default)]
struct How {
    prs: BTreeMap<u64, Value>,
    answer: Option<&'static str>,
    issued: u32,
    revoked: bool,
    is_down: bool,
    left: Option<u64>,
    peeks: u32,
    reads: u32,
    told: Vec<(String, Value)>,
}

impl GitHub {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let github = Self {
            at: format!("http://{}", listener.local_addr().unwrap()),
            how: Arc::default(),
        };
        let router = Router::new()
            .route("/login/device/code", post(device_code))
            .route("/login/oauth/access_token", post(access_token))
            .route("/user", get(user))
            .route("/graphql", post(graphql))
            .with_state(github.clone());
        tokio::spawn(async move { axum::serve(listener, router).await });
        github
    }

    fn set(&self, change: impl FnOnce(&mut How)) {
        change(&mut self.how.lock().unwrap());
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
        let wanted = format!("Bearer gho-{}", how.issued);
        !how.revoked && headers["authorization"] == *wanted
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

async fn device_code(Shared(github): Shared<GitHub>, body: String) -> Json<Value> {
    let sent = openai::fields(&body);
    assert_eq!(sent["client_id"], "Ov23li0zPDiCabbw6SrG");
    assert_eq!(sent["scope"], "repo workflow");
    Json(json!({
        "device_code": "device-1", "user_code": "5C4E-1234", "expires_in": 900, "interval": 0,
        "verification_uri": format!("{}/login/device", github.at),
    }))
}

async fn access_token(Shared(github): Shared<GitHub>, body: String) -> Json<Value> {
    let sent = openai::fields(&body);
    assert!(!sent.contains_key("client_secret"));
    let mut how = github.how.lock().unwrap();
    let is_renewal = sent["grant_type"] == "refresh_token";
    let is_known = match is_renewal {
        true => sent["refresh_token"] == format!("ghr-{}", how.issued) && !how.revoked,
        false => sent["device_code"] == "device-1",
    };
    if !is_known {
        return Json(json!({"error": "bad_refresh_token"}));
    }
    if let (false, answer) = (is_renewal, how.answer)
        && answer != Some("yes")
    {
        return Json(json!({"error": answer.unwrap_or("authorization_pending")}));
    }
    how.issued += 1;
    how.revoked = false;
    let number = how.issued;
    Json(json!({
        "access_token": format!("gho-{number}"), "refresh_token": format!("ghr-{number}"),
        "expires_in": 8 * 60 * 60, "token_type": "bearer",
    }))
}

async fn user(Shared(github): Shared<GitHub>, headers: HeaderMap) -> Json<Value> {
    assert!(github.is_right(&headers));
    Json(json!({"login": "dana"}))
}

type Said = (StatusCode, HeaderMap, Json<Value>);

async fn graphql(Shared(github): Shared<GitHub>, headers: HeaderMap, body: String) -> Said {
    let is_right = github.is_right(&headers);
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
        let into = json!({"id": "R_1", "defaultBranchRef": {"name": "main"}});
        let said = json!({"data": {"into": into, "from": {"id": "R_1"}}});
        return say(StatusCode::OK, said);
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
    fn told(&mut self, query: &str, input: &Value) -> Value {
        let what = query.split("{ ").nth(1).unwrap();
        let what = what.split('(').next().unwrap().to_owned();
        self.told.push((what.clone(), input.clone()));
        let mut said = json!({"clientMutationId": null});
        if what == "createPullRequest" {
            let mut pr = fresh(482);
            pr["isDraft"] = input["draft"].clone();
            pr["title"] = input["title"].clone();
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
        }
        json!({"data": {what: said}})
    }
}

fn number(number: u64) -> PrId {
    PrId::new("acme/api", number).unwrap()
}

fn card(index: &Index) -> Option<&PrCard> {
    index.prs.get(&number(482))
}

async fn sign_in(github: &GitHub, app: &Client, news: &mut Stream<News>, index: &mut Index) {
    github.set(|how| how.answer = None);
    app.post::<GitHubStarted>("/v1/github", &json!({}))
        .await
        .unwrap();
    github.set(|how| how.answer = Some("yes"));
    until(news, index, |index| index.github.is_signed_in()).await;
}

fn point_at_github(remote: &Remote, thread: ThreadId) -> PathBuf {
    let folder = remote.desk.worker().local(thread).unwrap().worktree.path;
    let there = remote.net.dir.join("there.git");
    let hooks = remote.net.dir.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let lent = remote.net.dir.join("lent");
    let hook = format!(
        "#!/bin/sh\necho \"$MEH_LENT_TOKEN\" >> '{}'\n",
        lent.display()
    );
    std::fs::write(hooks.join("pre-push"), hook).unwrap();
    for line in [
        format!("init -q --bare '{}'", there.display()),
        "remote add origin https://github.com/acme/api.git".to_owned(),
        format!("config remote.origin.pushurl '{}'", there.display()),
        format!("config core.hooksPath '{}'", hooks.display()),
    ] {
        git(&folder, &line);
    }
    let script = format!("chmod +x '{}'", hooks.join("pre-push").display());
    let made = Command::new("sh").args(["-c", &script]).status();
    assert!(made.unwrap().success());
    lent
}

#[tokio::test(flavor = "multi_thread")]
async fn you_sign_in_to_github_once_at_the_gateway() {
    let github = GitHub::start().await;
    let remote = remote_in(Net::with_github(&github.at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let (gateway, app) = (&remote.net.gateway, &remote.app);
    let begin = async || {
        app.post::<GitHubStarted>("/v1/github", &json!({}))
            .await
            .unwrap()
    };

    let refused = remote.client.post::<Value>("/v1/github", &json!({})).await;
    assert!(refusal(refused).contains("only a client"));
    let started = begin().await;
    assert_eq!(started.code, "5C4E-1234");
    assert_eq!(started.page, format!("{}/login/device", github.at));
    for (answer, why) in [
        ("access_denied", "you said no"),
        ("expired_token", "too old"),
    ] {
        github.set(|how| how.answer = None);
        begin().await;
        github.set(|how| how.answer = Some(answer));
        let is_told = |index: &Index| {
            let trouble = index.github.trouble.as_ref();
            trouble.is_some_and(|trouble| trouble.contains(why))
        };
        until(&mut news, &mut index, is_told).await;
        assert!(!index.github.is_signed_in());
    }

    sign_in(&github, app, &mut news, &mut index).await;
    assert_eq!(index.github.who.as_deref(), Some("dana"));
    assert_eq!(index.github.trouble, None);
    let shown = serde_json::to_string(&index).unwrap();
    assert!(!shown.contains("gho-") && !shown.contains("ghr-"));

    gateway.renew_github().await;
    assert_eq!(github.how.lock().unwrap().issued, 1, "it's still good");
    gateway.end_github_soon();
    gateway.renew_github().await;
    assert_eq!(gateway.github_token().unwrap().unwrap().0, "gho-2");
    let (own, key) = (gateway.id(), gateway.key().clone());
    let folder = remote.net.dir.join("atlas");
    let nowhere = NOWHERE.to_owned();
    let again = Gateway::open_with(&folder, own, key, "atlas", nowhere, github_at(&github.at));
    let again = again.unwrap();
    assert!(again.index().github.is_signed_in());
    assert_eq!(again.github_token().unwrap().unwrap().0, "gho-2");
    drop(again);

    github.set(|how| how.revoked = true);
    gateway.end_github_soon();
    gateway.renew_github().await;
    until(&mut news, &mut index, |index| index.github.is_over).await;
    assert!(gateway.github_token().unwrap().is_none());
    sign_in(&github, app, &mut news, &mut index).await;

    app.post::<()>("/v1/github/leave", &json!({}))
        .await
        .unwrap();
    until(&mut news, &mut index, |index| index.github.who.is_none()).await;
    let kept = std::fs::read_to_string(folder.join("secrets.json")).unwrap();
    assert!(!kept.contains("gho-") && !kept.contains("ghr-"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pull_request_goes_through_the_gateway_from_start_to_end() {
    let github = GitHub::start().await;
    let remote = remote_in(Net::with_github(&github.at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let (desk, app) = (&remote.desk, &remote.app);
    let thread = remote.start("one").await;
    remote.idle_after(thread, 0).await;
    let lent = point_at_github(&remote, thread);

    let why = desk.open_pr(thread, "Fix it", "", true).await.unwrap_err();
    assert!(why.contains("GitHub isn't signed in"), "{why}");
    sign_in(&github, app, &mut news, &mut index).await;
    let opened = desk.open_pr(thread, "Fix it", "Why", true).await.unwrap();
    assert_eq!((opened.number, opened.state), (482, PrState::Draft));
    let tokens = std::fs::read_to_string(&lent).unwrap();
    assert_eq!(tokens.lines().last(), Some("gho-1"));
    {
        let how = github.how.lock().unwrap();
        let (_, input) = &how.told[0];
        assert_eq!(
            (&input["baseRefName"], &input["draft"]),
            (&json!("main"), &json!(true))
        );
        let tree = desk.worker().local(thread).unwrap().worktree;
        assert_eq!(input["headRefName"], tree.branch);
    }
    let is =
        |state: PrState| move |index: &Index| card(index).is_some_and(|its| its.state == state);
    until(&mut news, &mut index, is(PrState::Draft)).await;

    desk.change_pr(thread, PrChange::Ready).await.unwrap();
    until(&mut news, &mut index, is(PrState::Open)).await;
    let text = "Looks good".to_owned();
    desk.change_pr(thread, PrChange::Comment { text })
        .await
        .unwrap();
    github.change(482, json!({"headRefOid": "b".repeat(40)}));
    let stale = desk.change_pr(thread, PrChange::Merge).await.unwrap_err();
    assert!(stale.contains("Head branch was modified"), "{stale}");
    desk.pr_at_most(thread, Duration::ZERO).await.unwrap();
    let merged = desk.change_pr(thread, PrChange::Merge).await.unwrap();
    assert_eq!(merged.state, PrState::Merged);
    until(&mut news, &mut index, is(PrState::Merged)).await;
    let told = github.told();
    assert_eq!(
        told[..3],
        [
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
        .args(["-rlaE", "gho-[0-9]|ghr-[0-9]"])
        .arg(remote.net.dir.join("gpu-01"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&found.stdout), "", "it's only lent");
}

#[tokio::test(flavor = "multi_thread")]
async fn everybody_shares_one_copy_of_a_pull_request() {
    let github = GitHub::start().await;
    let remote = remote_in(Net::with_github(&github.at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let (gateway, desk, app) = (&remote.net.gateway, &remote.desk, &remote.app);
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

    let ask = async |at_most: u32| {
        let path = format!("/v1/pulls/acme/api/482?at_most={at_most}");
        app.get::<Known<PrDetail>>(&path).await
    };
    let (first, second, third) = tokio::join!(ask(60), desk.read_pr(one), desk.read_pr(two));
    let first = first.unwrap();
    assert_eq!(first.trouble, None);
    assert_eq!(second.unwrap().unwrap(), first);
    assert_eq!(third.unwrap().unwrap(), first);
    assert_eq!(github.asked(), (1, 1), "three asked, one answer");
    ask(0).await.unwrap();
    assert_eq!(github.asked(), (2, 1), "nothing changed, so it only peeked");

    github.change(482, checked(Some("FAILURE")));
    let watching = tokio::spawn(gateway.clone().watch_prs());
    let fails = |index: &Index| {
        let threads = [one, two].map(|thread| index.threads[&thread].summary.pr.clone());
        threads
            .iter()
            .flatten()
            .all(|pr| pr.checks == Checks::Failing)
    };
    until(&mut news, &mut index, fails).await;
    assert_eq!(github.asked(), (3, 2), "one look for both threads");
    watching.abort();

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

    let missing = app.get::<Value>("/v1/pulls/acme/web/7").await;
    assert!(refusal(missing).contains("Could not resolve to a Repository"));
    let before = github.asked();
    github.set(|how| how.left = Some(0));
    ask(0).await.unwrap();
    let limited = ask(0).await.unwrap().trouble.unwrap();
    assert!(limited.contains("allows no more questions"), "{limited}");
    let after = github.asked();
    assert_eq!(after.0, before.0 + 1, "it doesn't ask once it knows");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_was_away_hears_what_it_missed_once() {
    let github = GitHub::start().await;
    let remote = remote_in(Net::with_github(&github.at).await).await;
    let (mut news, mut index) = remote.ready().await;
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
    let gateway = &remote.net.gateway;
    gateway.pr(&number(482), Duration::ZERO).await.unwrap();
    let summary = || remote.desk.worker().summary(thread).unwrap();
    assert_eq!(summary().pr.unwrap().checks, Checks::Passing);

    for wakes in [1, 1] {
        let (client, desk) = (remote.client.clone(), remote.desk.clone());
        let linked = tokio::spawn(link::stay_linked(client, desk, Default::default(), |_| {}));
        let back = |index: &Index| index.workers[&remote.worker].online;
        until(&mut news, &mut index, back).await;
        remote.idle_after(thread, wakes).await;
        assert_eq!(summary().pr.unwrap().checks, Checks::Failing);
        linked.abort();
        until(&mut news, &mut index, away).await;
    }
}
