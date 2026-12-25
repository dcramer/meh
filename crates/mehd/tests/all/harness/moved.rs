use super::{
    bench::{Bench, ends},
    gone::files_of,
    network::without_the_internet,
    site::with_a_home,
};
use meh_proto::{event::TurnEnd, profile::Harness};
use mehd::harness::Described;
use std::path::Path;

const CLAUDES_OWN_STATISTICS: &str = "/telemetry/";

fn records(folder: &Path, session: &str) -> Vec<String> {
    let mut its = files_of(folder, session);
    its.retain(|path| !path.contains(CLAUDES_OWN_STATISTICS));
    its
}

async fn goes_on_in_mehs_own_folder(harness: Harness) {
    let mut bench = Bench::pretend(harness, false).await;
    let ours = bench.sign_in.home.take();
    let theirs = {
        let its = Described::default().accounts(harness);
        bench.sign_in.folder(&*its)
    };
    std::fs::create_dir_all(&theirs).unwrap();
    std::fs::copy(
        bench.account.join("config.toml"),
        theirs.join("config.toml"),
    )
    .unwrap();

    let (agents, worker) = bench.start();
    let mut updates = worker.updates();
    let thread = bench.thread(&worker, "What colour is the shed?").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let first = worker.local(thread).unwrap().session.unwrap();
    worker.stop().await;
    drop((worker, updates, agents));
    assert!(!records(&theirs, &first).is_empty(), "{harness:?}");

    bench.sign_in.home = ours;
    let (_agents, worker) = bench.start();
    let mut updates = worker.updates();
    bench.say(&worker, thread, "Is it dry?").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished, "{harness:?}");
    let session = worker.local(thread).unwrap().session;
    assert_eq!(session.as_ref(), Some(&first), "{harness:?}");
    let heard = bench.last_heard("Is it dry?");
    for once in ["What colour is the shed?", "Is it dry?"] {
        assert_eq!(heard.matches(once).count(), 1, "{once}: {heard}");
    }
    assert_eq!(records(&theirs, &first), [""; 0], "{harness:?}");
    assert!(!records(&bench.account, &first).is_empty(), "{harness:?}");
    worker.delete(thread).await.unwrap();
    let left = worker.look_up(|reads| reads.sessions_left()).unwrap();
    let left: Vec<_> = left.into_iter().map(|(_, left)| left).collect();
    let gone = worker.forget_sessions(bench.profile, &left).await.unwrap();
    assert_eq!((gone.len(), &gone), (1, &left), "{harness:?}");
    worker.stop().await;
    assert_eq!(records(&bench.account, &first), [""; 0], "{harness:?}");
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn a_thread_from_your_own_folder_goes_on_in_mehs() {
    with_a_home(|_| {
        without_the_internet(async {
            for harness in Harness::IN_MEH {
                goes_on_in_mehs_own_folder(harness).await;
            }
        });
    });
}
