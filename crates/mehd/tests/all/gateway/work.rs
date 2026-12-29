use super::*;
use meh_link::api::{
    Commits,
    files::GetEnclosed,
    gateway_rpc,
    threads::SearchThreads,
    updates::{UpdateDevices, UpdateItself},
    worker_rpc,
};
use meh_proto::id::{ParcelId, SecretRequestId};

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_only_runs_threads_and_sees_its_own() {
    let remote = remote().await;
    drop(remote.ready().await);
    let thread = remote.start("one").await;
    let (worker, other) = (
        &remote.client,
        &remote.net.join("gpu-02", DeviceKind::Computer).await,
    );
    let own: Index = worker.ask(GetIndex::OURS).await.unwrap();
    assert!(own.threads.contains_key(&thread));
    assert_eq!(own.workers.keys().collect::<Vec<_>>(), [&remote.worker]);
    let own: Index = other.ask(GetIndex::OURS).await.unwrap();
    assert!(own.threads.is_empty() && own.workers.is_empty());
    let all: Index = remote.app.ask(GetIndex::OURS).await.unwrap();
    assert!(all.threads.contains_key(&thread));

    let update = async |id| {
        let devices = vec![id];
        let asked = UpdateDevices { devices };
        other.ask(asked).await
    };
    other.ask(UpdateItself {}).await.unwrap();
    for device in [other.paired().device, remote.worker] {
        let why = refusal(update(device).await);
        assert!(why.contains("only a client"), "{why}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_only_reaches_the_projects_its_device_is_for() {
    let remote = remote().await;
    drop(remote.ready().await);
    let (one, two) = (remote.start("one").await, remote.start("two").await);
    for thread in [one, two] {
        remote.idle_after(thread, 0).await;
    }
    let (local_device, project) = (&remote.local_device, remote.project);
    let threads = async || {
        local_device
            .ask(worker_rpc::Threads {
                project,
                only: None,
                in_its_group: false,
                with_families: false,
            })
            .await
    };
    let search = async |project| {
        let search = SearchThreads {
            words: "one".into(),
            project,
            file: None,
        };
        local_device.ask(worker_rpc::Search { search }).await
    };
    let send = async |thread, from: Option<ThreadId>| {
        let from = from.map(|thread| Sender {
            thread,
            title: "one".into(),
        });
        let command = ThreadCommand::Send {
            seen: None,
            saw: Default::default(),
            id: None,
            content: vec![Block::text("hello")],
            from,
        };
        local_device
            .ask(worker_rpc::Thread {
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
            may_wait: false,
            habitat: None,
            prompt_source: None,
        };
        let start = Box::new(start);
        let from = Commits {
            branch: "meh/one".into(),
            commit: String::new(),
            bundle: Bytes(vec![]),
        };
        local_device
            .ask(worker_rpc::Start {
                start,
                from: Some(from),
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
    let gives = ThreadCommand::GiveSecret {
        request: SecretRequestId::made_at(1),
        value: None,
    };
    for command in [ThreadCommand::Delete, gives] {
        let told = worker_rpc::Thread {
            thread: two,
            command,
            parcel: None,
        };
        let why = local_device.ask(told).await.unwrap_err().words;
        assert!(why.contains("can't do that to another thread"), "{why}");
    }
    let why = search(None).await.unwrap_err().words;
    assert!(why.contains("isn't for that project"), "{why}");

    let groups = [
        Asks::Set(Change::Group {
            of: Grouped::Project(project),
            group: Some("acme".into()),
        }),
        Asks::Set(Change::Group {
            of: Grouped::Device(remote.worker),
            group: Some("home".into()),
        }),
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
    assert_eq!(gone.kind, RpcErrorKind::NoThread, "{gone}");
    let commits = gateway_rpc::Commits { thread: two };
    let gone = local_device.ask(commits).await.unwrap_err();
    assert_eq!(gone.kind, RpcErrorKind::NoThread, "{gone}");
    let attachment = GetEnclosed {
        thread: two,
        parcel: ParcelId::made_at(1),
        file: 0,
        from: 0,
        mark: String::new(),
    };
    let Err(gone) = local_device
        .gateway_client()
        .unwrap()
        .download_attachment(attachment)
        .await
    else {
        panic!("it may not get the files of another project");
    };
    assert!(
        !gone.retryable && gone.message.contains("no such thread"),
        "{}",
        gone.message
    );

    change(&remote.app, [Asks::RemoveProject(project)]).await;
    let why = threads().await.unwrap_err().words;
    assert!(why.contains("isn't for that project"), "{why}");
    let commits = gateway_rpc::Commits { thread: two };
    let gone = local_device.ask(commits).await.unwrap_err();
    assert_eq!(gone.kind, RpcErrorKind::NoThread, "{gone}");
}
