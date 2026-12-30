use super::*;
use crate::{
    components::skills::{
        self, AddSkills,
        tests::{given, leaves_no_room, sets},
    },
    shared::permissions::approved,
    test_harness::remote_repository::RemoteRepository,
    workflows::permissions::{
        message_arrives, message_is_delivered, read_requested_skill, read_requested_skill_file,
    },
};
use meh_link::{
    api::{
        connector_skills::SkillToReview,
        permissions::{ReadRequestedSkill, ReadRequestedSkillFile},
        settings::Change as Setting,
        skill_sources::{Review, SetSource, SkillIsNow, SkillSource},
    },
    shared::SkillOrigin,
};
use meh_proto::id::MessageId;
use meh_testing::Committed;
use std::fs;

const ITS: &str = "acme/skills";

pub struct Library {
    pub office: Office,
    pub repository: RemoteRepository,
    pub from: SkillOrigin,
}

impl Library {
    pub async fn with(names: &[&str]) -> Self {
        let library = Self::unlisted(names).await;
        library.is_listed_for(None);
        library.looks().await;
        library
    }

    pub async fn unlisted(names: &[&str]) -> Self {
        let (repository, at) = RemoteRepository::starts(7, "Acme/skills").await;
        let office = Office::with_bench(Bench::with_github(&at));
        let project = office.project;
        office.edits(|state| {
            let its = state.projects.entry(project).or_default();
            its.name = "shop".to_owned();
        });
        let library = Self {
            office,
            repository,
            from: SkillOrigin::Repository(ITS.to_owned()),
        };
        library.push(names, "1");
        library
    }

    pub fn is_listed_for(&self, group: Option<&str>) {
        let listed = Setting::AddSkills {
            repository: ITS.to_owned(),
            group: group.map(str::to_owned),
        };
        self.office.gateway.set(listed).unwrap();
    }

    pub fn push(&self, names: &[&str], text: &str) {
        let files = names.iter().map(|name| {
            let sheet = format!("---\nname: {name}\ndescription: For {name}\n---\nStep {text}");
            (format!("skills/{name}/SKILL.md"), sheet)
        });
        let files: Vec<_> = files.collect();
        let files = files.iter().map(|(path, text)| Committed::File(path, text));
        self.repository.commits(&files.collect::<Vec<_>>());
    }

    pub async fn looks(&self) {
        let looked = skills::look(self.office.gateway.clone(), ITS.to_owned()).await;
        assert!(looked.is_ok());
    }

    pub async fn asks(
        &self,
        call: &str,
        names: &[&str],
    ) -> std::result::Result<PermissionAnswer, String> {
        let with = json!({"from": ITS, "skills": names});
        let asked = self
            .office
            .asks_for("skills_add", self.office.thread, call, with);
        asked.await
    }

    pub async fn asked(&self, call: &str, names: &[&str]) -> PermissionId {
        let answer = self.asks(call, names).await.unwrap();
        let id = answer.permission;
        id.unwrap_or_else(|| panic!("{}", answer.for_the_agent))
    }

    pub fn says_yes_without(
        &self,
        id: PermissionId,
        looked: &PermissionQuestion,
        leaves_out: &[&str],
    ) -> Result<Option<ChangedPermission>> {
        let asked = ApprovePermission {
            permission: id,
            hash: looked.hash.clone(),
            format: 2,
            leaves_out: leaves_out.iter().map(|its| (*its).to_owned()).collect(),
            automation: None,
        };
        let who = self.office.who(self.office.laptop);
        let answer = at_once(approve_permission(self.office.gateway.clone(), who, asked))?;
        Ok(answer.changed)
    }

    pub fn says_yes(&self, id: PermissionId, leaves_out: &[&str]) {
        let looked = self.office.question(id).unwrap();
        let changed = self.says_yes_without(id, &looked, leaves_out).unwrap();
        assert_eq!(changed, None);
    }

    pub fn why_not(&self, id: PermissionId, leaves_out: &[&str]) -> String {
        let looked = self.office.question(id).unwrap();
        let refused = self.says_yes_without(id, &looked, leaves_out);
        refused.unwrap_err().to_string()
    }

