use super::{
    bench::{Bench, ends},
    mind::{Does, Step},
    network::without_the_internet,
    site::{Site, with_a_home, write},
};
use meh_proto::{event::TurnEnd, profile::Harness};
use mehd::{
    adapter::{Catalog, Looks},
    desk::skills::shared_skills,
    harness::Described,
    home::Home,
    search_path::found_in,
    worker::NewThread,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const ASKS: &str = "What do you know?";
const OF_THE_REPOSITORY: [&str; 2] = ["the-repositorys-rule", "the-repositorys-skill"];
const PERSONAL: [&str; 2] = ["a-personal-rule", "a-personal-skill"];
const ABOVE_THE_WORKTREE: &str = "above-the-worktree";
const FROM_A_STARTUP_FILE: &str = "from-a-startup-file";
const STARTUP_FILES: [&str; 6] = [
    ".zshenv",
    ".zprofile",
    ".zshrc",
    ".bash_profile",
    ".bashrc",
    ".profile",
];
const LOOKS_FOR_THEIR_SETUP: &str = "echo \"found ${THEIRS:-nothing}\"; alias; typeset -f theirs; bash -c 'echo \"nested ${THEIRS:-nothing}\"'";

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
    set_up: fn(&Site, &Path),
    still: &'static [&'static str],
}

fn setup(harness: Harness, as_it_is: bool) -> Option<Vec<Setup>> {
    let runs_in = if as_it_is {
        RunsIn::TheirFolder
    } else {
        RunsIn::ItsOwn
    };
    let codex = |runs_in, still| Setup {
        runs_in,
        rules: "AGENTS.md",
        also_reads: &["AGENTS.override.md"],
        skills: ".agents/skills",
        set_up: |site, _| {
            let at = "account/config.toml";
            let config = std::fs::read_to_string(site.path(at)).unwrap();
            let notify = json!(["sh", "-c", ran(site)]);
            site.write(at, format!("notify = {notify}\n{config}"));
        },
        still,
    };
    let claude = |rules, skills| Setup {
        runs_in,
        rules,
        also_reads: &[
            "CLAUDE.local.md",
            "AGENTS.md",
            ".claude/CLAUDE.md",
            ".claude/AGENTS.md",
            ".claude/rules/one.md",
        ],
        skills,
        set_up: |site, theirs| {
            let at = site.path("account/settings.json");
            let settings = std::fs::read_to_string(&at).unwrap();
            std::fs::remove_file(at).unwrap();
            let mut settings: Value = serde_json::from_str(&settings).unwrap();
            let hook = json!({"type": "command", "command": ran(site)});
            settings["hooks"] = json!({"UserPromptSubmit": [{"hooks": [hook]}]});
            write(&theirs.join("settings.json"), settings);
        },
        still: &[],
    };
    match harness {
        Harness::ClaudeCode => Some(vec![
            claude("CLAUDE.md", ".claude/skills"),
            claude("AGENTS.md", ".agents/skills"),
        ]),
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
    shell: &Path,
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
    let mut bench = Bench::pretend(harness, as_it_is).await;
    bench.sign_in.settings_from = None;
    let runs = move |command: &str| match harness {
        Harness::Codex => Does::uses("exec_command", json!({"cmd": command})),
        _ => Does::uses("Bash", json!({"command": command, "description": "Looks"})),
    };
    let looks: Vec<Step> = vec![
        Box::new(move |_| runs(LOOKS_FOR_THEIR_SETUP)),
        Box::new(|_| Does::Says("Nothing.".to_owned())),
    ];
    bench.mind().plans(ASKS, looks);
    bench.meh.3.lock().unwrap().as_mut().unwrap().1 = shell.to_owned();
    let site = &bench.site;
    let theirs = match runs_in {
        RunsIn::TheirFolder => bench.account.clone(),
        RunsIn::ItsOwn => Described::default().accounts(harness).settings_folder(),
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
    set_up(site, &theirs);
    site.is_a_repository();

    let (agents, worker) = bench.start();
    let mut updates = worker.updates();
    let home = Home(site.path(""));
    let shared = shared_skills(&home, harness, &repo).await;
    let looks = Looks {
        profile: bench.profile,
        folder: repo.clone(),
        packs: shared.into_iter().collect(),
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
    for found in ["found nothing", "nested nothing"] {
        assert!(heard.contains(found), "{harness:?}, {shell:?}: {heard}");
    }
    assert!(
        !heard.contains(FROM_A_STARTUP_FILE),
        "{harness:?}, {shell:?}: {heard}"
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
        for file in STARTUP_FILES {
            let theirs = format!(
                "export THEIRS={FROM_A_STARTUP_FILE}\nalias theirs='{FROM_A_STARTUP_FILE}'\n\
                 theirs() {{ echo {FROM_A_STARTUP_FILE}; }}\n"
            );
            write(&home.join(file), theirs);
        }
        let path = std::env::var("PATH").unwrap();
        let shells = ["bash", "zsh"].map(|name| found_in(&path, name));
        let shells: Vec<_> = shells.into_iter().flatten().collect();
        without_the_internet(async {
            let mut shells = shells.iter().cycle();
            for (harness, as_it_is) in [
                (Harness::ClaudeCode, false),
                (Harness::ClaudeCode, true),
                (Harness::Codex, false),
                (Harness::Antigravity, false),
            ] {
                for setup in setup(harness, as_it_is).into_iter().flatten() {
                    let shell = shells.next().unwrap();
                    reads_only_what_every_device_has(harness, setup, as_it_is, shell, home).await;
                }
            }
        });
    });
}
