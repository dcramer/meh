use super::*;
use axum::{
    extract::Request,
    http::{HeaderMap, StatusCode},
    middleware::{Next, from_fn},
    response::{IntoResponse, Response},
};
use meh_link::{
    api::{
        Problem, Scope,
        threads::{ChooseModel, PinThread, RenameThread},
        usage::{GetThreadUsage, GetUsage, Periods, UsageKept},
    },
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
        (_, Scope::Read | Scope::Operate) => true,
        (DeviceKind::App | DeviceKind::Script, Scope::Admin) => true,
        (DeviceKind::App, Scope::App) => true,
        (_, Scope::Admin | Scope::App | Scope::Work | Scope::Ticket) => false,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_request_is_refused_without_its_scope_whatever_is_in_it() {
    let net = Net::new().await;
    for kind in KINDS {
        let member = net.join("one", kind).await;
        for it in http::requests() {
            let segments = it.path.split('/').map(|part| match part.starts_with('{') {
                true => "odd",
                false => part,
            });
            let path = segments.collect::<Vec<_>>().join("/");
            let asked = member.carry(it.method, &path, HeaderMap::new(), "{".into());
            let answer = asked.await.unwrap();
            let status = answer.status();
            let problem = serde_json::from_slice::<Problem>(&answer.bytes().await.unwrap());
            let refused = problem.is_ok_and(|it| it.code == Some(ErrorCode::Refused));
            assert_eq!(
                refused,
                !may(kind, it.scope),
                "{} {kind:?} {status}",
                it.name
            );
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

async fn as_if_older(net: &Net, app: &Client) -> Client {
    let tls = net.gateway.certificate().server_config().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let older = encrypt(listener, TlsAcceptor::from(Arc::new(tls)), None).unwrap();
    let mut paired = app.paired().clone();
    paired.addresses = vec![older.address.to_string()];
    let router = http::router(net.gateway.clone()).layer(from_fn(doesnt_know_v2));
    let router = router.into_make_service_with_connect_info::<Guest>();
    tokio::spawn(async move { axum::serve(older, router).await });
    Client::new(paired, app.key().clone()).unwrap()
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
