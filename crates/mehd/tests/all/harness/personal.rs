use super::{
    bench::{Bench, ends},
    network::without_the_internet,
    site::{Site, with_a_home, write},
};
use meh_proto::{event::TurnEnd, profile::Harness};
use mehd::{
    adapter::{Catalog, Looks},
    harness::on_device,
    worker::NewThread,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const ASKS: &str = "What do you know?";
const OF_THE_REPOSITORY: [&str; 2] = ["the-repositorys-rule", "the-repositorys-skill"];
const PERSONAL: [&str; 2] = ["a-personal-rule", "a-personal-skill"];
const ABOVE_THE_WORKTREE: &str = "above-the-worktree";

#[derive(Clone, Copy, Debug)]
enum RunsIn {
    TheirFolder,
    ItsOwn,
}

struct Setup {
    runs_in: RunsIn,
    rules: &'static str,
    also_reads: &'static [&'static str],
    skills: &'static str,
    set_up: fn(&Site),
    still: &'static [&'static str],
}

fn setup(harness: Harness) -> Option<Vec<Setup>> {
    let codex = |runs_in, still| Setup {
        runs_in,
        rules: "AGENTS.md",
        also_reads: &["AGENTS.override.md"],
        skills: ".agents/skills",
        set_up: |site| {
            let at = "account/config.toml";
            let config = std::fs::read_to_string(site.path(at)).unwrap();
            let notify = json!(["sh", "-c", ran(site)]);
            site.write(at, format!("notify = {notify}\n{config}"));
        },
        still,
    };
    let claude = |rules| Setup {
        runs_in: RunsIn::TheirFolder,
        rules,
        also_reads: &[
            "CLAUDE.local.md",
            "AGENTS.md",
            ".claude/CLAUDE.md",
            ".claude/AGENTS.md",
            ".claude/rules/one.md",
        ],
        skills: ".claude/skills",
        set_up: |site| {
            let at = "account/settings.json";
            let settings = std::fs::read_to_string(site.path(at)).unwrap();
            let mut settings: Value = serde_json::from_str(&settings).unwrap();
            let hook = json!({"type": "command", "command": ran(site)});
            settings["hooks"] = json!({"UserPromptSubmit": [{"hooks": [hook]}]});
            site.write(at, settings);
        },
        still: &[],
    };
    match harness {
        Harness::ClaudeCode => Some(vec![claude("CLAUDE.md"), claude("AGENTS.md")]),
        Harness::Codex => Some(vec![
            codex(RunsIn::ItsOwn, &[]),
            codex(RunsIn::TheirFolder, &["a-personal-rule"]),
        ]),
        Harness::Antigravity | Harness::Added(_) => None,
    }
}

fn ran(site: &Site) -> String {
    format!("touch '{}'", site.path("ran").display())
}

fn skill(name: &str) -> String {
    format!("---\nname: {name}\ndescription: Knows it\n---\nIt.")
}

async fn reads_only_what_every_device_has(
    harness: Harness,
    setup: Setup,
    as_it_is: bool,
    home: &Path,
) {
    let Setup {
        runs_in,
        rules,
        also_reads,
        skills,
        set_up,
        still,
    } = setup;
    let bench = Bench::pretend(harness, as_it_is).await;
    let site = &bench.site;
    let theirs = match runs_in {
        RunsIn::TheirFolder => bench.account.clone(),
        RunsIn::ItsOwn => on_device(harness).settings_folder(),
    };
    let has = |[rule, its_skill]: [&str; 2], at: &Path, skills: &[PathBuf]| {
        write(&at.join(rules), rule);
        for skills in skills {
            write(&skills.join(its_skill).join("SKILL.md"), skill(its_skill));
        }
    };
    has(
        PERSONAL,
        &theirs,
        &[theirs.join("skills"), home.join(skills)],
    );
    let repo = site.path("repo");
    has(OF_THE_REPOSITORY, &repo, &[repo.join(skills)]);
    let trees = site.path("trees/of (ann) [work]");
    for above in [site.path(""), trees.clone()] {
        for file in also_reads.iter().chain([&rules]) {
            write(&above.join(file), format!("{ABOVE_THE_WORKTREE}: {file}"));
        }
    }
    set_up(site);
    site.is_a_repository();

    let (agents, worker) = bench.start();
    let mut updates = worker.updates();
    let looks = Looks {
        profile: bench.profile,
        folder: site.path("repo"),
        packs: vec![],
    };
    let listed = agents.skills(&looks).await.unwrap();
    let listed: Vec<_> = listed.iter().map(|skill| &*skill.name).collect();
    assert_eq!(listed, [OF_THE_REPOSITORY[1]], "{harness:?}, {runs_in:?}");

    let new = NewThread {
        root: trees,
        ..bench.new_thread(ASKS)
    };
    let thread = worker.create(new).await.unwrap();
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let heard = bench.last_heard(ASKS);
    for its in OF_THE_REPOSITORY {
        assert!(heard.contains(its), "{harness:?} has {its}: {heard}");
    }
    assert!(
        !heard.contains(ABOVE_THE_WORKTREE),
        "{harness:?}, {runs_in:?}: {heard}"
    );
    let personal = PERSONAL.into_iter().filter(|its| heard.contains(its));
    let personal: Vec<_> = personal.collect();
    assert_eq!(personal, still, "{harness:?}, {runs_in:?}: {heard}");
    worker.delete(thread).await.unwrap();
    worker.stop().await;
    assert!(!site.path("ran").exists(), "{harness:?} ran a personal one");
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn a_thread_reads_only_what_every_device_has() {
    with_a_home(|home| {
        without_the_internet(async {
            for harness in Harness::IN_MEH {
                for setup in setup(harness).into_iter().flatten() {
                    reads_only_what_every_device_has(harness, setup, false, home).await;
                }
            }
            let claude = Harness::ClaudeCode;
            for setup in setup(claude).into_iter().flatten() {
                reads_only_what_every_device_has(claude, setup, true, home).await;
            }
        });
    });
}
