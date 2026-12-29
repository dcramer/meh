use super::{skills_add::Library, *};
use crate::{
    components::skills::tests::{comes, given, turns},
    shared::{github::KnownRepository, repositories},
};
use meh_daemon_common::git_credentials::CredentialSource;
use meh_link::{
    api::{
        settings::Change as Setting,
        skill_sources::{Review, SkillIsNow},
        skills::SkillIs,
    },
    shared::{SignInUse, SkillOrigin},
};
use meh_testing::Committed;

const ITS: &str = "acme/skills";
const TEXT_OF_SKILLS: [&str; 4] = ["For ", "Step ", "Refunds: how to", "Read `more"];

pub fn quotes_no_skill(said: &str) {
    for text in TEXT_OF_SKILLS {
        assert!(!said.contains(text), "{said}");
    }
}

impl Library {
    pub async fn wants(&self, with: Value) -> std::result::Result<PermissionAnswer, String> {
        let call = format!(
            "call {with} {}",
            self.office.gateway.index().permissions.len()
        );
        let thread = self.office.thread;
        self.office
            .asks_for("skills_add", thread, &call, with)
            .await
    }

    pub async fn hears_at_once(&self, with: Value) -> String {
        let answer = self.wants(with).await;
        let said = match answer {
            Ok(answer) => {
                assert_eq!(answer.permission, None, "{}", answer.for_the_agent);
                answer.for_the_agent
            }
            Err(why) => why,
        };
        quotes_no_skill(&said);
        said
    }

    pub async fn wants_and_is_asked(&self, with: Value) -> PermissionId {
        let answer = self.wants(with).await.unwrap();
        quotes_no_skill(&answer.for_the_agent);
        let id = answer.permission;
        id.unwrap_or_else(|| panic!("{}", answer.for_the_agent))
    }

    pub fn says(&self, id: PermissionId) -> Question {
        self.office.question(id).unwrap().question
    }

    pub async fn loads(&self, skill: &str) -> SkillIs {
        let agent = AgentGateway::new(self.office.gateway.clone(), self.office.worker.id);
        let asked = worker_rpc::WantSkill {
            thread: self.office.thread,
            skill: skill.to_owned(),
            was_found: false,
        };
        let said = answers(&agent, asked.into()).await.unwrap();
        quotes_no_skill(&said.to_string());
        serde_json::from_value(said).unwrap()
    }

    pub fn its_project_is_in(&self, group: Option<&str>) {
        let project = self.office.project;
        self.office.edits(|state| {
            let its = state.projects.get_mut(&project).unwrap();
            its.group = group.map(str::to_owned);
        });
    }

    pub fn group(&self) -> Option<Option<String>> {
        let state = &self.office.gateway.index().state;
        state.skills.get(ITS).map(|its| its.group.clone())
    }

    pub fn is_for_another_group(&self) {
        self.office
            .edits(|state| state.skills.get_mut(ITS).unwrap().group = Some("Work".to_owned()));
    }

    pub fn is_private(&self) {
        self.repository.is_only_readable_with(&[("dana", "1")]);
        self.office.gives_git_a_sign_in();
    }

    pub async fn turns_on(&self, name: &str) {
        let sum = self.shown().skill(name).unwrap().sum.clone().unwrap();
        let gateway = &self.office.gateway;
        turns(gateway, &self.from, name, Some(&sum)).await.unwrap();
        comes(gateway, &self.from).await;
    }

    pub fn settings(&self, about: &str) -> Value {
        let agent = AgentGateway::new(self.office.gateway.clone(), self.office.worker.id);
        let said = agent.read_settings(self.office.thread, about).unwrap();
        serde_json::from_str(&said).unwrap()
    }

    pub fn loses_its_files(&self) {
        let folder = self.office.gateway.folder();
        for its in ["skills/newest", "clones"] {
            std::fs::remove_dir_all(folder.join(its)).unwrap();
        }
        self.repository.there().is_gone = true;
    }

    pub fn in_the_bell(&self) -> Vec<String> {
        let shown = self.shown();
        let wanted = shown
            .skills
            .iter()
            .filter(|its| matches!(its.review, Some(Review::Wanted { .. })));
        wanted.map(|its| its.name.clone()).collect()
    }

    pub async fn until_bell(&self, names: &[&str]) {
        let read = async || self.in_the_bell();
        meh_testing::until(read, |now| now == names).await;
    }
}

