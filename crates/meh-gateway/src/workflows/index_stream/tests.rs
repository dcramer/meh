use super::*;
use crate::{
    components::extensions::{get_offers, get_package},
    shared::api::{Software, listens},
    test_harness::{Bench, Laptop, Worker, with_a_thread},
};
use axum::http::HeaderMap;
use futures_core::Stream as _;
use meh_link::{
    api::{
        devices::BEFORE_CLIENTS_SAID,
        extensions::{GetExtensionPackage, GetOfferedExtensions},
        settings::Change,
    },
    system_load::SystemLoad,
};
use meh_proto::extension::{Ours, Package};
use std::pin::Pin;
use tokio::sync::watch;

#[test]
fn an_app_with_two_connections_is_online_until_both_are_gone() {
    let bench = Bench::new();
    let (gateway, app) = (&bench.gateway, Laptop::joins(&bench.gateway).id);
    let opens = || {
        let software = Software {
            release: "0.41.0".into(),
            number: None,
            system: "linux".into(),
        };
        OpenApp::new(gateway, app, software).unwrap()
    };
    let is_online = || gateway.index().apps[&app].online;
    let (first, again) = (opens(), opens());
    drop(first);
    assert!(is_online());
    drop(again);
    assert!(!is_online());
    let kept = bench.opened_again().index().apps[&app].clone();
    assert_eq!((kept.online, kept.system.as_str()), (false, "linux"));
}

#[test]
fn only_a_client_thats_there_counts_as_open() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let worker = Worker::joins(gateway, 2);
    for other in [worker.id, gateway.id(), DeviceId::made_at(8)] {
        assert!(OpenApp::new(gateway, other, Software::default()).is_none());
    }
    assert!(gateway.index().apps.is_empty());
}

#[tokio::test]
async fn a_worker_gets_only_whats_its_own() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (worker, _, thread) = with_a_thread(&bench);
    let other = Worker::joins(gateway, 3);
    let app = Laptop::joins(gateway).id;
    let asks = async |device| {
        let caller = gateway.lets_in(device, &[Scope::Member]).unwrap();
        get_index(gateway.clone(), caller, GetIndex::OURS)
            .await
            .unwrap()
    };
    let mut whole = gateway.index();
    whole.state.only_facts();
    assert_eq!(asks(app).await, whole);
    let its = asks(worker).await;
    assert_eq!(its.threads.keys().collect::<Vec<_>>(), [&thread]);
    assert_eq!(its.workers.keys().collect::<Vec<_>>(), [&worker]);
    assert!(asks(other.id).await.threads.is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_app_that_falls_behind_gets_all_of_it_again_after_a_pause() {
    let bench = Bench::new();
    let (gateway, app) = (&bench.gateway, Laptop::joins(&bench.gateway));
    let caller = gateway.lets_in(app.id, &[Scope::Member]).unwrap();
    let its = (gateway.clone(), caller, FollowNews::OURS);
    let (_stays, session) = watch::channel(());
    let headers = HeaderMap::new();
    let open = listens(its, session, &headers, follow_news);
    let mut said = open.await.unwrap().into_body().into_data_stream();
    let mut wholes = vec![];
    while wholes.len() < 3 {
        let next = std::future::poll_fn(|context| Pin::new(&mut said).poll_next(context));
        let said = meh_testing::soon(next).await.unwrap().unwrap();
        if String::from_utf8_lossy(&said).contains("\"index\"") {
            wholes.push(Instant::now());
            for _ in 0..3000 {
                let worker = gateway.id();
                let load = SystemLoad::default();
                gateway.core().view().show(News::Load { worker, load });
            }
        }
    }
    for two in wholes.windows(2) {
        assert!(two[1] - two[0] >= BETWEEN_WHOLE_INDEXES);
    }
}

#[tokio::test]
async fn an_older_app_never_gets_the_two_it_brings_itself() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let app = Laptop::joins(gateway).id;
    for asks_for_views in [true, false] {
        let caller = gateway.lets_in(app, &[Scope::Member]).unwrap();
        let asked = GetIndex {
            asks_for_views,
            asks_for_facts: false,
            ..GetIndex::OURS
        };
        let index = get_index(gateway.clone(), caller, asked).await.unwrap();
        let state = Box::new(gateway.index().state);
        let changed = News::State {
            state,
            questions: vec![],
            may_answer: [].into(),
            views: None,
        };
        let asked = FollowNews {
            asks_for_views,
            asks_for_facts: false,
            ..FollowNews::OURS
        };
        let changed = as_asked(gateway, changed, asked);
        let News::State { state: later, .. } = changed else {
            panic!("it's still about settings");
        };
        for state in [&index.state, &*later] {
            for name in ["changes", "files"] {
                assert_eq!(state.extensions.contains_key(name), asks_for_views);
            }
            assert!(state.extensions.contains_key("sentry"));
        }
    }
    let views = gateway.index().views.unwrap();
    let first: Vec<_> = views[..2].iter().map(|it| &*it.extension).collect();
    assert_eq!(first, ["changes", "files"]);
}

