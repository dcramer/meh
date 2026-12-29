use super::{
    super::{Most, github_release, hold_back, look},
    *,
};
use crate::{
    gateway::{Gateway, Keep, While, bench::Bench},
    now_ms,
};
use axum::{Json, Router, routing::get};
use meh_daemon_common::agent_releases::release_policy::ReleasePolicy;
use meh_link::api::settings::Change;
use meh_proto::formatting::read_time;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::net::TcpListener;

const HOUR: u64 = 60 * 60 * 1000;
const PUBLISHED: &str = "2026-12-10T00:00:00Z";
const GH: &str = "gh";

fn published_ms() -> u64 {
    read_time(PUBLISHED).unwrap()
}

fn shipped(name: &str) -> Command {
    static SHIPPED: OnceLock<BTreeMap<String, Command>> = OnceLock::new();
    let all = SHIPPED.get_or_init(|| {
        let state = Bench::new().gateway.index().state;
        let all = state.extensions.into_values();
        all.flat_map(|kept| ours_in(&kept.manifest).unwrap().commands)
            .collect()
    });
    all[name].clone()
}

fn gh() -> Command {
    shipped(GH)
}

fn sum_of(name: &str) -> String {
    format!("{:064x}", name.len())
}

fn release(command: &Command, version: &str) -> Value {
    let github = command.github().unwrap();
    let tag = format!("v{version}");
    let assets = github.files(version).map(|(_, name)| {
        let at = format!(
            "https://github.com/{}/releases/download",
            github.repository()
        );
        let url = format!("{at}/{tag}/{name}");
        let digest = format!("sha256:{}", sum_of(&url));
        json!({"name": name, "browser_download_url": url, "digest": digest})
    });
    let assets: Vec<_> = assets.collect();
    json!({
        "tag_name": tag, "draft": false, "prerelease": false,
        "published_at": PUBLISHED, "assets": assets,
    })
}

fn with(mut release: Value, field: &str, value: Value) -> Value {
    release[field] = value;
    release
}

fn finds_at_most(
    command: &Command,
    releases: &[Value],
    most: Option<Version>,
) -> std::result::Result<NewerCommand, String> {
    let policy = ReleasePolicy {
        max_version: most,
        accepted_versions: vec![],
        is_requested: false,
        now_ms: published_ms() + HOUR,
    };
    let newest = github_release::newest(
        command.github().unwrap(),
        command.version(),
        releases,
        policy,
    );
    newest.map(|(version, get)| NewerCommand { version, get })
}

fn looked_for(name: &str, command: &Command) -> Followed {
    Followed::of(name, command).unwrap()
}

fn holds_back(gateway: &Gateway, name: &str, most: Option<&str>) {
    let most = most.map(|its| (name.to_owned(), its.parse().unwrap()));
    let most = Most {
        commands: most.into_iter().collect(),
        ..Most::default()
    };
    hold_back(gateway, most);
}

fn finds(command: &Command, releases: &[Value]) -> NewerCommand {
    finds_at_most(command, releases, None).unwrap()
}

#[test]
fn whats_shipped_says_where_its_next_releases_are() {
    let gh = gh();
    let its = finds(&gh, &[release(&gh, "2.999.1")]);
    assert_eq!(its.version, "2.999.1");
    assert_eq!(its.get.len(), 4, "for each system");
    let its = its.get["linux-x64"].clone();
    let url = "https://github.com/cli/cli/releases/download/v2.999.1/gh_2.999.1_linux_amd64.tar.gz";
    assert_eq!((&*its.url, its.sha256), (url, sum_of(url)));
}

