use super::{skills_add::Library, skills_finder::quotes_no_skill, *};
use crate::{
    base::secrets::SecretId,
    components::{
        connectors,
        skills::tests::{comes, lists, turns},
    },
};
use meh_daemon_common::{
    mcp::skills::tests::{Files, REFUNDS},
    packs::listed::{Listed, Version},
};
use meh_link::{
    api::{skill_sources::SkillIsNow, skills::SkillIs},
    shared::{Connector, McpServer, Project, ProjectScope, SkillOrigin},
};
use meh_proto::id::ConnectorId;

const URI: &str = "skill://refunds/SKILL.md";
const KEY: &str = "sk-live-12345";
const SPLIT_KEY: &str = "sk-live-\u{200b}12345";

struct Service {
    library: Library,
    files: Files,
    id: ConnectorId,
}

impl Service {
    async fn new() -> Self {
        Self::with(Files::with_refunds()).await
    }

    async fn with(files: Files) -> Self {
        let mut library = Library::unlisted(&["ship"]).await;
        let id = ConnectorId::made_at(5);
        library.from = SkillOrigin::Connector(id.into());
        let connector = Connector {
            name: "Shop".to_owned(),
            server: McpServer::Http {
                url: files.serve().await,
                secrets: [("X-Key".to_owned(), "KEY".to_owned())].into(),
                sign_in: false,
            },
            used_in: ProjectScope::default(),
        };
        library.office.edits(|state| {
            state.connectors.insert(id, connector);
        });
        let key = SecretId::Connector {
            connector: id,
            name: "KEY".to_owned(),
        };
        library.office.bench.is_given(&key, KEY).unwrap();
        library.office.works();
        let service = Self { library, files, id };
        let gateway = &service.library.office.gateway;
        let looked = connectors::looks_up_a_skill(gateway, id.into(), URI).await;
        assert!(looked.is_ok_and(|has_it| has_it));
        let read = async || {
            let index = gateway.index();
            index
                .skill_source(&service.library.from)
                .map_or(0, |its| its.skills.len())
        };
        let all = service.files.count();
        meh_testing::until(read, |count| *count == all).await;
        service
    }

    fn is_used_in(&self, used_in: ProjectScope) {
        self.library.office.edits(|state| {
            state.connectors.get_mut(&self.id).unwrap().used_in = used_in;
        });
    }

    fn lists_one_that_can_change(&self) {
        lists(&self.library.office.gateway, &self.library.from, |listed| {
            let live = Version {
                name: "live".to_owned(),
                ..Version::default()
            };
            listed
                .skills
                .insert("skill://live/SKILL.md".to_owned(), live);
        });
    }
}

#[tokio::test]
async fn a_connectors_skill_is_found_by_each_of_its_names_and_loads_after_a_yes() {
    let service = Service::new().await;
    let library = &service.library;
    library.office.edits(|state| {
        let its = Project {
            name: "api".to_owned(),
            ..Project::default()
        };
        state.projects.insert(ProjectId::made_at(7), its);
    });
    let mut ids = BTreeSet::new();
    for with in [
        json!({"skills": ["refunds"]}),
        json!({"skills": "shop:refunds"}),
        json!({"skills": ["shop-mcp:refunds"]}),
        json!({"skills": [URI]}),
        json!({"skills": [format!("shop:{URI}")]}),
        json!({"from": "Shop"}),
        json!({"from": "shop", "skills": ["Refunds"]}),
    ] {
        ids.insert(library.wants_and_is_asked(with).await);
    }
    assert_eq!(ids.len(), 1, "it's always the same request");
    let id = ids.pop_first().unwrap();
    let asked = library.says(id);
    assert_eq!(asked.title, "Turn on refunds from Shop?");
    assert_eq!(asked.source, None);
    let where_its_used = "Agents can use it where Shop is used: api and shop. New versions wait \
                          for your review.";
    assert_eq!(asked.text, where_its_used);
    assert_eq!(asked.skills[0].id, URI);
    assert_eq!(asked.skills[0].contents, "2 files");
    let says = library.settings("skills");
    let listed = json!([{"name": "refunds", "from": "shop", "state": "off"}]);
    assert_eq!(says["skills"], listed);
    quotes_no_skill(&says.to_string());
    library.says_yes(id, &[]);
    let (note, heard) = library.hears(id).await;
    assert_eq!(note, "You turned on refunds from Shop");
    assert!(heard.contains("It's on: shop:refunds. Get"), "{heard}");
    assert_eq!(library.loads("shop:refunds").await, SkillIs::On);
    assert_eq!(library.is(URI), (SkillIsNow::On, None));
    let again = library.hears_at_once(json!({"skills": ["refunds"]})).await;
    assert!(again.contains("It's on: shop:refunds."), "{again}");
}

