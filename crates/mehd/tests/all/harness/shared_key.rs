use super::{
    bench::{Bench, ends},
    mind::Does,
    network::Asked,
};
use meh_proto::{event::TurnEnd, profile::Harness};
use mehd::adapter::Catalog;
use serde_json::json;
use std::collections::BTreeSet;

const KEY: &str = "the-shared-key";
const TOOLS_ANY_PROVIDER_CAN_READ: [&str; 4] = ["function", "custom", "namespace", "web_search"];

pub fn on_a_shared_key(of: Harness) -> &'static str {
    match of {
        Harness::Codex => "openai/gpt-6.3-astra",
        _ => "anthropic/claude-opus-5.6",
    }
}

async fn works_on_a_shared_key(harness: Harness) {
    let mut bench = Bench::pretend(harness, false).await;
    let on = on_a_shared_key(harness);
    bench.pays_with_a_shared_key(KEY, &[on]);
    bench.mind().plans(
        "Go",
        vec![
            Box::new(move |_| Does::runs(harness, "echo went well")),
            Box::new(move |_| {
                Does::uses(
                    "mcp__meh__user_notify",
                    json!({"message": "from a tool", "audio": harness == Harness::Codex}),
                )
            }),
            Box::new(|_| Does::Says("It works.".to_owned())),
        ],
    );
    bench.choice.effort = Some("high".to_owned());
    let (agents, worker) = bench.start();
    let mut updates = worker.updates();
    let thread = bench.thread(&worker, "Go").await;
    let end = ends(&mut updates).await;
    let log = worker.after(thread, 0, 100).unwrap();
    assert_eq!(end, TurnEnd::Finished, "{log:#?}");
    if harness == Harness::Codex {
        agents
            .title((thread, bench.profile), on, "Go")
            .await
            .unwrap();
    }
    let heard: Vec<Asked> = match harness {
        Harness::Codex => bench.openai.heard(),
        _ => bench.anthropic.heard(),
    };
    let models: BTreeSet<_> = heard
        .iter()
        .map(|asked| asked.request["model"].as_str())
        .collect();
    assert_eq!(models, [Some(on)].into(), "nothing else is turned on");
    for asked in &heard {
        assert_eq!(asked.paid_with, format!("Bearer {KEY}"));
        for tool in asked.request["tools"].as_array().into_iter().flatten() {
            let kind = tool["type"].as_str().unwrap_or("function");
            assert!(TOOLS_ANY_PROVIDER_CAN_READ.contains(&kind), "{tool}");
        }
        if harness == Harness::Codex {
            for item in asked.request["input"].as_array().into_iter().flatten() {
                assert_ne!(item["type"], "agent_message", "{item}");
                let parts = item["content"]
                    .as_array()
                    .or_else(|| item["output"].as_array());
                for part in parts.into_iter().flatten() {
                    assert_ne!(part["type"], "input_audio", "{item}");
                }
            }
        }
    }
    let names_the_tool = match harness {
        Harness::Codex => "Leave a note",
        _ => "mcp__meh__user_notify",
    };
    let first = heard.iter().find(|asked| {
        let said = asked.request.to_string();
        said.contains(names_the_tool) && said.contains("high")
    });
    assert!(
        first.is_some(),
        "it has meh's tools, and thinks as hard as asked"
    );
    let last = heard.iter().any(|asked| {
        let said = asked.request.to_string();
        said.contains("went well") && said.contains("Noted for the person.")
    });
    assert!(last, "both answers came back");
    worker.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn claude_code_works_on_a_shared_key() {
    works_on_a_shared_key(Harness::ClaudeCode).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn codex_works_on_a_shared_key() {
    works_on_a_shared_key(Harness::Codex).await;
}