#[test]
fn the_newest_that_is_finished_whole_and_an_hour_old_is_followed() {
    let gh = gh();
    let good = release(&gh, "2.900.0");
    let newer = || release(&gh, "2.901.0");
    let mut lacks_one = newer();
    lacks_one["assets"].as_array_mut().unwrap().pop();
    let mut has_no_sum = newer();
    has_no_sum["assets"][0]["digest"] = Value::Null;
    let mut elsewhere = newer();
    for asset in elsewhere["assets"].as_array_mut().unwrap() {
        let url = asset["browser_download_url"].as_str().unwrap();
        asset["browser_download_url"] = json!(url.replace("cli/cli", "evil/cli"));
    }
    for (case, another) in [
        ("a draft", with(newer(), "draft", json!(true))),
        ("a try", with(newer(), "prerelease", json!(true))),
        (
            "too new",
            with(newer(), "published_at", json!("2026-12-10T00:00:01Z")),
        ),
        ("without a date", with(newer(), "published_at", Value::Null)),
        ("not for every system", lacks_one),
        ("without a checksum", has_no_sum),
        ("from somebody else", elsewhere),
        ("one that may break things", release(&gh, "3.0.0")),
        ("an older one", release(&gh, "2.899.9")),
        ("nothing", json!({})),
    ] {
        let its = finds(&gh, &[another, good.clone()]);
        assert_eq!(its.version, "2.900.0", "{case}");
    }
    assert_eq!(finds(&gh, &[good.clone(), newer()]).version, "2.901.0");
    let since = with(
        release(&gh, gh.version()),
        "published_at",
        json!("2026-12-10T00:00:01Z"),
    );
    let at_most = |most: &str| {
        let most = most.parse().ok();
        let its = finds_at_most(&gh, &[newer(), good.clone(), since.clone()], most);
        its.unwrap().version
    };
    assert_eq!(at_most("2.900.5"), "2.900.0");
    assert_eq!(
        at_most("2.0.0"),
        gh.version(),
        "what it needs is always fine"
    );
}

#[test]
fn a_new_one_that_was_taken_stays_but_opens_the_door_for_no_other() {
    let gh = gh();
    let finds = |known: &[&str], versions: &[&str]| {
        let policy = ReleasePolicy {
            max_version: None,
            accepted_versions: known.iter().map(|its| its.parse().unwrap()).collect(),
            is_requested: false,
            now_ms: published_ms(),
        };
        let releases: Vec<_> = versions.iter().map(|its| release(&gh, its)).collect();
        github_release::newest(gh.github().unwrap(), gh.version(), &releases, policy)
            .map(|its| its.0)
    };
    let taken = finds(&["2.901.0"], &["2.900.0", "2.901.0", "2.902.0"]);
    assert_eq!(taken.as_deref(), Ok("2.901.0"));
    assert!(
        finds(&["2.901.0"], &["2.900.0"]).is_err(),
        "it was withdrawn"
    );
    let both = ["2.901.0", "2.902.0"];
    let used = finds(&both, &["2.900.0", "2.901.0"]);
    assert_eq!(
        used.as_deref(),
        Ok("2.901.0"),
        "only the one that waits was"
    );
}

#[test]
fn a_list_without_any_of_its_releases_changes_nothing() {
    let another = with(release(&gh(), "2.999.0"), "assets", json!([]));
    for releases in [vec![], vec![another]] {
        let refused = finds_at_most(&gh(), &releases, None).unwrap_err();
        assert!(refused.contains("no release of cli/cli"), "{refused}");
    }
}