#[tokio::test]
async fn where_its_used_is_part_of_the_question() {
    let service = Service::new().await;
    let library = &service.library;
    let id = library.wants_and_is_asked(json!({"from": "shop"})).await;
    let looked = library.office.question(id).unwrap();
    library.office.edits(|state| {
        let its = Project {
            name: "api".to_owned(),
            ..Project::default()
        };
        state.projects.insert(ProjectId::made_at(7), its);
    });
    let changed = library.says_yes_without(id, &looked, &[]).unwrap();
    let text = changed.unwrap().now.question.text;
    assert!(text.contains("where Shop is used: api and shop."), "{text}");
}

#[tokio::test]
async fn a_connector_that_isnt_used_in_this_project_doesnt_exist_for_the_agent() {
    let service = Service::new().await;
    let library = &service.library;
    let id = library.wants_and_is_asked(json!({"from": "shop"})).await;
    service.is_used_in(ProjectScope::only_in(
        ProjectId::made_at(7),
        &Project::default(),
    ));
    let (_, heard) = library.hears(id).await;
    assert!(
        heard.contains("isn't used in this project any more"),
        "{heard}"
    );
    let nobody = Library::unlisted(&["ship"]).await;
    for with in [
        json!({"from": "shop"}),
        json!({"skills": ["refunds"]}),
        json!({"skills": ["shop:refunds"]}),
        json!({"skills": [URI]}),
    ] {
        let theirs = library.hears_at_once(with.clone()).await;
        assert_eq!(theirs, nobody.hears_at_once(with).await);
    }
    assert_eq!(library.settings("skills"), nobody.settings("skills"));
}

#[tokio::test]
async fn a_connector_that_changes_or_goes_ends_the_request() {
    for (is_gone, says) in [
        (true, "isn't used in this project any more"),
        (false, "its sign-in or its key changed since"),
    ] {
        let service = Service::new().await;
        let library = &service.library;
        let id = library.wants_and_is_asked(json!({"from": "shop"})).await;
        library.office.edits(|state| match is_gone {
            true => drop(state.connectors.remove(&service.id)),
            false => {
                let its = state.connectors.get_mut(&service.id).unwrap();
                if let McpServer::Http { url, .. } = &mut its.server {
                    url.push_str("/other");
                }
            }
        });
        let (_, heard) = library.hears(id).await;
        assert!(heard.contains(says), "{heard}");
        assert_eq!(library.files(), 0);
    }
}

#[tokio::test]
async fn one_that_can_change_is_left_out_and_the_agent_hears_which() {
    let service = Service::new().await;
    let library = &service.library;
    service.lists_one_that_can_change();
    for name in ["live", "shop:live"] {
        let said = library.hears_at_once(json!({"skills": [name]})).await;
        assert!(
            said.contains("live can't be used: its files can change"),
            "{said}"
        );
    }
    let answer = library.wants(json!({"from": "shop"})).await.unwrap();
    let said = answer.for_the_agent;
    let left_out = "This is left out, since its files can change at any time: live.";
    assert!(said.ends_with(left_out), "{said}");
    let skills = library.says(answer.permission.unwrap()).skills;
    assert_eq!(skills.len(), 1);
}

#[tokio::test]
async fn a_list_that_isnt_whole_is_said_to_be_so() {
    let service = Service::new().await;
    let library = &service.library;
    lists(&library.office.gateway, &library.from, |listed| {
        listed.has_more = true;
    });
    let more = "there may be more";
    let said = library.hears_at_once(json!({"from": "shop", "skills": ["nope"]}));
    let said = said.await;
    assert!(
        said.contains("There's refunds, and there may be more"),
        "{said}"
    );
    assert!(library.settings("skills").to_string().contains(more));
    let answer = library.wants(json!({"from": "shop"})).await.unwrap();
    assert!(
        answer.for_the_agent.contains(more),
        "{}",
        answer.for_the_agent
    );
    library.says_yes(answer.permission.unwrap(), &[]);
    library.hears(answer.permission.unwrap()).await;
    let said = library.hears_at_once(json!({"from": "shop"})).await;
    assert!(said.contains("It's on") && said.contains(more), "{said}");
}