#[tokio::test]
async fn a_new_repository_is_one_request_one_yes_and_its_skill_loads() {
    for (is_away, is_listed) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut library = match is_listed {
            true => Library::with(&["ship", "tidy"]).await,
            false => Library::unlisted(&["ship", "tidy"]).await,
        };
        library.its_project_is_in(Some("Home"));
        library.office.works();
        let id = library
            .wants_and_is_asked(json!({"from": ITS, "skills": ["ship"]}))
            .await;
        let asked = library.says(id);
        assert_eq!(asked.title, "Turn on ship from Acme/skills?");
        let adds = asked.source.unwrap().detail;
        let says =
            "Also adds Acme/skills to your skills, for projects in Home, with its others off.";
        assert_eq!(adds.contains(says), !is_listed, "{adds}");
        assert_eq!(library.group().is_some(), is_listed);
        if is_away {
            library.office.is_off();
        }
        library.says_yes(id, &[]);
        let (_, heard) = library.hears(id).await;
        assert!(heard.contains("It's on: acme/skills:ship."), "{heard}");
        if is_away {
            library.office.comes_back();
        }
        assert_eq!(library.loads("acme/skills:ship").await, SkillIs::On);
        let group = (!is_listed).then(|| "Home".to_owned());
        assert_eq!(library.group(), Some(group));
        assert_eq!(
            given(&library.office.gateway, library.office.worker.id),
            ["ship"]
        );
        library.looks().await;
        assert_eq!(
            library.is("ship"),
            (SkillIsNow::On, None),
            "also after a look"
        );
        assert_eq!(library.is("tidy"), (SkillIsNow::Off, None));
        let extensions = library
            .office
            .gateway
            .index()
            .state
            .extension_repositories
            .clone();
        assert!(extensions.is_empty());
    }
}

#[tokio::test]
async fn asking_again_for_a_new_repository_is_the_same_request() {
    let library = Library::unlisted(&["ship"]).await;
    let with = json!({"from": ITS});
    let first = library.wants(with.clone()).await.unwrap();
    let again = library
        .office
        .asks_for("skills_add", library.office.thread, "again", with)
        .await;
    assert_eq!(again.unwrap().permission, first.permission);
}

#[tokio::test]
async fn settings_read_lists_names_and_states_but_never_what_a_skill_says() {
    let library = Library::with(&["ship", "tidy"]).await;
    library.turns_on("ship").await;
    let said = library.settings("skills");
    assert_eq!(
        said["skills"],
        json!([
            {"name": "ship", "from": ITS, "state": "on"},
            {"name": "tidy", "from": ITS, "state": "off"},
        ])
    );
    assert_eq!(said["changes"][0]["change"], "skills_add");
    quotes_no_skill(&said.to_string());
    library.is_for_another_group();
    assert_eq!(library.settings("skills")["skills"], json!([]));
}

#[tokio::test]
async fn a_repository_of_another_group_looks_like_one_nobody_has() {
    for is_private in [false, true] {
        for is_on in [false, true] {
            let theirs = Library::with(&["a", "b"]).await;
            if is_on {
                theirs.turns_on("a").await;
            }
            theirs.is_for_another_group();
            let nobodys = Library::unlisted(&["a", "b"]).await;
            let mut answers = vec![];
            let mut ids = vec![];
            for library in [&theirs, &nobodys] {
                if is_private {
                    library.is_private();
                }
                let mut said = vec![];
                for with in [
                    json!({"skills": ["a"]}),
                    json!({"skills": ["acme-skills:a"]}),
                    json!({"from": ITS, "skills": ["nothing"]}),
                    json!({"from": ITS, "skills": ["a", "b"]}),
                ] {
                    let answer = library.wants(with).await;
                    ids.push(answer.as_ref().ok().and_then(|its| its.permission));
                    said.push(answer.map(|its| (its.note, its.for_the_agent)));
                    if is_private && said.len() == 3 {
                        library.person_writes();
                    }
                }
                said.push(Ok((library.settings("skills").to_string(), String::new())));
                answers.push(said);
            }
            assert_eq!(answers[0], answers[1], "{is_private} {is_on}");
            let id = ids[3].unwrap();
            let asked = theirs.says(id);
            assert!(
                asked.text.contains("already, for projects in Work"),
                "{}",
                asked.text
            );
            assert!(
                asked.text.contains("shop, where this was asked"),
                "{}",
                asked.text
            );
            theirs.office.works();
            theirs.says_yes(id, &[]);
            let (_, heard) = theirs.hears(id).await;
            assert!(heard.contains("not used in this project"), "{heard}");
            assert_eq!(theirs.group(), Some(Some("Work".to_owned())));
            let expected = (is_private && !is_on).then_some(SkillIsNow::Off);
            assert_eq!(
                theirs.is("b").0,
                match is_private {
                    true => SkillIsNow::Off,
                    false => SkillIsNow::On,
                }
            );
            assert_eq!(theirs.is("a").0, expected.unwrap_or(SkillIsNow::On));
        }
    }
}

