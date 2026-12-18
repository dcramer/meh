use crate::{
    network::without_the_internet,
    offline::{Offline, ends},
};
use meh_proto::{
    event::{EventKind, TurnEnd},
    profile::Harness,
};
use mehd::adapter::Launcher;
use std::{os::unix::fs::PermissionsExt, path::Path};

fn allow(folder: &Path, mode: u32) {
    std::fs::set_permissions(folder, PermissionsExt::from_mode(mode)).unwrap();
}

async fn goes_on_without_its_session(harness: Harness, as_it_is: bool) {
    let offline = Offline::new(harness, as_it_is).await;
    let (agents, worker) = offline.start();
    let mut updates = worker.updates();
    let thread = offline.thread(&worker, "What colour is the shed?").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let first = worker.local(thread).unwrap().session.unwrap();
    worker.stop().await;
    drop((worker, updates, agents));

    let records = offline.account.join(match harness {
        Harness::ClaudeCode => "projects",
        _ => "sessions",
    });
    let (agents, worker) = offline.start();
    let mut updates = worker.updates();
    allow(&records, 0o0);
    offline.say(&worker, thread, "Is it dry?").await;
    let unreadable = ends(&mut updates).await;
    allow(&records, 0o700);
    let TurnEnd::Failed { error } = unreadable else {
        panic!("{harness:?}: {unreadable:?}");
    };
    assert!(error.contains("it may still be there"), "{error}");
    offline.say(&worker, thread, "Is it dry now?").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished, "{harness:?}");
    let session = worker.local(thread).unwrap().session;
    assert_eq!(session.as_ref(), Some(&first));
    let last = offline.last_heard("Is it dry now?");
    for once in ["What colour is the shed?", "Is it dry?", "Is it dry now?"] {
        assert_eq!(last.matches(once).count(), 1, "{once}: {last}");
    }
    worker.stop().await;
    drop((worker, updates));
    agents.forget(offline.profile, &first);
    drop(agents);

    let (_agents, worker) = offline.start();
    let mut updates = worker.updates();
    for said in ["Paint the door too.", "And the fence."] {
        offline.say(&worker, thread, said).await;
        assert_eq!(ends(&mut updates).await, TurnEnd::Finished, "{harness:?}");
        let heard = offline.last_heard(said);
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
#[ignore = "needs `npm ci` in agents/"]
fn claude_goes_on_when_its_session_is_gone() {
    without_the_internet(async {
        for as_it_is in [false, true] {
            goes_on_without_its_session(Harness::ClaudeCode, as_it_is).await;
        }
    });
}

#[test]
#[ignore = "needs `npm ci` in agents/"]
fn codex_goes_on_when_its_session_is_gone() {
    without_the_internet(goes_on_without_its_session(Harness::Codex, false));
}