    pub async fn hears(&self, id: PermissionId) -> (String, String) {
        let read = async || {
            let request = self.office.gateway.with(|core| {
                let view = core.view();
                view.read(|db| crate::shared::permissions::one(db, id))
            });
            let outcome = request.unwrap().and_then(|its| its.outcome().cloned());
            outcome.map(|its| (its.note, its.for_the_agent))
        };
        meh_testing::until(read, Option::is_some).await.unwrap()
    }

    pub async fn waits_again(&self, id: PermissionId) -> String {
        let trouble = async || self.office.shown(id).and_then(|its| its.trouble);
        meh_testing::until(trouble, Option::is_some).await.unwrap()
    }

    pub fn shown(&self) -> SkillSource {
        let index = self.office.gateway.index();
        index.skill_source(&self.from).unwrap().clone()
    }

    pub fn is(&self, name: &str) -> (SkillIsNow, Option<Review>) {
        let shown = self.shown();
        let its = shown.skill(name).unwrap();
        (its.is, its.review.clone())
    }

    pub fn on(&self) -> Vec<String> {
        let mut on = given(&self.office.gateway, self.office.worker.id);
        on.sort();
        on
    }

    pub async fn sets(&self, is_trusted: Option<bool>, takes_all: Option<bool>) {
        let asked = SetSource {
            from: self.from.clone(),
            is_trusted,
            takes_all,
            yes: BTreeMap::new(),
            off: BTreeSet::new(),
        };
        sets(&self.office.gateway, asked).await.unwrap();
    }

    pub fn sum_now(&self, name: &str) -> String {
        self.shown().skill(name).unwrap().sum.clone().unwrap()
    }

    pub fn approved_files(&self) -> usize {
        let folder = self.office.gateway.folder().join("skills/copies");
        let sources = fs::read_dir(folder).into_iter().flatten();
        let files = sources.flat_map(|its| fs::read_dir(its.unwrap().path()).unwrap());
        files.count()
    }

    pub fn files(&self) -> u32 {
        self.office.gateway.with(|core| {
            let sql = "SELECT count(*) FROM permission_files";
            let view = core.view();
            view.read(|db| Ok(db.query_row(sql, [], |row| row.get(0))?))
                .unwrap()
        })
    }

    pub fn sum(&self, id: PermissionId, name: &str) -> String {
        let asked = self.office.question(id).unwrap().question.skills;
        let its = asked.into_iter().find(|its| its.id == name);
        its.unwrap().sum
    }

    pub async fn reads(
        &self,
        device: DeviceId,
        permission: PermissionId,
        (id, sum): (&str, &str),
    ) -> std::result::Result<SkillToReview, String> {
        let asked = ReadRequestedSkill {
            permission,
            id: id.to_owned(),
            sum: sum.to_owned(),
        };
        let who = self.office.who(device);
        let read = read_requested_skill(self.office.gateway.clone(), who, asked).await;
        read.map_err(|why| why.to_string())
    }

    pub fn person_writes(&self) {
        let message = MessageId::made_at(9);
        let accepted = self.office.gateway.with(|core| {
            message_arrives(core, self.office.thread, message)?;
            message_is_delivered(core, self.office.thread, message)
        });
        accepted.unwrap();
    }
}