#[tokio::test]
async fn skills_that_are_all_on_in_another_group_are_only_said_after_a_yes() {
    let library = Library::with(&["a"]).await;
    library.turns_on("a").await;
    library.push(&["a"], "2");
    library.is_for_another_group();
    let id = library.wants_and_is_asked(json!({"from": ITS})).await;
    let asked = library.office.question(id).unwrap();
    assert_eq!((asked.format, asked.question.skills.len()), (1, 0));
    assert_eq!(asked.question.title, "Say that you have Acme/skills?");
    assert_eq!(
        asked.question.text,
        "You have Acme/skills already, for projects in Work, and a is turned on there. shop, \
         where this was asked, doesn't get it. Nothing changes: the agent only learns that you \
         have it."
    );
    let before = library.shown();
    library.office.works();
    library.says_yes(id, &[]);
    let (note, heard) = library.hears(id).await;
    assert_eq!(note, "You said that you have Acme/skills");
    assert!(
        heard.contains("It's on, but not used in this project"),
        "{heard}"
    );
    assert_eq!(library.shown(), before, "the version they use stays");
}

#[tokio::test]
async fn a_private_one_joins_only_the_group_of_the_project_that_asked() {
    let library = Library::unlisted(&["a", "b"]).await;
    library.is_private();
    library.its_project_is_in(Some("Home"));
    library.office.works();
    let id = library
        .wants_and_is_asked(json!({"from": ITS, "skills": ["a"]}))
        .await;
    let asked = library.says(id);
    assert_eq!(asked.title, "Look for acme/skills?");
    assert!(
        asked.text.ends_with(
            "If it's there, it joins your skills, for projects in Home, all off, and the agent \
             learns their names."
        ),
        "{}",
        asked.text
    );
    library.says_yes(id, &[]);
    let (_, heard) = library.hears(id).await;
    assert!(heard.contains("It has a and b."), "{heard}");
    quotes_no_skill(&heard);
    assert_eq!(library.group(), Some(Some("Home".to_owned())));
    assert!(
        library
            .office
            .gateway
            .index()
            .state
            .extension_repositories
            .is_empty()
    );
    let id = library
        .wants_and_is_asked(json!({"from": ITS, "skills": ["a"]}))
        .await;
    assert_eq!(library.says(id).title, "Turn on a from acme/skills?");
    library.says_yes(id, &[]);
    library.hears(id).await;
    assert_eq!(library.loads("acme/skills:a").await, SkillIs::On);
    library.its_project_is_in(Some("Work"));
    for about in ["skills", "extensions"] {
        let mut said = library.settings(about);
        said.as_object_mut().unwrap().remove("changes");
        let said = said.to_string().to_lowercase();
        assert!(!said.contains(ITS), "{said}");
    }
    assert_eq!(library.loads("acme/skills:a").await, SkillIs::NotThere);
}

#[tokio::test]
async fn a_look_that_finds_nothing_or_no_skills_adds_nothing() {
    for is_there in [true, false] {
        let library = Library::unlisted(&[]).await;
        library
            .repository
            .commits(&[Committed::File("README.md", "hello")]);
        library.is_private();
        library.repository.there().is_gone = !is_there;
        library.office.works();
        let id = library.wants_and_is_asked(json!({"from": ITS})).await;
        library.says_yes(id, &[]);
        let (_, heard) = library.hears(id).await;
        let says = match is_there {
            true => "acme/skills is there, but it has no skills, so nothing was added",
            false => "It can't be read from here",
        };
        assert!(
            heard.to_lowercase().contains(&says.to_lowercase()),
            "{heard}"
        );
        assert_eq!(library.group(), None);
    }
}

#[tokio::test]
async fn what_an_agent_hears_at_once() {
    let library = Library::with(&["a", "b"]).await;
    let hears = async |with: Value, says: &str| {
        let said = library.hears_at_once(with).await;
        assert!(said.contains(says), "{said}");
    };
    hears(json!({}), "say which skills").await;
    hears(json!({"from": "not one"}), "neither a repository on GitHub").await;
    hears(
        json!({"from": ITS, "skills": ["c"]}),
        "acme/skills has no skill called c. There's a and b",
    )
    .await;
    hears(
        json!({"skills": ["c"]}),
        "no source they have here has a skill called c",
    )
    .await;
    hears(
        json!({"skills": ["acme/skills:a", "other/skills:b"]}),
        "one place at a time",
    )
    .await;
    let many: Vec<_> = (0..21).map(|at| format!("s{at}")).collect();
    hears(json!({"from": ITS, "skills": many}), "20 skills at most").await;
    library.turns_on("a").await;
    for with in [
        json!({"skills": ["a"]}),
        json!({"skills": "acme-skills:a"}),
        json!({"from": "acme-skills", "skills": ["A"]}),
        json!({"from": "https://github.com/Acme/Skills", "skills": ["a"]}),
    ] {
        hears(with, "It's on: acme/skills:a.").await;
    }
    library.push(&["a", "b"], "2");
    library.looks().await;
    hears(json!({"skills": ["a"]}), "It's on: acme/skills:a.").await;
    let id = library
        .wants_and_is_asked(json!({"from": ITS, "skills": ["a", "b"]}))
        .await;
    let skills = library.says(id).skills;
    assert_eq!(skills.len(), 1, "a version they use is never replaced");
    assert_eq!(skills[0].id, "b");
}

