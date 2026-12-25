use super::*;
use crate::{
    gateway::bench::{Adds, Bench, with_a_thread},
    gateway_server,
};
use axum::{body::Body, body::to_bytes, http::Request as Asked};
use meh_link::{
    api::{
        ErrorCode, Order, Problem, Report, Scope,
        members::{RemoveDevice, TurnScope},
        threads::{KeepThread, StopTask, StopThread},
        usage::{GetUsage, UsageKept},
    },
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
};
use meh_proto::id::{DeviceId, ThreadId};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Notify, mpsc};
use tower_service::Service;

const TOKEN: &str = "its-token";
const MOST: usize = 16 * 1024;

fn joins(bench: &Bench, kind: DeviceKind) -> DeviceId {
    let id = DeviceId::made_at(1);
    let device = Introduction {
        id,
        key: DeviceKey::generate().public(),
        name: "one".into(),
        kind,
    };
    bench.gateway.set(Adds::Device { device }).unwrap();
    let mut core = bench.gateway.core();
    core.access.gives(id, TOKEN.into());
    id
}

fn asks(method: &str, path: &str, body: impl Into<Body>) -> Asked<Body> {
    let request = Asked::builder().method(method).uri(path);
    let request = request.header("authorization", format!("Bearer {TOKEN}"));
    request.body(body.into()).unwrap()
}

async fn answers(router: &mut axum::Router, request: Asked<Body>) -> (StatusCode, String, Value) {
    let response = router.call(request).await.unwrap();
    let status = response.status();
    let kind = response.headers().get(header::CONTENT_TYPE);
    let kind = kind.map_or("", |kind| kind.to_str().unwrap()).to_owned();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = match body.is_empty() {
        true => Value::Null,
        false => serde_json::from_slice(&body).unwrap(),
    };
    (status, kind, body)
}

fn only(bench: &Bench, routes: Routes) -> axum::Router {
    routes.into_router().with_state(bench.gateway.clone())
}

fn a_title(title: &str) -> String {
    json!({ "title": title }).to_string()
}

#[tokio::test]
async fn whats_wrong_is_said_as_a_problem_with_our_code() {
    let bench = Bench::new();
    joins(&bench, DeviceKind::App);
    let mut router = gateway_server::router(bench.gateway.clone(), None);
    let thread = ThreadId::made_at(1);
    let title = format!("/v2/threads/{thread}/title");
    let long = a_title(&"x".repeat(MOST));
    for (request, status, code) in [
        (asks("PUT", &title, "{"), 400, "unreadable"),
        (asks("PUT", &title, "{}"), 400, "unreadable"),
        (
            asks("PUT", "/v2/threads/x/title", a_title("a")),
            400,
            "unreadable",
        ),
        (asks("GET", "/v2/usage?since=2,1", ""), 400, "unreadable"),
        (asks("PUT", &title, long), 413, "too_large"),
        (asks("PUT", &title, a_title("a")), 404, "no_thread"),
        (asks("GET", &title, ""), 404, "unknown_request"),
        (asks("GET", "/v2/nothing", ""), 404, "unknown_request"),
    ] {
        let what = format!("{} {}", request.method(), request.uri());
        let (answered, kind, body) = answers(&mut router, request).await;
        assert_eq!(
            (answered.as_u16(), kind.as_str()),
            (status, PROBLEM),
            "{what}"
        );
        assert_eq!(
            (&body["code"], &body["status"]),
            (&json!(code), &json!(status)),
            "{what}"
        );
        assert_eq!(body["type"], "about:blank");
        assert_eq!(body["title"], answered.canonical_reason().unwrap());
        let read: Problem = serde_json::from_value(body.clone()).unwrap();
        assert_eq!(body["detail"], read.error, "{what}");
    }
}

#[tokio::test]
async fn nobody_is_read_before_theyre_let_in() {
    let bench = Bench::new();
    let worker = joins(&bench, DeviceKind::Computer);
    let title = "/v2/threads/x/title";
    let mut router = gateway_server::router(bench.gateway.clone(), None);
    let never_ends = || Body::from_stream(Waiting);
    let mut code = async |request| {
        let answer = answers(&mut router, request);
        let (_, _, body) = meh_testing::soon(answer).await;
        serde_json::from_value::<ErrorCode>(body["code"].clone()).unwrap()
    };
    let refused = code(asks("PUT", title, never_ends())).await;
    assert_eq!(refused, ErrorCode::Refused);
    let mut stranger = asks("PUT", title, never_ends());
    stranger.headers_mut().remove("authorization");
    assert_eq!(code(stranger).await, ErrorCode::SignedOut);
    bench.gateway.set(RemoveDevice { device: worker }).unwrap();
    let gone = code(asks("PUT", title, never_ends())).await;
    assert!(matches!(gone, ErrorCode::NotPaired | ErrorCode::SignedOut));
}