#[tokio::test]
async fn two_of_four_are_unticked_and_a_restart_turns_on_only_the_others() {
    let mut library = Library::with(&["a", "b", "c", "d"]).await;
    let id = library.asked("1", &["a", "b", "c", "d"]).await;
    let looked = library.office.question(id).unwrap();
    let Question {
        title,
        text,
        button,
        source,
        skills,
        ..
    } = &looked.question;
    assert_eq!(looked.format, 2);
    assert_eq!(library.office.shown(id).unwrap().format, 2);
    let by_an_older_app = library
        .office
        .yes_by(library.office.laptop, id, &looked.hash, 1);
    let why = by_an_older_app.unwrap_err().to_string();
    assert!(why.contains("Update meh"), "{why}");
    assert_eq!(title, "Turn on skills from Acme/skills?");
    assert_eq!(
        text,
        "Agents can use them in every project. New versions wait for your review."
    );
    assert_eq!(button, "Turn on");
    assert!(source.as_ref().unwrap().detail.starts_with("Commit "));
    let names: Vec<_> = skills.iter().map(|its| (&*its.name, &*its.about)).collect();
    assert_eq!(
        names,
        [
            ("a", "For a"),
            ("b", "For b"),
            ("c", "For c"),
            ("d", "For d")
        ]
    );
    library.says_yes(id, &["b", "d"]);
    let shown = library.office.shown(id).unwrap();
    assert_eq!(shown.title, "Turning on a and c");
    let log = library.office.bench.audited();
    let said = log.iter().find(|its| its.contains("do this from")).unwrap();
    assert!(said.ends_with("Turn on a and c from Acme/skills"), "{said}");
    assert_eq!(library.files(), 4);
    library.office.restarts();
    library.office.works();
    let (note, heard) = library.hears(id).await;
    assert_eq!(note, "You turned on a and c from Acme/skills");
    assert!(
        heard.contains("They're on: acme/skills:a and acme/skills:c."),
        "{heard}"
    );
    assert!(heard.contains("They left out the rest"), "{heard}");
    assert_eq!(library.on(), ["a", "c"]);
    assert_eq!(library.files(), 0);
    library.office.restarts();
    assert_eq!(library.on(), ["a", "c"]);
    let why = library.asks("2", &["b"]).await.unwrap_err();
    assert!(why.contains("only kept this"), "{why}");
    library.person_writes();
    library.asked("3", &["b"]).await;
}

#[tokio::test]
async fn the_question_says_what_a_review_cant_show() {
    let library = Library::with(&["plain"]).await;
    let sheet = |name: &str, text: &str| {
        let path = format!("skills/{name}/SKILL.md");
        (
            path,
            format!("---\nname: {name}\ndescription: x\n---\n{text}"),
        )
    };
    let [plain, hides, only, script] = [
        sheet("plain", "1"),
        sheet("hides", "1"),
        sheet("only", "a\u{200b}b"),
        sheet("script", "1"),
    ];
    let long = "a".repeat(2 * 1024 * 1024);
    library.repository.commits(&[
        Committed::File(&plain.0, &plain.1),
        Committed::File(&hides.0, &hides.1),
        Committed::File("skills/hides/a.md", "a\u{200b}b"),
        Committed::File("skills/hides/b.md", "\u{200b}"),
        Committed::File(&only.0, &only.1),
        Committed::File(&script.0, &script.1),
        Committed::Bytes("skills/script/logo.png", &[0xff, 0xfe, 0]),
        Committed::File("skills/script/long.md", &long),
        Committed::Program("skills/script/go.sh", "echo"),
    ]);
    library.looks().await;
    let id = library
        .asked("1", &["plain", "hides", "only", "script"])
        .await;
    let skills = library.office.question(id).unwrap().question.skills;
    let says: Vec<_> = skills
        .iter()
        .map(|its| (&*its.id, &*its.contents))
        .collect();
    assert_eq!(
        says,
        [
            ("hides", "3 files, hidden characters"),
            ("only", "1 file, hidden characters"),
            ("plain", ""),
            ("script", "4 files, 1 script, 1 not text, 1 too long"),
        ]
    );
}

#[tokio::test]
async fn an_unticked_one_that_changes_after_the_yes_doesnt_stop_the_others() {
    let library = Library::with(&["a", "b", "c"]).await;
    let id = library.asked("1", &["a", "b", "c"]).await;
    library.says_yes(id, &["b"]);
    let sum = library.shown().skill("b").unwrap().sum.clone().unwrap();
    let turned = skills::tests::turns(&library.office.gateway, &library.from, "b", Some(&sum));
    turned.await.unwrap();
    library.push(&["a", "b", "c"], "2");
    library.looks().await;
    library.office.works();
    let (note, _) = library.hears(id).await;
    assert_eq!(note, "You turned on a and c from Acme/skills");
    for name in ["a", "c"] {
        assert_eq!(library.is(name).0, SkillIsNow::On);
    }
}

