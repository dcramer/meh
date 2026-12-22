use super::{
    bench::{Bench, ends},
    host::COMMAND,
    mind::{Does, Mind, Step},
    network::{is_for_a_name, without_the_internet},
    site::with_a_home,
};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, Response, StepKind, TurnEnd, Usage},
    id::ThreadId,
    profile::Harness,
};
use mehd::{
    adapter::Catalog,
    worker::{Limits, Worker},
};
use serde_json::json;
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

const FIX: &str = "In calc.py the function `add` returns a - b, but it should return a + b. \
    Do exactly these things, one at a time:\n\
    1. Change that one line and nothing else. Don't commit it or test it.\n\
    2. Run this shell command: echo \"port is $PORT\"\n\
    3. Call the meh `user_notify` tool with the message: from a tool\n\
    Remember the code word heron for later. Then reply with only the output of the command.";
const REMEMBER: &str = "What was the code word? Reply with just the word.";
const PRINTS_THE_PORT: &str = "echo \"port is $PORT\"";

fn only_worktree(trees: &Path) -> PathBuf {
    let mut all = std::fs::read_dir(trees).unwrap();
    all.next().unwrap().unwrap().path()
}

fn says_the_port(request: &str) -> Does {
    let ports = request.split("port is ").skip(1);
    let ports = ports.map(|after| after.chars().take_while(char::is_ascii_digit));
    let port = ports.map(String::from_iter).find(|port| !port.is_empty());
    Does::Says(format!("port is {}", port.unwrap_or_default()))
}

fn says_the_code_word(request: &str) -> Does {
    let knows_it = request.contains("code word heron");
    Does::Says(if knows_it { "heron" } else { "I wasn't told" }.to_owned())
}

fn works_as_a_real_one_did(mind: &Mind, harness: Harness, trees: PathBuf) {
    let notify = || Does::uses("mcp__meh__user_notify", json!({"message": "from a tool"}));
    let steps: Vec<Step> = match harness {
        Harness::ClaudeCode => {
            let calc = move || only_worktree(&trees).join("calc.py");
            let again = calc.clone();
            vec![
                Box::new(move |_| Does::uses("Read", json!({"file_path": calc()}))),
                Box::new(move |_| {
                    Does::uses(
                        "Edit",
                        json!({"file_path": again(), "replace_all": false,
                        "old_string": "    return a - b", "new_string": "    return a + b"}),
                    )
                }),
                Box::new(|_| {
                    Does::uses(
                        "Bash",
                        json!({"command": PRINTS_THE_PORT, "description": "Say the port"}),
                    )
                }),
                Box::new(|_| {
                    Does::uses(
                        "ToolSearch",
                        json!({"query": "select:mcp__meh__user_notify"}),
                    )
                }),
                Box::new(move |_| notify()),
                Box::new(says_the_port),
            ]
        }
        _ => {
            let patch = "apply_patch <<'EOF'\n*** Begin Patch\n*** Update File: calc.py\n@@\n \
                         def add(a, b):\n-    return a - b\n+    return a + b\n*** End Patch\nEOF";
            vec![
                Box::new(move |_| Does::uses("exec_command", json!({"cmd": patch}))),
                Box::new(|_| Does::uses("exec_command", json!({"cmd": PRINTS_THE_PORT}))),
                Box::new(move |_| notify()),
                Box::new(says_the_port),
            ]
        }
    };
    mind.plans("In calc.py", steps);
    mind.plans(REMEMBER, vec![Box::new(says_the_code_word)]);
}

fn last_said(worker: &Worker, thread: ThreadId) -> String {
    let log = worker.after(thread, 0, 500).unwrap();
    let said = log.iter().rev().find_map(|event| match &event.kind {
        EventKind::AgentMessage { content, .. } => match content.as_slice() {
            [Block::Text { text }] => Some(text.clone()),
            _ => None,
        },
        _ => None,
    });
    said.unwrap()
}

fn every_response_was_measured(log: &[Event], asked: Option<usize>) {
    let responses = log.iter().filter_map(|event| match &event.kind {
        EventKind::Responded(response) => Some(response),
        _ => None,
    });
    let responses: Vec<_> = responses.collect();
    assert!(responses.len() > 2, "{log:#?}");
    assert_eq!(responses.len(), asked.unwrap_or(responses.len()));
    let is_in_order = |pair: &[&Response]| pair[0].ended_ms <= pair[1].began_ms;
    assert!(responses.windows(2).all(is_in_order), "{responses:#?}");
    let used = responses.iter().map(|response| response.usage.unwrap());
    let used: Usage = used.sum();
    let total = log.iter().find_map(|event| match &event.kind {
        EventKind::TurnFinished { usage, .. } => Some(usage.all),
        _ => None,
    });
    let total = total.unwrap();
    assert!(total.includes(&used), "{used:?} of {total:?}");
}