struct Waiting;

impl futures_core::Stream for Waiting {
    type Item = std::result::Result<Bytes, std::convert::Infallible>;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::task::Poll::Pending
    }
}

#[derive(Clone, Default)]
struct Slow {
    began: Arc<Notify>,
    goes_on: Arc<Notify>,
    done: Arc<AtomicUsize>,
}

impl Slow {
    fn routes(&self) -> Routes {
        let slow = self.clone();
        Routes::default().on(move |_, _, _: GetUsage| slow.clone().answers())
    }

    fn while_wanted(&self) -> Routes {
        let slow = self.clone();
        Routes::default().while_wanted(move |_, _, _: GetUsage| slow.clone().answers())
    }

    async fn answers(self) -> Result<UsageKept> {
        self.began.notify_one();
        self.goes_on.notified().await;
        self.done.fetch_add(1, Ordering::SeqCst);
        Ok(UsageKept::default())
    }

    async fn is_done(&self) {
        self.goes_on.notify_one();
        let done = async || self.done.load(Ordering::SeqCst);
        meh_testing::until(done, |done| *done == 1).await;
    }
}

#[tokio::test]
async fn it_goes_on_when_the_caller_hangs_up() {
    let bench = Bench::new();
    joins(&bench, DeviceKind::Phone);
    let slow = Slow::default();
    let mut router = only(&bench, slow.routes());
    let asking = tokio::spawn(router.call(asks("GET", "/v2/usage?since=1", "")));
    meh_testing::soon(slow.began.notified()).await;
    asking.abort();
    assert!(asking.await.unwrap_err().is_cancelled());
    slow.is_done().await;
}

#[tokio::test]
async fn what_only_shows_something_ends_when_the_caller_hangs_up() {
    let bench = Bench::new();
    joins(&bench, DeviceKind::Phone);
    let slow = Slow::default();
    let mut router = only(&bench, slow.while_wanted());
    let asking = tokio::spawn(router.call(asks("GET", "/v2/usage?since=1", "")));
    meh_testing::soon(slow.began.notified()).await;
    drop(router);
    let held = || Arc::strong_count(&slow.done);
    let before = held();
    asking.abort();
    assert!(asking.await.unwrap_err().is_cancelled());
    meh_testing::until(async || held(), |now| *now < before).await;
    assert_eq!(slow.done.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn who_is_removed_meanwhile_hears_nothing_more() {
    let bench = Bench::new();
    let id = joins(&bench, DeviceKind::Phone);
    let slow = Slow::default();
    let mut router = only(&bench, slow.routes());
    let mut asker = router.clone();
    let asking = tokio::spawn(async move {
        let request = asks("GET", "/v2/usage?since=1", "");
        answers(&mut asker, request).await
    });
    meh_testing::soon(slow.began.notified()).await;
    bench.gateway.set(RemoveDevice { device: id }).unwrap();
    let (status, _, body) = meh_testing::soon(asking).await.unwrap();
    assert_eq!(
        (status.as_u16(), &body["code"]),
        (403, &json!("not_paired"))
    );
    slow.is_done().await;
    let again = answers(&mut router, asks("GET", "/v2/usage?since=1", "")).await;
    assert!(again.0.is_client_error());
}

#[tokio::test]
async fn what_doesnt_need_the_scope_thats_turned_off_meanwhile_goes_on() {
    let bench = Bench::new();
    let device = joins(&bench, DeviceKind::Phone);
    let slow = Slow::default();
    let mut router = only(&bench, slow.routes());
    let asking = tokio::spawn(async move {
        let request = asks("GET", "/v2/usage?since=1", "");
        answers(&mut router, request).await
    });
    meh_testing::soon(slow.began.notified()).await;
    let (scope, on) = (Scope::Manage, false);
    bench.gateway.set(TurnScope { device, scope, on }).unwrap();
    slow.is_done().await;
    let (status, ..) = meh_testing::soon(asking).await.unwrap();
    assert_eq!(status, StatusCode::OK, "it wasn't removed");
}

#[tokio::test]
async fn who_leaves_hears_that_it_worked() {
    fn later<T: Send + 'static>(answer: T) -> JoinHandle<Result<T>> {
        tokio::spawn(async {
            meh_testing::pretend_it_takes(Duration::from_millis(1)).await;
            Ok(answer)
        })
    }
    let is_out = || async { GatewayError::NotPaired };
    heard(is_out(), later(())).await.unwrap();
    let answer = heard(is_out(), later("what only a member hears")).await;
    assert!(matches!(answer, Err(GatewayError::NotPaired)));
}

#[tokio::test]
async fn what_it_means_is_its_status_and_nothing_to_say_has_no_body() {
    let body = |response: Response| async {
        let status = response.status().as_u16();
        let kind = response.headers().get(header::CONTENT_TYPE).is_some();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, kind, body.len())
    };
    let said = |means, text: &str| body(with_status(means, text.into()));
    assert_eq!(said(Means::Done, "null").await, (204, false, 0));
    assert_eq!(said(Means::Done, "[]").await, (200, true, 2));
    assert_eq!(said(Means::Made, "{}").await, (201, true, 2));
    assert_eq!(said(Means::Begun, "null").await, (202, false, 0));
}

