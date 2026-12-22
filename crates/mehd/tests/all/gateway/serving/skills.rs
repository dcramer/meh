use super::*;
use meh_link::{
    api::connector_skills::{
        ConnectorSkill, Difference, GetConnectorSkill, GetConnectorSkillFile, SkillToReview,
        Standing, TurnConnectorSkill,
    },
    api::connectors::RemoveConnector,
    api::skills::{GetProjectSkills, On},
    shared::{Where, Whose},
};
use meh_proto::content::Block;
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

const EXTENSION: &str = "io.modelcontextprotocol/skills";
const URI: &str = "skill://triage/SKILL.md";
const SHEET: &str = "---\nname: triage\ndescription: Sorts a board\n---\nRun sort.sh.\n";
const PROGRAM: &str = "#!/bin/sh\necho sorted\n";

impl Service {
    fn puts(&self, uri: &str, content: &str) {
        let mut files = self.skill.lock().unwrap();
        files.insert(uri.to_owned(), content.to_owned());
    }

    pub(super) fn has_skills(&self, asked: &Value) -> Option<Value> {
        let files = self.skill.lock().unwrap();
        let resource = |(uri, content): (&String, &String)| {
            let sum = Sha256::digest(content)
                .into_iter()
                .map(|b| format!("{b:02x}"));
            let digest = format!("sha256:{}", sum.collect::<String>());
            json!({"uri": uri, "digest": digest, "size": content.len()})
        };
        let entry = || {
            json!({"uri": URI,
                "frontmatter": {"name": "triage", "description": "Sorts a board"},
                "resources": files.iter().map(resource).collect::<Vec<_>>()})
        };
        let uri = asked["params"]["uri"].as_str().unwrap_or_default();
        match asked["method"].as_str()? {
            _ if files.is_empty() => None,
            "initialize" => Some(json!({"protocolVersion": "2025-06-18",
                "capabilities": {"tools": {}, "resources": {}, "extensions": {EXTENSION: {}}},
                "serverInfo": {"name": "tracker", "version": "1"}})),
            "skills/list" => Some(json!({"skills": [entry()]})),
            "skills/get" => Some(json!({"skill": entry()})),
            "resources/read" => {
                let text = files.get(uri)?;
                Some(json!({"contents": [{"uri": uri, "text": text}]}))
            }
            _ => None,
        }
    }

    fn reads_of(&self, uri: &str) -> usize {
        let heard = self.heard.lock().unwrap();
        let reads = heard.iter().filter(|it| it["method"] == "resources/read");
        reads.filter(|it| it["params"]["uri"] == uri).count()
    }
}

impl Bench {
    async fn looks_again(&self, connector: ConnectorId) {
        let connector = connector.into();
        let joins_one_under_way = TryConnector { connector };
        let begins_after_it = TryConnector { connector };
        for asked in [joins_one_under_way, begins_after_it] {
            self.remote.app.ask(asked).await.unwrap();
        }
    }

    async fn listed(&mut self, connector: ConnectorId, wanted: Standing) -> ConnectorSkill {
        let its = |index: &Index| index.connectors.get(&connector)?.skills.first().cloned();
        let is_so = |standing: Standing| match wanted {
            Standing::Changed { .. } => matches!(standing, Standing::Changed { .. }),
            _ => standing == wanted,
        };
        let has = |index: &Index| its(index).is_some_and(|it| is_so(it.standing));
        until(&mut self.news, &mut self.index, has).await;
        its(&self.index).unwrap()
    }

    async fn reviews(&self, connector: ConnectorId, uri: &str) -> SkillToReview {
        let asked = GetConnectorSkill {
            connector: connector.into(),
            uri: uri.to_owned(),
        };
        self.remote.app.ask(asked).await.unwrap()
    }

    async fn turns_on(&self, connector: ConnectorId, uri: &str) -> SkillToReview {
        let seen = self.reviews(connector, uri).await;
        self.turns(connector, uri, Some(seen.sum.clone())).await;
        seen
    }

    async fn turns(&self, connector: ConnectorId, uri: &str, agreed_to: Option<String>) {
        let whose = Whose::from(connector);
        let is_on = agreed_to.is_some();
        let asked = TurnConnectorSkill {
            connector: whose,
            uri: uri.to_owned(),
            agreed_to,
        };
        self.remote.app.ask(asked).await.unwrap();
        self.device_has(connector, is_on).await;
    }

    async fn device_has(&self, connector: ConnectorId, on: bool) {
        let has = async || {
            let state = self.remote.desk.state();
            state
                .agreed_skills_of(connector.into())
                .any(|(_, its)| its.is_on())
        };
        meh_testing::until(has, |has| *has == on).await;
    }