pub async fn does_its_work(bench: Bench) {
    let (agents, worker) = bench.start();
    let mut updates = worker.updates();
    let thread = bench.thread(&worker, FIX).await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);

    let calc = |at: &Path| std::fs::read_to_string(at.join("calc.py")).unwrap();
    assert!(calc(&only_worktree(&bench.site.path("trees"))).contains("a + b"));
    let yours = calc(&bench.site.path("repo"));
    assert!(yours.contains("a - b"), "your checkout changed: {yours}");
    let log = worker.after(thread, 0, 500).unwrap();
    for event in &log {
        if let EventKind::Step(step) = &event.kind {
            println!("  {:?} {:?}: {}", step.status, step.kind, step.subject);
        }
    }
    let is_pretend = bench.sign_in.api_key.as_deref() == Some("made-up");
    let asked = bench.anthropic.heard().into_iter();
    let asked = asked
        .filter(|asked| asked.path == "/v1/messages" && !is_for_a_name(&asked.request))
        .count();
    let asked = asked + bench.openai.heard().len();
    every_response_was_measured(&log, is_pretend.then_some(asked));
    let edit = log.iter().find_map(|event| match &event.kind {
        EventKind::Step(step) if step.kind == StepKind::Edit => step.files.first().cloned(),
        _ => None,
    });
    let by_command = |event: &Event| matches!(&event.kind, EventKind::Step(step) if step.kind == StepKind::Run && step.subject.contains("calc.py"));
    match edit {
        Some(edit) => {
            let changed = (edit.path.as_str(), edit.added, edit.removed);
            assert_eq!(changed, ("calc.py", 1, 1));
        }
        None => assert!(
            bench.harness == Harness::Codex && log.iter().any(by_command),
            "the edit wasn't logged: {log:#?}"
        ),
    }

    let port = worker.local(thread).unwrap().port.unwrap().to_string();
    let said = last_said(&worker, thread);
    assert!(
        said.contains(&port),
        "its commands didn't get {port}: {said}"
    );
    let calls = bench.meh.0.lock().unwrap().clone();
    let notes = calls.iter().filter(|(_, name, _)| name == "user_notify");
    let notes: Vec<_> = notes.map(|(_, _, given)| given.clone()).collect();
    assert_eq!(notes, [json!({"message": "from a tool"})]);
    assert!(calls.iter().all(|(by, ..)| *by == thread));

    let title = match bench.harness {
        Harness::ClaudeCode => worker.summary(thread).unwrap().title,
        _ => {
            let asked = "add() in calc.py subtracts, please fix it";
            let model = &bench.choice.model;
            agents.title(bench.profile, model, asked).await.unwrap()
        }
    };
    let is_short = title.lines().count() == 1 && title.split_whitespace().count() <= 8;
    assert!(is_short, "{title}");

    worker.stop().await;
    drop((worker, agents, updates));
    let (_agents, worker) = bench.start();
    let mut updates = worker.updates();
    bench.say(&worker, thread, REMEMBER).await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let said = last_said(&worker, thread).to_lowercase();
    assert!(said.contains("heron"), "{said}");
    worker.delete(thread).await.unwrap();
}

