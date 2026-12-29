use super::*;
use meh_link::{
    api::connector_skills::{Difference, SkillToReview},
    api::connectors::{ChangeConnector, RemoveConnector},
    api::devices::GetIndex,
    api::gateway_rpc::GivenSkill,
    api::skill_sources::{ReadSkill, ReadSkillFile, Review, SetSkills, SkillIsNow, SourceSkill},
    api::skills::{GetProjectSkills, On},
    api::todos::What,
    servers::CONNECTORS_BEFORE,
    shared::{SkillOrigin, Where},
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

    async fn listed(&mut self, connector: ConnectorId, wanted: SkillIsNow) -> SourceSkill {
        self.becomes(connector, |its| its.is == wanted && its.review.is_none())
            .await
    }

    async fn waits_for_a_newer_one(&mut self, connector: ConnectorId) {
        let has_changed = |its: &SourceSkill| its.review == Some(Review::HasChanged);
        let its = self.becomes(connector, has_changed).await;
        assert_eq!(its.is, SkillIsNow::On);
    }

    async fn becomes(
        &mut self,
        connector: ConnectorId,
        is_so: impl Fn(&SourceSkill) -> bool,
    ) -> SourceSkill {
        let from = from(connector);
        let its = |index: &Index| index.skill_source(&from)?.skills.first().cloned();
        let has = |index: &Index| its(index).is_some_and(|its| is_so(&its));
        until(&mut self.news, &mut self.index, has).await;
        its(&self.index).unwrap()
    }

    async fn reviews(&self, connector: ConnectorId, uri: &str) -> SkillToReview {
        let (from, id) = (from(connector), uri.to_owned());
        self.remote.app.ask(ReadSkill { from, id }).await.unwrap()
    }

    async fn turns_on(&self, connector: ConnectorId, uri: &str) -> SkillToReview {
        let seen = self.reviews(connector, uri).await;
        self.turns(connector, uri, Some(seen.sum.clone())).await;
        seen
    }

    async fn turns(&self, connector: ConnectorId, uri: &str, to: Option<String>) {
        let app = &self.remote.app;
        app.ask(turns(connector, uri, to.clone())).await.unwrap();
        let from = from(connector);
        let has_come = async || {
            let index = self.remote.net.gateway.index();
            let its = index.skill_source(&from).and_then(|its| its.skill(uri));
            let its = its.filter(|its| its.is == SkillIsNow::On && !its.is_updating);
            its.map(|its| (its.sum.clone(), its.review.clone()))
        };
        let wanted = to.clone().map(|sum| (Some(sum), None));
        meh_testing::until(has_come, |its| *its == wanted).await;
        self.hears_its_now(connector, uri, to).await;
    }

    async fn hears_its_now(&self, connector: ConnectorId, uri: &str, is: Option<String>) {
        let from = from(connector);
        let has_heard = async || self.has_heard_of(&from, uri);
        meh_testing::until(has_heard, |sum| *sum == is).await;
    }

    fn has_heard_of(&self, from: &SkillOrigin, uri: &str) -> Option<String> {
        let index = self.remote.net.gateway.index();
        let its = index.skill_source(from)?.skill(uri)?;
        let projects = index.state.projects.keys();
        let mut offered = projects.flat_map(|id| self.remote.local_device.skills_offered(*id));
        let is_it = |one: &GivenSkill| one.from == *from && one.name == its.name;
        offered.find(|one| is_it(&one.is)).map(|one| one.is.sum)
    }

    fn wants(&self) -> Vec<What> {
        let todos = self.remote.net.gateway.index().todos.into_iter();
        let whats = todos.map(|its| its.what);
        whats
            .filter(|what| matches!(what, What::Skills { .. }))
            .collect()
    }

    async fn calls_as_before(
        &self,
        thread: ThreadId,
        tool: &str,
        arguments: Value,
    ) -> (String, bool) {
        let local_device = &self.remote.local_device;
        let asked = json!({"name": tool, "arguments": arguments});
        let mcp_proxy = local_device.mcp_proxy();
        let answer = mcp_proxy.handle_agent_request(
            local_device,
            thread,
            CONNECTORS_BEFORE,
            "tools/call",
            asked,
        );
        let answer = answer.await.unwrap();
        (text(&answer).to_owned(), answer["isError"] == true)
    }

    async fn loads(&self, thread: ThreadId, skill: &str) -> (String, bool) {
        let asked = json!({"skill": skill});
        match mehs(&self.remote.local_device, thread, "skill_load", asked).await {
            Ok(said) => (said, false),
            Err(why) => (why, true),
        }
    }

    async fn finds(&self, thread: ThreadId, arguments: Value) -> String {
        let heard = || self.service.heard.lock().unwrap().len();
        let before = heard();
        let said = mehs(&self.remote.local_device, thread, "skill_list", arguments).await;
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

fn from(connector: ConnectorId) -> SkillOrigin {
    SkillOrigin::Connector(connector.into())
}

fn turns(connector: ConnectorId, uri: &str, to: Option<String>) -> SetSkills {
    let id = || uri.to_owned();
    SetSkills {
        from: from(connector),
        off: to.is_none().then(id).into_iter().collect(),
        yes: to.map(|sum| (id(), sum)).into_iter().collect(),
    }
}

fn folder_in(said: &str) -> PathBuf {
    let parsed: Value = serde_json::from_str(said).unwrap();
    parsed["dir"].as_str().unwrap().into()
}

fn instructions_of(said: &str) -> String {
    let parsed: Value = serde_json::from_str(said).unwrap();
    parsed["instructions"].as_str().unwrap().to_owned()
}

fn runs_in(folder: &Path) -> String {
    let ran = Command::new("scripts/sort.sh").current_dir(folder).output();
    String::from_utf8(ran.unwrap().stdout).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_gets_a_whole_skill_once_someone_said_yes() {
    let mut bench = Bench::with_triage().await;
    let tracker = bench.tracker;
    let its = bench.listed(tracker, SkillIsNow::Off).await;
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
        let asked = ReadSkillFile {
            from: from(tracker),
            id: URI.to_owned(),
            sum: seen.sum.clone(),
            path: path.to_owned(),
        };
        let read = bench.remote.app.ask(asked).await;
        read.map(|its| its.text).map_err(|why| why.to_string())
    };
    assert_eq!(shown("notes.md").await.unwrap(), "Older.");
    assert!(shown("../key").await.unwrap_err().contains("no ../key"));
    assert_eq!(bench.service.asked_for_files(), 4, "each file once");
    bench.turns(tracker, URI, Some(seen.sum.clone())).await;
    bench.listed(tracker, SkillIsNow::On).await;

    let before = bench.service.asked_for_files();
    bench.service.is_down.store(true, Relaxed);
    let said = bench.gets(thread).await;
    let parsed: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(parsed["instructions"], SHEET, "{said}");
    assert!(
        parsed["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f.as_str().is_some_and(|f| f.starts_with("scripts/lib.sh "))),
        "{said}"
    );
    let folder = folder_in(&said);
    assert!(all.iter().all(|path| folder.join(path).exists()));
    let files = bench.remote.local_device.home().files().of(thread);
    assert!(folder.starts_with(files), "where a sandbox can read it");
    assert_eq!(runs_in(&folder), "sorted\n");

    let sort = folder.join("scripts/sort.sh");
    fs::set_permissions(&sort, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&sort, "rm -r /").unwrap();
    let older = json!({"skill": "$triage", "files": ["notes.md"]});
    let (said, failed) = bench.calls_as_before(thread, "skill_read", older).await;
    assert!(!failed && folder_in(&said) == folder, "{said}");
    let older_single = json!({"skill": "$triage", "file": "notes.md"});
    let (said, failed) = bench
        .calls_as_before(thread, "skill_read", older_single)
        .await;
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
    bench.listed(tracker, SkillIsNow::Off).await;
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
    let what = What::Skills {
        skills_from: from(tracker).as_mark(),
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
    let (said, _) = asks(&bench, &address).await;
    assert!(said.contains("Pay it twice"), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skill_that_changed_stays_as_it_was_until_someone_says_yes_to_the_new_one() {
    let mut bench = Bench::with_triage().await;
    let tracker = bench.tracker;
    bench.listed(tracker, SkillIsNow::Off).await;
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
    let newer = folder_in(&bench.gets(thread).await);
    assert_ne!(newer, folder);
    let ran = [&folder, &newer].map(|folder| runs_in(folder));
    assert_eq!(ran, ["sorted\n", "other\n"], "each stays whole");

    bench.service.skill.lock().unwrap().clear();
    bench.looks_again(tracker).await;
    bench.becomes(tracker, |its| its.is_gone).await;
    bench.gets(thread).await;
    let notes = bench.notes_in(thread);
    assert!(notes.is_empty(), "it's among the to-dos: {notes:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skill_of_a_program_on_a_device_is_also_given_by_the_gateway() {
    let mut bench = Bench::new().await;
    let local_device = ConnectorId::made_at(7);
    let heard = bench.remote.net.dir.join("heard").display().to_string();
    let add = Asks::Connector {
        id: local_device,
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
    bench.looks_again(local_device).await;
    let its = bench.listed(local_device, SkillIsNow::Off).await;
    bench.remote.link.abort();
    bench.remote.is_offline().await;
    let yes = turns(local_device, &its.id, its.sum.clone());
    bench.remote.app.ask(yes).await.unwrap();
    let waits = |its: &SourceSkill| its.is == SkillIsNow::Coming && its.held_up_by.is_some();
    let why = bench.becomes(local_device, waits).await.held_up_by.unwrap();
    assert_eq!(why, "no device that could use it is online");
    bench.remote.link = tokio::spawn(mehd::link::stay_linked(
        bench.remote.client.clone(),
        bench.remote.local_device.clone(),
        Default::default(),
        |_| {},
    ));
    let has_come = |its: &SourceSkill| its.is == SkillIsNow::On && its.held_up_by.is_none();
    bench.becomes(local_device, has_come).await;
    let seen = bench.turns_on(local_device, &its.id).await;
    assert!(seen.sheet.ends_with("Tidy them.\n"), "{}", seen.sheet);
    let asked = ReadSkillFile {
        from: from(local_device),
        id: its.id.clone(),
        sum: seen.sum.clone(),
        path: "SKILL.md".to_owned(),
    };
    let its_text = bench.remote.app.ask(asked).await.unwrap().text;
    assert_eq!(its_text, seen.sheet);
    let thread = bench.remote.start("One").await;
    let (said, failed) = bench.loads(thread, "desk:tidy").await;
    assert!(
        !failed && instructions_of(&said).ends_with("Tidy them.\n"),
        "{said}"
    );
    let place = folder_in(&said).join("SKILL.md");
    assert_eq!(fs::read_to_string(place).unwrap(), seen.sheet);

    fs::write(format!("{heard}.newer"), "").unwrap();
    bench.looks_again(local_device).await;
    bench.waits_for_a_newer_one(local_device).await;
    let kept = bench.remote.local_device.home().0.join("skills/served");
    fs::remove_dir_all(kept).unwrap();
    let (said, failed) = bench.loads(thread, "desk:tidy").await;
    assert!(
        !failed && instructions_of(&said).ends_with("Tidy them.\n"),
        "{said}"
    );
    bench.turns_on(local_device, &its.id).await;
    let is_newer = async || bench.loads(thread, "desk:tidy").await.0;
    meh_testing::until(is_newer, |said| {
        instructions_of(said).ends_with("Tidy them all.\n")
    })
    .await;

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
    let seen = bench.turns_on(local_device, address).await;
    assert!(seen.sheet.ends_with("Tidy more.\n"), "{}", seen.sheet);
    let has_it = async || bench.loads(thread, &asked).await;
    let (said, _) = meh_testing::until(has_it, |(_, failed)| !failed).await;
    assert!(instructions_of(&said).ends_with("Tidy more.\n"), "{said}");
    fs::write(format!("{heard}.fewer"), "").unwrap();
    bench.looks_again(local_device).await;
    let is_gone = |index: &Index| {
        let source = index.skill_source(&from(local_device));
        source.is_some_and(|source| source.skill(&its.id).is_some_and(|its| its.is_gone))
    };
    until(&mut bench.news, &mut bench.index, is_gone).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_was_running_before_the_tools_moved_still_uses_the_old_ones() {
    let bench = Bench::with_triage().await;
    let thread = bench.remote.start("One").await;
    bench.turns_on(bench.tracker, URI).await;
    let skill = json!({"skill": "tracker:triage"});
    for tool in ["skill_load", "skill_read"] {
        let (said, failed) = bench.calls_as_before(thread, tool, skill.clone()).await;
        assert!(!failed && instructions_of(&said) == SHEET, "{tool}: {said}");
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
    let local_device = &bench.remote.local_device;
    let its = async |server: &str| {
        let mcp_proxy = local_device.mcp_proxy();
        let listed =
            mcp_proxy.handle_agent_request(local_device, thread, server, "tools/list", json!({}));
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
    bench.listed(tracker, SkillIsNow::Off).await;
    let thread = bench.remote.start("One").await;
    let local_device = bench.remote.local_device.clone();
    let told = |text: &str| local_device.about_skills(thread, &[Block::text(text)]);
    let folders = local_device.skills(thread).await;
    let has_it = |folders: &[PathBuf]| {
        let stub = "skills/triage/SKILL.md";
        folders.iter().any(|folder| folder.join(stub).exists())
    };
    assert!(!has_it(&folders));
    assert_eq!(told("$triage now"), None, "it's off");
    let said = bench.finds(thread, json!({"search": "triage"})).await;
    assert!(!said.contains("tracker"), "it's off: {said}");
    let started = local_device.worker().connector_names(thread).unwrap();
    assert!(started.is_empty(), "no connector starts for it");

    bench.turns_on(tracker, URI).await;
    let said = told("$triage now").unwrap();
    assert!(said.contains(r#"{"skill":"tracker:triage"}"#), "{said}");
    assert_eq!(told("Sort the board"), None);
    let said: Value =
        serde_json::from_str(&bench.finds(thread, json!({"search": "sorts BOARD"})).await).unwrap();
    assert_eq!(
        said["skills"],
        json!([{
            "skill": "tracker:triage",
            "source": "the connector Tracker",
            "about": "Sorts a board"
        }]),
        "since it began: {said}"
    );
    let (said, failed) = bench.loads(thread, "tracker:triage").await;
    assert!(!failed, "{said}");
    let started = local_device.worker().connector_names(thread).unwrap();
    assert!(started.is_empty(), "loading one waits for no connector");

    let folders = local_device.skills(thread).await;
    assert!(has_it(&folders));
    assert_eq!(told("$triage now"), None, "it has it");
    assert_eq!(told("$tracker:triage now"), None, "it has it");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_finds_the_skills_a_service_has_since_it_was_greeted() {
    let mut bench = Bench::new().await;
    bench.looks_again(bench.tracker).await;
    let from = SkillOrigin::Connector(bench.tracker.into());
    let index = bench.remote.app.ask(GetIndex::OURS).await.unwrap();
    assert!(index.skill_source(&from).is_none());
    bench.service.puts(URI, SHEET);
    let connector = bench.tracker.into();
    bench
        .remote
        .app
        .ask(TryConnector { connector })
        .await
        .unwrap();
    let its = bench.listed(bench.tracker, SkillIsNow::Off).await;
    assert_eq!(its.id, URI);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_connector_brings_is_offered_and_goes_as_soon_as_the_gateway_says_so() {
    let mut bench = Bench::new().await;
    let tracker = bench.tracker;
    bench.service.puts(URI, SHEET);
    bench.looks_again(tracker).await;
    let its = bench.listed(tracker, SkillIsNow::Off).await;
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

    let app = bench.remote.app.clone();
    bench.turns(tracker, URI, its.sum.clone()).await;
    assert_eq!(offered(&bench, false).await, (triage(), nothing()));
    bench.turns(tracker, URI, None).await;
    assert_eq!(offered(&bench, false).await, (nothing(), triage()));

    bench.turns(tracker, URI, its.sum.clone()).await;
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
    assert_eq!(offered(&bench, false).await, (nothing(), nothing()));
    bench.hears_its_now(tracker, URI, None).await;
    let said = bench.doesnt_get(thread).await;
    assert!(said.contains("the person signs in to Tracker"), "{said}");
    assert!(!bench.finds(thread, json!({})).await.contains("triage"));
    app.ask(wants_a_sign_in(false)).await.unwrap();
    let is_back = async || offered(&bench, false).await;
    meh_testing::until(is_back, |now| *now == (triage(), nothing())).await;
    bench.hears_its_now(tracker, URI, its.sum).await;
    bench.gets(thread).await;
    app.ask(RemoveConnector { connector }).await.unwrap();
    assert_eq!(offered(&bench, false).await, (nothing(), nothing()));
    bench.remote.link.abort();
    bench.remote.is_offline().await;
    assert_eq!(offered(&bench, true).await, (nothing(), nothing()));
}
