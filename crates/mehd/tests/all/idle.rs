use crate::{
    network::without_the_internet,
    offline::{Offline, ends, processes_of},
};
use meh_proto::{event::TurnEnd, profile::Harness, thread::Mark};
use serde_json::json;
use std::{process::Command, time::Duration};

async fn goes_on_after_its_idle_agent_exits(harness: Harness) {
    let offline = Offline::new(harness, false).await;
    let (_agents, worker) = offline.start();
    let mut updates = worker.updates();
    let thread = offline.thread(&worker, "What colour is the shed?").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let session = worker.local(thread).unwrap().session.unwrap();
    for (said, waits_ms) in [("Is it dry?", 1000), ("Is it dry now?", 0), ("Still?", 5)] {
        let running = processes_of(thread);
        let kills = running.iter().map(|pid| {
            let kill = Command::new("kill").args(["-KILL", pid]).output();
            kill.unwrap().status.success()
        });
        assert!(kills.filter(|killed| *killed).count() > 0, "{harness:?}");
        tokio::time::sleep(Duration::from_millis(waits_ms)).await;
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

async fn says_what_it_goes_on_with() {
    let offline = Offline::new(Harness::ClaudeCode, false).await;
    let (_agents, worker) = offline.start();
    let mut updates = worker.updates();
    let soon = json!({"delaySeconds": 600, "reason": "They take a while", "noop": false,
        "prompt": "Look at the checks again"});
    let first = format!("Use ScheduleWakeup {soon}");
    let thread = offline.thread(&worker, &first).await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let known = worker.summary(thread).unwrap();
    assert_eq!(known.mark(), Mark::Waiting);
    let [soon] = &known.wake_ups[..] else {
        panic!("{:?}", known.wake_ups);
    };
    assert_eq!(soon.text, "Look at the checks again");
    let minutes = (soon.at_ms.unwrap() - known.last_active_ms) / 60_000;
    assert!((8..=12).contains(&minutes), "{minutes}");

    let daily = json!({"cron": "0 9 * * *", "prompt": "Look at the day", "recurring": true,
        "durable": true});
    offline
        .say(&worker, thread, &format!("Use CronCreate {daily}"))
        .await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let known = worker.summary(thread).unwrap().wake_ups;
    let texts: Vec<_> = known.iter().map(|wake_up| &*wake_up.text).collect();
    assert_eq!(texts, ["Look at the checks again", "Look at the day"]);

    offline
        .say(&worker, thread, r#"Use ScheduleWakeup {"stop": true}"#)
        .await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    assert_eq!(worker.summary(thread).unwrap().wake_ups.len(), 1);
    worker.delete(thread).await.unwrap();
}

#[test]
#[ignore = "needs `npm ci` in agents/"]
fn claude_says_what_it_goes_on_with_by_itself() {
    without_the_internet(says_what_it_goes_on_with());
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