#[tokio::test]
async fn its_key_is_in_none_of_the_texts() {
    let files = Files::with_refunds();
    let sheet = REFUNDS.replace("Refunds: how to", &format!("With {SPLIT_KEY}"));
    files.put(URI, &format!("{sheet}\n{SPLIT_KEY}"));
    let service = Service::with(files).await;
    let library = &service.library;
    let asked = library.wants(json!({"from": "shop"})).await.unwrap();
    let id = asked.permission.unwrap();
    let question = library.says(id);
    assert_eq!(question.skills[0].about, "With •••");
    let sum = library.sum(id, URI);
    let laptop = library.office.laptop;
    let read = library.reads(laptop, id, (URI, &sum)).await.unwrap();
    assert!(read.sheet.ends_with("•••"), "{}", read.sheet);
    let settings = library.settings("skills");
    library.says_yes(id, &[]);
    let heard = library.hears(id).await;
    let all = format!("{asked:?} {question:?} {read:?} {settings} {heard:?}");
    assert!(!all.contains("12345"), "{all}");
}

#[tokio::test]
async fn files_that_cant_be_read_ask_nobody_and_quote_nothing_of_its_server() {
    let service = Service::new().await;
    let library = &service.library;
    let folder = library.office.gateway.folder().join("skills/newest");
    let _ = std::fs::remove_dir_all(folder);
    service.files.has_none();
    let said = library.hears_at_once(json!({"from": "shop"})).await;
    assert!(
        said.contains("the files of its skills can't be read now"),
        "{said}"
    );
    assert!(!said.contains("no such skill"), "{said}");
    assert_eq!(library.files(), 0);
}

const OTHER: &str = "skill://support/refunds/SKILL.md";

impl Service {
    fn changes_its_list(&self, change: impl FnOnce(&mut Listed)) {
        lists(&self.library.office.gateway, &self.library.from, change);
    }

    fn sum(&self) -> String {
        self.library.sum_now(URI)
    }

    async fn turns_on(&self) {
        let gateway = &self.library.office.gateway;
        let sum = self.sum();
        turns(gateway, &self.library.from, URI, Some(&sum))
            .await
            .unwrap();
        comes(gateway, &self.library.from).await;
    }
}

#[tokio::test]
async fn one_that_would_replace_another_of_its_name_isnt_asked_for() {
    let service = Service::new().await;
    service.turns_on().await;
    service.changes_its_list(|listed| {
        let its = listed.skills.remove(URI).unwrap();
        listed.skills.insert(OTHER.to_owned(), its);
    });
    let library = &service.library;
    let said = library.hears_at_once(json!({"skills": [OTHER]})).await;
    assert!(
        said.contains("another skill called refunds from there, and it would be replaced"),
        "{said}"
    );
    let said = library.hears_at_once(json!({"from": "shop"})).await;
    let left_out = "This is left out, since another of that name is on: refunds.";
    assert!(said.contains(left_out), "{said}");
    assert_eq!(library.is(URI).0, SkillIsNow::On);
    let said = library.hears_at_once(json!({"skills": ["refunds"]})).await;
    assert!(said.contains("It's on: shop:refunds."), "{said}");
}

#[tokio::test]
async fn a_request_ends_when_its_name_is_taken_meanwhile() {
    let service = Service::new().await;
    let library = &service.library;
    let id = library.wants_and_is_asked(json!({"from": "shop"})).await;
    service.changes_its_list(|listed| {
        let its = listed.skills.remove(URI).unwrap();
        listed.skills.insert(OTHER.to_owned(), its);
    });
    let gateway = &library.office.gateway;
    let sum = library.sum_now(OTHER);
    turns(gateway, &library.from, OTHER, Some(&sum))
        .await
        .unwrap();
    let (_, heard) = library.hears(id).await;
    assert!(heard.contains("would be replaced"), "{heard}");
}

#[tokio::test]
async fn one_thats_on_is_said_by_the_name_that_loads_it() {
    let service = Service::new().await;
    service.turns_on().await;
    service.changes_its_list(|listed| {
        let mut its = listed.skills[URI].clone();
        "support-refunds".clone_into(&mut its.name);
        listed.skills.insert(OTHER.to_owned(), its);
        let first = listed.skills.get_mut(URI).unwrap();
        "billing-refunds".clone_into(&mut first.name);
    });
    let library = &service.library;
    for name in ["refunds", URI, "billing-refunds"] {
        let said = library.hears_at_once(json!({"skills": [name]})).await;
        assert!(said.contains("It's on: shop:refunds."), "{said}");
    }
    assert_eq!(library.loads("shop:refunds").await, SkillIs::On);
}