#[tokio::test]
async fn whats_made_for_an_app_is_never_kept_with_the_settings() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let app = Laptop::joins(gateway).id;
    let caller = gateway.lets_in(app, &[Scope::Admin]).unwrap();
    let asked = GetIndex::OURS;
    let index = get_index(gateway.clone(), caller, asked).await.unwrap();
    let facts = index.state.extension_facts.unwrap();
    assert!(facts.contains_key("sentry") && index.state.extensions.is_empty());
    let extension = "sentry".to_owned();
    gateway.set(Change::RemoveExtension { extension }).unwrap();
    let whole = bench.all_on_disk();
    let has = |text: &str| whole.windows(text.len()).any(|its| its == text.as_bytes());
    assert!(has("sentry"), "its manifest is");
    let made = ["extension_facts", "is_experimental", "runs_on_devices"];
    assert!(made.iter().all(|name| !has(name)));
}

#[tokio::test]
async fn an_older_client_gets_each_extension_as_it_knows_it() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let app = Laptop::joins(gateway).id;
    let caller = || gateway.lets_in(app, &[Scope::Admin]).unwrap();
    let asked: GetIndex = serde_json::from_str("{}").unwrap();
    let index = get_index(gateway.clone(), caller(), asked).await.unwrap();
    let follows: FollowNews = serde_json::from_str("{}").unwrap();
    let whole = Box::new(gateway.index());
    let News::All { index: told } = as_asked(gateway, News::All { index: whole }, follows) else {
        panic!("it's still all of it");
    };
    assert_eq!(told.state, index.state);

    assert_eq!(index.state.extension_facts, None);

    let now = gateway.index().state;
    let asked_18: GetIndex = serde_json::from_str(r#"{"knows_extensions": 18}"#).unwrap();
    let index_18 = get_index(gateway.clone(), caller(), asked_18)
        .await
        .unwrap();
    for (id, kept) in &index.state.extensions {
        if id == "sentry" && !kept.is_known_to(BEFORE_CLIENTS_SAID) {
            assert_eq!(kept.mark, now.extensions[id].mark, "{id}");
            let kept_18 = &index_18.state.extensions[id];
            assert!(kept_18.is_known_to(18), "{id}");
            assert_ne!(kept_18.mark, now.extensions[id].mark, "{id}");
            let asked = GetExtensionPackage {
                mark: kept_18.mark.clone(),
            };
            let file = get_package(gateway.clone(), caller(), asked).await.unwrap();
            let package: Package = serde_json::from_slice(&file.bytes.0).unwrap();
            assert_eq!(package.mark(), kept_18.mark, "{id}");
            assert_eq!(package.manifest, kept_18.manifest, "{id}");
            continue;
        }
        assert!(kept.is_known_to(BEFORE_CLIENTS_SAID), "{id}");
        let is_same = now.extensions[id].is_known_to(BEFORE_CLIENTS_SAID);
        assert_eq!(kept.mark == now.extensions[id].mark, is_same, "{id}");
        let mark = kept.mark.clone();
        let asked = GetExtensionPackage { mark };
        let file = get_package(gateway.clone(), caller(), asked).await.unwrap();
        let package: Package = serde_json::from_slice(&file.bytes.0).unwrap();
        assert_eq!(package.mark(), kept.mark, "{id}");
        assert_eq!(package.manifest, kept.manifest, "{id}");
    }
    let pi = &index.state.extensions["pi"];
    assert!(pi.is_an_agent() && !pi.manifest.contains("pi_messages"));
    assert!(now.extensions["pi"].manifest.contains("pi_messages"));
    assert_eq!(index.state.extensions_off, now.extensions_off);

    let extension = "pi".to_owned();
    gateway.set(Change::RemoveExtension { extension }).unwrap();
    let offered = async |asked| {
        let all = get_offers(gateway.clone(), caller(), asked).await.unwrap();
        let mut all = all.offers.into_iter();
        all.find(|offer| offer.extension == "pi").unwrap()
    };
    let older = offered(serde_json::from_str("{}").unwrap()).await;
    let newest = offered(GetOfferedExtensions::OURS).await;
    assert!(older.ours.is_null() && newest.ours.is_object());
    assert!((1..=BEFORE_CLIENTS_SAID).contains(&older.to_older.api));
    let in_pieces = Ours::read(serde_json::to_value(&older.to_older).unwrap()).unwrap();
    assert_eq!(in_pieces.agent.unwrap().harness("pi"), pi.agent("pi"));
    assert_eq!(older.mark, newest.mark, "that's what is added");
}