#[tokio::test]
async fn a_gateway_follows_what_you_use_until_a_notice_holds_it_back() {
    let releases = Arc::new(Mutex::new(vec![release(&gh(), "2.900.0")]));
    let asked = Arc::<Mutex<Vec<bool>>>::default();
    let (says, hears) = (releases.clone(), asked.clone());
    let list = async move |headers: axum::http::HeaderMap| {
        hears
            .lock()
            .unwrap()
            .push(headers.contains_key("authorization"));
        Json(says.lock().unwrap().clone())
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new().route("/repos/cli/cli/releases", get(list));
    tokio::spawn(async move { axum::serve(listener, router).await });

    let bench = Bench::with_github(&at);
    let works = tokio::spawn(bench.gateway.clone().works());
    let runs = |gateway: &Gateway| {
        let state = &gateway.index().state;
        let its = state.newest_of(GH, gh());
        its.downloads().map(|_| its.version().to_owned())
    };
    let is_followed = || {
        let state = &bench.gateway.index().state;
        followed(state).contains_key(GH)
    };
    assert!(!is_followed(), "nobody signed in");
    bench.is_in_github("dana", 1, now_ms() + HOUR);
    assert!(is_followed());
    assert_eq!(runs(&bench.gateway), None, "the first has to be found too");
    let becomes = async |version: &str| {
        meh_testing::until(
            async || runs(&bench.gateway),
            |its| its.as_deref() == Some(version),
        )
        .await
    };
    becomes("2.900.0").await;
    let is_kept = runs(&bench.opened_again());
    assert_eq!(is_kept.as_deref(), Some("2.900.0"));
    assert_eq!(*asked.lock().unwrap(), [false], "once, and as nobody");

    let holds_back = |most: Option<&str>| holds_back(&bench.gateway, GH, most);
    holds_back(Some("2.900.0"));
    assert_eq!(asked.lock().unwrap().len(), 1, "it's still fine");
    releases.lock().unwrap().push(release(&gh(), "2.899.0"));
    holds_back(Some("2.899.5"));
    becomes("2.899.0").await;
    releases
        .lock()
        .unwrap()
        .push(release(&gh(), gh().version()));
    holds_back(Some("2.0.0"));
    becomes(gh().version()).await;
    let asked_before = asked.lock().unwrap().len();
    holds_back(Some("2.0.1"));
    assert_eq!(asked.lock().unwrap().len(), asked_before);
    assert_eq!(runs(&bench.gateway).as_deref(), Some(gh().version()));

    holds_back(None);
    let just_now = json!("2999-01-01T00:00:00Z");
    let new = with(release(&gh(), "2.950.0"), "published_at", just_now);
    releases.lock().unwrap().push(new);
    let looks = async || {
        let looked = look(bench.gateway.clone(), looked_for(GH, &gh())).await;
        assert!(looked.is_ok());
    };
    looks().await;
    assert_eq!(
        runs(&bench.gateway).as_deref(),
        Some("2.900.0"),
        "it's too new"
    );
    for asked in bench.gateway.with(|core| look_now(&mut core.view())) {
        asked.ends().await.unwrap();
    }
    assert_eq!(
        runs(&bench.gateway).as_deref(),
        Some("2.950.0"),
        "somebody asked"
    );
    looks().await;
    assert_eq!(runs(&bench.gateway).as_deref(), Some("2.950.0"), "it stays");
    works.abort();
}

#[tokio::test]
async fn one_from_npm_is_followed_there_by_the_same_rules() {
    let (old, just_now) = (PUBLISHED, "2999-01-01T00:00:00Z");
    let versions = Arc::new(Mutex::new(vec![("4.900.0", old), ("4.901.0", just_now)]));
    let says = versions.clone();
    let lists = async move || {
        let all = says.lock().unwrap();
        let each: BTreeMap<_, _> = all.iter().map(|(its, _)| (*its, json!({}))).collect();
        let time: BTreeMap<_, _> = all.iter().copied().collect();
        Json(json!({"name": "sentry", "versions": each, "time": time}))
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new().route("/sentry", get(lists));
    tokio::spawn(async move { axum::serve(listener, router).await });

    let bench = Bench::with_npm(&at);
    let from_before = json!({"version": "4.950.0", "get": {}});
    let from_before: NewerCommand = serde_json::from_value(from_before).unwrap();
    bench.gateway.with(|core| {
        let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.edit(|state| {
                let all = &mut state.newer_commands;
                all.insert("sentry".to_owned(), from_before);
                Ok(())
            })
        });
        saved.unwrap();
    });
    bench.is_signed_in_to("sentry", "dana", 1, now_ms() + HOUR);
    let works = tokio::spawn(bench.gateway.clone().works());
    let runs = |gateway: &Gateway| {
        let its = gateway.index().state.newest_of("sentry", shipped("sentry"));
        its.version().to_owned()
    };
    let becomes = async |version: &str| {
        meh_testing::until(async || runs(&bench.gateway), |its| its == version).await
    };
    becomes("4.900.0").await;
    let kept = bench.gateway.index().state.newer_commands.clone();
    let kept: Vec<_> = kept.into_keys().collect();
    assert_eq!(
        kept,
        [r#"sentry {"npm":"sentry"}"#],
        "the one from before is gone"
    );
    assert_eq!(runs(&bench.opened_again()), "4.900.0", "it's kept");
    for asked in bench.gateway.with(|core| look_now(&mut core.view())) {
        asked.ends().await.unwrap();
    }
    assert_eq!(runs(&bench.gateway), "4.901.0", "somebody asked");
    holds_back(&bench.gateway, "sentry", Some("4.900.0"));
    becomes("4.900.0").await;
    works.abort();
}

fn without_updates(bench: &Bench, is: bool) {
    let change = Change::AutomaticUpdates { on: !is };
    bench.gateway.set(change).unwrap();
}

fn finds_out(gateway: &Gateway, name: &str, version: &str) {
    let its = looked_for(name, &shipped(name));
    let Program::Command { kept_as, .. } = its.program else {
        panic!("it's a command");
    };
    let newest = Newest {
        version: version.to_owned(),
        ..Newest::default()
    };
    let saved = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            keeps(step, name, &kept_as, Some(newest))
        })
    });
    saved.unwrap();
}

