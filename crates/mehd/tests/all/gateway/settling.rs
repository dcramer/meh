use super::*;
use meh_link::shared::Setup;
use mehd::worker::{Limits, NewThread};

fn new(net: &Net, n: u64, text: &str, script: Option<&str>) -> NewThread {
    NewThread {
        sandbox: None,
        message: None,
        is_chat: false,
        is_folder: false,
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
        content: vec![Block::text(text)],
        device: None,
        notes: Default::default(),
        setup: Setup {
            script: script.map(str::to_owned),
            ..Setup::default()
        },
    }
}

fn is_over(worker: &Worker, thread: ThreadId) {
    let last = worker.after(thread, 0, 100).unwrap().pop().unwrap();
    let is_over = matches!(last.kind, EventKind::TurnFinished { .. });
    assert!(is_over, "{last:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn once_a_worker_is_settled_nothing_is_left_to_happen() {
    let net = Net::new().await;
    let store = Store::open(&net.dir.join("threads.db")).unwrap();
    let one_turn = Limits {
        turns: 1,
        ..Limits::default()
    };
    let worker =
        Worker::start_with(store, net.echoes.clone(), net.echoes.clone(), one_turn).unwrap();
    let mut threads = vec![];
    for n in (1..10).rev() {
        let script = (n == 9).then_some("sleep 0.3");
        let thread = worker.create(new(&net, n, "one", script)).await;
        threads.push(thread.unwrap());
    }
    settled(&worker).await;
    for thread in threads {
        is_over(&worker, thread);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_that_is_over_already_isnt_rest() {
    let net = Net::new().await;
    let store = Store::open(&net.dir.join("threads.db")).unwrap();
    let worker = Worker::start(store, net.echoes.clone(), net.echoes.clone()).unwrap();
    for n in 1..5 {
        let thread = worker.create(new(&net, n, USED_UP, None)).await.unwrap();
        settled(&worker).await;
        is_over(&worker, thread);
    }
}
