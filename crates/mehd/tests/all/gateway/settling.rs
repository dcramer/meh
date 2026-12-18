use super::*;
use meh_link::shared::Setup;
use mehd::worker::NewThread;

#[tokio::test(flavor = "multi_thread")]
async fn once_a_worker_is_settled_nothing_is_left_to_happen() {
    let net = Net::new().await;
    let store = Store::open(&net.dir.join("threads.db")).unwrap();
    let worker = Worker::start_with(store, net.echoes.clone(), 1).unwrap();
    let new = |n: u64, script: Option<&str>| NewThread {
        id: ThreadId::made_at(n),
        title: None,
        project: ProjectId::made_at(1),
        profile: ProfileId::made_at(1),
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        repo: net.repository(),
        root: net.dir.join("trees"),
        from: "main".into(),
        parent: None,
        sender: None,
        content: vec![Block::text("one")],
        device: None,
        notes: Default::default(),
        setup: Setup {
            script: script.map(str::to_owned),
            ..Setup::default()
        },
    };
    let mut threads = vec![worker.create(new(1, Some("sleep 0.3"))).await.unwrap()];
    for n in 2..10 {
        threads.push(worker.create(new(n, None)).await.unwrap());
    }

    worker.settled().await;
    for thread in threads {
        let last = worker.after(thread, 0, 100).unwrap().pop().unwrap();
        let is_over = matches!(last.kind, EventKind::TurnFinished { .. });
        assert!(is_over, "{last:?}");
    }
}
