use super::*;
use crate::gateway::{
    base::secrets::SecretId,
    bench::{Bench, Laptop, Worker},
};
use axum::{Json, Router, routing::post};
use meh_link::api::{FoundRepository, Scope, order::What, projects::LookIn};
use meh_link::shared::State as Settings;
use meh_proto::id::DeviceId;
use serde_json::json;
use tokio::net::TcpListener;

fn repository(name: &str) -> FoundRepository {
    FoundRepository {
        path: format!("/home/dana/src/{name}"),
        shown: format!("~/src/{name}"),
        name: name.into(),
        remote: Some(format!("git@github.com:acme/{name}.git")),
        touched_ms: 1,
        used_for: None,
    }
}

fn lists_repositories(what: &What) -> bool {
    format!("{what:?}").contains("KnownRepositories")
}

const DEVICE: Option<LookIn> = Some(LookIn::Device);
const GITHUB: Option<LookIn> = Some(LookIn::GitHub);

struct Desk {
    bench: Bench,
    caller: Caller,
    worker: Worker,
}

impl Desk {
    fn with(bench: Bench) -> Self {
        let laptop = Laptop::joins(&bench.gateway);
        let worker = Worker::joins(&bench.gateway, 2);
        let caller = bench.gateway.lets_in(laptop.id, &[Scope::Admin]).unwrap();
        Self {
            bench,
            caller,
            worker,
        }
    }

    fn asks(
        &self,
        device: Option<DeviceId>,
        look: Option<LookIn>,
    ) -> impl Future<Output = ProjectOffers> + use<> {
        let asked = GetProjectOffers { device, look };
        let asks = get_project_offers(self.bench.gateway.clone(), self.caller.clone(), asked);
        async { asks.await.unwrap() }
    }

    async fn looks_and_hears(&mut self, its: &[FoundRepository]) -> ProjectOffers {
        let asks = self.asks(Some(self.worker.id), DEVICE);
        let answers = async {
            let order = self.worker.is_asked(lists_repositories).await;
            self.worker.answers(&self.bench.gateway, order, its);
        };
        tokio::join!(asks, answers).0
    }
}

fn names(offers: &ProjectOffers) -> Vec<&str> {
    offers.offers.iter().map(|it| it.name.as_str()).collect()
}

async fn github_with(names: &'static [&'static str]) -> String {
    let nodes = names.iter().map(|name| {
        json!({
            "nameWithOwner": name, "url": format!("https://github.com/{name}"),
            "pushedAt": "2026-12-01T00:00:00Z", "isArchived": false,
        })
    });
    let nodes: Vec<_> = nodes.collect();
    let page =
        json!({"totalCount": nodes.len(), "nodes": nodes, "pageInfo": {"hasNextPage": false}});
    let said = json!({"data": {"viewer": {"repositories": page}}});
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new().route("/graphql", post(async move || Json(said.clone())));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    at
}

#[tokio::test]
async fn whats_known_is_there_at_once_and_a_look_brings_the_rest() {
    let mut desk = Desk::with(Bench::new());
    let device = Some(desk.worker.id);
    assert_eq!(names(&desk.asks(device, None).await), [""; 0]);
    assert!(desk.worker.wasnt_asked(lists_repositories));
    let odd = FoundRepository {
        path: "/home/dana/My  Work/od\u{a0}d".into(),
        shown: "~/My  Work/od\u{a0}d".into(),
        name: "od\u{a0}d".into(),
        ..repository("odd")
    };
    let looked = desk.looks_and_hears(&[repository("api"), odd]).await;
    assert_eq!(
        (names(&looked), &looked.trouble),
        (vec!["api", "od d"], &None)
    );
    let its = &looked.offers[1];
    let path = its.path.as_deref();
    assert_eq!(
        path,
        Some("/home/dana/My  Work/od\u{a0}d"),
        "as it is there"
    );
    assert_eq!(its.shown.as_deref(), Some("~/My Work/od d"));
    assert_eq!(desk.asks(device, None).await.offers, looked.offers);
    let many: Vec<_> = (0..600).map(|n| repository(&format!("r{n}"))).collect();
    assert_eq!(desk.looks_and_hears(&many).await.offers.len(), 500);
}

#[tokio::test]
async fn a_device_that_cant_answer_says_why_and_keeps_what_was_known() {
    let mut desk = Desk::with(Bench::new());
    let device = desk.worker.id;
    desk.looks_and_hears(&[repository("api")]).await;
    tokio::time::pause();
    let slow = desk.asks(Some(device), DEVICE).await;
    assert_eq!(names(&slow), ["api"]);
    assert!(slow.trouble.is_some());
    tokio::time::resume();
    let removes = |state: &mut Settings| drop(state.devices.remove(&device));
    desk.bench.edits(removes).unwrap();
    let gone = desk.asks(Some(device), DEVICE).await;
    assert_eq!(names(&gone), [""; 0]);
    assert!(gone.trouble.is_some());
}

#[tokio::test]
async fn githubs_are_offered_without_waiting_for_a_silent_device() {
    let at = github_with(&["acme/api", "acme/web"]).await;
    let bench = Bench::with_github(&at);
    tokio::spawn(bench.gateway.clone().works());
    let mut desk = Desk::with(bench);
    let without = desk.asks(None, GITHUB).await;
    assert_eq!((names(&without), &without.trouble), (vec![], &None));
    let session = json!({
        "who": "dana", "access": "gho-1", "refresh": "ghr-1", "ends_ms": u64::MAX,
    });
    let session = session.to_string();
    desk.bench.is_given(&SecretId::GitHub, &session).unwrap();

    let device = Some(desk.worker.id);
    let silent = tokio::spawn(desk.asks(device, DEVICE));
    let order = desk.worker.is_asked(lists_repositories).await;
    let there = desk.asks(device, GITHUB).await;
    assert_eq!(names(&there), ["acme/api", "acme/web"]);
    let its = [repository("api")];
    desk.worker.answers(&desk.bench.gateway, order, &its);
    let both = silent.await.unwrap();
    assert_eq!(names(&both), ["acme/web", "api"], "github's came meanwhile");
    assert_eq!(both.trouble, None);
}