#[tokio::test]
async fn only_what_was_in_the_question_can_be_left_out_and_never_all_of_it() {
    let library = Library::with(&["a", "b", "c"]).await;
    let part = library.asked("0", &["a"]).await;
    let hash_of_a_part = library.office.question(part).unwrap().hash;
    let id = library.asked("1", &["a", "b"]).await;
    for (leaves_out, says) in [
        (&["c"] as &[_], "isn't in this question"),
        (&["a", "nothing"], "isn't in this question"),
        (&["a", "b"], "leaves everything out"),
    ] {
        let why = library.why_not(id, leaves_out);
        assert!(why.contains(says), "{why}");
    }
    let looked = library.office.question(id).unwrap();
    let of_a_part = PermissionQuestion {
        hash: hash_of_a_part.clone(),
        ..looked.clone()
    };
    for leaves_out in [&[][..], &["b"]] {
        let changed = library.says_yes_without(id, &of_a_part, leaves_out);
        assert_eq!(changed.unwrap().unwrap().now, looked);
    }
    assert_eq!(library.office.state(id), Some(PermissionState::Waiting));
    library.person_writes();
    let rename = library.office.asked("2", "Den").await;
    let why = library.why_not(rename, &["a"]);
    assert!(why.contains("nothing of this can be left out"), "{why}");
}

#[tokio::test]
async fn leaving_one_out_changes_nothing_else_of_its_source() {
    let library = Library::with(&["a", "b", "c"]).await;
    library.sets(None, Some(true)).await;
    let before = library.shown();
    let id = library.asked("1", &["a", "b"]).await;
    library.says_yes(id, &["b"]);
    library.office.works();
    library.hears(id).await;
    let after = library.shown();
    assert_eq!(library.is("a"), (SkillIsNow::On, None));
    for name in ["b", "c"] {
        assert_eq!(after.skill(name), before.skill(name), "{name}");
    }
    assert_eq!((after.takes_all, after.is_trusted), (true, false));
}

#[tokio::test]
async fn the_version_they_saw_goes_on_whatever_its_repository_does() {
    for then in ["a push", "another history", "gone"] {
        let library = Library::with(&["a"]).await;
        let id = library.asked("1", &["a"]).await;
        let sum = library.sum(id, "a");
        let looked = library.office.question(id).unwrap();
        match then {
            "gone" => library.repository.there().is_gone = true,
            _ => {
                if then == "another history" {
                    library.repository.loses_its_history();
                }
                library.push(&["a"], "2");
                library.looks().await;
            }
        }
        assert_eq!(library.office.question(id).unwrap(), looked, "{then}");
        library.says_yes(id, &[]);
        library.office.works();
        library.hears(id).await;
        let worker = library.office.worker.id;
        assert!(
            skills::tests::gets(&library.office.gateway, worker, &sum).await,
            "{then}"
        );
        let review = (then != "gone").then_some(Review::HasChanged);
        assert_eq!(library.is("a"), (SkillIsNow::On, review), "{then}");
    }
}

#[tokio::test]
async fn the_question_says_if_new_versions_go_live_and_asks_again_if_that_changes() {
    let library = Library::with(&["a"]).await;
    let id = library.asked("1", &["a"]).await;
    for (is_trusted, says) in [
        (
            true,
            "New versions from Acme/skills go live without a review.",
        ),
        (false, "New versions wait for your review."),
    ] {
        let looked = library.office.question(id).unwrap();
        library.sets(Some(is_trusted), None).await;
        let changed = library.says_yes_without(id, &looked, &[]).unwrap().unwrap();
        assert!(changed.now.question.text.ends_with(says));
    }
}