struct Office {
    bench: Bench,
    worker: DeviceId,
    link: u64,
    orders: mpsc::Receiver<Order>,
    thread: ThreadId,
}

impl Office {
    fn new() -> Self {
        let bench = Bench::new();
        let (worker, _, thread) = with_a_thread(&bench);
        joins(&bench, DeviceKind::Phone);
        let (link, orders) = bench.gateway.link(worker);
        Self {
            bench,
            worker,
            link,
            orders,
            thread,
        }
    }

    fn stops(&self) -> Asked<Body> {
        let path = format!("/v2/threads/{}/stop", self.thread);
        asks("POST", &path, "{}")
    }

    async fn order(&mut self) -> (u64, Value) {
        let about_a_thread = async {
            loop {
                let order = self.orders.recv().await.unwrap();
                let what = serde_json::to_value(&order).unwrap();
                if what.to_string().contains("\"interrupt\"") {
                    return (order.id, what);
                }
            }
        };
        meh_testing::soon(about_a_thread).await
    }

    fn waiting(&self) -> usize {
        let core = self.bench.gateway.core();
        core.links[&self.worker].pending.len()
    }
}

#[tokio::test]
async fn a_relay_asks_the_threads_device_and_says_what_it_said() {
    let mut office = Office::new();
    let mut router = gateway_server::router(office.bench.gateway.clone(), None);
    let asking = tokio::spawn(router.call(office.stops()));
    let (order, what) = office.order().await;
    assert!(what.to_string().contains(&office.thread.to_string()));
    let answered = Report::Answer {
        order,
        result: Ok(Value::Null),
    };
    let gateway = &office.bench.gateway;
    gateway
        .report(office.worker, office.link, vec![answered])
        .unwrap();
    let answer = meh_testing::soon(asking).await.unwrap().unwrap();
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    let noted = office.bench.audited().pop().unwrap();
    assert_eq!(
        noted,
        format!("stopped thread {} \"Fix it\"", office.thread)
    );
}

#[tokio::test(start_paused = true)]
async fn a_device_that_never_answers_isnt_waited_for_forever() {
    let mut office = Office::new();
    let before = office.waiting();
    let mut router = gateway_server::router(office.bench.gateway.clone(), None);
    let request = office.stops();
    let asking = tokio::spawn(async move { answers(&mut router, request).await });
    office.order().await;
    assert_eq!(office.waiting(), before + 1);
    tokio::time::advance(<StopThread as ThreadRelay>::WAITS).await;
    let (status, _, body) = asking.await.unwrap();
    assert_eq!((status.as_u16(), &body["code"]), (504, &json!("too_slow")));
    assert_eq!(office.waiting(), 0, "nothing is left of it");
    let gateway = &office.bench.gateway;
    gateway.unlink(office.worker, office.link);
    let mut router = gateway_server::router(gateway.clone(), None);
    let (status, _, body) = answers(&mut router, office.stops()).await;
    assert_eq!((status.as_u16(), &body["code"]), (503, &json!("offline")));
}

#[test]
fn each_route_is_listed_once_joined() {
    let one = Routes::default().relay::<KeepThread, _>();
    let both = one.and(Routes::default().relay::<StopTask, _>());
    let names: Vec<_> = both.all().iter().map(|it| it.name).collect();
    assert_eq!(names, ["KeepThread", "StopTask"]);
}

#[tokio::test]
async fn a_request_someone_gave_up_on_takes_its_place_until_its_done() {
    let mut office = Office::new();
    let mut router = gateway_server::router(office.bench.gateway.clone(), None);
    let asking = tokio::spawn(router.call(office.stops()));
    let (order, _) = office.order().await;
    let room = office.bench.gateway.core().view().room();
    let taken = || room.taken_by_all();
    assert_eq!(taken(), 1);
    asking.abort();
    assert!(asking.await.is_err());
    assert_eq!(taken(), 1);
    let answered = Report::Answer {
        order,
        result: Ok(Value::Null),
    };
    let gateway = &office.bench.gateway;
    gateway
        .report(office.worker, office.link, vec![answered])
        .unwrap();
    meh_testing::until(async || taken(), |taken| *taken == 0).await;
}
