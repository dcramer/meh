use super::{
    bench::{Bench, ends},
    mind::{Does, Step},
    network::{is_for_a_name, without_the_internet},
};
use meh_proto::{event::TurnEnd, profile::Harness};
use serde_json::{Value, json};

const LOOK: &str = "Look at the branch";
const OLD: &str = "-look-at-the-branch";
const NEW: &str = "-fix-the-race";

fn heard(bench: &Bench) -> Vec<Value> {
    let by_claude = bench.anthropic.heard().into_iter();
    let by_claude = by_claude.filter(|it| it.path == "/v1/messages" && !is_for_a_name(&it.request));
    let all = by_claude.chain(bench.openai.heard());
    all.map(|asked| asked.request).collect()
}

fn without_marks(part: &Value) -> Value {
    let mut part = part.clone();
    if let Some(text) = part["content"].as_str() {
        part["content"] = json!([{"type": "text", "text": text}]);
    }
    for content in part["content"].as_array_mut().into_iter().flatten() {
        content.as_object_mut().unwrap().remove("cache_control");
    }
    part
}

fn conversation(request: &Value) -> Vec<Value> {
    let all = request["messages"].as_array();
    let all = all.or(request["input"].as_array()).unwrap();
    all.iter().map(without_marks).collect()
}

fn prompt(request: &Value) -> Value {
    match request["system"].as_array() {
        Some(system) => {
            let but_its_version = system[1..].iter();
            but_its_version.map(|part| part["text"].clone()).collect()
        }
        None => request["instructions"].clone(),
    }
}

fn goes_on_as_if_nothing_happened(harness: Harness) {
    without_the_internet(async move {
        let bench = Bench::pretend(harness, false).await;
        let gate = bench.site.path("gate");
        let command = format!(
            "while [ ! -f '{}' ]; do sleep 0.05; done; git branch --show-current",
            gate.display()
        );
        let looks = move |_: &str| match harness {
            Harness::ClaudeCode => {
                Does::uses("Bash", json!({"command": command, "description": "Look"}))
            }
            _ => Does::uses(
                "exec_command",
                json!({"cmd": command, "yield_time_ms": 20_000}),
            ),
        };
        let done = |_: &str| Does::Says("Done.".to_owned());
        let steps: Vec<Step> = vec![Box::new(looks), Box::new(done)];
        bench.mind().plans(LOOK, steps);
        let (agents, worker) = bench.start();
        let mut updates = worker.updates();
        let thread = bench.thread(&worker, LOOK).await;
        let branch = || worker.local(thread).unwrap().worktree.branch;
        assert!(branch().ends_with(OLD));
        let asked = async || bench.last_conversation_with(LOOK);
        meh_testing::until(asked, Option::is_some).await;
        worker.rename(thread, "Fix the race".into()).await.unwrap();
        meh_testing::until(async || branch(), |branch| branch.ends_with(NEW)).await;
        std::fs::write(&gate, "").unwrap();
        assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
        bench.say(&worker, thread, "And now?").await;
        assert_eq!(ends(&mut updates).await, TurnEnd::Finished);

        worker.stop().await;
        drop((worker, agents, updates));
        let (_agents, worker) = bench.start();
        let mut updates = worker.updates();
        bench.say(&worker, thread, "After a restart").await;
        assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
        worker.delete(thread).await.unwrap();

        let heard = heard(&bench);
        assert_eq!(heard.len(), 4);
        for (before, after) in heard.iter().zip(&heard[1..]) {
            let (said, goes_on) = (conversation(before), conversation(after));
            assert_eq!(said, goes_on[..said.len()]);
            assert_eq!(prompt(before), prompt(after));
            assert_eq!(before["tools"], after["tools"]);
        }
        let last = heard[3].to_string();
        assert_eq!(
            last.matches(NEW).count(),
            1,
            "only what git told it: {last}"
        );
    });
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn claude_goes_on_as_if_nothing_happened_when_its_branch_is_named() {
    goes_on_as_if_nothing_happened(Harness::ClaudeCode);
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn codex_goes_on_as_if_nothing_happened_when_its_branch_is_named() {
    goes_on_as_if_nothing_happened(Harness::Codex);
}