#[tokio::test]
async fn a_yes_that_fails_keeps_the_files_and_works_later() {
    let library = Library::with(&["a", "b"]).await;
    let id = library.asked("1", &["a", "b"]).await;
    let looked = library.office.question(id).unwrap();
    let copies = library.office.gateway.folder().join("skills/copies");
    let _ = fs::remove_dir(&copies);
    fs::write(&copies, "in its way").unwrap();
    library.office.works();
    library.says_yes(id, &["b"]);
    let trouble = library.waits_again(id).await;
    assert!(trouble.contains("couldn't save its skills"), "{trouble}");
    assert_eq!((library.on(), library.files()), (vec![], 2));
    let now = library.office.question(id).unwrap();
    let left: Vec<_> = now.question.skills.iter().map(|its| &*its.id).collect();
    assert_eq!(left, ["a"], "what they left out stays out");
    assert_ne!(now.hash, looked.hash);
    fs::remove_file(copies).unwrap();
    library.says_yes(id, &[]);
    library.hears(id).await;
    assert_eq!((library.on(), library.files()), (vec!["a".to_owned()], 0));
}

#[tokio::test]
async fn without_room_for_all_none_is_on() {
    let library = Library::with(&["a", "b", "large"]).await;
    let sum = library.shown().skill("large").unwrap().sum.clone().unwrap();
    let gateway = &library.office.gateway;
    let turned = skills::tests::turns(gateway, &library.from, "large", Some(&sum));
    turned.await.unwrap();
    skills::tests::comes(gateway, &library.from).await;
    leaves_no_room(gateway, &library.from, &sum);
    let id = library.asked("1", &["a", "b"]).await;
    library.office.works();
    library.says_yes(id, &[]);
    let trouble = library.waits_again(id).await;
    assert!(trouble.contains("1 GB of skills"), "{trouble}");
    assert_eq!(library.on(), ["large"]);
    assert_eq!(library.files(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_disk_that_fails_at_any_write_turns_on_nothing() {
    let library = Library::with(&["a", "b"]).await;
    let id = library.asked("1", &["a", "b"]).await;
    library.says_yes(id, &[]);
    let gateway = &library.office.gateway;
    let does = || {
        let approval = gateway.with(|core| approved::<AddSkills>(&core.view(), id))?;
        let approval = approval.unwrap();
        let look = Look::new(gateway.clone());
        let ready = tokio::task::block_in_place(|| {
            let prepares = AddSkills::prepare(&look, &approval);
            tokio::runtime::Handle::current().block_on(prepares)
        })?;
        let applied = gateway
            .with(|core| core.apply_approved(approval, ready))
            .map(drop);
        assert_eq!(
            library.approved_files(),
            if applied.is_ok() { 2 } else { 0 }
        );
        applied
    };
    assert!(library.office.bench.refused_at_each_write(does) > 2);
    assert_eq!(library.on(), ["a", "b"]);
}

#[tokio::test]
async fn a_gateway_that_dies_before_it_saves_turns_them_on_after_a_restart() {
    let done = Library::with(&["a", "b"]).await;
    let id = done.asked("1", &["a", "b"]).await;
    done.office.works();
    done.says_yes(id, &[]);
    done.hears(id).await;
    let mut library = Library::with(&["a", "b"]).await;
    let id = library.asked("1", &["a", "b"]).await;
    library.says_yes(id, &[]);
    let [from, to] = [&done, &library].map(|its| its.office.gateway.folder().join("skills/copies"));
    let source = fs::read_dir(&from).unwrap().next().unwrap().unwrap();
    let to = to.join(source.file_name());
    fs::create_dir_all(&to).unwrap();
    for file in fs::read_dir(source.path()).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), to.join(file.file_name())).unwrap();
    }
    library.office.restarts();
    assert_eq!((library.on(), library.files()), (vec![], 2));
    assert_eq!(library.approved_files(), 2, "they were renamed already");
    library.office.works();
    library.hears(id).await;
    assert_eq!(library.on(), ["a", "b"]);
    assert_eq!((library.approved_files(), library.files()), (2, 0));
    let worker = library.office.worker.id;
    for name in ["a", "b"] {
        let sum = library.sum_now(name);
        assert!(skills::tests::gets(&library.office.gateway, worker, &sum).await);
    }
}

