use super::{
    bench::{Bench, ends},
    mind::{Does, Mind, Step},
    network::without_the_internet,
};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, StepKind, TurnEnd},
    id::ThreadId,
    profile::Harness,
};
use mehd::{adapter::Launcher, worker::Worker};
use serde_json::json;
use std::path::{Path, PathBuf};

const FIX: &str = "In calc.py the function `add` returns a - b, but it should return a + b. \
    Do exactly these things, one at a time:\n\
    1. Change that one line and nothing else. Don't commit it or test it.\n\
    2. Run this shell command: echo \"port is $PORT\"\n\
    3. Call the meh `notify` tool with the message: from a tool\n\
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
    let notify = || Does::uses("mcp__meh__notify", json!({"message": "from a tool"}));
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
                Box::new(|_| Does::uses("ToolSearch", json!({"query": "select:mcp__meh__notify"}))),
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
    let notes = calls.iter().filter(|(_, name, _)| name == "notify");
    let notes: Vec<_> = notes.map(|(_, _, given)| given.clone()).collect();
    assert_eq!(notes, [json!({"message": "from a tool"})]);
    assert!(calls.iter().all(|(by, ..)| *by == thread));

    let title = match bench.harness {
        Harness::ClaudeCode => worker.summary(thread).unwrap().title,
        _ => {
            let asked = "add() in calc.py subtracts, please fix it";
            agents.title(bench.profile, asked).await.unwrap()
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
