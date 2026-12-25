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

pub fn files_of(account: &Path, session: &str) -> Vec<String> {
    let entries = std::fs::read_dir(account).into_iter().flatten().flatten();
    let within = entries.flat_map(|entry| {
        let (path, name) = (entry.path(), entry.file_name());
        let its = name.to_string_lossy().contains(session);
        match its {
            true => vec![path.display().to_string()],
            false if path.is_symlink() => vec![],
            false => files_of(&path, session),
        }
    });
    within.collect()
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
    if harness == Harness::Codex {
        let gone = agents.forget(bench.profile, std::slice::from_ref(&first));
        assert_eq!(gone.await.unwrap(), [""; 0], "it's still open");
    }
    bench.stops(thread).await;
    let forgets = std::slice::from_ref(&first);
    for _ in 0..2 {
        let gone = agents.forget(bench.profile, forgets).await.unwrap();
        assert_eq!(gone, forgets, "{harness:?}");
    }
    assert_eq!(files_of(&bench.account, &first), [""; 0]);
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
    let left = || worker.look_up(|reads| reads.sessions_left()).unwrap();
    let all: Vec<_> = left().into_iter().map(|(_, left)| left).collect();
    assert_eq!(all.len(), 2, "{all:?}");
    let gone = worker.forget_sessions(bench.profile, &all).await.unwrap();
    assert_eq!(gone, all);
    assert_eq!(left(), []);
    assert_eq!(files_of(&bench.account, &second), [""; 0]);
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