fn runs(gateway: &Gateway, name: &str) -> String {
    let its = gateway.index().state.newest_of(name, shipped(name));
    its.version().to_owned()
}

fn waits(gateway: &Gateway) -> Vec<(String, String)> {
    gateway.index().newest_commands.into_iter().collect()
}

fn is_out(version: &str) -> [(String, String); 1] {
    [("sentry".to_owned(), version.to_owned())]
}

fn takes(gateway: &Gateway, name: &str) -> Result<()> {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            update(step, name)
        })
    })
}

#[tokio::test]
async fn without_updates_a_newer_one_waits_until_someone_takes_it() {
    let bench = Bench::with_github("http://127.0.0.1:1");
    let gateway = &bench.gateway;
    bench.is_signed_in_to("sentry", "dana", 1, now_ms() + HOUR);
    without_updates(&bench, true);
    let since = runs(gateway, "sentry");
    finds_out(gateway, "sentry", &since);
    assert_eq!(waits(gateway), [], "it's the one that's used");
    finds_out(gateway, "sentry", "4.900.0");
    assert_eq!(waits(gateway), is_out("4.900.0"));
    assert_eq!(runs(gateway, "sentry"), since);
    let again = bench.opened_again();
    again.with(|core| crate::gateway::components::programs::follow(&mut core.view()));
    assert_eq!(waits(&again), is_out("4.900.0"), "it's kept");
    drop(again);

    holds_back(gateway, "sentry", Some("4.899.0"));
    assert_eq!(waits(gateway), [], "a notice holds it back");
    takes(gateway, "sentry").unwrap();
    assert_eq!(runs(gateway, "sentry"), since, "also from who saw it");
    holds_back(gateway, "sentry", None);
    assert_eq!(waits(gateway), is_out("4.900.0"));

    takes(gateway, "sentry").unwrap();
    assert_eq!(runs(gateway, "sentry"), "4.900.0");
    assert_eq!(waits(gateway), []);
    takes(gateway, "sentry").unwrap();
    assert_eq!(runs(gateway, "sentry"), "4.900.0", "twice is once");
    assert!(takes(gateway, "gone").is_err());

    finds_out(gateway, "sentry", "4.901.0");
    assert_eq!(waits(gateway), is_out("4.901.0"));
    without_updates(&bench, false);
    assert_eq!(
        waits(gateway),
        [],
        "it comes by itself, also if npm is away"
    );
    without_updates(&bench, true);
    assert_eq!(waits(gateway), is_out("4.901.0"));
    finds_out(gateway, "sentry", "4.900.0");
    assert_eq!(waits(gateway), [], "it was withdrawn");
    assert_eq!(runs(gateway, "sentry"), "4.900.0");
}