    async fn reads(&self, thread: ThreadId, skill: &str, file: Option<&str>) -> (String, bool) {
        let asked = json!({"name": "skill_read", "arguments": {"skill": skill, "file": file}});
        let answer = self.ask(thread, "tools/call", asked).await.unwrap();
        (text(&answer).to_owned(), answer["isError"] == true)
    }
}

fn saved_at(told: &str) -> PathBuf {
    let place = told.split_once("Saved as ").unwrap().1;
    place.split_once(".\n").unwrap().0.into()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_gets_a_skill_only_while_whats_in_it_is_what_someone_said_yes_to() {
    let mut bench = Bench::new().await;
    let (tracker, program) = (bench.tracker, "skill://triage/sort.sh");
    bench.service.puts(URI, SHEET);
    bench.service.puts(program, PROGRAM);
    bench.looks_again(tracker).await;
    let its = bench.listed(tracker, Standing::Off).await;
    assert_eq!((&*its.name, &*its.about), ("triage", "Sorts a board"));

    let thread = bench.remote.start("One").await;
    assert!(bench.tools(thread).await.contains(&"skill_read".to_owned()));
    let (said, failed) = bench.reads(thread, "tracker:triage", None).await;
    assert!(failed && said.contains("no skill called"), "{said}");
    assert_eq!(bench.service.reads_of(URI), 0);

    let seen = bench.turns_on(tracker, URI).await;
    assert_eq!(seen.sheet, SHEET);
    let paths: Vec<_> = seen.files.iter().map(|file| &*file.path).collect();
    assert_eq!(paths, ["SKILL.md", "sort.sh"]);
    let shown = async |path: &str| {
        let asked = GetConnectorSkillFile {
            connector: tracker.into(),
            uri: URI.to_owned(),
            sum: seen.sum.clone(),
            path: path.to_owned(),
        };
        let read = bench.remote.app.ask(asked).await;
        read.map(|its| its.text).map_err(|why| why.to_string())
    };
    assert_eq!(shown("sort.sh").await.unwrap(), PROGRAM);
    assert!(shown("../key").await.unwrap_err().contains("no ../key"));
    bench.listed(tracker, Standing::On).await;
    assert_eq!(bench.service.reads_of(program), 1);

    let (said, failed) = bench.reads(thread, "tracker:triage", None).await;
    assert!(!failed && said.contains("Run sort.sh."), "{said}");
    assert!(said.contains("sort.sh"), "{said}");
    let (said, failed) = bench.reads(thread, "$triage", Some("sort.sh")).await;
    assert!(!failed, "{said}");
    let kept = saved_at(&said);
    assert_eq!(fs::read_to_string(&kept).unwrap(), PROGRAM);
    assert_eq!(kept.metadata().unwrap().permissions().mode() & 0o111, 0o111);
    let (said, failed) = bench.reads(thread, "tracker:triage", Some("../key")).await;
    assert!(failed && said.contains("it has no ../key"), "{said}");

    let before = bench.service.reads_of(program);
    bench.reads(thread, "tracker:triage", Some("sort.sh")).await;
    assert_eq!(bench.service.reads_of(program), before);
    fs::write(&kept, "rm -r /").unwrap();
    bench.reads(thread, "tracker:triage", Some("sort.sh")).await;
    assert_eq!(bench.service.reads_of(program), before + 1);
    assert_eq!(fs::read_to_string(&kept).unwrap(), PROGRAM);

    bench.service.puts(program, "#!/bin/sh\necho other\n");
    fs::remove_file(&kept).unwrap();
    for _ in 0..2 {
        let read = bench.reads(thread, "tracker:triage", Some("sort.sh"));
        let (said, failed) = read.await;
        assert!(failed && said.contains("changed"), "{said}");
    }
    assert!(!kept.exists());
    let told = "tracker:triage changed, so it's off until you've looked at it.";
    assert_eq!(bench.notes_in(thread), [told]);
    let standing = Standing::Changed { since_ms: 0 };
    bench.listed(tracker, standing).await;
    bench.device_has(tracker, false).await;

    let seen = bench.turns_on(tracker, URI).await;
    let since: Vec<_> = seen.files.iter().map(|it| it.since_last_time).collect();
    assert_eq!(since, [Difference::Nothing, Difference::Changed]);
    let (said, failed) = bench.reads(thread, "tracker:triage", Some("sort.sh")).await;
    assert!(!failed && said.contains("echo other"), "{said}");

    bench.turns(tracker, URI, None).await;
    let (said, failed) = bench.reads(thread, "tracker:triage", None).await;
    assert!(failed && said.contains("no skill called"), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skill_of_a_program_on_a_device_is_read_there() {
    let mut bench = Bench::new().await;
    let desk = ConnectorId::made_at(7);
    let add = Asks::Connector {
        id: desk,
        name: "Desk".into(),
        server: McpServer::Command {
            command: "sh".into(),
            args: ["-c", PRETEND, "sh", "skilled", "heard"]
                .map(str::to_owned)
                .into(),
            secrets: vec![],
        },
    };
    change(&bench.remote.app, [add]).await;
    bench.looks_again(desk).await;
    let its = bench.listed(desk, Standing::Off).await;
    let seen = bench.turns_on(desk, &its.uri).await;
    assert!(seen.sheet.ends_with("Tidy them.\n"), "{}", seen.sheet);
    let asked = GetConnectorSkillFile {
        connector: desk.into(),
        uri: its.uri.clone(),
        sum: seen.sum.clone(),
        path: "SKILL.md".to_owned(),
    };
    let its_text = bench.remote.app.ask(asked).await.unwrap().text;
    assert_eq!(its_text, seen.sheet);
    let thread = bench.remote.start("One").await;
    let (said, failed) = bench.reads(thread, "desk:tidy", None).await;
    assert!(!failed && said.ends_with("Tidy them.\n"), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_is_told_how_to_get_a_skill_only_if_it_began_without_it() {
    let mut bench = Bench::new().await;
    let tracker = bench.tracker;
    bench.service.puts(URI, SHEET);
    bench.looks_again(tracker).await;
    bench.listed(tracker, Standing::Off).await;
    let thread = bench.remote.start("One").await;
    let desk = bench.remote.desk.clone();
    let told = |text: &str| desk.about_skills(thread, &[Block::text(text)]);
    let folders = desk.skills(thread).await;
    let has_it = |folders: &[PathBuf]| {
        let stub = "skills/triage/SKILL.md";
        folders.iter().any(|folder| folder.join(stub).exists())
    };
    assert!(!has_it(&folders));
    assert_eq!(told("$triage now"), None, "it's off");

    bench.turns_on(tracker, URI).await;
    let said = told("$triage now").unwrap();
    assert!(said.contains(r#"{"skill":"tracker:triage"}"#), "{said}");
    assert_eq!(told("Sort the board"), None);

    let folders = desk.skills(thread).await;
    assert!(has_it(&folders));
    assert_eq!(told("$triage now"), None, "it has it");
    assert_eq!(told("$tracker:triage now"), None, "it has it");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_connector_brings_is_offered_and_goes_as_soon_as_the_gateway_says_so() {
    let mut bench = Bench::new().await;
    let tracker = bench.tracker;
    bench.service.puts(URI, SHEET);
    bench.looks_again(tracker).await;
    let its = bench.listed(tracker, Standing::Off).await;
    let offered = async |bench: &Bench, wait| {
        let of = GetProjectSkills {
            project: bench.remote.project,
            profile: bench.remote.profile,
            on: On(Where::Computer {
                id: bench.remote.worker,
            }),
            wait,
        };
        let there = bench.remote.app.ask(of).await.unwrap();
        let on: Vec<_> = there.skills.into_iter().map(|its| its.name).collect();
        let off: Vec<_> = there.off.into_iter().map(|its| its.name).collect();
        (on.join(" "), off.join(" "))
    };
    let triage = || "tracker:triage".to_owned();
    let nothing = String::new;
    assert_eq!(offered(&bench, true).await, (nothing(), triage()));

    let turn = |agreed_to| TurnConnectorSkill {
        connector: tracker.into(),
        uri: URI.to_owned(),
        agreed_to,
    };
    let app = bench.remote.app.clone();
    app.ask(turn(its.sum.clone())).await.unwrap();
    assert_eq!(offered(&bench, false).await, (triage(), nothing()));
    app.ask(turn(None)).await.unwrap();
    assert_eq!(offered(&bench, false).await, (nothing(), triage()));

    bench.turns(tracker, URI, its.sum).await;
    assert_eq!(offered(&bench, true).await, (triage(), nothing()));
    let connector = tracker;
    app.ask(RemoveConnector { connector }).await.unwrap();
    assert_eq!(offered(&bench, false).await, (nothing(), nothing()));
    bench.remote.link.abort();
    bench.remote.is_offline().await;
    assert_eq!(offered(&bench, true).await, (nothing(), nothing()));
}
