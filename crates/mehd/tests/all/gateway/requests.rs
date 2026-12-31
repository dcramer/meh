use super::*;
use axum::http::HeaderMap;
use meh_link::{
    api::{
        Endpoint as _, Problem, Scope, SidebarItem, SidebarSection,
        members::Leave,
        sidebar_order::MoveSidebarItem,
        threads::{ChooseModel, PinThread, RenameThread, SuggestTitle, SuggestedTitle},
        usage::{GetThreadUsage, GetUsage, Periods, UsageKept},
    },
    trust_alert::TrustAlert,
};

const KINDS: [DeviceKind; 4] = [
    DeviceKind::App,
    DeviceKind::Script,
    DeviceKind::Phone,
    DeviceKind::Computer,
];

fn may(kind: DeviceKind, scope: Scope) -> bool {
    match (kind, scope.effective()) {
        (_, Scope::Anyone | Scope::Member) => true,
        (DeviceKind::Computer, scope) => scope == Scope::Work,
        (_, Scope::Read | Scope::Operate | Scope::Manage) => true,
        (DeviceKind::App | DeviceKind::Script, Scope::Admin) => true,
        (DeviceKind::App, Scope::Install) => true,
        (_, Scope::Admin | Scope::App | Scope::Install | Scope::Work | Scope::Ticket) => false,
    }
}

const BODIES: [&str; 4] = ["{", "{}", "", r#"{"thread": 1}"#];

#[tokio::test(flavor = "multi_thread")]
async fn each_request_is_refused_without_its_scope_whatever_is_in_it() {
    let net = Net::new().await;
    for kind in KINDS {
        let member = net.join("one", kind).await;
        let device = member.paired().device;
        let is_yours = Asks::Settle(device, TrustAlert::Joined);
        change(&net.itself(), [is_yours]).await;
        for it in gateway_server::requests() {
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
            knows_chats: true,
            since: since.clone(),
            knows_spaces: true,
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
async fn an_app_moves_what_is_pinned_and_a_kind_from_a_later_one_is_refused() {
    let remote = remote().await;
    remote.ready().await;
    let threads = [remote.start("one").await, remote.start("two").await];
    for thread in threads {
        let pinned = true;
        let pins = PinThread { thread, pinned };
        remote.app.ask(pins).await.unwrap();
    }
    let [first, second] = threads.map(SidebarItem::Thread);
    let (item, before) = (first, Some(second));
    let moves = MoveSidebarItem { item, before };
    remote.app.ask(moves).await.unwrap();
    let pinned = async || {
        let index = remote.net.gateway.index();
        index.sidebar_items_in(SidebarSection::Pinned)
    };
    assert_eq!(pinned().await, [first, second]);

    let later = r#"{"item": {"page": {"extension": "coverage"}}, "before": null}"#;
    let (method, path) = (MoveSidebarItem::METHOD, MoveSidebarItem::PATH);
    let asked = remote
        .app
        .carry(method, path, HeaderMap::new(), later.into());
    let answer = asked.await.unwrap().chunk().await.unwrap().unwrap();
    let problem: Problem = serde_json::from_slice(&answer).unwrap();
    assert_eq!(problem.code, Some(ErrorCode::Unreadable));
    let why = "expected `thread` or `space`";
    assert!(problem.error.contains(why), "{}", problem.error);
    assert_eq!(pinned().await, [first, second]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_gateway_hears_what_a_threads_branch_is_called_now() {
    let remote = remote().await;
    remote.ready().await;
    tokio::spawn(remote.local_device.clone().follow());
    let thread = remote.start("one").await;
    let branch = async || {
        let index = remote.net.gateway.index();
        index.threads.get(&thread)?.there.branch.clone()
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

#[tokio::test(flavor = "multi_thread")]
async fn suggest_title_asks_the_threads_agent_with_the_conversation() {
    let remote = remote().await;
    remote.ready().await;
    *remote.net.echoes.name.lock().unwrap() = Some("Fix token refresh race");
    let thread = remote.start("Debug the token refresh race").await;
    let suggested = remote
        .app
        .ask(SuggestTitle {
            thread,
            current: Some("Old name".into()),
        })
        .await
        .unwrap();
    assert_eq!(
        suggested,
        SuggestedTitle {
            title: "Fix token refresh race".into()
        }
    );
    let asked = remote.net.echoes.asked_for_names.lock().unwrap().clone();
    assert!(
        asked
            .iter()
            .any(|text| text.contains("User: Debug the token refresh race")),
        "{asked:?}"
    );
}
