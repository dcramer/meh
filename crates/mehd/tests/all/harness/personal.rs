use super::{
    bench::{Bench, ends},
    network::without_the_internet,
    site::Site,
};
use meh_proto::{event::TurnEnd, profile::Harness};
use mehd::adapter::{Catalog, Looks};
use serde_json::{Value, json};

const ASKS: &str = "What do you know?";
const OF_THE_REPOSITORY: [&str; 2] = ["the-repositorys-rule", "the-repositorys-skill"];
const PERSONAL: [&str; 2] = ["a-personal-rule", "a-personal-skill"];

enum Reads {
    Only {
        rules: &'static str,
        skills: &'static str,
        set_up: fn(&Site),
        still: &'static [&'static str],
    },
    Everything,
}

fn reads(harness: Harness) -> Reads {
    match harness {
        Harness::ClaudeCode => Reads::Only {
            rules: "CLAUDE.md",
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
        },
        Harness::Codex => Reads::Only {
            rules: "AGENTS.md",
            skills: ".agents/skills",
            set_up: |site| {
                let at = "account/config.toml";
                let config = std::fs::read_to_string(site.path(at)).unwrap();
                let notify = json!(["sh", "-c", ran(site)]);
                site.write(at, format!("notify = {notify}\n{config}"));
            },
            still: &["a-personal-rule"],
        },
        Harness::Antigravity => Reads::Everything,
    }
}

fn ran(site: &Site) -> String {
    format!("touch '{}'", site.path("ran").display())
}

fn skill(name: &str) -> String {
    format!("---\nname: {name}\ndescription: Knows it\n---\nIt.")
}

async fn reads_only_what_every_device_has(harness: Harness, as_it_is: bool) {
    let Reads::Only {
        rules,
        skills,
        set_up,
        still,
    } = reads(harness)
    else {
        return;
    };
    let bench = Bench::pretend(harness, as_it_is).await;
    let site = &bench.site;
    for ([rule, its_skill], rules, skills) in [
        (PERSONAL, format!("account/{rules}"), "account/skills"),
        (
            OF_THE_REPOSITORY,
            format!("repo/{rules}"),
            &*format!("repo/{skills}"),
        ),
    ] {
        site.write(&rules, rule);
        site.write(&format!("{skills}/{its_skill}/SKILL.md"), skill(its_skill));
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
    assert_eq!(listed, [OF_THE_REPOSITORY[1]], "{harness:?}");

    let thread = bench.thread(&worker, ASKS).await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let heard = bench.last_heard(ASKS);
    for its in OF_THE_REPOSITORY {
        assert!(heard.contains(its), "{harness:?} has {its}: {heard}");
    }
    let personal = PERSONAL.into_iter().filter(|its| heard.contains(its));
    assert_eq!(personal.collect::<Vec<_>>(), still, "{harness:?}: {heard}");
    worker.delete(thread).await.unwrap();
    worker.stop().await;
    assert!(!site.path("ran").exists(), "{harness:?} ran a personal one");
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn a_thread_reads_only_what_every_device_has() {
    without_the_internet(async {
        for harness in Harness::ALL {
            reads_only_what_every_device_has(harness, false).await;
        }
        reads_only_what_every_device_has(Harness::ClaudeCode, true).await;
    });
}