#[tokio::test]
async fn one_thats_approved_but_isnt_there_yet_isnt_asked_for_again() {
    let library = Library::with(&["a", "b"]).await;
    library.turns_on("a").await;
    library.loses_its_files();
    let sum = library.shown().skill("b").unwrap().sum.clone().unwrap();
    let gateway = &library.office.gateway;
    turns(gateway, &library.from, "b", Some(&sum))
        .await
        .unwrap();
    assert_eq!(library.is("b").0, SkillIsNow::Coming);
    let said = library.hears_at_once(json!({"skills": ["a", "b"]})).await;
    let says = "It's on: acme/skills:a. Get what you need with skill_load. It's approved, but the \
                files aren't there yet: b.";
    assert!(said.contains(says), "{said}");
    library.office.works();
    let held_up = async || library.shown().skill("b")?.held_up_by.clone();
    let why = meh_testing::until(held_up, Option::is_some).await.unwrap();
    let said = library.hears_at_once(json!({"skills": ["b"]})).await;
    assert!(said.contains(&format!("Because: {why}")), "{said}");
    assert_eq!(
        library.settings("skills")["skills"][1]["state"],
        "approved, but its files aren't there yet"
    );
}

#[tokio::test]
async fn many_skills_are_listed_and_only_asked_for_by_name() {
    let names: Vec<_> = (100..221).map(|at| format!("s{at}")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    for is_listed in [true, false] {
        let library = match is_listed {
            true => Library::with(&names).await,
            false => Library::unlisted(&names).await,
        };
        let said = library.hears_at_once(json!({"from": ITS})).await;
        assert!(
            said.contains("has 121 skills that are off: s100, s101"),
            "{said}"
        );
        assert!(said.contains("s199 and 21 more"), "{said}");
        let id = library
            .wants_and_is_asked(json!({"from": ITS, "skills": &names[..20]}))
            .await;
        assert_eq!(library.says(id).skills.len(), 20);
        assert_eq!(library.files(), 20);
    }
}

#[tokio::test]
async fn a_source_without_its_account_says_so_and_asks_nobody() {
    let library = Library::unlisted(&["a"]).await;
    let signs_in = |who: &str, number| {
        let bench = &library.office.bench;
        bench.is_in_github(who, number, u64::MAX);
    };
    library
        .repository
        .is_only_readable_with(&[("x-access-token", "gho-1")]);
    signs_in("dana", 1);
    library.office.works();
    let id = library.wants_and_is_asked(json!({"from": ITS})).await;
    library.says_yes(id, &[]);
    library.hears(id).await;
    let id = library.wants_and_is_asked(json!({"from": ITS})).await;
    library.office.says_no(id).unwrap();
    library.person_writes();
    signs_in("sam", 2);
    let said = library.hears_at_once(json!({"from": ITS})).await;
    assert!(
        said.contains("can't be read with the account that's signed in to GitHub"),
        "{said}"
    );
    assert!(said.contains("can change that under Settings"), "{said}");
    assert_eq!(library.files(), 0);
}

#[tokio::test]
async fn one_whose_download_failed_is_asked_for_once_its_files_can_be_read() {
    let library = Library::with(&["a"]).await;
    let folder = library.office.gateway.folder();
    for its in ["skills/newest", "clones"] {
        std::fs::remove_dir_all(folder.join(its)).unwrap();
    }
    library.repository.loses_its_history();
    library.push(&["a"], "2");
    library.turns_on("a").await;
    let failed = library.shown().skill("a").unwrap().clone();
    assert_eq!(failed.is, SkillIsNow::Off, "{failed:?}");
    library.office.works();
    library.hears_at_once(json!({"skills": ["a"]})).await;
    assert_eq!(library.files(), 0);
    library.looks().await;
    let id = library.wants_and_is_asked(json!({"skills": ["a"]})).await;
    library.says_yes(id, &[]);
    library.hears(id).await;
    assert_eq!(library.is("a"), (SkillIsNow::On, None));
}

#[tokio::test]
async fn a_source_that_was_never_read_or_has_no_skills_says_so() {
    let library = Library::unlisted(&["a"]).await;
    library.is_listed_for(None);
    let said = library.hears_at_once(json!({"from": ITS})).await;
    assert!(said.contains("is still being read"), "{said}");
    let library = Library::unlisted(&[]).await;
    library
        .repository
        .commits(&[Committed::File("README.md", "hello")]);
    let said = library.hears_at_once(json!({"from": ITS})).await;
    assert!(said.contains("it has no skills"), "{said}");
}

#[tokio::test]
async fn a_name_thats_in_two_places_is_theirs_to_choose() {
    let library = Library::with(&["a"]).await;
    let other = SkillOrigin::Repository("other/skills".to_owned());
    let listed = Setting::AddSkills {
        repository: "other/skills".to_owned(),
        group: None,
    };
    library.office.gateway.set(listed).unwrap();
    crate::components::skills::tests::also_has(&library.office.gateway, &library.from, &other);
    let said = library.hears_at_once(json!({"skills": ["a"]})).await;
    assert!(
        said.contains("a is in several places: acme/skills and other/skills. Ask the person"),
        "{said}"
    );
}

#[tokio::test]
async fn a_file_thats_lost_is_read_again_before_they_are_asked() {
    let library = Library::with(&["a"]).await;
    let folder = library.office.gateway.folder().join("skills/newest");
    std::fs::remove_dir_all(folder).unwrap();
    library.office.works();
    let id = library.wants_and_is_asked(json!({"from": ITS})).await;
    assert_eq!(library.files(), 1);
    library.office.says_no(id).unwrap();
    library.person_writes();
    library.loses_its_files();
    let said = library.hears_at_once(json!({"from": ITS})).await;
    assert!(said.contains("couldn't reach GitHub"), "{said}");
    assert_eq!(library.files(), 0);
}

#[tokio::test]
async fn after_a_no_nothing_is_read_from_a_new_repository_until_they_write() {
    let library = Library::unlisted(&["a", "b"]).await;
    let id = library
        .wants_and_is_asked(json!({"from": ITS, "skills": ["a"]}))
        .await;
    library.office.says_no(id).unwrap();
    library.repository.requests();
    let why = library
        .hears_at_once(json!({"from": ITS, "skills": ["b"]}))
        .await;
    assert!(why.contains("they said no to this"), "{why}");
    assert_eq!(library.repository.requests(), (0, 0));
    library.person_writes();
    library
        .wants_and_is_asked(json!({"from": ITS, "skills": ["b"]}))
        .await;
}

#[tokio::test]
async fn the_bell_leaves_out_what_a_request_asks_for() {
    let library = Library::with(&["a", "b", "c"]).await;
    library.loads("acme/skills:a").await;
    library.loads("acme/skills:b").await;
    assert_eq!(library.in_the_bell(), ["a", "b"]);
    let id = library
        .wants_and_is_asked(json!({"skills": ["a", "c"]}))
        .await;
    assert_eq!(library.in_the_bell(), ["b"]);
    assert_eq!(library.files(), 2);
    library.wants_and_is_asked(json!({"skills": ["c"]})).await;
    assert_eq!(library.files(), 1, "the files of the replaced one are gone");
    assert_eq!(library.in_the_bell(), ["a", "b"], "it was replaced");
    assert_ne!(library.office.state(id), Some(PermissionState::Waiting));
    let id = library
        .wants_and_is_asked(json!({"skills": ["a", "c"]}))
        .await;
    assert_eq!(library.in_the_bell(), ["b"]);
    library.says_yes(id, &["a"]);
    assert_eq!(library.in_the_bell(), ["b"], "they answered for a too");
    library.office.works();
    library.hears(id).await;
    library.until_bell(&["b"]).await;
    assert_eq!(library.is("a").0, SkillIsNow::Off);
    assert_eq!(library.is("c").0, SkillIsNow::On);
}

#[tokio::test]
async fn a_no_answers_the_bell_and_a_request_that_only_ends_doesnt() {
    for is_answered in [true, false] {
        let mut library = Library::with(&["a", "b"]).await;
        library.loads("acme/skills:a").await;
        let id = library
            .wants_and_is_asked(json!({"skills": ["a", "b"]}))
            .await;
        assert_eq!(library.in_the_bell(), [""; 0]);
        library.office.restarts();
        assert_eq!(library.in_the_bell(), [""; 0], "also after a restart");
        match is_answered {
            true => library.office.says_no(id).unwrap(),
            false => {
                let mut summary = its();
                summary.seq = 9;
                summary.archived = Some(meh_proto::event::Archived::ByHand);
                library.office.lists(library.office.thread, summary);
            }
        }
        let left: &[&str] = if is_answered { &[] } else { &["a"] };
        assert_eq!(library.in_the_bell(), left);
        assert_eq!(library.files(), 0);
    }
}

#[tokio::test]
async fn two_threads_that_ask_for_one_skill_both_keep_it_out_of_the_bell() {
    let library = Library::with(&["a"]).await;
    library.loads("acme/skills:a").await;
    let other = ThreadId::made_at(3);
    let mut summary = its();
    summary.seq = 9;
    library.office.lists(other, summary);
    let mut ids = vec![];
    for thread in [library.office.thread, other] {
        let with = json!({"skills": ["a"]});
        let asked = library.office.asks_for("skills_add", thread, "1", with);
        ids.push(asked.await.unwrap().permission.unwrap());
    }
    assert_eq!(library.in_the_bell(), [""; 0]);
    library.office.works();
    library.says_yes(ids[0], &[]);
    library.hears(ids[0]).await;
    let (_, heard) = library.hears(ids[1]).await;
    assert!(
        heard.contains("It's done already. It's on: acme/skills:a."),
        "{heard}"
    );
    assert_eq!(library.files(), 0);
}

#[tokio::test]
async fn turned_on_in_settings_the_request_ends_or_shows_whats_left() {
    let library = Library::with(&["a", "b"]).await;
    library.office.works();
    let id = library.wants_and_is_asked(json!({"from": ITS})).await;
    library.turns_on("a").await;
    let title = async || library.office.shown(id).map(|its| its.title);
    let now = |its: &Option<String>| its.as_deref() == Some("Turn on b from Acme/skills?");
    meh_testing::until(title, now).await;
    let left = library.says(id).skills;
    assert_eq!(left.len(), 1);
    library.turns_on("b").await;
    let (_, heard) = library.hears(id).await;
    assert!(heard.starts_with("It's done already. "), "{heard}");
}

#[tokio::test]
async fn a_private_one_they_remove_while_it_waits_isnt_added_again() {
    let library = Library::unlisted(&["a"]).await;
    library.is_private();
    library.office.works();
    let id = library.wants_and_is_asked(json!({"from": ITS})).await;
    library.says_yes(id, &[]);
    library.hears(id).await;
    let id = library.wants_and_is_asked(json!({"from": ITS})).await;
    let removed = Setting::RemoveSkills {
        repository: ITS.to_owned(),
    };
    library.office.gateway.set(removed).unwrap();
    let (_, heard) = library.hears(id).await;
    assert!(heard.contains("isn't in their skills any more"), "{heard}");
    assert_eq!(library.group(), None);
}

#[tokio::test]
async fn a_yes_that_only_says_its_there_never_reads_a_repository() {
    let library = Library::with(&["a"]).await;
    library.is_for_another_group();
    library.is_private();
    let id = library.wants_and_is_asked(json!({"from": ITS})).await;
    assert_eq!(library.says(id).title, "Say that you have acme/skills?");
    library.says_yes(id, &[]);
    library.repository.requests();
    let removed = Setting::RemoveSkills {
        repository: ITS.to_owned(),
    };
    library.office.gateway.set(removed).unwrap();
    library.office.works();
    let trouble = library.waits_again(id).await;
    assert!(trouble.contains("changed since you said yes"), "{trouble}");
    assert_eq!(library.repository.requests(), (0, 0));
    assert_eq!(library.group(), None);
}

#[tokio::test]
async fn the_question_names_the_commit_its_skills_are_from() {
    let library = Library::with(&["a"]).await;
    let first = library.repository.there().commit[..7].to_owned();
    let many: Vec<_> = (0..1001).map(|at| format!("s{at}")).collect();
    let many: Vec<_> = many.iter().map(String::as_str).collect();
    library.push(&many, "1");
    let looked = crate::components::skills::look(library.office.gateway.clone(), ITS.to_owned());
    assert!(looked.await.is_err(), "it has too many now");
    let id = library.wants_and_is_asked(json!({"skills": ["a"]})).await;
    let source = library.says(id).source.unwrap();
    assert_eq!(source.words, format!("Acme/skills at {first}"));
}

#[tokio::test]
async fn a_request_for_another_repository_of_that_name_leaves_the_bell_alone() {
    let library = Library::with(&["a", "b"]).await;
    library.loads("acme/skills:a").await;
    library.is_for_another_group();
    library.repository.there().id = 8;
    let id = library.wants_and_is_asked(json!({"from": ITS})).await;
    let text = library.says(id).text;
    assert!(text.contains("this may be another one"), "{text}");
    assert_eq!(library.in_the_bell(), ["a"]);
    library.says_yes(id, &[]);
    library.office.works();
    library.hears(id).await;
    assert_eq!(library.in_the_bell(), ["a"]);
}

#[tokio::test]
async fn a_private_one_thats_only_an_extension_source_now_isnt_added_again() {
    let library = Library::unlisted(&["a"]).await;
    library.is_private();
    library.office.works();
    let id = library.wants_and_is_asked(json!({"from": ITS})).await;
    library.says_yes(id, &[]);
    library.hears(id).await;
    library.office.edits(|state| {
        let all = &mut state.extension_repositories;
        all.insert(ITS.to_owned(), Default::default());
    });
    let id = library.wants_and_is_asked(json!({"from": ITS})).await;
    let removed = Setting::RemoveSkills {
        repository: ITS.to_owned(),
    };
    library.office.gateway.set(removed).unwrap();
    let (_, heard) = library.hears(id).await;
    assert!(heard.contains("isn't in their skills any more"), "{heard}");
    assert_eq!(library.group(), None);
}

impl Library {
    fn is_known_by_extensions(&self, known: &KnownRepository) {
        let kept = self.office.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.edit(|state| {
                    let all = &mut state.extension_repositories;
                    all.insert(ITS.to_owned(), Default::default());
                    Ok(())
                })?;
                repositories::keep(step, ITS, known)
            })
        });
        kept.unwrap();
    }

    fn known(&self) -> KnownRepository {
        let gateway = &self.office.gateway;
        let known = gateway.with(|core| repositories::known_as(&core.view(), ITS));
        known.unwrap().unwrap()
    }
}