#[tokio::test]
async fn an_older_app_gets_only_default_pages_in_views_while_api_19_gets_all() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let app = Laptop::joins(gateway).id;
    let caller = || gateway.lets_in(app, &[Scope::Admin]).unwrap();
    let manifest = serde_json::json!({
        "name": "multi",
        "description": "",
        "extensions": {"tools.meh": {
            "api": 19,
            "name": "Multi",
            "icon": "box",
            "page": {"name": "Overview"},
            "pages": {
                "board": {"name": "Board"},
                "timeline": {"name": "Timeline"},
            },
        }}
    })
    .to_string();
    let package = Package::new(manifest, "export default {};");
    gateway
        .set(meh_link::api::extensions::KeepExtension {
            extension: "own:multi".to_owned(),
            package,
            source: None,
        })
        .unwrap();

    for asks_for_facts in [false, true] {
        let old_index = get_index(
            gateway.clone(),
            caller(),
            GetIndex {
                asks_for_views: true,
                asks_for_facts,
                knows_extensions: 18,
            },
        )
        .await
        .unwrap();
        let old_multi: Vec<_> = old_index
            .views
            .unwrap()
            .into_iter()
            .filter(|place| place.extension == "own:multi")
            .collect();
        assert_eq!(old_multi.len(), 1, "asks_for_facts={asks_for_facts}");
        assert_eq!(old_multi[0].page, None);

        let full_views = gateway.index().views.unwrap();
        let state = Box::new(gateway.index().state);
        let news = News::State {
            state,
            questions: vec![],
            may_answer: [].into(),
            views: Some(full_views),
        };
        let old_news = as_asked(
            gateway,
            news,
            FollowNews {
                asks_for_views: true,
                asks_for_facts,
                knows_extensions: 18,
            },
        );
        let News::State {
            views: Some(old_news_views),
            ..
        } = old_news
        else {
            panic!("expected News::State with views");
        };
        let old_news_multi: Vec<_> = old_news_views
            .into_iter()
            .filter(|place| place.extension == "own:multi")
            .collect();
        assert_eq!(old_news_multi.len(), 1, "asks_for_facts={asks_for_facts}");
        assert_eq!(old_news_multi[0].page, None);
    }

    let new_index = get_index(gateway.clone(), caller(), GetIndex::OURS)
        .await
        .unwrap();
    let new_multi: Vec<_> = new_index
        .views
        .unwrap()
        .into_iter()
        .filter(|place| place.extension == "own:multi")
        .collect();
    assert_eq!(new_multi.len(), 3);
    let page_ids: Vec<_> = new_multi.iter().map(|place| place.page).collect();
    assert_eq!(
        page_ids,
        [
            None,
            Some("board".parse().unwrap()),
            Some("timeline".parse().unwrap())
        ]
    );
    let froms: std::collections::BTreeSet<_> = new_multi.iter().map(|p| &p.from).collect();
    assert_eq!(froms.len(), 3, "each page has a distinct Place.from");
}