#[tokio::test]
async fn without_updates_the_first_one_and_one_for_a_notice_still_come_by_themselves() {
    let bench = Bench::with_github("http://127.0.0.1:1");
    let gateway = &bench.gateway;
    bench.is_in_github("dana", 1, now_ms() + HOUR);
    bench.is_signed_in_to("sentry", "dana", 1, now_ms() + HOUR);
    without_updates(&bench, true);
    let has_one = || !gateway.index().state.newer_commands.is_empty();
    finds_out(gateway, GH, "2.900.0");
    assert!(has_one(), "it can't run before one is found");
    assert_eq!(runs(gateway, GH), "2.900.0");
    finds_out(gateway, GH, "2.901.0");
    assert_eq!(runs(gateway, GH), "2.900.0");
    assert_eq!(waits(gateway), [(GH.to_owned(), "2.901.0".to_owned())]);
    holds_back(gateway, GH, Some("2.800.0"));
    assert!(!has_one());
    finds_out(gateway, GH, "2.799.0");
    assert_eq!(runs(gateway, GH), "2.799.0");
}

#[tokio::test]
async fn one_that_waits_is_taken_once_updates_are_on() {
    let list = json!({
        "name": "sentry", "versions": {"4.900.0": {}}, "time": {"4.900.0": PUBLISHED},
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new().route("/sentry", get(async move || Json(list.clone())));
    tokio::spawn(async move { axum::serve(listener, router).await });

    let bench = Bench::with_npm(&at);
    without_updates(&bench, true);
    bench.is_signed_in_to("sentry", "dana", 1, now_ms() + HOUR);
    let works = tokio::spawn(bench.gateway.clone().works());
    let found = async || waits(&bench.gateway);
    meh_testing::until(found, |its| *its == is_out("4.900.0")).await;
    assert_ne!(runs(&bench.gateway, "sentry"), "4.900.0");
    without_updates(&bench, false);
    let is_used = async || runs(&bench.gateway, "sentry");
    meh_testing::until(is_used, |its| its == "4.900.0").await;
    assert_eq!(waits(&bench.gateway), []);
    works.abort();
}

#[test]
fn another_repository_or_a_newer_need_is_looked_for_at_once() {
    let looked_for = |repository: &str, since: &str| {
        let its = json!({"github": repository, "since": since, "file": {"linux-x64": "acme"}});
        looked_for("acme", &serde_json::from_value(its).unwrap()).key()
    };
    let its = looked_for("acme/cli", "1.0.0");
    assert_ne!(its, looked_for("other/cli", "1.0.0"));
    assert_ne!(its, looked_for("acme/cli", "1.1.0"));
}

#[tokio::test]
async fn nothing_past_a_notice_comes_back_with_its_account() {
    let list = json!({
        "name": "sentry", "versions": {"4.900.0": {}, "4.950.0": {}},
        "time": {"4.900.0": PUBLISHED, "4.950.0": PUBLISHED},
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new().route("/sentry", get(async move || Json(list.clone())));
    tokio::spawn(async move { axum::serve(listener, router).await });

    let bench = Bench::with_npm(&at);
    let finds = |version: &str| {
        let its = json!({"version": version, "get": {}});
        let its: NewerCommand = serde_json::from_value(its).unwrap();
        let saved = bench.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.edit(|state| {
                    state.no_updates = true;
                    let kept_as = kept_for("sentry", &shipped("sentry")).unwrap();
                    state.newer_commands.insert(kept_as, its);
                    Ok(())
                })
            })
        });
        saved.unwrap();
    };
    let runs = || {
        let its = bench.gateway.index().state;
        its.newest_of("sentry", shipped("sentry"))
            .version()
            .to_owned()
    };
    finds("4.950.0");
    holds_back(&bench.gateway, "sentry", Some("4.900.0"));
    assert!(bench.gateway.index().state.newer_commands.is_empty());

    finds("4.950.0");
    assert_eq!(runs(), "4.950.0", "as if it couldn't be saved");
    let works = tokio::spawn(bench.gateway.clone().works());
    bench.is_signed_in_to("sentry", "dana", 1, now_ms() + HOUR);
    meh_testing::until(async || runs(), |its| its == "4.900.0").await;
    works.abort();
}