#[tokio::test]
async fn a_name_that_may_lead_elsewhere_than_their_extensions_adds_nothing() {
    let by_git = Some(CredentialSource::CredentialHelper);
    let publicly = Some(CredentialSource::Anonymous);
    for (known_id, source, is_in_github, is_added) in [
        (Some(99), publicly, true, false),
        (Some(7), publicly, true, true),
        (Some(99), by_git, false, false),
        (None, by_git, false, true),
    ] {
        let library = Library::unlisted(&["a"]).await;
        let first = library.repository.there().commit.clone();
        library
            .repository
            .is_only_readable_with(&[("x-access-token", "gho-1"), ("dana", "1")]);
        match is_in_github {
            true => library.office.bench.is_in_github("dana", 1, u64::MAX),
            false => library.office.gives_git_a_sign_in(),
        }
        library.office.works();
        let before = KnownRepository {
            id: known_id.unwrap_or(1 << 52),
            github_id: known_id,
            name: "Acme/skills".to_owned(),
            commit: if is_added { first } else { "1".repeat(40) },
            source,
            ..KnownRepository::default()
        };
        library.is_known_by_extensions(&before);
        let sheet = "---\nname: a\ndescription: For a\n---\n2";
        let next = [Committed::File("skills/a/SKILL.md", sheet)];
        library.repository.pushes(&next);
        let id = library.wants_and_is_asked(json!({"from": ITS})).await;
        library.says_yes(id, &[]);
        let (_, heard) = library.hears(id).await;
        assert_eq!(
            heard.contains("nother repository may have that name"),
            !is_added,
            "{known_id:?}: {heard}"
        );
        assert_eq!(library.group().is_some(), is_added, "{known_id:?}: {heard}");
        let known = library.known();
        assert_eq!((known.id, known.github_id), (before.id, before.github_id));
        assert_eq!(known.source == before.source, !is_added || source == by_git);
    }
}