#[tokio::test]
async fn nothing_is_prepared_while_the_question_would_be_another() {
    let library = Library::with(&["a", "b"]).await;
    let id = library.asked("1", &["a", "b"]).await;
    library.says_yes(id, &[]);
    let gateway = &library.office.gateway;
    let approval = || {
        let approval = gateway.with(|core| approved::<AddSkills>(&core.view(), id));
        approval.unwrap().unwrap()
    };
    let sum = library.sum_now("a");
    let turned = skills::tests::turns(gateway, &library.from, "a", Some(&sum));
    turned.await.unwrap();
    skills::tests::comes(gateway, &library.from).await;
    let look = Look::new(gateway.clone());
    let why = AddSkills::prepare(&look, &approval()).await.map(drop);
    let why = why.unwrap_err().to_string();
    assert!(why.contains("changed since you said yes"), "{why}");
    let turned = skills::tests::turns(gateway, &library.from, "a", None);
    turned.await.unwrap();
    let (approval, ready) = (approval(), AddSkills::prepare(&look, &approval()).await);
    let applied = gateway.with(|core| core.apply_approved(approval, ready.unwrap()));
    applied.map(drop).unwrap();
    assert_eq!(library.on(), ["a", "b"]);
}

#[tokio::test]
async fn an_answer_to_the_question_before_a_failure_doesnt_pass_for_the_one_after() {
    let library = Library::with(&["a", "b"]).await;
    let id = library.asked("1", &["a", "b"]).await;
    let first = library.office.question(id).unwrap();
    let copies = library.office.gateway.folder().join("skills/copies");
    let _ = fs::remove_dir(&copies);
    fs::write(&copies, "in its way").unwrap();
    library.office.works();
    library.says_yes(id, &["b"]);
    library.waits_again(id).await;
    fs::remove_file(copies).unwrap();
    library.says_yes(id, &[]);
    library.hears(id).await;
    let late = library.says_yes_without(id, &first, &[]);
    let why = late.unwrap_err().to_string();
    assert!(why.contains("not for the same ones"), "{why}");
    let repeated = library.says_yes_without(id, &first, &["b"]);
    assert_eq!(repeated.unwrap(), None);
    assert_eq!(library.on(), ["a"]);
}

#[tokio::test]
async fn a_second_yes_to_other_skills_hears_that_it_doesnt_count() {
    let library = Library::with(&["a", "b"]).await;
    let id = library.asked("1", &["a", "b"]).await;
    let looked = library.office.question(id).unwrap();
    library.says_yes_without(id, &looked, &["b"]).unwrap();
    for is_done in [false, true] {
        if is_done {
            library.office.works();
            library.hears(id).await;
        }
        assert_eq!(library.says_yes_without(id, &looked, &["b"]).unwrap(), None);
        for other in [&[][..], &["a"]] {
            let why = library.says_yes_without(id, &looked, other);
            let why = why.unwrap_err().to_string();
            assert!(why.contains("not for the same ones"), "{why}");
        }
    }
    assert_eq!(library.on(), ["a"]);
}

#[tokio::test]
async fn what_the_agent_hears_about_the_ones_left_out_is_true_however_it_ends() {
    for then in ["declined", "on already", "they wrote"] {
        let library = Library::with(&["a", "b"]).await;
        let id = library.asked("1", &["a", "b"]).await;
        library.says_yes(id, &["b"]);
        match then {
            "declined" => {
                let copies = library.office.gateway.folder().join("skills/copies");
                let _ = fs::remove_dir(&copies);
                fs::write(&copies, "in its way").unwrap();
                library.office.works();
                library.waits_again(id).await;
                library.office.says_no(id).unwrap();
            }
            "on already" => {
                let sum = library.sum_now("a");
                let gateway = &library.office.gateway;
                let turned = skills::tests::turns(gateway, &library.from, "a", Some(&sum));
                turned.await.unwrap();
                library.office.works();
            }
            _ => {
                library.person_writes();
                library.office.works();
            }
        }
        let (_, heard) = library.hears(id).await;
        let leaves_out = heard.contains("They left out the rest of what you asked for.");
        let cant_ask = heard.contains("Don't ask for it, or anything else from there");
        let expected = match then {
            "declined" => (false, false),
            "on already" => (true, true),
            _ => (true, false),
        };
        assert_eq!((leaves_out, cant_ask), expected, "{then}: {heard}");
        let next = library.asks("2", &["b"]).await;
        match then {
            "declined" => assert!(next.unwrap_err().contains("they said no to this")),
            "on already" => assert!(next.unwrap_err().contains("only kept this")),
            _ => assert!(next.unwrap().permission.is_some()),
        }
    }
}

