use super::*;
use meh_link::{
    api::{
        Commits, ask, order,
        updates::{UpdateDevices, UpdateItself},
    },
    search::Search,
};
use meh_proto::id::ParcelId;

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_only_runs_threads_and_sees_its_own() {
    let remote = remote().await;
    drop(remote.ready().await);
    let thread = remote.start("one").await;
    let (worker, other) = (
        &remote.client,
        &remote.net.join("gpu-02", DeviceKind::Computer).await,
    );
    let its = format!("/v1/threads/{thread}");
    for path in [
        "/v1/news".to_owned(),
        "/v1/audit".to_owned(),
        "/v1/search?words=one".to_owned(),
        "/v1/notifications".to_owned(),
        "/v1/repositories".to_owned(),
        "/v1/pulls/acme/api/1".to_owned(),
        format!("{its}/log"),
        format!("{its}/events"),
        format!("{its}/turns"),
    ] {
        let why = refusal(worker.get(&path).await);
        assert!(why.contains("only a client"), "{path}: {why}");
    }
    for path in [
        "/v1/codes".to_owned(),
        "/v1/threads".to_owned(),
        its,
        format!("/v1/workers/{}", remote.worker),
        "/v1/builds".to_owned(),
        "/v1/projects".to_owned(),
        "/v1/profiles".to_owned(),
        "/v1/gateway".to_owned(),
        "/v1/github/leave".to_owned(),
    ] {
        let why = refusal(worker.post(&path, &json!({})).await);
        assert!(why.contains("only a client"), "{path}: {why}");
    }

    let own: Index = worker.ask(GetIndex {}).await.unwrap();
    assert!(own.threads.contains_key(&thread));
    assert_eq!(own.workers.keys().collect::<Vec<_>>(), [&remote.worker]);
    let own: Index = other.ask(GetIndex {}).await.unwrap();
    assert!(own.threads.is_empty() && own.workers.is_empty());
    let all: Index = remote.app.ask(GetIndex {}).await.unwrap();
    assert!(all.threads.contains_key(&thread));

    let update = async |id| {
        let devices = vec![id];
        let asked = UpdateDevices { devices };
        other.post::<Value>("/v1/updates", &asked).await
    };
    other.ask(UpdateItself {}).await.unwrap();
    update(other.paired().device).await.unwrap();
    let why = refusal(update(remote.worker).await);
    assert!(why.contains("only a client"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_only_reaches_the_projects_its_device_is_for() {
    let remote = remote().await;
    drop(remote.ready().await);
    let (one, two) = (remote.start("one").await, remote.start("two").await);
    for thread in [one, two] {
        remote.idle_after(thread, 0).await;
    }
    let (desk, project) = (&remote.desk, remote.project);
    let threads = async || desk.ask(ask::Threads { project }).await;
    let search = async |project| {
        let search = Search {
            words: "one".into(),
            project,
            file: None,
        };
        desk.ask(ask::Search { search }).await
    };
    let send = async |thread, from: Option<ThreadId>| {
        let from = from.map(|thread| Sender {
            thread,
            title: "one".into(),
        });
        let command = ThreadCommand::Send {
            seen: None,
            id: None,
            content: vec![Block::text("hello")],
            from,
        };
        desk.ask(ask::Thread {
            thread,
            command,
            parcel: None,
        })
        .await
    };
    let start = async |parent| {
        let start = StartThread {
            id: ThreadId::made_at(1),
            on: Where::Anywhere,
            project,
            profile: remote.profile,
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            content: vec![Block::text("below")],
            parent,
            sender: None,
            title: None,
            notes: Default::default(),
            message: None,
        };
        let start = Box::new(start);
        let from = Commits {
            branch: "meh/one".into(),
            commit: String::new(),
            bundle: Bytes(vec![]),
        };
        desk.ask(ask::Start {
            start,
            from,
            parcel: None,
        })
        .await
    };

    assert_eq!(threads().await.unwrap().len(), 2);
    search(Some(project)).await.unwrap();
    send(two, Some(one)).await.unwrap();
    let nobodys = ThreadId::made_at(1);
    for refused in [
        send(two, None).await.unwrap_err(),
        send(two, Some(nobodys)).await.unwrap_err(),
        start(None).await.unwrap_err(),
        start(Some(nobodys)).await.unwrap_err(),
    ] {
        let why = refused.words;
        assert!(why.contains("only speak for its own"), "{why}");
    }
    let delete = ask::Thread {
        thread: two,
        command: ThreadCommand::Delete,
        parcel: None,
    };
    let why = desk.ask(delete).await.unwrap_err().words;
    assert!(why.contains("only message or interrupt"), "{why}");
    let why = search(None).await.unwrap_err().words;
    assert!(why.contains("isn't for that project"), "{why}");

    let groups = [
        Op::ProjectGroup {
            id: project,
            group: Some("acme".into()),
        },
        Op::DeviceGroup {
            id: remote.worker,
            group: Some("home".into()),
        },
    ];
    change(&remote.app, groups).await;
    for why in [
        threads().await.unwrap_err().words,
        search(Some(project)).await.unwrap_err().words,
        start(Some(one)).await.unwrap_err().words,
    ] {
        assert!(why.contains("isn't for that project"), "{why}");
    }
    let gone = send(two, Some(one)).await.unwrap_err();
    assert_eq!(gone.kind, FailureKind::NoThread, "{gone}");
    let commits = order::Commits { thread: two };
    let gone = desk.ask(commits).await.unwrap_err();
    assert_eq!(gone.kind, FailureKind::NoThread, "{gone}");
    let part = order::ParcelPart {
        thread: two,
        parcel: ParcelId::made_at(1),
        file: 0,
        at: 0,
    };
    let gone = desk.ask(part).await.unwrap_err();
    assert_eq!(gone.kind, FailureKind::NoThread, "{gone}");

    change(&remote.app, [Op::ProjectGone { id: project }]).await;
    let why = threads().await.unwrap_err().words;
    assert!(why.contains("isn't for that project"), "{why}");
    let commits = order::Commits { thread: two };
    let gone = desk.ask(commits).await.unwrap_err();
    assert_eq!(gone.kind, FailureKind::NoThread, "{gone}");
}
