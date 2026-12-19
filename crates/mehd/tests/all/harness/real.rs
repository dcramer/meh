use super::{bench::Bench, work::does_its_work};
use meh_proto::profile::{Harness, Model};
use mehd::{adapter::Catalog, runner::SignInSpec};

fn small(model: &&Model) -> bool {
    let sizes = ["haiku", "luna", "mini"];
    sizes.iter().any(|name| model.id.contains(name))
}

async fn works_on_your_account(harness: Harness) {
    let mut bench = Bench::on_your_account(harness).await;
    let (agents, worker) = bench.start();
    let found = agents.inspect(harness, &SignInSpec::default()).await;
    drop((worker, agents));
    let (account, models) = found.unwrap();
    assert!(account.is_some(), "not signed in");
    let first = models.iter().filter(|model| model.is_default);
    assert_eq!(first.count(), 1, "{models:?}");
    let model = models.iter().find(small).expect("a small model");
    bench.choice.model = model.id.clone();
    let low = model.efforts.iter().find(|effort| *effort == "low");
    bench.choice.effort = low.cloned();
    println!("  {:?}", bench.choice);
    does_its_work(bench).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "uses your Claude account"]
async fn claude_works_on_your_account() {
    works_on_your_account(Harness::ClaudeCode).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "uses your OpenAI account"]
async fn codex_works_on_your_account() {
    works_on_your_account(Harness::Codex).await;
}
