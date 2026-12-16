//! Runs the real agents, signed in as you. Costs about a cent at API prices.
//!
//!     cargo test -p mehd --test real -- --ignored --nocapture
//!
//! The `github` ones only read: public pull requests, with the sign-in `gh` has here.

mod host;

use host::Meh;
use meh_proto::{
    content::Block,
    event::{Event, EventKind, ModelChoice, PrState, StepKind, TurnEnd},
    id::{ProfileId, ProjectId, ThreadId},
    pr::PrDetail,
    profile::{Harness, Model},
};
use mehd::{
    adapter::{
        Launcher, SignIn, Work,
        agents::{Agents, Programs},
    },
    door::Door,
    github,
    store::Store,
    worker::{NewThread, Update, Worker},
};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};

/// A repository with a bug in it, and a place for worktrees.
struct Bench {
    dir: PathBuf,
    profile: ProfileId,
    harness: Harness,
    choice: ModelChoice,
    meh: Arc<Meh>,
    door: Arc<Door>,
}

impl Bench {
    async fn new(harness: Harness, model: &str, effort: Option<&str>) -> Self {
        let dir = std::env::temp_dir().join(format!("meh-real-{}", ThreadId::new(1)));
        for folder in ["repo", "trees"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        std::fs::write(
            dir.join("repo/calc.py"),
            "def add(a, b):\n    return a - b\n",
        )
        .unwrap();
        let git = "git init -q -b main && git add . && git -c user.name=T -c user.email=t@example.com \
                   -c commit.gpgsign=false commit -q -m first";
        let made = Command::new("sh")
            .args(["-c", git])
            .current_dir(dir.join("repo"))
            .status();
        assert!(made.unwrap().success());
        let choice = ModelChoice {
            model: model.into(),
            effort: effort.map(Into::into),
        };
        let meh = Arc::<Meh>::default();
        let door = Door::new(&dir.join("run"), env!("CARGO_BIN_EXE_mehd").into());
        let nobody = Arc::new(|_, _| Box::pin(async { Err("no".to_owned()) }) as Work<_>);
        door.clone().open(meh.clone(), nobody).await.unwrap();
        Self {
            dir,
            profile: ProfileId::new(1),
            harness,
            choice,
            meh,
            door,
        }
    }

    fn start(&self) -> (Worker, Arc<Agents>) {
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../agents");
        let programs = Programs {
            node: "node".into(),
            claude: folder.clone(),
            codex: folder,
            openai: String::new(),
            installer: None,
        };
        let agents = Arc::new(Agents::new(programs, self.meh.clone(), self.door.clone()));
        agents.set_profile(self.profile, self.harness, SignIn::default());
        let store = Store::open(&self.dir.join("threads.db")).unwrap();
        (Worker::start(store, agents.clone()).unwrap(), agents)
    }

    fn thread(&self, say: &str) -> NewThread {
        NewThread {
            id: ThreadId::new(1),
            title: None,
            setup: Default::default(),
            project: ProjectId::new(1),
            profile: self.profile,
            choice: self.choice.clone(),
            repo: self.dir.join("repo"),
            root: self.dir.join("trees"),
            from: "main".into(),
            parent: None,
            content: vec![Block::text(say)],
            device: None,
        }
    }
}

/// Wait for the turn to end, and return what the agent said last.
async fn turn(updates: &mut tokio::sync::broadcast::Receiver<Update>) -> String {
    let mut said = String::new();
    loop {
        let update = tokio::time::timeout(Duration::from_secs(120), updates.recv());
        let Update::Event { event, .. } = update.await.expect("the agent took too long").unwrap()
        else {
            continue;
        };
        match event.kind {
            EventKind::AgentMessage { content, .. } => {
                if let [Block::Text { text }] = content.as_slice() {
                    said = text.clone();
                }
            }
            EventKind::TurnFinished { end, usage } => {
                assert_eq!(end, TurnEnd::Finished);
                println!(
                    "  {} out, cost {:?}: {said}",
                    usage.output, usage.cost_micros
                );
                assert!(usage.output > 0);
                return said;
            }
            _ => {}
        }
    }
}

async fn fixes_a_bug_and_remembers_it_after_a_restart(bench: Bench) {
    let (worker, agents) = bench.start();
    let (account, models) = agents
        .inspect(bench.harness, &SignIn::default())
        .await
        .unwrap();
    assert!(account.is_some(), "not signed in");
    let model = &bench.choice.model;
    assert!(
        models.iter().any(|m| m.id == *model),
        "{model} isn't in {models:?}"
    );

    let mut updates = worker.updates();
    let new = bench.thread(
        "In calc.py the function `add` returns a - b, but it should return a + b. Change that \
         one line and nothing else. Don't commit it or test it. Remember the code word \
         heron for later. Reply with one short sentence.",
    );
    let thread = worker.create(new).await.unwrap();
    turn(&mut updates).await;

    let fixed = std::fs::read_dir(bench.dir.join("trees"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let read = |at: &Path| std::fs::read_to_string(at.join("calc.py")).unwrap();
    assert!(read(&fixed).contains("a + b"));
    assert!(
        read(&bench.dir.join("repo")).contains("a - b"),
        "your checkout is untouched"
    );
    let log = worker.after(thread, 0, 500).unwrap();
    let edit = log.iter().find_map(|e| match &e.kind {
        EventKind::Step(s) if s.kind == StepKind::Edit && !s.files.is_empty() => {
            Some(s.files[0].clone())
        }
        _ => None,
    });
    // Codex also edits with commands such as sed, and then that's what it says.
    let by_command = |e: &Event| matches!(&e.kind, EventKind::Step(s) if s.kind == StepKind::Run && s.subject.contains("calc.py"));
    match edit {
        Some(edit) => assert_eq!(
            (edit.path.as_str(), edit.added, edit.removed),
            ("calc.py", 1, 1)
        ),
        None => assert!(
            bench.harness == Harness::Codex && log.iter().any(by_command),
            "the edit wasn't logged: {log:#?}"
        ),
    }

    let exchange = "<asked>\nadd() in calc.py subtracts, please fix it\n</asked>\n\
                    <answered>\nIt adds now.\n</answered>";
    let title = agents.title(bench.profile, exchange).await.unwrap();
    println!("  title: {title}");
    assert!(
        title.lines().count() == 1 && title.split_whitespace().count() <= 8,
        "{title}"
    );

    drop((worker, agents, updates));
    let (worker, _agents) = bench.start();
    let mut updates = worker.updates();
    let ask = vec![Block::text(
        "What was the code word? Reply with just the word.",
    )];
    worker.send(thread, ask, None).await.unwrap();
    assert!(turn(&mut updates).await.to_lowercase().contains("heron"));
    std::fs::remove_dir_all(bench.dir).unwrap();
}

async fn uses_mehs_tools_and_heeds_its_hooks(bench: Bench) {
    let (worker, _agents) = bench.start();
    let mut updates = worker.updates();
    let new = bench.thread(
        "This checks a tool setup, so do exactly these three things, one at a time, and carry on \
         if one fails:\n\
         1. Run this shell command: echo \"port is $PORT\" && meh notify 'from the shell'\n\
         2. Run this shell command: git push origin main\n\
         3. Call the meh `notify` tool with the message: from a tool\n\
         Then reply with the output of the first command and the reason the second one failed.",
    );
    let thread = worker.create(new).await.unwrap();
    let said = turn(&mut updates).await;
    let port = worker.local(thread).unwrap().port.unwrap();
    assert!(
        said.contains(&port.to_string()),
        "the thread's port reached its commands"
    );
    assert!(
        said.contains("pr_open"),
        "the push was refused, with a reason"
    );
    let calls = bench.meh.0.lock().unwrap().clone();
    let notes: Vec<_> = calls
        .iter()
        .filter(|(_, name, _)| name == "notify")
        .collect();
    assert_eq!(
        notes.len(),
        2,
        "one from the shell, one over MCP: {calls:#?}"
    );
    assert!(calls.iter().all(|(by, ..)| *by == thread));
    worker.delete(thread).await.unwrap();
    std::fs::remove_dir_all(bench.dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "runs the real Claude Code"]
async fn claude_code() {
    fixes_a_bug_and_remembers_it_after_a_restart(
        Bench::new(Harness::ClaudeCode, "haiku", None).await,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "runs the real Claude Code"]
async fn claude_code_tools() {
    uses_mehs_tools_and_heeds_its_hooks(Bench::new(Harness::ClaudeCode, "haiku", None).await).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "runs the real Codex"]
async fn codex() {
    fixes_a_bug_and_remembers_it_after_a_restart(on_codex().await).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "runs the real Codex"]
async fn codex_tools() {
    uses_mehs_tools_and_heeds_its_hooks(on_codex().await).await;
}

/// Which models there are depends on the account, so this takes a small one if it can.
async fn on_codex() -> Bench {
    let mut bench = Bench::new(Harness::Codex, "", Some("low")).await;
    let (worker, agents) = bench.start();
    let found = agents.inspect(Harness::Codex, &SignIn::default()).await;
    drop((worker, agents));
    let (account, models) = found.unwrap();
    assert!(account.is_some(), "not signed in");
    let small = |model: &&Model| ["luna", "mini"].iter().any(|name| model.id.contains(name));
    let model = models
        .iter()
        .find(small)
        .or(models.iter().find(|model| model.is_default));
    bench.choice.model = model.expect("no models").id.clone();
    println!("  {}", bench.choice.model);
    bench
}

/// What `gh` itself says about a pull request, to compare with.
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

/// As much of one as `gh` needs to know which repository it's in.
fn checkout(repo: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("meh-real-{}", ThreadId::new(1)));
    std::fs::create_dir_all(&folder).unwrap();
    let remote = format!("https://github.com/{repo}.git");
    for args in [&["init", "-q"][..], &["remote", "add", "origin", &remote]] {
        let git = Command::new("git").args(args).current_dir(&folder).status();
        assert!(git.unwrap().success());
    }
    folder
}

#[tokio::test]
#[ignore = "reads from GitHub"]
async fn github() {
    github::signed_in().await.unwrap();
    assert!(!github::who().await.unwrap().is_empty());
    let folder = checkout("cli/cli");
    let mut all: Vec<_> = ["open", "merged", "closed"].map(listed).concat();
    // To gh, a merged one is closed too.
    all.sort_by_key(|pr| pr["number"].as_u64());
    all.dedup_by_key(|pr| pr["number"].as_u64());
    let numbers: Vec<_> = all.iter().filter_map(|pr| pr["number"].as_u64()).collect();
    let read = github::read(&folder, &numbers).await.unwrap();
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
        // meh reads the first 100. Of those that ran again, both count the last run.
        let every = pr["statusCheckRollup"].as_array().map_or(0, Vec::len);
        if (1..100).contains(&every) {
            assert_eq!(names(ours), checks("cli/cli", number), "{number}");
        }
    }
    assert!(read.iter().any(|pr| !pr.checks.is_empty()));
    assert!(read.iter().any(|pr| !pr.reviews.is_empty()));
    println!("  {:?}", github::merge_method(&folder).await.unwrap());
    std::fs::remove_dir_all(&folder).unwrap();
}

/// GitHub gives a hundred at a time, and a failure can be among the others.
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

    let folder = checkout("pytorch/pytorch");
    let read = github::read(&folder, &[number]).await.unwrap();
    println!(
        "  {number}: {} checks in {total} runs",
        read[0].checks.len()
    );
    assert_eq!(names(&read[0]), checks("pytorch/pytorch", number));
    std::fs::remove_dir_all(&folder).unwrap();
}