#[tokio::test]
async fn whats_asked_about_is_read_only_by_who_may_say_yes_and_while_it_waits() {
    let library = Library::with(&["a", "b"]).await;
    let id = library.asked("1", &["a"]).await;
    let sum = library.sum(id, "a");
    library.push(&["a"], "2");
    library.looks().await;
    let (laptop, phone) = (library.office.laptop, library.office.phone);
    let its = library.reads(laptop, id, ("a", &sum)).await.unwrap();
    assert_eq!((&*its.name, &its.sum), ("a", &sum));
    assert!(its.sheet.ends_with('1'), "{}", its.sheet);
    assert!(!its.is_a_new_version());
    let asked = |path: &str| ReadRequestedSkillFile {
        permission: id,
        id: "a".to_owned(),
        sum: sum.clone(),
        path: path.to_owned(),
    };
    let reads = |path: &str| {
        let who = library.office.who(laptop);
        read_requested_skill_file(library.office.gateway.clone(), who, asked(path))
    };
    assert!(reads("SKILL.md").await.unwrap().text.ends_with('1'));
    assert!(reads("../SKILL.md").await.is_err());
    let newer = library.shown().skill("a").unwrap().sum.clone().unwrap();
    for (id_of_it, sum) in [("a", &newer), ("b", &sum)] {
        let why = library.reads(laptop, id, (id_of_it, sum)).await;
        assert!(why.unwrap_err().contains("nothing to read"));
    }
    assert!(library.reads(phone, id, ("a", &sum)).await.is_err());
    let who = library.office.who(phone);
    let gateway = library.office.gateway.clone();
    let read = read_requested_skill_file(gateway, who, asked("SKILL.md")).await;
    assert!(read.is_err());
    library.office.says_no(id).unwrap();
    assert!(library.reads(laptop, id, ("a", &sum)).await.is_err());
}

#[tokio::test]
async fn a_no_is_for_every_skill_of_that_source_until_they_write() {
    let library = Library::with(&["a", "b"]).await;
    let id = library.asked("1", &["a"]).await;
    library.office.says_no(id).unwrap();
    assert_eq!(library.files(), 0);
    let why = library.asks("2", &["b"]).await.unwrap_err();
    assert!(why.contains("they said no to this: Turn on a"), "{why}");
    library.person_writes();
    library.asked("3", &["b"]).await;
}

#[tokio::test]
async fn skills_of_another_group_go_on_there_and_the_agent_hears_it_cant_load_them() {
    let library = Library::with(&["a"]).await;
    library
        .office
        .edits(|state| state.skills.get_mut(ITS).unwrap().group = Some("Work".to_owned()));
    let id = library.asked("1", &["a"]).await;
    let text = library.office.question(id).unwrap().question.text;
    assert!(
        text.starts_with(
            "You have Acme/skills already, for projects in Work. It's turned on there, and shop, \
             where this was asked, doesn't get it."
        ),
        "{text}"
    );
    library.says_yes(id, &[]);
    library.office.works();
    let (_, heard) = library.hears(id).await;
    assert!(
        heard.contains("It's on, but not used in this project, so you can't load it here: a"),
        "{heard}"
    );
    assert_eq!(library.is("a").0, SkillIsNow::On);
}
