use crate::{bench::Bench, work::does_its_work};
use meh_link::api::Hidden;
use meh_proto::{
    event::PrState,
    pr::{PrDetail, PrId},
    profile::{Harness, Model},
};
use mehd::{
    adapter::{Launcher, SignIn},
    gateway::{
        github::{GitHub, Places},
        kept::Source,
    },
};
use std::process::Command;

fn small(model: &&Model) -> bool {
    let sizes = ["haiku", "luna", "mini"];
    sizes.iter().any(|name| model.id.contains(name))
}

async fn works_on_your_account(harness: Harness) {
    let mut bench = Bench::on_your_account(harness).await;
    let (agents, worker) = bench.start();
    let found = agents.inspect(harness, &SignIn::default()).await;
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

fn listed(state: &str) -> Vec<serde_json::Value> {
    let fields = "number,title,state,isDraft,headRefName,reviewDecision,statusCheckRollup";
    let output = Command::new("gh")
        .args(["pr", "list", "-R", "cli/cli", "--limit", "8", "--state"])
        .args([state, "--json", fields])
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn checks(repo: &str, number: u64) -> Vec<String> {
    let output = Command::new("gh")
        .args(["pr", "checks", &number.to_string(), "-R", repo])
        .args(["--json", "name"])
        .output()
        .unwrap();
    let all: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
    let names = all.iter().filter_map(|check| check["name"].as_str());
    let mut names: Vec<_> = names.map(str::to_owned).collect();
    names.sort();
    names
}

fn names(pr: &PrDetail) -> Vec<String> {
    let mut names: Vec<_> = pr.checks.iter().map(|check| check.name.clone()).collect();
    names.sort();
    names
}

fn github_as_gh() -> GitHub {
    let output = Command::new("gh").args(["auth", "token"]).output().unwrap();
    assert!(output.status.success(), "not signed in");
    let token = String::from_utf8(output.stdout).unwrap().trim().to_owned();
    let github = GitHub::new(Places::usual());
    github.use_token(Some(Hidden(token)));
    github
}

async fn read(repo: &str, numbers: &[u64]) -> Vec<PrDetail> {
    let ids = numbers.iter().map(|number| PrId::new(repo, *number));
    let ids: Vec<_> = ids.collect::<Result<_, _>>().unwrap();
    let github = github_as_gh();
    let peeked = github.peek(&ids).await.unwrap();
    assert!(peeked.values().all(Result::is_ok) && peeked.len() == ids.len());
    let read = github.read(&ids).await.unwrap();
    read.into_values().map(Result::unwrap).collect()
}

#[tokio::test]
#[ignore = "reads from GitHub"]
async fn github() {
    let mut all: Vec<_> = ["open", "merged", "closed"].map(listed).concat();
    all.sort_by_key(|pr| pr["number"].as_u64());
    all.dedup_by_key(|pr| pr["number"].as_u64());
    let numbers: Vec<_> = all.iter().filter_map(|pr| pr["number"].as_u64()).collect();
    let read = read("cli/cli", &numbers).await;
    assert_eq!(read.len(), all.len());
    for pr in &all {
        let number = pr["number"].as_u64().unwrap();
        let ours = read.iter().find(|ours| ours.number == number).unwrap();
        let state = match (pr["state"].as_str().unwrap(), pr["isDraft"] == true) {
            ("MERGED", _) => PrState::Merged,
            ("CLOSED", _) => PrState::Closed,
            (_, true) => PrState::Draft,
            _ => PrState::Open,
        };
        println!(
            "  {number} {state:?}: {:?}, {} checks, {} reviews, {} comments, {:?}",
            ours.checks_state(),
            ours.checks.len(),
            ours.reviews.len(),
            ours.comments.len(),
            ours.mergeable,
        );
        assert_eq!(ours.state, state, "{number}");
        assert_eq!(ours.title, pr["title"].as_str().unwrap());
        assert_eq!(ours.branch, pr["headRefName"].as_str().unwrap());
        let wanted = pr["reviewDecision"] == "CHANGES_REQUESTED";
        assert_eq!(ours.changes_requested, wanted, "{number}");
        let every = pr["statusCheckRollup"].as_array().map_or(0, Vec::len);
        if (1..100).contains(&every) {
            assert_eq!(names(ours), checks("cli/cli", number), "{number}");
        }
    }
    assert!(read.iter().any(|pr| !pr.checks.is_empty()));
    assert!(read.iter().any(|pr| !pr.reviews.is_empty()));
}

#[tokio::test]
#[ignore = "reads from GitHub"]
async fn github_many_checks() {
    let query = "query=query { repository(owner: \"pytorch\", name: \"pytorch\") {
        pullRequests(last: 25, states: [MERGED]) { nodes { number commits(last: 1) { nodes {
            commit { statusCheckRollup { contexts(first: 1) { totalCount } } } } } } } } }";
    let output = Command::new("gh")
        .args(["api", "graphql", "-f", query])
        .output()
        .unwrap();
    let found: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let all = found["data"]["repository"]["pullRequests"]["nodes"].as_array();
    let total = |pr: &serde_json::Value| {
        let commit = &pr["commits"]["nodes"][0]["commit"];
        commit["statusCheckRollup"]["contexts"]["totalCount"].as_u64()
    };
    let most = all.unwrap().iter().max_by_key(|pr| total(pr)).unwrap();
    let (number, total) = (most["number"].as_u64().unwrap(), total(most).unwrap());
    assert!(total > 100, "none has that many just now");

    let read = read("pytorch/pytorch", &[number]).await;
    println!(
        "  {number}: {} checks in {total} runs",
        read[0].checks.len()
    );
    assert_eq!(names(&read[0]), checks("pytorch/pytorch", number));
}