#[tokio::test]
async fn the_same_commit_doesnt_make_another_private_one_theirs() {
    for (is_in_github, name) in [
        (true, "Acme/skills"),
        (false, "Acme/skills"),
        (false, "Acme/better"),
    ] {
        let library = Library::unlisted(&["a"]).await;
        library
            .repository
            .is_only_readable_with(&[("x-access-token", "gho-1"), ("dana", "1")]);
        match is_in_github {
            true => library.office.bench.is_in_github("dana", 1, u64::MAX),
            false => library.office.gives_git_a_sign_in(),
        }
        let theirs = KnownRepository {
            id: 99,
            github_id: Some(99),
            name: name.to_owned(),
            commit: library.repository.there().commit.clone(),
            source: Some(CredentialSource::Anonymous),
            ..KnownRepository::default()
        };
        library.is_known_by_extensions(&theirs);
        library.office.edits(|state| {
            let its = state.extension_repositories.get_mut(ITS).unwrap();
            its.sign_in = SignInUse::Never;
        });
        let id = library.wants_and_is_asked(json!({"from": ITS})).await;
        library.office.works();
        library.says_yes(id, &[]);
        let (_, heard) = library.hears(id).await;
        assert!(
            heard.contains("nother repository may have that name"),
            "{is_in_github} {name}: {heard}"
        );
        assert_eq!(library.group(), None);
        let settings = &library.office.gateway.index().state;
        assert_eq!(settings.sign_in_use(ITS), SignInUse::Never);
    }
}