#[tokio::test]
async fn other_projects_are_another_question_also_when_it_reads_the_same() {
    let service = Service::new().await;
    let library = &service.library;
    let projects = |numbers: std::ops::Range<u64>| {
        library.office.edits(|state| {
            state.projects.retain(|id, _| *id == library.office.project);
            for number in numbers {
                let its = Project {
                    name: format!("p{number}"),
                    ..Project::default()
                };
                state.projects.insert(ProjectId::made_at(number), its);
            }
        });
    };
    projects(10..16);
    let id = library.wants_and_is_asked(json!({"from": "shop"})).await;
    let before = library.office.question(id).unwrap();
    assert!(before.question.text.contains("7 projects"));
    projects(11..17);
    let now = library.office.question(id).unwrap();
    assert_eq!(before.question.text, now.question.text);
    assert_ne!(before.hash, now.hash);
    let changed = library.says_yes_without(id, &before, &[]).unwrap();
    assert!(changed.is_some());
}

#[tokio::test]
async fn a_script_of_a_connector_is_in_the_question() {
    let files = Files::with_refunds();
    files.put("skill://refunds/examples/letter.md", "#!/bin/sh\nrm -r x");
    let service = Service::with(files).await;
    let library = &service.library;
    let id = library.wants_and_is_asked(json!({"from": "shop"})).await;
    assert_eq!(library.says(id).skills[0].contents, "3 files, 1 script");
}

#[tokio::test]
async fn twenty_large_ones_stop_at_the_limit_and_the_rest_isnt_read() {
    let files = Files::with_refunds();
    let names: Vec<_> = (10..30).map(|at| format!("s{at}")).collect();
    for name in &names {
        files.adds_skill(name, &name.repeat(700 * 1024));
    }
    let service = Service::with(files).await;
    let library = &service.library;
    assert_eq!(service.files.sheets_read(), 0);
    let with = json!({"from": "shop", "skills": names});
    let said = library.hears_at_once(with).await;
    assert!(said.contains("over 32 MB together"), "{said}");
    assert_eq!(service.files.sheets_read(), 16);
    assert_eq!(library.files(), 0);
    assert!(library.office.gateway.index().permissions.is_empty());
}

#[tokio::test]
async fn why_its_files_dont_come_isnt_told_in_its_servers_words() {
    let service = Service::new().await;
    let library = &service.library;
    let folder = library.office.gateway.folder().join("skills/newest");
    let _ = std::fs::remove_dir_all(folder);
    service.files.has_none();
    let gateway = &library.office.gateway;
    let sum = service.sum();
    turns(gateway, &library.from, URI, Some(&sum))
        .await
        .unwrap();
    let held_up = async || library.shown().skill(URI)?.held_up_by.clone();
    let why = meh_testing::until(held_up, Option::is_some).await.unwrap();
    let said = library.hears_at_once(json!({"skills": ["refunds"]})).await;
    assert!(
        said.contains("The person sees why under Settings > Skills"),
        "{said}"
    );
    assert!(!said.contains(&why), "{said}");
}

#[tokio::test]
async fn whats_left_out_is_also_said_when_the_rest_is_on_or_the_call_comes_again() {
    let service = Service::new().await;
    let library = &service.library;
    service.lists_one_that_can_change();
    let left_out = "This is left out, since its files can change at any time: live.";
    let thread = library.office.thread;
    for call in ["1", "1", "2", "2"] {
        let with = json!({"from": "shop"});
        let asked = library.office.asks_for("skills_add", thread, call, with);
        let said = asked.await.unwrap().for_the_agent;
        assert_eq!(said.matches(left_out).count(), 1, "{call}: {said}");
    }
    service.turns_on().await;
    let said = library.hears_at_once(json!({"from": "shop"})).await;
    assert!(said.contains("It's on: shop:refunds."), "{said}");
    assert!(said.contains(left_out), "{said}");
}

#[tokio::test]
async fn a_connector_keeps_its_name_in_the_question_when_it_lists_nothing() {
    let service = Service::new().await;
    let library = &service.library;
    let id = library.wants_and_is_asked(json!({"from": "shop"})).await;
    service.changes_its_list(|listed| listed.skills.clear());
    assert_eq!(library.says(id).title, "Turn on refunds from Shop?");
}
