use super::*;
use crate::gateway::{
    bench::{Bench, Laptop, Worker, with_a_thread},
    shared::api::Software,
};

#[test]
fn an_app_with_two_connections_is_online_until_both_are_gone() {
    let bench = Bench::new();
    let (gateway, app) = (&bench.gateway, Laptop::joins(&bench.gateway).id);
    let opens = || {
        let software = Software {
            release: "0.41.0".into(),
            system: "linux".into(),
        };
        OpenApp::new(gateway, app, software, &FollowNews::default()).unwrap()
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
        assert!(
            OpenApp::new(gateway, other, Software::default(), &FollowNews::default()).is_none()
        );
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
        get_index(gateway.clone(), caller, GetIndex {})
            .await
            .unwrap()
    };
    assert_eq!(asks(app).await, gateway.index());
    let its = asks(worker).await;
    assert_eq!(its.threads.keys().collect::<Vec<_>>(), [&thread]);
    assert_eq!(its.workers.keys().collect::<Vec<_>>(), [&worker]);
    assert!(asks(other.id).await.threads.is_empty());
}
