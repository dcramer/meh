use super::*;
use axum::{
    Router,
    extract::Request,
    http::{HeaderMap, StatusCode},
    middleware::{Next, from_fn},
    response::{IntoResponse, Response},
};
use meh_link::{
    api::{
        Endpoint as _, Problem, Scope,
        members::Leave,
        threads::{ChooseModel, PinThread, RenameThread},
        usage::{GetThreadUsage, GetUsage, Periods, UsageKept},
    },
    concern::Concern,
    listen::{Guest, encrypt},
};
use tokio_rustls::TlsAcceptor;

const KINDS: [DeviceKind; 4] = [
    DeviceKind::App,
    DeviceKind::Script,
    DeviceKind::Phone,
    DeviceKind::Computer,
];

fn may(kind: DeviceKind, scope: Scope) -> bool {
    match (kind, scope) {
        (_, Scope::Anyone | Scope::Member) => true,
        (DeviceKind::Computer, scope) => scope == Scope::Work,
        (_, Scope::Read | Scope::Operate | Scope::Profiles) => true,
        (DeviceKind::App | DeviceKind::Script, Scope::Admin) => true,
        (DeviceKind::App, Scope::App) => true,
        (_, Scope::Admin | Scope::App | Scope::Work | Scope::Ticket) => false,
    }
}

const BODIES: [&str; 4] = ["{", "{}", "", r#"{"thread": 1}"#];

#[tokio::test(flavor = "multi_thread")]
async fn each_request_is_refused_without_its_scope_whatever_is_in_it() {
    let net = Net::new().await;
    for kind in KINDS {
        let member = net.join("one", kind).await;
        let device = member.paired().device;
        let is_yours = Op::DeviceConcern {
            id: device,
            concern: Concern::Joined,
            since_ms: None,
        };
        net.gateway.set(is_yours).unwrap();
        for it in http::requests() {
            let segments = it.path.split('/').map(|part| match part.starts_with('{') {
                true => "odd",
                false => part,
            });
            let path = segments.collect::<Vec<_>>().join("/");
            for body in BODIES {
                let member = match it.name {
                    Leave::NAME => net.join("another", kind).await,
                    _ => member.clone(),
                };
                let method = it.method.clone();
                let asked = member.carry(method, &path, HeaderMap::new(), body.into());
                let mut answer = asked.await.unwrap();
                let answer = answer.chunk().await.unwrap().unwrap_or_default();
                let problem = serde_json::from_slice::<Problem>(&answer);
                let refused = problem.is_ok_and(|it| {
                    let needs_github = it.error.contains("GitHub isn't signed in");
                    let needs_a_ticket = it.code == Some(ErrorCode::SignedOut);
                    needs_a_ticket || it.code == Some(ErrorCode::Refused) && !needs_github
                });
                let what = format!("{} {kind:?} {body:?}", it.name);
                assert_eq!(refused, !may(kind, it.scope), "{what}");
            }
        }
    }
}

async fn doesnt_know_v2(request: Request, next: Next) -> Response {
    if !request.uri().path().starts_with("/v2/") {
        return next.run(request).await;
    }
    let problem = json!({
        "error": "the gateway doesn't know that request. It may need an update",
        "code": "unknown_request",
    });
    (StatusCode::NOT_FOUND, problem.to_string()).into_response()
}

async fn keeps_usage_from_phones(request: Request, next: Next) -> Response {
    if request.uri().path() != "/v1/usage" {
        return doesnt_know_v2(request, next).await;
    }
    let problem = json!({"error": "a phone can only use threads", "code": "refused"});
    (StatusCode::CONFLICT, problem.to_string()).into_response()
}

pub(super) async fn as_if_older(net: &Net, app: &Client) -> Client {
    served_by(net, app, older(net)).await
}

pub(super) async fn older_at(net: &Net) -> String {
    listens(net, older(net)).await
}

fn older(net: &Net) -> Router {
    http::router(net.gateway.clone()).layer(from_fn(doesnt_know_v2))
}

async fn served_by(net: &Net, app: &Client, router: Router) -> Client {
    let mut paired = app.paired().clone();
    paired.addresses = vec![listens(net, router).await];
    Client::new(paired, app.key().clone()).unwrap()
}

async fn listens(net: &Net, router: Router) -> String {
    let tls = net.gateway.certificate().server_config().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let older = encrypt(listener, TlsAcceptor::from(Arc::new(tls)), None).unwrap();
    let address = older.address.to_string();
    let router = router.into_make_service_with_connect_info::<Guest>();
    tokio::spawn(async move { axum::serve(older, router).await });
    address
}

async fn asks_for_all_five(remote: &Remote, app: &Client, title: &str) {
    let thread = remote.start("one").await;
    let choice = ModelChoice {
        model: title.into(),
        effort: None,
    };
    let (title, pinned) = (title.to_owned(), true);
    let (named, chosen) = (title.clone(), choice.clone());
    app.ask(RenameThread { thread, title }).await.unwrap();
    app.ask(ChooseModel { thread, choice }).await.unwrap();
    app.ask(PinThread { thread, pinned }).await.unwrap();
    let is_all = |it: &Summary| it.title == named && it.choice == chosen && it.pinned;
    let summary = async || remote.net.gateway.index().threads[&thread].summary.clone();
    meh_testing::until(summary, is_all).await;

    let since = Periods::starting(vec![0]).unwrap();
    let kept = async || {
        app.ask(GetUsage {
            since: since.clone(),
        })
        .await
        .unwrap()
    };
    let has_it = |kept: &UsageKept| kept.used.iter().any(|it| it.thread == thread);
    meh_testing::until(kept, has_it).await;
    let used = app.ask(GetThreadUsage { thread }).await.unwrap();
    assert_eq!(used.turns.len(), 1);

    let thread = ThreadId::made_at(1);
    let used = app.ask(GetThreadUsage { thread }).await.unwrap();
    assert_eq!(used, Default::default(), "it may have been deleted");
    let refused = app.ask(PinThread { thread, pinned }).await.unwrap_err();
    let ClientError::Refused { code, .. } = refused else {
        panic!("{refused}");
    };
    assert_eq!(code, ErrorCode::NoThread);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_asks_a_gateway_and_one_thats_older_the_same_way() {
    let remote = remote().await;
    remote.ready().await;
    asks_for_all_five(&remote, &remote.app, "now").await;
    let older = as_if_older(&remote.net, &remote.app).await;
    asks_for_all_five(&remote, &older, "a day older").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_keeps_usage_from_phones_is_older_not_refusing() {
    let net = Net::new().await;
    let phone = net.join("phone", DeviceKind::Phone).await;
    let router = http::router(net.gateway.clone()).layer(from_fn(keeps_usage_from_phones));
    let phone = served_by(&net, &phone, router).await;
    let since = Periods::starting(vec![0]).unwrap();
    let refused = phone.ask(GetUsage { since }).await.unwrap_err();
    let ClientError::Refused { code, .. } = refused else {
        panic!("{refused}");
    };
    assert_eq!(code, ErrorCode::UnknownRequest);
}
