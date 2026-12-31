#[cfg(target_os = "linux")]
mod what_is_left;

use super::{
    bench::{Bench, ends, ends_with, processes_of},
    network::without_the_internet,
};
use meh_proto::{event::TurnEnd, profile::Harness, thread::Mark};
use mehd::worker::Limits;
use serde_json::json;
use std::{process::Command, time::Duration};

pub async fn goes_on_after_its_idle_agent_exits(harness: Harness) {
    let bench = Bench::pretend(harness, false).await;
    let (_agents, worker) = bench.start();
    let mut updates = worker.updates();
    let thread = bench.thread(&worker, "What colour is the shed?").await;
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
        bench.say(&worker, thread, said).await;
        assert_eq!(ends(&mut updates).await, TurnEnd::Finished, "{harness:?}");
        let heard = bench.last_heard(said);
        for once in ["What colour is the shed?", said] {
            assert_eq!(heard.matches(once).count(), 1, "{once}: {heard}");
        }
        let now = worker.local(thread).unwrap().session;
        assert_eq!(now.as_ref(), Some(&session), "{harness:?}");
    }
    worker.delete(thread).await.unwrap();
}

async fn moves_to_a_new_version_between_turns() {
    let bench = Bench::pretend(Harness::Antigravity, false).await;
    let (_agents, worker) = bench.start();
    let mut updates = worker.updates();
    let thread = bench.thread(&worker, "What colour is the shed?").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let session = worker.local(thread).unwrap().session;
    let before = processes_of(thread);
    assert_eq!(before.len(), 1);
    bench.say(&worker, thread, "Is it dry?").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    assert_eq!(processes_of(thread), before, "nothing's newer");

    bench.site.write("agents/antigravity/version", "1.6.1");
    bench.say(&worker, thread, "Is it dry now?").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let after = processes_of(thread);
    assert_eq!(after.len(), 1);
    assert_ne!(after, before, "the old one still runs");
    assert_eq!(worker.local(thread).unwrap().session, session);
    let heard = bench.last_heard("Is it dry now?");
    for once in ["What colour is the shed?", "Is it dry?", "Is it dry now?"] {
        assert_eq!(heard.matches(once).count(), 1, "{once}: {heard}");
    }

    let server = "exec node -e 'setTimeout(() => {}, 60_000)'";
    let serves = json!({"CommandLine": server, "runs_on": true});
    let serves = format!("Use run_command {serves}");
    bench.say(&worker, thread, &serves).await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let serving = processes_of(thread);
    assert_eq!(serving.len(), 2);
    bench.site.write("agents/antigravity/version", "1.6.2");
    bench.say(&worker, thread, "Is it up?").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    assert_eq!(processes_of(thread), serving, "the server went with it");
    let server = serving.iter().find(|pid| !after.contains(pid)).unwrap();
    assert!(Command::new("kill").arg(server).status().unwrap().success());
    meh_testing::until(async || processes_of(thread), |left| *left == after).await;
    bench.say(&worker, thread, "Is it down?").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let newest = processes_of(thread);
    assert!(
        newest.len() == 1 && newest != after,
        "the old one still runs"
    );
    worker.delete(thread).await.unwrap();
    assert!(processes_of(thread).is_empty());
}

const SOON: Duration = Duration::from_secs(1);

pub async fn keeps_what_was_said_since_it_was_cleared() {
    let bench = Bench::pretend(Harness::ClaudeCode, false).await;
    let limits = Limits {
        idle_close_after: SOON,
        ..Limits::default()
    };
    let (_agents, worker) = bench.start_with(limits);
    let mut updates = worker.updates();
    let thread = bench.thread(&worker, "The shed is red").await;
    ends(&mut updates).await;
    let first = worker.local(thread).unwrap().session;
    let mut used = vec![];
    for said in ["/clear", "The shed is blue", "What colour is it?"] {
        bench.say(&worker, thread, said).await;
        used.push(ends_with(&mut updates).await.1.output);
    }
    assert!(used[1] > 0 && used[2] > 0, "{used:?}");
    meh_testing::until(async || processes_of(thread), Vec::is_empty).await;
    bench.say(&worker, thread, "And now?").await;
    let (_, usage) = ends_with(&mut updates).await;
    assert_eq!(usage.output, used[2]);
    let heard = bench.last_heard("And now?");
    assert!(heard.contains("The shed is blue"), "{heard}");
    assert!(!heard.contains("The shed is red"), "{heard}");
    assert_ne!(worker.local(thread).unwrap().session, first);
    worker.delete(thread).await.unwrap();
}

pub async fn says_what_it_goes_on_with() {
    let bench = Bench::pretend(Harness::ClaudeCode, false).await;
    let (_agents, worker) = bench.start();
    let mut updates = worker.updates();
    let soon = json!({"delaySeconds": 600, "reason": "They take a while", "noop": false,
        "prompt": "Look at the checks again"});
    let first = format!("Use ScheduleWakeup {soon}");
    let thread = bench.thread(&worker, &first).await;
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
    bench
        .say(&worker, thread, &format!("Use CronCreate {daily}"))
        .await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let known = worker.summary(thread).unwrap().wake_ups;
    let texts: Vec<_> = known.iter().map(|wake_up| &*wake_up.text).collect();
    assert_eq!(texts, ["Look at the checks again", "Look at the day"]);

    bench
        .say(&worker, thread, r#"Use ScheduleWakeup {"stop": true}"#)
        .await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    assert_eq!(worker.summary(thread).unwrap().wake_ups.len(), 1);
    worker.delete(thread).await.unwrap();
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn claude_says_what_it_goes_on_with_by_itself() {
    without_the_internet(says_what_it_goes_on_with());
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn claude_goes_on_after_it_exits_while_idle() {
    without_the_internet(goes_on_after_its_idle_agent_exits(Harness::ClaudeCode));
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn codex_goes_on_after_it_exits_while_idle() {
    without_the_internet(goes_on_after_its_idle_agent_exits(Harness::Codex));
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn claude_keeps_what_was_said_since_it_was_cleared() {
    without_the_internet(keeps_what_was_said_since_it_was_cleared());
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn antigravity_goes_on_after_it_exits_while_idle() {
    without_the_internet(goes_on_after_its_idle_agent_exits(Harness::Antigravity));
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn antigravity_moves_to_a_new_version_between_turns() {
    without_the_internet(moves_to_a_new_version_between_turns());
}
