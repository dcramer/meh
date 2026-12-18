use crate::{
    network::without_the_internet,
    offline::{Offline, ends, processes_of},
};
use meh_proto::{event::TurnEnd, profile::Harness};
use std::{process::Command, time::Duration};

async fn goes_on_after_its_idle_agent_exits(harness: Harness) {
    let offline = Offline::new(harness, false).await;
    let (_agents, worker) = offline.start();
    let mut updates = worker.updates();
    let thread = offline.thread(&worker, "What colour is the shed?").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let session = worker.local(thread).unwrap().session.unwrap();
    for said in ["Is it dry?", "Is it dry now?"] {
        let running = processes_of(thread);
        assert!(!running.is_empty(), "{harness:?}");
        for process in running {
            let kill = Command::new("kill").args(["-KILL", &process.pid]).status();
            assert!(kill.unwrap().success(), "{}", process.command);
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        offline.say(&worker, thread, said).await;
        assert_eq!(ends(&mut updates).await, TurnEnd::Finished, "{harness:?}");
        let heard = offline.last_heard(said);
        for once in ["What colour is the shed?", said] {
            assert_eq!(heard.matches(once).count(), 1, "{once}: {heard}");
        }
        let now = worker.local(thread).unwrap().session;
        assert_eq!(now.as_ref(), Some(&session), "{harness:?}");
    }
    worker.delete(thread).await.unwrap();
}

#[test]
#[ignore = "needs `npm ci` in agents/"]
fn claude_goes_on_after_it_exits_while_idle() {
    without_the_internet(goes_on_after_its_idle_agent_exits(Harness::ClaudeCode));
}

#[test]
#[ignore = "needs `npm ci` in agents/"]
fn codex_goes_on_after_it_exits_while_idle() {
    without_the_internet(goes_on_after_its_idle_agent_exits(Harness::Codex));
}
