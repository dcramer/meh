use super::*;
use axum::http::HeaderMap;
use meh_link::{
    api::{
        Endpoint as _, Problem, Scope,
        members::Leave,
        threads::{ChooseModel, PinThread, RenameThread},
        usage::{GetThreadUsage, GetUsage, Periods, UsageKept},
    },
    concern::Concern,
};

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
        let is_yours = Asks::Settle(device, Concern::Joined);
        change(&net.itself(), [is_yours]).await;
        for it in http::requests() {
            let segments = it.path.split('/').map(|part| match part.starts_with('{') {
                true => "Odd",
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

#[tokio::test(flavor = "multi_thread")]
async fn what_an_app_changes_about_a_thread_and_its_usage_come_back() {
    let remote = remote().await;
    remote.ready().await;
    let (app, title) = (&remote.app, "now");
    let thread = remote.start("one").await;
    let choice = ModelChoice {
        model: title.into(),
        effort: None,
    };
    let (title, pinned) = (title.to_owned(), true);
    let (named, chosen) = (title.clone(), choice.clone());
    app.ask(RenameThread {
        thread,
        title,
        was: None,
    })
    .await
    .unwrap();
    app.ask(ChooseModel {
        thread,
        choice,
        was: None,
    })
    .await
    .unwrap();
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
async fn the_gateway_hears_what_a_threads_branch_is_called_now() {
    let remote = remote().await;
    remote.ready().await;
    tokio::spawn(remote.desk.clone().follow());
    let thread = remote.start("one").await;
    let branch = async || {
        let index = remote.net.gateway.index();
        let branches = &index.workers[&remote.worker].threads.branches;
        branches.get(&thread).cloned()
    };
    let is = |name: &'static str| {
        move |it: &Option<String>| it.as_ref().is_some_and(|it| it.ends_with(name))
    };
    meh_testing::until(branch, is("-one")).await;
    let title = "Fix the race".to_owned();
    remote
        .app
        .ask(RenameThread {
            thread,
            title,
            was: None,
        })
        .await
        .unwrap();
    meh_testing::until(branch, is("-fix-the-race")).await;
}
