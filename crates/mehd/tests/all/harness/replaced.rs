use super::{
    bench::{Bench, ends},
    host::ITS_LAST_TOOL,
    mind::{Does, Step},
    network::without_the_internet,
};
use meh_proto::{event::TurnEnd, profile::Harness};
use serde_json::{Value, json};
use std::{collections::BTreeSet, iter::empty};

const LEND: &str = "Lend a book";
const LEND_AGAIN: &str = "Lend another";

fn lends(harness: Harness, servers: &[&str]) -> Vec<Step> {
    let mut steps: Vec<Step> = vec![];
    for server in servers {
        let tool = format!("mcp__{server}__{ITS_LAST_TOOL}");
        if harness == Harness::ClaudeCode {
            let asked = json!({"query": format!("select:{tool}"), "max_results": 1});
            steps.push(Box::new(move |_| Does::uses("ToolSearch", asked.clone())));
        }
        steps.push(Box::new(move |_| Does::uses(&tool, json!({}))));
    }
    steps.push(Box::new(|_| Does::Says("Lent.".to_owned())));
    steps
}

fn names_in<'a>(value: &'a Value, key: &'a str) -> Box<dyn Iterator<Item = &'a str> + 'a> {
    let own = value[key].as_str().into_iter();
    let parts: Box<dyn Iterator<Item = &Value>> = match value {
        Value::Array(all) => Box::new(all.iter()),
        Value::Object(all) => Box::new(all.values()),
        _ => Box::new(empty()),
    };
    Box::new(own.chain(parts.flat_map(move |part| names_in(part, key))))
}

async fn goes_on_after_a_server_is_replaced(harness: Harness) {
    let bench = Bench::pretend(harness, false).await;
    bench.meh.has_servers(&["library"]);
    bench.mind().plans(LEND, lends(harness, &["library"]));
    bench
        .mind()
        .plans(LEND_AGAIN, lends(harness, &["library", "archive"]));
    let (_agents, worker) = bench.start();
    let mut updates = worker.updates();
    let thread = bench.thread(&worker, LEND).await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let session = worker.local(thread).unwrap().session;
    assert!(bench.last_heard(LEND).contains("Lent by library."));

    bench.stops(thread).await;
    bench.meh.has_servers(&["archive"]);
    bench.say(&worker, thread, LEND_AGAIN).await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    assert_eq!(worker.local(thread).unwrap().session, session);
    let heard = bench.anthropic.heard().into_iter();
    let heard = heard.chain(bench.openai.heard()).map(|asked| asked.request);
    let after: Vec<_> = heard
        .filter(|request| request.to_string().contains(LEND_AGAIN))
        .collect();
    for request in &after {
        let defined: BTreeSet<_> = names_in(&request["tools"], "name").collect();
        for loaded in names_in(&request["messages"], "tool_name") {
            assert!(defined.contains(&loaded), "{loaded} isn't defined any more");
        }
    }
    let last = after.last().unwrap().to_string();
    assert!(last.contains("Lent by archive."), "{last}");
    worker.delete(thread).await.unwrap();
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn claude_goes_on_after_a_server_is_replaced() {
    without_the_internet(goes_on_after_a_server_is_replaced(Harness::ClaudeCode));
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn codex_goes_on_after_a_server_is_replaced() {
    without_the_internet(goes_on_after_a_server_is_replaced(Harness::Codex));
}