#[tokio::test]
async fn a_signed_skills_look_allows_the_sign_in_only_for_that_name() {
    for had_extensions in [false, true] {
        let library = Library::unlisted(&["a"]).await;
        library
            .repository
            .is_only_readable_with(&[("x-access-token", "gho-1")]);
        library.office.bench.is_in_github("dana", 1, u64::MAX);
        if had_extensions {
            library.office.edits(|state| {
                let its = meh_link::shared::ExtensionRepository {
                    sign_in: SignInUse::Never,
                };
                state.extension_repositories.insert(ITS.to_owned(), its);
            });
        }
        let id = library.wants_and_is_asked(json!({"from": ITS})).await;
        library.office.works();
        library.says_yes(id, &[]);
        let (_, heard) = library.hears(id).await;
        assert!(heard.contains("one of their skill sources now"), "{heard}");
        let settings = &library.office.gateway.index().state;
        assert_eq!(settings.skills[ITS].sign_in, SignInUse::ForThisName);
        assert_eq!(settings.sign_in_use(ITS), SignInUse::ForThisName);
        if had_extensions {
            assert_eq!(
                settings.extension_repositories[ITS].sign_in,
                SignInUse::ForThisName
            );
        }
    }
}

#[tokio::test]
async fn a_yes_to_public_skills_leaves_whats_known_about_the_repository() {
    let library = Library::unlisted(&["a"]).await;
    let first = library.repository.there().commit.clone();
    let by_git = KnownRepository {
        id: 1 << 52,
        name: "Acme/skills".to_owned(),
        commit: first,
        source: Some(CredentialSource::CredentialHelper),
        ..KnownRepository::default()
    };
    let is_newer = KnownRepository {
        id: 7,
        github_id: Some(7),
        name: "Acme/better".to_owned(),
        commit: "2".repeat(40),
        source: Some(CredentialSource::SignIn),
        unproven_commit: Some("3".repeat(40)),
    };
    for known in [by_git, is_newer] {
        let kept = library.office.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.edit(|state| {
                    let all = &mut state.extension_repositories;
                    all.insert(ITS.to_owned(), Default::default());
                    Ok(())
                })?;
                repositories::keep(step, ITS, &known)?;
                let now = KnownRepository {
                    id: 7,
                    github_id: Some(7),
                    name: "Acme/skills".to_owned(),
                    commit: "1".to_owned(),
                    source: Some(CredentialSource::Anonymous),
                    unproven_commit: None,
                };
                repositories::keep_access(step, ITS, &now)
            })
        });
        kept.unwrap();
        assert_eq!(library.known(), known);
    }
}

