use super::*;
use crate::gateway::{
    bench::{Bench, Laptop, Worker, with_a_thread},
    shared::api::{Software, listens},
};
use axum::http::HeaderMap;
use futures_core::Stream as _;
use meh_link::load::Load;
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
    assert_eq!(asks(app).await, gateway.index());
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
                let load = Load::default();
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
        let asked = GetIndex { asks_for_views };
        let index = get_index(gateway.clone(), caller, asked).await.unwrap();
        let state = Box::new(gateway.index().state);
        let changed = News::State {
            state,
            questions: vec![],
            may_answer: [].into(),
            views: None,
        };
        let changed = as_asked(changed, FollowNews { asks_for_views });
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
