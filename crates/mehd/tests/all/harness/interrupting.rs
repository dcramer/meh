use super::bench::{Bench, processes_of};
use meh_proto::{
    event::{EventKind, StepStatus, TurnEnd},
    id::ThreadId,
    profile::Harness,
    thread::WaitsForYou,
};
use meh_testing::{TestDir, soon_or_say, until};
use mehd::worker::{Update, Worker};
use serde_json::json;
use tokio::sync::broadcast::Receiver;

const THE_MESSAGE: &str = "Is it dry?";
const SECONDS_UNTIL_CLAUDE_CAN_MOVE_IT: u64 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    SendNow,
    SendNowLater,
    Interrupt,
    Stop,
    Nothing,
}

pub async fn runs_a_command(
    bench: &Bench,
    worker: &Worker,
    updates: &mut Receiver<Update>,
    command: &str,
) -> ThreadId {
    let asked = match bench.harness {
        Harness::ClaudeCode => format!("Use Bash {}", json!({"command": command})),
        _ => format!("Use exec_command {}", json!({"cmd": command})),
    };
    let thread = bench.thread(worker, &asked).await;
    let runs = async {
        while !matches!(updates.recv().await.unwrap(), Update::Event { event, .. }
            if matches!(&event.kind, EventKind::Step(step) if step.status == StepStatus::Running))
        {
        }
    };
    soon_or_say(runs, || "it runs nothing".to_owned()).await;
    thread
}

async fn goes_on_with_the_message(harness: Harness, press: Press) {
    let case = format!("{harness:?}, {press:?}");
    let bench = Bench::pretend(harness, false).await;
    let (_agents, worker) = bench.start();
    let mut updates = worker.updates();
    let folder = TestDir::new();
    let has_run_a_while = folder.join("has-run-a-while");
    let command = match press {
        Press::Nothing => "sleep 2".to_owned(),
        Press::SendNowLater => format!(
            "sleep {SECONDS_UNTIL_CLAUDE_CAN_MOVE_IT}; touch '{}'; sleep 60",
            has_run_a_while.display()
        ),
        _ => "sleep 60".to_owned(),
    };
    let thread = runs_a_command(&bench, &worker, &mut updates, &command).await;
    if press == Press::SendNowLater {
        until(async || has_run_a_while.exists(), |it| *it).await;
    }
    bench.say(&worker, thread, THE_MESSAGE).await;
    let before = processes_of(thread);
    match press {
        Press::SendNow | Press::SendNowLater => {
            worker.interrupt(thread, vec![], true).await.unwrap();
        }
        Press::Interrupt => worker.interrupt(thread, vec![], false).await.unwrap(),
        Press::Stop => worker.stop_turn(thread).await.unwrap(),
        Press::Nothing => {}
    }
    let log = || worker.after(thread, 0, 1000).unwrap();
    if press == Press::Stop {
        let is_stopped = async || {
            let log = log();
            let ended = log.iter().any(|event| {
                matches!(
                    event.kind,
                    EventKind::TurnFinished {
                        end: TurnEnd::Interrupted,
                        goes_on: false,
                        ..
                    }
                )
            });
            match ended {
                true => Ok(()),
                false => Err(format!("{case}: {log:#?}")),
            }
        };
        until(is_stopped, Result::is_ok).await.unwrap();
        worker.settled().await;
        assert_eq!(
            worker.summary(thread).unwrap().waits_for_you,
            Some(WaitsForYou::YouStoppedIt),
            "{case}"
        );
        assert!(
            bench.last_conversation_with(THE_MESSAGE).is_none(),
            "{case}"
        );
        worker.delete(thread).await.unwrap();
        return;
    }
    let is_answered = async || {
        let log = log();
        let told = log.iter().position(|event| {
            matches!(&event.kind, EventKind::Delivered { messages, .. } if !messages.is_empty())
        });
        let after = told.map(|at| &log[at..]).unwrap_or_default();
        let ends = |kind: &EventKind| matches!(kind, EventKind::TurnFinished { .. });
        match after.iter().any(|event| ends(&event.kind)) {
            true => Ok(()),
            false => Err(format!("{case}: {log:#?}")),
        }
    };
    until(is_answered, Result::is_ok).await.unwrap();
    let ends: Vec<_> = log()
        .into_iter()
        .filter_map(|event| match event.kind {
            EventKind::TurnFinished { end, goes_on, .. } => Some((end, goes_on)),
            _ => None,
        })
        .collect();
    let moves = harness == Harness::ClaudeCode && press == Press::SendNowLater;
    let expected = match moves || press == Press::Nothing {
        true => vec![(TurnEnd::Finished, false)],
        false => vec![(TurnEnd::Interrupted, true), (TurnEnd::Finished, false)],
    };
    assert_eq!(ends, expected, "{case}: {:#?}", log());
    assert_eq!(
        worker.summary(thread).unwrap().waits_for_you,
        None,
        "{case}"
    );
    let all = bench.last_conversation_with(THE_MESSAGE).unwrap();
    assert_eq!(all.matches(THE_MESSAGE).count(), 1, "{case}: {all}");
    let after = processes_of(thread);
    let agent = before.first();
    assert!(agent.is_some_and(|pid| after.contains(pid)), "{case}");
    if press == Press::Nothing {
        let heard = bench.conversations();
        let done = |it: &&String| {
            ["tool_result", "call_output"]
                .iter()
                .any(|its| it.contains(its))
        };
        let next = heard.iter().find(done).unwrap();
        assert!(
            next.contains(THE_MESSAGE),
            "{case}, a step late: {heard:#?}"
        );
    }
    worker.delete(thread).await.unwrap();
}

pub async fn goes_on_whatever_was_pressed(harness: Harness) {
    tokio::join!(
        goes_on_with_the_message(harness, Press::SendNow),
        goes_on_with_the_message(harness, Press::SendNowLater),
        goes_on_with_the_message(harness, Press::Interrupt),
        goes_on_with_the_message(harness, Press::Stop),
        goes_on_with_the_message(harness, Press::Nothing),
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn claude_code_goes_on_with_a_message_sent_now() {
    goes_on_whatever_was_pressed(Harness::ClaudeCode).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn codex_goes_on_with_a_message_sent_now() {
    goes_on_whatever_was_pressed(Harness::Codex).await;
}
