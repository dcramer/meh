use super::{
    bench::{Bench, ends},
    network::without_the_internet,
};
use meh_proto::{
    event::{EventKind, TurnEnd},
    profile::Harness,
};
use mehd::adapter::Catalog;
use std::{os::unix::fs::PermissionsExt, path::Path};

fn allow(folder: &Path, mode: u32) {
    std::fs::set_permissions(folder, PermissionsExt::from_mode(mode)).unwrap();
}

async fn goes_on_without_its_session(harness: Harness, as_it_is: bool) {
    let bench = Bench::pretend(harness, as_it_is).await;
    let (agents, worker) = bench.start();
    let mut updates = worker.updates();
    let thread = bench.thread(&worker, "What colour is the shed?").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let first = worker.local(thread).unwrap().session.unwrap();
    worker.stop().await;
    drop((worker, updates, agents));

    let records = bench.account.join(match harness {
        Harness::ClaudeCode => "projects",
        Harness::Codex => "sessions",
        Harness::Antigravity => "antigravity-cli/conversations",
        Harness::Added(_) => panic!("the kit in adapted.rs tests it"),
    });
    let (agents, worker) = bench.start();
    let mut updates = worker.updates();
    allow(&records, 0o0);
    bench.say(&worker, thread, "Is it dry?").await;
    let unreadable = ends(&mut updates).await;
    allow(&records, 0o700);
    let TurnEnd::Failed { error } = unreadable else {
        panic!("{harness:?}: {unreadable:?}");
    };
    assert!(error.contains("it may still be there"), "{error}");
    bench.say(&worker, thread, "Is it dry now?").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished, "{harness:?}");
    let session = worker.local(thread).unwrap().session;
    assert_eq!(session.as_ref(), Some(&first));
    let last = bench.last_heard("Is it dry now?");
    for once in ["What colour is the shed?", "Is it dry?", "Is it dry now?"] {
        assert_eq!(last.matches(once).count(), 1, "{once}: {last}");
    }
    worker.stop().await;
    drop((worker, updates));
    agents.forget(bench.profile, &first).await.unwrap();
    drop(agents);

    let (_agents, worker) = bench.start();
    let mut updates = worker.updates();
    for said in ["Paint the door too.", "And the fence."] {
        bench.say(&worker, thread, said).await;
        assert_eq!(ends(&mut updates).await, TurnEnd::Finished, "{harness:?}");
        let heard = bench.last_heard(said);
        for once in ["What colour is the shed?", "Paint the door too.", said] {
            assert_eq!(heard.matches(once).count(), 1, "{once}: {heard}");
        }
        assert!(heard.contains("You: Done."), "{heard}");
    }
    let second = worker.local(thread).unwrap().session.unwrap();
    assert_ne!(first, second);
    let log = worker.after(thread, 0, 100).unwrap();
    let told = log.iter().filter(
        |event| matches!(&event.kind, EventKind::Note { text, .. } if text.contains("is gone")),
    );
    assert_eq!(told.count(), 1);
    worker.delete(thread).await.unwrap();
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn claude_goes_on_when_its_session_is_gone() {
    without_the_internet(async {
        for as_it_is in [false, true] {
            goes_on_without_its_session(Harness::ClaudeCode, as_it_is).await;
        }
    });
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn codex_goes_on_when_its_session_is_gone() {
    without_the_internet(goes_on_without_its_session(Harness::Codex, false));
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn antigravity_goes_on_when_its_session_is_gone() {
    without_the_internet(goes_on_without_its_session(Harness::Antigravity, false));
}
