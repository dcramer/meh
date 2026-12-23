use super::*;
use meh_link::{
    api::connector_skills::{
        ConnectorSkill, Difference, GetConnectorSkill, GetConnectorSkillFile, SkillToReview,
        Standing, TurnConnectorSkill,
    },
    api::connectors::{ChangeConnector, RemoveConnector},
    api::skills::{GetProjectSkills, On},
    api::todos::What,
    servers::CONNECTORS_BEFORE,
    shared::{SkillsFrom, Where, Whose},
};
use meh_proto::content::Block;
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

const EXTENSION: &str = "io.modelcontextprotocol/skills";
const URI: &str = "skill://triage/SKILL.md";
const UNLISTED: &str = "skill://acme/billing/refunds/SKILL.md";
const REFUNDS: &str = "---\nname: refunds\ndescription: Pays back\n---\nPay it back.\n";
const SHEET: &str = "---\nname: triage\ndescription: Sorts a board\n---\nRun scripts/sort.sh.\n";
const PROGRAM: &str = "#!/bin/sh\n. ./scripts/lib.sh\nsorts\n";
const SORT: &str = "skill://triage/scripts/sort.sh";
const LIBRARY: &str = "skill://triage/scripts/lib.sh";
const NOTES: &str = "skill://triage/notes.md";

impl Service {
    fn puts(&self, uri: &str, content: &str) {
        let mut files = self.skill.lock().unwrap();
        files.insert(uri.to_owned(), content.to_owned());
    }

    pub(super) fn lacks_a_skill(&self, asked: &Value) -> bool {
        let files = self.skill.lock().unwrap();
        let uri = asked["params"]["uri"].as_str().unwrap_or_default();
        asked["method"] == "skills/get" && !files.contains_key(uri)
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
        let entry = |uri: &str| {
            let root = uri.trim_end_matches("SKILL.md");
            let its = files.iter().filter(|(uri, _)| uri.starts_with(root));
            let (name, about) = match uri {
                UNLISTED => ("refunds", "Pays back"),
                _ => ("triage", "Sorts a board"),
            };
            json!({"uri": uri,
                "frontmatter": {"name": name, "description": about},
                "resources": its.map(resource).collect::<Vec<_>>()})
        };
        let uri = asked["params"]["uri"].as_str().unwrap_or_default();
        match asked["method"].as_str()? {
            _ if files.is_empty() => None,
            "initialize" => Some(json!({"protocolVersion": "2025-06-18",
                "capabilities": {"tools": {}, "resources": {}, "extensions": {EXTENSION: {}}},
                "serverInfo": {"name": "tracker", "version": "1"}})),
            "skills/list" => Some(json!({"skills": [entry(URI)]})),
            "skills/get" => Some(json!({"skill": entry(uri)})),
            "resources/read" => {
                let instead = self.sends_instead.lock().unwrap().get(uri).cloned();
                let text = instead.or_else(|| files.get(uri).cloned())?;
                Some(json!({"contents": [{"uri": uri, "text": text}]}))
            }
            _ => None,
        }
    }

