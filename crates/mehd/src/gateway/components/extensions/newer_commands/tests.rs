use super::{
    super::{Apps, shipped},
    *,
};
use crate::{gateway::bench::Bench, now_ms};
use axum::{Json, Router, routing::get};
use meh_proto::words::read_time;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

const HOUR: u64 = 60 * 60 * 1000;
const PUBLISHED: &str = "2026-12-10T00:00:00Z";
const GH: &str = "gh";

fn published_ms() -> u64 {
    read_time(PUBLISHED).unwrap()
}

fn shipped(name: &str) -> Command {
    let all = shipped::all(&Apps::default()).into_iter();
    let mut all = all.flat_map(|offer| ours_in(&offer.package.manifest).unwrap().commands);
    all.find(|(its, _)| its == name).unwrap().1
}

fn gh() -> Command {
    shipped(GH)
}

fn sum_of(name: &str) -> String {
    format!("{:064x}", name.len())
}

fn release(command: &Command, version: &str) -> Value {
    let urls = command.downloads().unwrap().values().map(|its| &its.url);
    let assets = urls.map(|url| {
        let url = url.replace(command.version(), version);
        json!({"browser_download_url": url, "digest": format!("sha256:{}", sum_of(&url))})
    });
    json!({
        "draft": false, "prerelease": false, "published_at": PUBLISHED,
        "assets": assets.collect::<Vec<_>>(),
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
) -> Result<Option<NewerCommand>, String> {
    let tag = command.tag().unwrap();
    let rule = Rule {
        most,
        known: None,
        is_asked_for: false,
        now_ms: published_ms() + HOUR,
    };
    newest(command, &tag, releases, rule)
}

fn finds(command: &Command, releases: &[Value]) -> Option<NewerCommand> {
    finds_at_most(command, releases, None).unwrap()
}

#[test]
fn whats_shipped_says_where_its_next_releases_are() {
    let linux = |its: NewerCommand| its.get["linux-x64"].clone();
    let gh = gh();
    let its = finds(&gh, &[release(&gh, "2.999.1")]).unwrap();
    assert_eq!(its.version, "2.999.1");
    assert_eq!(its.get.len(), gh.downloads().unwrap().len());
    let its = linux(its);
    let url = "https://github.com/cli/cli/releases/download/v2.999.1/gh_2.999.1_linux_amd64.tar.gz";
    assert_eq!((&*its.url, its.sha256), (url, sum_of(url)));
    assert_eq!(its.file.unwrap(), "gh_2.999.1_linux_amd64/bin/gh");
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
        let its = finds(&gh, &[another, good.clone()]).unwrap();
        assert_eq!(its.version, "2.900.0", "{case}");
    }
    assert_eq!(
        finds(&gh, &[good.clone(), newer()]).unwrap().version,
        "2.901.0"
    );
    let at_most = |most: &str| {
        let most = most.parse().ok();
        let its = finds_at_most(&gh, &[newer(), good.clone()], most);
        its.unwrap().map(|its| its.version)
    };
    assert_eq!(at_most("2.900.5").as_deref(), Some("2.900.0"));
    assert_eq!(at_most("2.0.0"), None);
}

#[test]
fn a_new_one_that_was_taken_stays_but_opens_the_door_for_no_other() {
    let gh = gh();
    let finds = |known: &str, versions: &[&str]| {
        let rule = Rule {
            most: None,
            known: known.parse().ok(),
            is_asked_for: false,
            now_ms: published_ms(),
        };
        let releases: Vec<_> = versions.iter().map(|its| release(&gh, its)).collect();
        let its = newest(&gh, &gh.tag().unwrap(), &releases, rule);
        its.unwrap().map(|its| its.version)
    };
    let taken = finds("2.901.0", &["2.900.0", "2.901.0", "2.902.0"]);
    assert_eq!(taken.as_deref(), Some("2.901.0"));
    assert_eq!(finds("2.901.0", &["2.900.0"]), None, "it was withdrawn");
}

#[test]
fn a_list_without_any_of_its_releases_changes_nothing() {
    let mut another = release(&gh(), "2.999.0");
    another["assets"] = json!([{"browser_download_url": "https://github.com/evil/cli/a"}]);
    let refused = finds_at_most(&gh(), &[another], None);
    assert!(refused.unwrap_err().contains("none of its releases"));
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
        let id: ExtensionId = shared::GITHUB.parse().unwrap();
        let its = state.newest_of(id, GH, gh());
        its.version().to_owned()
    };
    let is_followed = || {
        let state = &bench.gateway.index().state;
        followed(state).contains_key(GH)
    };
    assert!(!is_followed(), "nobody signed in");
    bench.is_in_github("dana", 1, now_ms() + HOUR);
    assert!(is_followed());
    let becomes = async |version: &str| {
        meh_testing::until(async || runs(&bench.gateway), |its| its == version).await
    };
    becomes("2.900.0").await;
    assert_eq!(runs(&bench.opened_again()), "2.900.0", "it's kept");
    assert_eq!(*asked.lock().unwrap(), [false], "once, and as nobody");

    let most = |version: &str| [(GH.to_owned(), version.parse().unwrap())].into();
    hold_back(&bench.gateway, most("2.900.0"));
    assert_eq!(asked.lock().unwrap().len(), 1, "it's still fine");
    releases.lock().unwrap().push(release(&gh(), "2.899.0"));
    hold_back(&bench.gateway, most("2.899.5"));
    becomes("2.899.0").await;
    hold_back(&bench.gateway, most("2.0.0"));
    assert_eq!(runs(&bench.gateway), gh().version());

    hold_back(&bench.gateway, BTreeMap::new());
    let just_now = json!("2999-01-01T00:00:00Z");
    let new = with(release(&gh(), "2.950.0"), "published_at", just_now);
    releases.lock().unwrap().push(new);
    let looks = async || {
        let looked = look(bench.gateway.clone(), GH.to_owned()).await;
        assert!(looked.is_ok());
    };
    looks().await;
    assert_eq!(runs(&bench.gateway), "2.900.0", "it's too new");
    for asked in bench.gateway.with(|core| look_now(&mut core.view())) {
        asked.ends().await.unwrap();
    }
    assert_eq!(runs(&bench.gateway), "2.950.0", "somebody asked");
    looks().await;
    assert_eq!(runs(&bench.gateway), "2.950.0", "it stays");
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
    let id: ExtensionId = "sentry".parse().unwrap();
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
        let its = gateway
            .index()
            .state
            .newest_of(id, "sentry", shipped("sentry"));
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
    hold_back(
        &bench.gateway,
        [("sentry".to_owned(), "4.900.0".parse().unwrap())].into(),
    );
    becomes("4.900.0").await;
    works.abort();
}