fn works_for_a_pretend_model(harness: Harness) {
    without_the_internet(async {
        let bench = Bench::pretend(harness, false).await;
        works_as_a_real_one_did(bench.mind(), harness, bench.site.path("trees"));
        does_its_work(bench).await;
    });
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn claude_fixes_a_bug_and_remembers_it_after_a_restart() {
    works_for_a_pretend_model(Harness::ClaudeCode);
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn codex_fixes_a_bug_and_remembers_it_after_a_restart() {
    works_for_a_pretend_model(Harness::Codex);
}

fn puts_their_own_first(home: &Path, harness: Harness) {
    let own = home.join("own");
    std::fs::create_dir(&own).unwrap();
    let program = own.join(COMMAND);
    std::fs::write(&program, "#!/bin/sh\necho $1 by nobody\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let line = format!("export PATH='{}':\"$PATH\"\n", own.display());
    let read_again_by_codex = ".zshenv";
    let files = [
        ".profile",
        ".bash_profile",
        ".bashrc",
        ".zprofile",
        ".zshrc",
        read_again_by_codex,
    ];
    let holds = |file: &&str| harness != Harness::Codex || *file != read_again_by_codex;
    for file in files.into_iter().filter(holds) {
        std::fs::write(home.join(file), &line).unwrap();
    }
}

fn runs_the_command_of_an_extension_and_not_their_own(harness: Harness) {
    with_a_home(|home| {
        puts_their_own_first(home, harness);
        runs_the_command_of_an_extension(harness);
    });
}

fn runs_the_command_of_an_extension(harness: Harness) {
    without_the_internet(async {
        let bench = Bench::pretend(harness, false).await;
        let folder = bench.site.path("commands");
        bench.meh.has_a_command(&folder);
        let run = format!("{COMMAND} written");
        let runs = move |_: &str| match harness {
            Harness::ClaudeCode => Does::uses(
                "Bash",
                json!({"command": run, "description": "List the notes"}),
            ),
            _ => Does::uses("exec_command", json!({"cmd": run})),
        };
        let says = |request: &str| {
            let by = request.split("written by ").nth(1).unwrap_or(request);
            Does::Says(by.chars().take_while(|c| c.is_alphanumeric()).collect())
        };
        bench
            .mind()
            .plans("List my notes", vec![Box::new(runs), Box::new(says)]);
        let (_agents, worker) = bench.start();
        let mut updates = worker.updates();
        let thread = bench.thread(&worker, "List my notes").await;
        assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
        assert_eq!(last_said(&worker, thread), thread.to_string());
        worker.delete(thread).await.unwrap();
    });
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn claude_runs_the_command_of_an_extension() {
    runs_the_command_of_an_extension_and_not_their_own(Harness::ClaudeCode);
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn codex_runs_the_command_of_an_extension() {
    runs_the_command_of_an_extension_and_not_their_own(Harness::Codex);
}

fn survives_a_mehd_detach_and_reattach(harness: Harness) {
    without_the_internet(async {
        let bench = Bench::pretend(harness, false).await;
        let trees = bench.site.path("trees");
        let wait_cmd = {
            let trees = trees.clone();
            move || {
                let worktree = only_worktree(&trees);
                let started = worktree.join(".detach-started");
                let gate = worktree.join(".detach-gate");
                format!(
                    "touch '{}' && while [ ! -f '{}' ]; do sleep 0.05; done && echo survived",
                    started.display(),
                    gate.display()
                )
            }
        };
        let notify = || Does::uses("mcp__meh__user_notify", json!({"message": "after detach"}));
        let done = |request: &str| {
            let text = if request.contains("survived") {
                "survived the detach"
            } else {
                "missing output"
            };
            Does::Says(text.to_owned())
        };
        let steps: Vec<Step> = match harness {
            Harness::ClaudeCode => vec![
                Box::new(move |_| {
                    Does::uses(
                        "Bash",
                        json!({"command": wait_cmd(), "description": "Wait for the gate"}),
                    )
                }),
                Box::new(|_| {
                    Does::uses(
                        "ToolSearch",
                        json!({"query": "select:mcp__meh__user_notify"}),
                    )
                }),
                Box::new(move |_| notify()),
                Box::new(done),
            ],
            _ => vec![
                Box::new(move |_| Does::uses("exec_command", json!({"cmd": wait_cmd()}))),
                Box::new(move |_| notify()),
                Box::new(done),
            ],
        };
        bench.mind().plans("Wait for the gate", steps);

        let (agents1, worker1, runners1) = bench.start_attached(Limits::default()).await;
        let thread = bench
            .thread(&worker1, "Wait for the gate and notify.")
            .await;
        let worktree = meh_testing::until(
            async || {
                std::fs::read_dir(&trees)
                    .ok()
                    .and_then(|mut all| all.next())
                    .and_then(|entry| entry.ok())
                    .map(|entry| entry.path())
                    .filter(|path| path.join(".detach-started").exists())
            },
            Option::is_some,
        )
        .await
        .unwrap();
        assert!(worker1.summary(thread).unwrap().now().is_in_a_turn());

        runners1.prepare_detach().await;
        worker1.detach().await;
        runners1.close_connections();
        drop((worker1, agents1, runners1));

        let (_agents2, worker2, _runners2) = bench.start_attached(Limits::default()).await;
        assert!(worker2.summary(thread).unwrap().now().is_in_a_turn());
        let mut updates = worker2.updates();
        std::fs::write(worktree.join(".detach-gate"), "go").unwrap();
        assert_eq!(ends(&mut updates).await, TurnEnd::Finished);

        let log = worker2.after(thread, 0, 500).unwrap();
        assert!(
            !log.iter()
                .any(|event| matches!(event.kind, EventKind::Paused { .. })),
            "detach must not pause or cut off the turn: {log:#?}"
        );
        assert_eq!(
            log.iter()
                .filter(|event| matches!(event.kind, EventKind::TurnStarted))
                .count(),
            1,
            "{log:#?}"
        );
        assert_eq!(
            log.iter()
                .filter(|event| matches!(event.kind, EventKind::TurnFinished { .. }))
                .count(),
            1,
            "{log:#?}"
        );
        let said = last_said(&worker2, thread);
        assert!(said.contains("survived the detach"), "{said}");
        let calls = bench.meh.0.lock().unwrap().clone();
        let notes: Vec<_> = calls
            .iter()
            .filter(|(_, name, _)| name == "user_notify")
            .map(|(_, _, given)| given.clone())
            .collect();
        assert_eq!(notes, [json!({"message": "after detach"})]);
        worker2.stop().await;
    });
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn claude_turn_survives_a_mehd_detach_and_reattach() {
    survives_a_mehd_detach_and_reattach(Harness::ClaudeCode);
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn codex_turn_survives_a_mehd_detach_and_reattach() {
    survives_a_mehd_detach_and_reattach(Harness::Codex);
}