    fn asked_for_files(&self) -> usize {
        [URI, SORT, LIBRARY, NOTES]
            .map(|uri| self.reads_of(uri))
            .iter()
            .sum()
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

    async fn waits_for_a_newer_one(&mut self, connector: ConnectorId) {
        let its = |index: &Index| index.connectors.get(&connector)?.skills.first().cloned();
        let waits = |index: &Index| its(index).is_some_and(|its| its.newer_ms.is_some());
        until(&mut self.news, &mut self.index, waits).await;
        assert_eq!(its(&self.index).unwrap().standing, Standing::On);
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

    fn wants(&self) -> Vec<What> {
        let todos = self.remote.net.gateway.index().todos.into_iter();
        let whats = todos.map(|its| its.what);
        whats
            .filter(|what| matches!(what, What::WantedSkills { .. }))
            .collect()
    }

    async fn calls_as_before(
        &self,
        thread: ThreadId,
        tool: &str,
        arguments: Value,
    ) -> (String, bool) {
        let desk = &self.remote.desk;
        let asked = json!({"name": tool, "arguments": arguments});
        let proxy = desk.proxy();
        let answer = proxy.agent(desk, thread, CONNECTORS_BEFORE, "tools/call", asked);
        let answer = answer.await.unwrap();
        (text(&answer).to_owned(), answer["isError"] == true)
    }

    async fn loads(&self, thread: ThreadId, skill: &str) -> (String, bool) {
        let asked = json!({"skill": skill});
        match mehs(&self.remote.desk, thread, "skill_load", asked).await {
            Ok(said) => (said, false),
            Err(why) => (why, true),
        }
    }

    async fn finds(&self, thread: ThreadId, arguments: Value) -> String {
        let heard = || self.service.heard.lock().unwrap().len();
        let before = heard();
        let said = mehs(&self.remote.desk, thread, "skill_list", arguments).await;
        assert_eq!(heard(), before, "no server is asked for it");
        said.unwrap()
    }

    async fn gets(&self, thread: ThreadId) -> String {
        let (said, failed) = self.loads(thread, "tracker:triage").await;
        assert!(!failed, "{said}");
        said
    }

    async fn doesnt_get(&self, thread: ThreadId) -> String {
        let (said, failed) = self.loads(thread, "tracker:triage").await;
        assert!(failed, "{said}");
        said
    }

    async fn with_triage() -> Self {
        let bench = Self::new().await;
        let library = "sorts() { echo sorted; }\n";
        for (uri, content) in [
            (URI, SHEET),
            (SORT, PROGRAM),
            (LIBRARY, library),
            (NOTES, "Older."),
        ] {
            bench.service.puts(uri, content);
        }
        bench.looks_again(bench.tracker).await;
        bench
    }
}

fn folder_in(said: &str) -> PathBuf {
    let place = said.split_once("All its files are in ").unwrap().1;
    place.split_once(". They're read-only").unwrap().0.into()
}

fn runs_in(folder: &Path) -> String {
    let ran = Command::new("scripts/sort.sh").current_dir(folder).output();
    String::from_utf8(ran.unwrap().stdout).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_gets_a_whole_skill_once_someone_said_yes() {
    let mut bench = Bench::with_triage().await;
    let tracker = bench.tracker;
    let its = bench.listed(tracker, Standing::Off).await;
    assert_eq!((&*its.name, &*its.about), ("triage", "Sorts a board"));

    let thread = bench.remote.start("One").await;
    let other = bench.remote.start("Two").await;
    let said = bench.doesnt_get(thread).await;
    assert!(
        said.contains("isn't on. The person has been asked"),
        "{said}"
    );
    assert_eq!(bench.service.asked_for_files(), 0);

    let seen = bench.reviews(tracker, URI).await;
    assert_eq!(seen.sheet, SHEET);
    let paths: Vec<_> = seen.files.iter().map(|file| &*file.path).collect();
    let all = ["SKILL.md", "notes.md", "scripts/lib.sh", "scripts/sort.sh"];
    assert_eq!(paths, all);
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
    assert_eq!(shown("notes.md").await.unwrap(), "Older.");
    assert!(shown("../key").await.unwrap_err().contains("no ../key"));
    assert_eq!(bench.service.asked_for_files(), 2, "only what's looked at");
    bench.turns(tracker, URI, Some(seen.sum.clone())).await;
    bench.listed(tracker, Standing::On).await;

    let before = bench.service.asked_for_files();
    bench.service.is_down.store(true, Relaxed);
    let said = bench.gets(thread).await;
    assert!(said.ends_with(SHEET), "{said}");
    assert!(said.contains("- scripts/: lib.sh"), "{said}");
    let folder = folder_in(&said);
    assert!(all.iter().all(|path| folder.join(path).exists()));
    let files = bench.remote.desk.home().files().of(thread);
    assert!(folder.starts_with(files), "where a sandbox can read it");
    assert_eq!(runs_in(&folder), "sorted\n");

    let sort = folder.join("scripts/sort.sh");
    fs::set_permissions(&sort, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&sort, "rm -r /").unwrap();
    let older = json!({"skill": "$triage", "files": ["notes.md"]});
    let (said, failed) = bench.calls_as_before(thread, "skill_read", older).await;
    assert!(!failed && folder_in(&said) == folder, "{said}");
    assert_eq!(fs::read_to_string(&sort).unwrap(), PROGRAM);
    let its = folder_in(&bench.gets(other).await);
    assert_ne!(its, folder);
    assert_eq!(runs_in(&its), "sorted\n");
    assert_eq!(bench.service.asked_for_files(), before, "from the gateway");
    bench.service.is_down.store(false, Relaxed);

    bench.turns(tracker, URI, None).await;
    let said = bench.doesnt_get(thread).await;
    assert!(
        said.contains("isn't on. The person was asked before"),
        "{said}"
    );
    assert!(bench.wants().is_empty(), "they turned it off themselves");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skill_its_server_doesnt_list_is_found_by_its_address_and_asked_for_once() {
    let mut bench = Bench::with_triage().await;
    let tracker = bench.tracker;
    bench.listed(tracker, Standing::Off).await;
    let thread = bench.remote.start("One").await;
    let asks = async |bench: &Bench, skill: &str| bench.loads(thread, skill).await;
    let address = format!("tracker:{UNLISTED}");

    let (said, failed) = asks(&bench, &address).await;
    assert!(failed && said.contains("there's no skill called"), "{said}");
    assert!(bench.wants().is_empty());

    bench.service.puts(UNLISTED, REFUNDS);
    let (said, failed) = asks(&bench, &address).await;
    assert!(failed, "{said}");
    assert!(
        said.contains("tracker:refunds isn't on. The person has been asked"),
        "{said}"
    );
    assert!(!said.contains("Pay it back"), "{said}");
    assert_eq!(bench.service.reads_of(UNLISTED), 0);
    let whose = SkillsFrom::Connector(tracker.into());
    let what = What::WantedSkills {
        wanted_from: whose.as_mark(),
    };
    assert_eq!(bench.wants(), [what]);
    for skill in [UNLISTED, &address, "tracker:refunds"] {
        let (said, failed) = asks(&bench, skill).await;
        assert!(failed && said.contains("was asked before"), "{said}");
    }
    let (said, failed) = asks(&bench, "refunds").await;
    assert!(
        failed && said.contains("whole name: tracker:refunds"),
        "{said}"
    );

    bench.looks_again(tracker).await;
    assert_eq!(bench.wants(), [what], "a new look keeps it");
    bench.turns_on(tracker, UNLISTED).await;
    let until_its_over = async || bench.wants();
    meh_testing::until(until_its_over, Vec::is_empty).await;
    for skill in [&address, "tracker:refunds"] {
        let (said, failed) = asks(&bench, skill).await;
        assert!(!failed && said.contains("Pay it back"), "{said}");
    }
    bench.looks_again(tracker).await;
    let (said, failed) = asks(&bench, &address).await;
    assert!(!failed, "{said}");

    let other = REFUNDS.replace("Pay it back", "Pay it twice");
    bench.service.puts(UNLISTED, &other);
    bench.looks_again(tracker).await;
    let (said, failed) = asks(&bench, &address).await;
    assert!(!failed && said.contains("Pay it back"), "{said}");
    bench.turns_on(tracker, UNLISTED).await;
    let is_newer = async || asks(&bench, &address).await.0;
    meh_testing::until(is_newer, |said| said.contains("Pay it twice")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skill_that_changed_stays_as_it_was_until_someone_says_yes_to_the_new_one() {
    let mut bench = Bench::with_triage().await;
    let tracker = bench.tracker;
    bench.listed(tracker, Standing::Off).await;
    bench.turns_on(tracker, URI).await;
    let thread = bench.remote.start("One").await;
    let folder = folder_in(&bench.gets(thread).await);

    bench.service.puts(NOTES, "Newer.");
    bench.service.puts(LIBRARY, "sorts() { echo other; }\n");
    bench.looks_again(tracker).await;
    bench.waits_for_a_newer_one(tracker).await;
    let fresh = bench.remote.start("Two").await;
    let its = folder_in(&bench.gets(fresh).await);
    assert_eq!(fs::read_to_string(its.join("notes.md")).unwrap(), "Older.");
    let seen = bench.reviews(tracker, URI).await;
    let since: Vec<_> = seen.files.iter().map(|it| it.since_last_time).collect();
    let (same, differs) = (Difference::Nothing, Difference::Changed);
    assert_eq!(since, [same, differs, differs, same]);

    bench.turns_on(tracker, URI).await;
    let newest = async || folder_in(&bench.gets(thread).await);
    let newer = meh_testing::until(newest, |its| *its != folder).await;
    let ran = [&folder, &newer].map(|folder| runs_in(folder));
    assert_eq!(ran, ["sorted\n", "other\n"], "each stays whole");

    bench.service.skill.lock().unwrap().remove(URI);
    bench.looks_again(tracker).await;
    bench.device_has(tracker, false).await;
    bench.doesnt_get(thread).await;
    let notes = bench.notes_in(thread);
    assert!(notes.is_empty(), "it's among the to-dos: {notes:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skill_of_a_program_on_a_device_is_also_given_by_the_gateway() {
    let mut bench = Bench::new().await;
    let desk = ConnectorId::made_at(7);
    let heard = bench.remote.net.dir.join("heard").display().to_string();
    let add = Asks::Connector {
        id: desk,
        name: "Desk".into(),
        server: McpServer::Command {
            command: "sh".into(),
            args: ["-c", PRETEND, "sh", "skilled", &heard]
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
    let (said, failed) = bench.loads(thread, "desk:tidy").await;
    assert!(!failed && said.ends_with("Tidy them.\n"), "{said}");
    let place = folder_in(&said).join("SKILL.md");
    assert_eq!(fs::read_to_string(place).unwrap(), seen.sheet);

    fs::write(format!("{heard}.newer"), "").unwrap();
    bench.looks_again(desk).await;
    bench.waits_for_a_newer_one(desk).await;
    let kept = bench.remote.desk.home().0.join("skills/served");
    fs::remove_dir_all(kept).unwrap();
    let (said, failed) = bench.loads(thread, "desk:tidy").await;
    assert!(!failed && said.ends_with("Tidy them.\n"), "{said}");
    bench.turns_on(desk, &its.uri).await;
    let is_newer = async || bench.loads(thread, "desk:tidy").await.0;
    meh_testing::until(is_newer, |said| said.ends_with("Tidy them all.\n")).await;

    let (said, failed) = bench.loads(thread, "desk:skill://nope/SKILL.md").await;
    assert!(failed && said.contains("there's no skill called"), "{said}");
    let address = "skill://extra/SKILL.md";
    let asked = format!("desk:{address}");
    let (said, failed) = bench.loads(thread, &asked).await;
    assert!(failed, "{said}");
    assert!(
        said.contains("desk:extra isn't on. The person has been asked"),
        "{said}"
    );
    let is_wanted = async || {
        bench.remote.net.gateway.tick(ages::now_ms());
        bench.wants().len()
    };
    meh_testing::until(is_wanted, |wanted| *wanted == 1).await;
    let seen = bench.turns_on(desk, address).await;
    assert!(seen.sheet.ends_with("Tidy more.\n"), "{}", seen.sheet);
    let has_it = async || bench.loads(thread, &asked).await;
    let (said, _) = meh_testing::until(has_it, |(_, failed)| !failed).await;
    assert!(said.ends_with("Tidy more.\n"), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_was_running_before_the_tools_moved_still_uses_the_old_ones() {
    let bench = Bench::with_triage().await;
    let thread = bench.remote.start("One").await;
    bench.turns_on(bench.tracker, URI).await;
    let skill = json!({"skill": "tracker:triage"});
    for tool in ["skill_load", "skill_read"] {
        let (said, failed) = bench.calls_as_before(thread, tool, skill.clone()).await;
        assert!(!failed && said.ends_with(SHEET), "{tool}: {said}");
    }
    let (found, _) = bench.calls_as_before(thread, "skill_list", json!({})).await;
    assert!(found.contains("tracker:triage"), "{found}");
    let (found, _) = bench
        .calls_as_before(thread, "tracker_find", json!({}))
        .await;
    assert_eq!(found, "through the gateway");

    let refused = bench.ask(thread, "tools/call", call("skill_load")).await;
    assert_eq!(refused.unwrap_err(), "there's no tool called skill_load");
    let tools = bench.tools(thread).await;
    assert!(!tools.iter().any(|tool| tool.starts_with("skill_")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_agents_shortened_names_last_whichever_server_is_asked_first() {
    let bench = Bench::new().await;
    let long = "The one with a name that hardly ends";
    let (connector, _service) = bench.adds_its_own(long).await;
    sets_key(&bench.remote.app, connector, "KEY", KEY).await;
    let thread = bench.remote.start("One").await;
    bench.thread_has(thread, connector, true).await;
    let desk = &bench.remote.desk;
    let its = async |server: &str| {
        let listed = desk.proxy();
        let listed = listed.agent(desk, thread, server, "tools/list", json!({}));
        let listed = listed.await.unwrap();
        let mut names = listed["tools"].as_array().unwrap().iter();
        let name = names.find_map(|tool| {
            let name = tool["name"].as_str().unwrap();
            (name.starts_with("the-one") && name.contains("_find")).then(|| name.to_owned())
        });
        name.unwrap()
    };
    let whole = "the-one-with-a-name-that-hardly-ends_find";
    assert!(its(CONNECTORS).await.len() < whole.len());
    let before = its(CONNECTORS_BEFORE).await;
    assert_eq!(before, whole);
    let (found, failed) = bench.calls_as_before(thread, &before, json!({})).await;
    assert!(!failed && found == "through the gateway", "{found}");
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
    let said = bench.finds(thread, json!({"search": "triage"})).await;
    assert!(!said.contains("tracker"), "it's off: {said}");
    let started = desk.worker().connector_names(thread).unwrap();
    assert!(started.is_empty(), "no connector starts for it");

    bench.turns_on(tracker, URI).await;
    let said = told("$triage now").unwrap();
    assert!(said.contains(r#"{"skill":"tracker:triage"}"#), "{said}");
    assert_eq!(told("Sort the board"), None);
    let said = bench.finds(thread, json!({"search": "sorts BOARD"})).await;
    let entry = "From the connector Tracker:\n- tracker:triage: Sorts a board\n";
    assert!(said.starts_with(entry), "since it began: {said}");
    let (said, failed) = bench.loads(thread, "tracker:triage").await;
    assert!(!failed, "{said}");
    let started = desk.worker().connector_names(thread).unwrap();
    assert!(started.is_empty(), "loading one waits for no connector");

    let folders = desk.skills(thread).await;
    assert!(has_it(&folders));
    assert_eq!(told("$triage now"), None, "it has it");
    assert_eq!(told("$tracker:triage now"), None, "it has it");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_finds_the_skills_a_service_has_since_it_was_greeted() {
    let bench = Bench::new().await;
    let connector = bench.tracker.into();
    let finds = async || {
        let checked = bench.remote.app.ask(TryConnector { connector }).await;
        let skills = checked.unwrap().skills.into_iter();
        skills.map(|its| its.uri).collect::<Vec<_>>()
    };
    bench.looks_again(bench.tracker).await;
    assert!(finds().await.is_empty());
    bench.service.puts(URI, SHEET);
    assert_eq!(finds().await, [URI]);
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
    let wants_a_sign_in = |wants_one| {
        let mut server = bench.service.server();
        if let McpServer::Http { sign_in, .. } = &mut server {
            *sign_in = wants_one;
        }
        ChangeConnector { connector, server }
    };
    let thread = bench.remote.start("One").await;
    bench.gets(thread).await;
    app.ask(wants_a_sign_in(true)).await.unwrap();
    bench.device_has(tracker, false).await;
    assert_eq!(offered(&bench, false).await, (nothing(), nothing()));
    let said = bench.doesnt_get(thread).await;
    assert!(said.contains("the person signs in to Tracker"), "{said}");
    assert!(!bench.finds(thread, json!({})).await.contains("triage"));
    app.ask(wants_a_sign_in(false)).await.unwrap();
    bench.device_has(tracker, true).await;
    assert_eq!(offered(&bench, false).await, (triage(), nothing()));
    bench.gets(thread).await;
    app.ask(RemoveConnector { connector }).await.unwrap();
    assert_eq!(offered(&bench, false).await, (nothing(), nothing()));
    bench.remote.link.abort();
    bench.remote.is_offline().await;
    assert_eq!(offered(&bench, true).await, (nothing(), nothing()));
}