#[tokio::test]
async fn nobody_is_asked_about_a_public_one_that_isnt_the_one_of_their_extensions() {
    let library = Library::unlisted(&["a"]).await;
    let theirs = KnownRepository {
        id: 99,
        github_id: Some(99),
        name: "Acme/skills".to_owned(),
        commit: "1".to_owned(),
        ..KnownRepository::default()
    };
    library.is_known_by_extensions(&theirs);
    let said = library.hears_at_once(json!({"from": ITS})).await;
    assert!(
        said.contains("another repository may have that name"),
        "{said}"
    );
    assert_eq!((library.group(), library.known()), (None, theirs));
}

#[tokio::test]
async fn while_github_cant_say_whose_it_is_the_agent_hears_to_ask_again() {
    let library = Library::unlisted(&["a"]).await;
    let theirs = KnownRepository {
        id: 7,
        github_id: Some(7),
        name: "Acme/skills".to_owned(),
        commit: library.repository.there().commit.clone(),
        ..KnownRepository::default()
    };
    library.is_known_by_extensions(&theirs);
    let limit_ends_s = crate::now_ms() / 1000 + 600;
    library.repository.there().api_limit_ends_s = Some(limit_ends_s);
    let said = library.hears_at_once(json!({"from": ITS})).await;
    assert!(said.contains("Ask again later, an hour at most"), "{said}");
    assert!(!said.contains("another repository"), "{said}");
}

#[tokio::test]
async fn the_agent_hears_at_once_which_of_them_are_on_already() {
    let library = Library::with(&["a", "b"]).await;
    library.turns_on("a").await;
    let answer = library.wants(json!({"skills": ["Acme/skills:a", "acme-skills:b"]}));
    let said = answer.await.unwrap().for_the_agent;
    let on = "It's on: acme/skills:a. Get what you need with skill_load.";
    assert!(said.ends_with(on), "{said}");
    assert!(
        said.contains("What for: Turn on b from Acme/skills."),
        "{said}"
    );
}
