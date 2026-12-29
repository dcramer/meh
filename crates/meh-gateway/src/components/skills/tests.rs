use super::{
    adding::{RequestedRepository, RequestedVersion},
    reading,
    requests::{check, set_skills, set_source},
    *,
};
use crate::{
    Gateway, Keep, While,
    base::work::{Next, Then},
    shared::{
        access::Caller,
        error::Error,
        github::Visit,
        permissions::{AnyAction, AskedBy, Look},
    },
    test_harness::{Adds, Bench, Worker, at_once, project, remote_repository::RemoteRepository},
};
use meh_daemon_common::packs::{
    Saved,
    copy::{Copy, sum_of_all, tests::files},
};
use meh_link::api::{
    GatewayRequest, Hidden, Scope,
    connector_skills::{Difference, SkillToReview},
    github::GitHub,
    members::RemoveDevice,
    profiles::RemoveProfile,
    settings::Change,
    skill_sources::{ReadSkill, ReadSkillFile, Review, SetSkills, SetSource, SkillIsNow},
    skills::CheckSkills,
};
use meh_link::shared::SignInUse;
use meh_proto::{
    id::{ProfileId, ProjectId},
    profile::{Account, Harness},
};
use meh_testing::Committed;
use std::{fs, path::PathBuf};

const ITS: &str = "acme/skills";
const NOBODY: [&str; 0] = [];

fn itself(gateway: &Gateway) -> Caller {
    gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap()
}

pub async fn reads(gateway: &Gateway, from: &SkillOrigin, id: &str) -> Result<SkillToReview> {
    let (from, id) = (from.clone(), id.to_owned());
    reading::read_skill(gateway.clone(), itself(gateway), ReadSkill { from, id }).await
}

pub async fn turns(
    gateway: &Gateway,
    from: &SkillOrigin,
    id: &str,
    to: Option<&str>,
) -> Result<()> {
    let mut asked = SetSkills {
        from: from.clone(),
        yes: BTreeMap::new(),
        off: BTreeSet::new(),
    };
    match to {
        Some(sum) => drop(asked.yes.insert(id.to_owned(), sum.to_owned())),
        None => drop(asked.off.insert(id.to_owned())),
    }
    set_skills(gateway.clone(), itself(gateway), asked).await
}

pub async fn sets(gateway: &Gateway, asked: SetSource) -> Result<()> {
    set_source(gateway.clone(), itself(gateway), asked).await
}

pub async fn comes(gateway: &Gateway, from: &SkillOrigin) {
    let _ = fetching::fetches(gateway.clone(), from.to_string()).await;
}

pub fn given(gateway: &Gateway, worker: DeviceId) -> Vec<String> {
    let given = gateway.with(|core| distribution::skills_for_device(&core.view(), worker));
    given.into_iter().map(|its| its.name).collect()
}

pub fn copies_of(gateway: &Gateway, sum: &str) -> Vec<PathBuf> {
    let all = fs::read_dir(gateway.folder().join("skills/copies"));
    let all = all.into_iter().flatten().flatten();
    let all = all.map(|source| source.path().join(sum));
    all.filter(|copy| copy.exists()).collect()
}

pub fn loses(gateway: &Gateway, sum: &str) {
    let newest = gateway.folder().join("skills/newest");
    if newest.exists() {
        fs::remove_dir_all(newest).unwrap();
    }
    let copies = copies_of(gateway, sum);
    assert!(!copies.is_empty());
    for copy in copies {
        fs::remove_file(copy).unwrap();
    }
}

pub async fn gets(gateway: &Gateway, worker: DeviceId, sum: &str) -> bool {
    let caller = gateway.admits_worker(worker).unwrap();
    let got = skill_archive_for_device(gateway.clone(), caller, sum.to_owned()).await;
    got.is_ok_and(|got| Copy::read(&got, sum).is_ok())
}

pub fn leaves_no_room(gateway: &Gateway, from: &SkillOrigin, sum: &str) {
    let place = Place::approved(from, sum);
    gateway.with(|core| {
        let kept = (place, cache::MOST_KEPT);
        core.view().mine_mut::<State>().copies.has_kept(kept);
    });
}

pub async fn adds_listed(
    look: &Look,
    by: AskedBy,
    repository: &str,
    names: &[String],
) -> Result<AnyAction> {
    let from = SkillOrigin::Repository(repository.to_owned());
    let (source, root) = look.view(|view| {
        let state = view.mine::<State>();
        (state.sources[&from].clone(), state.copies.root().to_owned())
    });
    let at = source.at.as_ref().unwrap();
    let repository = RequestedRepository {
        id: at.id,
        name: at.name.clone(),
        commit: at.commit.clone(),
        is_private: at.is_private,
    };
    let versions = names.iter().map(|name| {
        let is = source.now(name).unwrap().clone();
        (name.clone(), is)
    });
    let versions: BTreeMap<_, _> = versions.collect();
    let mut skills = BTreeMap::new();
    let mut files = look.skill_files(by.thread)?;
    for (name, is) in versions {
        if files.needs(&is.sum)? {
            let kept = Place::newest(&from, &source.mark, &is.sum).read(&root);
            let Saved::AsItWas((copy, _)) = kept else {
                panic!("it was just kept");
            };
            let sum = is.sum.clone();
            skills.insert(name, RequestedVersion::of(is, &copy));
            files = files.with(sum, copy).await?;
        }
    }
    let whose = (from.clone(), source.mark.clone());
    let action = AddSkills::new(whose, Some(repository), by.project, skills);
    Ok(AnyAction::new(&action).with_skills(files.written()))
}

struct Home {
    bench: Bench,
    repository: RemoteRepository,
    from: SkillOrigin,
}

impl Home {
    async fn new() -> Self {
        let (repository, at) = RemoteRepository::starts(7, "Acme/skills").await;
        let home = Self {
            bench: Bench::with_github(&at),
            repository,
            from: SkillOrigin::Repository(ITS.into()),
        };
        let gateway = home.gateway();
        gateway.set(project(ProjectId::made_at(1), "meh")).unwrap();
        home.adds();
        home
    }

    async fn with_two() -> Self {
        let home = Self::new().await;
        home.push(&[("ship", "1"), ("tidy", "1")]);
        home.looks().await.unwrap();
        home
    }

    fn gateway(&self) -> &Gateway {
        &self.bench.gateway
    }

    fn adds(&self) {
        let added = Change::AddSkills {
            repository: ITS.into(),
            group: None,
        };
        self.gateway().set(added).unwrap();
    }

    fn removes(&self) {
        let repository = ITS.to_owned();
        let removed = Change::RemoveSkills { repository };
        self.gateway().set(removed).unwrap();
    }

    fn push(&self, skills: &[(&str, &str)]) {
        let files = skills.iter().map(|(name, text)| {
            let sheet = format!("---\nname: {name}\ndescription: For {name}\n---\n{text}");
            (format!("skills/{name}/SKILL.md"), sheet)
        });
        let files: Vec<_> = files.collect();
        let files = files.iter().map(|(path, text)| Committed::File(path, text));
        self.repository.commits(&files.collect::<Vec<_>>());
    }

    fn has_no_skills(&self) {
        self.repository
            .commits(&[Committed::File("README.md", "hello")]);
    }

    fn fetches(&self) -> u32 {
        self.repository.fetches()
    }

    async fn looks_on(&self, gateway: &Gateway) -> std::result::Result<Next, String> {
        let looked = polling::look(gateway.clone(), self.from.to_string()).await;
        self.comes_on(gateway).await;
        looked.map_err(|failed| {
            assert!(
                matches!(failed.then, Then::Next(Next::UsualSince(_)),),
                "it isn't tried sooner"
            );
            failed.why.words
        })
    }

    async fn looks(&self) -> std::result::Result<Next, String> {
        self.looks_on(self.gateway()).await
    }

    async fn comes_on(&self, gateway: &Gateway) {
        comes(gateway, &self.from).await;
    }

    async fn turns_on(&self, id: &str) -> SkillToReview {
        let its = reads(self.gateway(), &self.from, id).await.unwrap();
        turns(self.gateway(), &self.from, id, Some(&its.sum))
            .await
            .unwrap();
        self.comes_on(self.gateway()).await;
        its
    }

    async fn sets(&self, is_trusted: Option<bool>, takes_all: Option<bool>) {
        let asked = SetSource {
            from: self.from.clone(),
            is_trusted,
            takes_all,
            yes: BTreeMap::new(),
            off: [].into(),
        };
        sets(self.gateway(), asked).await.unwrap();
        self.comes_on(self.gateway()).await;
    }

    fn shown_on(&self, gateway: &Gateway) -> SkillSource {
        gateway.index().skill_source(&self.from).unwrap().clone()
    }

    fn shown(&self) -> SkillSource {
        self.shown_on(self.gateway())
    }

    fn is(&self, id: &str) -> (SkillIsNow, Option<Review>) {
        let shown = self.shown();
        let its = shown.skill(id).unwrap();
        (its.is, its.review.clone())
    }

    fn sources(&self) -> Sources {
        let mut core = self.gateway().core();
        core.view().mine::<State>().sources.clone()
    }
}

#[tokio::test]
async fn a_new_version_waits_and_what_was_approved_stays_live() {
    let home = Home::with_two().await;
    let gateway = home.gateway();
    let worker = Worker::joins(gateway, 2).id;
    assert_eq!(home.is("ship"), (SkillIsNow::Off, None));
    assert_eq!(given(gateway, worker), NOBODY);
    let first = home.turns_on("ship").await;
    assert_eq!((&*first.name, &*first.about), ("ship", "For ship"));
    assert_eq!(home.is("ship"), (SkillIsNow::On, None));
    assert!(gets(gateway, worker, &first.sum).await);

    home.push(&[("ship", "2"), ("tidy", "2")]);
    home.looks().await.unwrap();
    let waits = (SkillIsNow::On, Some(Review::HasChanged));
    assert_eq!(home.is("ship"), waits);
    assert_eq!(home.is("tidy"), (SkillIsNow::Off, None), "it isn't used");
    let second = reads(gateway, &home.from, "ship").await.unwrap();
    assert_eq!(second.files[0].since_last_time, Difference::Changed);
    assert!(gets(gateway, worker, &first.sum).await);
    assert!(!gets(gateway, worker, &second.sum).await);
    let stale = turns(gateway, &home.from, "ship", Some(&first.sum)).await;
    assert!(stale.unwrap_err().to_string().contains("changed just now"));

    let again = home.bench.opened_again();
    assert_eq!(home.shown_on(&again), home.shown(), "also after a restart");
    home.turns_on("ship").await;
    assert_eq!(home.is("ship"), (SkillIsNow::On, None));
    assert!(gets(gateway, worker, &second.sum).await);
    assert!(!gets(gateway, worker, &first.sum).await);
    assert_eq!(home.fetches(), 2, "each version once");
}

#[tokio::test]
async fn a_file_is_only_shown_of_the_version_someone_looks_at() {
    let home = Home::with_two().await;
    let gateway = home.gateway();
    let its = reads(gateway, &home.from, "ship").await.unwrap();
    let file = async |sum: &str, path: &str| {
        let asked = ReadSkillFile {
            from: home.from.clone(),
            id: "ship".into(),
            sum: sum.into(),
            path: path.into(),
        };
        let shown = reading::read_skill_file(gateway.clone(), itself(gateway), asked).await;
        shown.map_err(|error| error.to_string())
    };
    assert!(
        file(&its.sum, "SKILL.md")
            .await
            .unwrap()
            .text
            .ends_with('1')
    );
    let elsewhere = file(&its.sum, "../tidy/SKILL.md").await.unwrap_err();
    assert!(elsewhere.contains("it has no"), "{elsewhere}");
    home.push(&[("ship", "2")]);
    home.looks().await.unwrap();
    let older = file(&its.sum, "SKILL.md").await.unwrap_err();
    assert!(older.contains("changed just now"), "{older}");
}

#[tokio::test]
async fn a_review_marks_what_cant_be_seen_and_says_which_files_have_it() {
    let home = Home::new().await;
    let sheet = "---\nname: ship\ndescription: Ships\u{200b} it\n---\nGo\u{202e}.";
    home.repository.commits(&[
        Committed::File("skills/ship/SKILL.md", sheet),
        Committed::File("skills/ship/go.sh", "ls\u{e0041}"),
        Committed::File("skills/ship/plain.md", "Hi 👨\u{200d}👩"),
    ]);
    home.looks().await.unwrap();
    let gateway = home.gateway();
    assert_eq!(home.shown().skill("ship").unwrap().about, "Ships it");
    let its = reads(gateway, &home.from, "ship").await.unwrap();
    assert_eq!(its.about, "Ships it");
    assert!(its.sheet.ends_with("Go[U+202E]."), "{}", its.sheet);
    assert_eq!(its.not_shown.marked_characters, 2);
    let hidden = its.files.iter();
    let hidden = hidden.map(|file| (&*file.path, file.not_shown.hidden_characters));
    let all = [("SKILL.md", 2), ("go.sh", 1), ("plain.md", 0)];
    assert_eq!(hidden.collect::<Vec<_>>(), all);
    let asked = ReadSkillFile {
        from: home.from.clone(),
        id: "ship".into(),
        sum: its.sum,
        path: "go.sh".into(),
    };
    let opened = reading::read_skill_file(gateway.clone(), itself(gateway), asked).await;
    let opened = opened.unwrap();
    assert_eq!(opened.text, "ls[hidden: \"A\"]");
    assert_eq!(opened.not_shown.marked_characters, 1);
}

#[tokio::test]
async fn new_versions_go_live_by_themselves_only_once_somebody_said_so() {
    let home = Home::with_two().await;
    home.turns_on("ship").await;
    let is_on = |sum_of: &str| {
        let shown = home.shown();
        let its = shown.skill(sum_of);
        its.is_some_and(|its| its.is == SkillIsNow::On && its.review.is_none())
    };
    assert!(!home.shown().is_trusted && !home.shown().takes_all);
    home.push(&[("new", "1"), ("ship", "2"), ("tidy", "1")]);
    home.looks().await.unwrap();
    assert!(!is_on("ship"));
    home.sets(Some(true), None).await;
    assert!(is_on("ship") && !is_on("new"), "only the ones that are on");
    home.sets(None, Some(true)).await;
    assert!(is_on("new") && is_on("tidy"));
    home.sets(Some(false), None).await;
    home.push(&[("last", "1"), ("new", "1"), ("ship", "3"), ("tidy", "1")]);
    home.looks().await.unwrap();
    assert_eq!(home.is("last"), (SkillIsNow::Off, Some(Review::IsNew)));
    assert_eq!(home.is("ship"), (SkillIsNow::On, Some(Review::HasChanged)));
    let audited = home.bench.audited().join("\n");
    assert!(audited.contains("approved every new version from Acme/skills, without a review"));
    let by_itself = audited.matches("approved ship from Acme/skills without a review");
    assert_eq!(by_itself.count(), 1, "{audited}");
}

#[tokio::test]
async fn one_thats_gone_from_its_repository_stays_on_and_says_so() {
    let home = Home::with_two().await;
    let its = home.turns_on("ship").await;
    let worker = Worker::joins(home.gateway(), 2).id;
    home.push(&[("tidy", "1")]);
    home.looks().await.unwrap();
    assert!(home.shown().skill("ship").unwrap().is_gone);
    assert!(gets(home.gateway(), worker, &its.sum).await);
    turns(home.gateway(), &home.from, "ship", None)
        .await
        .unwrap();
    assert_eq!(home.shown().skill("ship"), None);
    assert_eq!(given(home.gateway(), worker), NOBODY);
}

#[tokio::test]
async fn another_repository_under_the_same_name_changes_nothing() {
    let home = Home::with_two().await;
    home.turns_on("ship").await;
    home.sets(Some(true), None).await;
    let worker = Worker::joins(home.gateway(), 2).id;
    assert_eq!(given(home.gateway(), worker), ["ship"]);
    home.repository.loses_its_history();
    home.repository.there().id = 8;
    let before = home.shown();
    home.push(&[("ship", "2")]);
    let why = home.looks().await.unwrap_err();
    assert!(why.contains("another repository"), "{why}");
    assert_eq!(home.shown(), before);
    assert!(home.shown().is_trusted);
    assert_eq!(given(home.gateway(), worker), ["ship"]);
}

#[tokio::test]
async fn a_renamed_repository_goes_on_and_nobody_gets_in_with_its_old_name() {
    let home = Home::with_two().await;
    home.turns_on("ship").await;
    home.sets(Some(true), None).await;
    let worker = Worker::joins(home.gateway(), 2).id;
    home.repository.is_renamed("Acme/tools");
    home.looks().await.unwrap();
    assert_eq!(home.shown().name, "Acme/tools");
    home.repository.is_taken("Acme/skills", 9);
    home.push(&[("ship", "2")]);
    home.looks().await.unwrap();
    home.comes_on(home.gateway()).await;
    assert_eq!(given(home.gateway(), worker), ["ship"]);
    assert_eq!(home.is("ship"), (SkillIsNow::On, None));
    let ship = reads(home.gateway(), &home.from, "ship").await.unwrap();
    assert!(gets(home.gateway(), worker, &ship.sum).await);
}

#[tokio::test]
async fn a_skill_without_a_name_keeps_its_id_when_its_repository_is_renamed() {
    let home = Home::new().await;
    let sheet = "---\ndescription: The only one\n---\n";
    home.repository
        .commits(&[Committed::File("SKILL.md", sheet)]);
    home.looks().await.unwrap();
    let ids = || -> Vec<_> {
        home.shown()
            .skills
            .iter()
            .map(|its| its.id.clone())
            .collect()
    };
    let before = ids();
    assert_eq!(before.len(), 1);
    home.turns_on(&before[0]).await;
    home.repository.is_renamed("Acme/better");
    home.repository
        .commits(&[Committed::File("SKILL.md", &format!("{sheet}2"))]);
    home.looks().await.unwrap();
    assert_eq!(ids(), before);
    assert_eq!(home.is(&before[0]).0, SkillIsNow::On);
}

#[tokio::test]
async fn a_private_repositorys_skills_wait_for_the_account_that_can_read_it() {
    let home = Home::new().await;
    let token = |who: &str| format!("gho-{who}");
    let tokens = ["dana", "sam", "kim"].map(token);
    let tokens = tokens.each_ref().map(|token| ("x-access-token", &**token));
    home.repository.is_only_readable_with(&tokens);
    let gateway = home.gateway();
    let signs = |who: Option<&str>| {
        let github = GitHub {
            who: who.map(str::to_owned),
            ..gateway.index().github
        };
        gateway.with(|core| {
            let token = who.map(|who| Hidden(token(who)));
            let signed_out = Error::SignedOut("GitHub");
            core.view().github().use_token(token.ok_or(signed_out));
            core.view().show(News::GitHub { github });
            github_changed(&mut core.view());
        });
    };
    let worker = Worker::joins(gateway, 2).id;
    home.push(&[("ship", "1")]);
    signs(Some("dana"));
    home.looks().await.unwrap();
    home.turns_on("ship").await;
    assert_eq!(given(gateway, worker), ["ship"]);
    let is_open = |is_open: bool| home.repository.there().is_gone = !is_open;
    is_open(false);
    signs(Some("sam"));
    let looked = polling::look(gateway.clone(), home.from.to_string()).await;
    assert!(looked.is_err());
    home.comes_on(gateway).await;
    assert_eq!(given(gateway, worker), NOBODY, "dana's copy proves nothing");
    assert!(home.shown().lacks_its_account);
    home.sets(Some(false), None).await;
    assert!(home.shown().lacks_its_account, "sam still hasn't read it");
    is_open(true);
    home.looks().await.unwrap();
    assert_eq!(given(gateway, worker), ["ship"], "it reads the same files");
    assert!(!home.shown().lacks_its_account);

    let fetches = home.fetches();
    signs(None);
    assert_eq!(given(gateway, worker), NOBODY);
    assert!(home.shown().lacks_its_account);
    signs(Some("sam"));
    assert_eq!(given(gateway, worker), ["ship"]);
    assert!(!home.shown().lacks_its_account);
    assert_eq!(home.is("ship"), (SkillIsNow::On, None));
    let again = home.bench.opened_again();
    assert!(
        home.shown_on(&again).lacks_its_account,
        "it isn't signed in"
    );
    assert_eq!(home.fetches(), fetches, "nothing was forgotten");

    let too_many = (0..=1_000).map(|at| format!("skills/{at}/SKILL.md"));
    let too_many: Vec<_> = too_many.collect();
    let too_many = too_many.iter().map(|path| Committed::File(path, ""));
    home.repository.commits(&too_many.collect::<Vec<_>>());
    signs(Some("kim"));
    assert!(home.looks().await.is_err(), "its newest can't be read");
    assert_eq!(
        given(gateway, worker),
        ["ship"],
        "what was approved still can"
    );
}

#[tokio::test]
async fn a_failure_of_an_earlier_version_goes_at_the_next_look() {
    let home = Home::with_two().await;
    home.turns_on("ship").await;
    let failed = |sum: &str| {
        let failed = model::Failed {
            why: "it's gone".into(),
            sum: sum.into(),
        };
        home.gateway().with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                settle(step, |all| {
                    change_one(all, &home.from, |source| {
                        source.entries.get_mut("ship").unwrap().failed = Some(failed);
                    });
                })
            })
            .unwrap();
        });
    };
    failed("before");
    assert!(matches!(home.is("ship").1, Some(Review::Again { .. })));
    home.looks().await.unwrap();
    assert_eq!(home.is("ship"), (SkillIsNow::On, None));
    assert_eq!(home.fetches(), 1, "nothing new was listed");
}

#[tokio::test]
async fn whats_refused_is_downloaded_again_only_once_its_new_or_somebody_asks() {
    let home = Home::new().await;
    home.has_no_skills();
    let no_skills = || Err("it has no skills".to_owned());
    for _ in 0..3 {
        assert_eq!(home.looks().await, no_skills());
        let again = home.bench.opened_again();
        assert_eq!(home.looks_on(&again).await, no_skills());
        assert_eq!(home.fetches(), 1);
    }
    let gateway = home.gateway();
    let checks = check(gateway.clone(), itself(gateway), CheckSkills::default());
    at_once(checks).unwrap();
    assert!(home.looks().await.is_err());
    assert_eq!(home.fetches(), 1, "the clone has it");

    home.push(&[("ship", "1"), ("tidy", "1")]);
    assert!(home.looks().await.is_ok());
    assert_eq!(home.fetches(), 2, "there's a new one");
    home.turns_on("ship").await;
    home.has_no_skills();
    assert_eq!(home.looks().await, no_skills());
    let shown = home.shown();
    assert_eq!(shown.skills.len(), 1, "nobody can turn on one that's gone");
    assert!(shown.skill("ship").unwrap().is_gone);
    assert_eq!(home.is("ship"), (SkillIsNow::On, None));
}

#[tokio::test]
async fn a_lost_copy_whose_commit_is_gone_waits_for_a_review_of_the_newest() {
    let home = Home::with_two().await;
    let gateway = home.gateway();
    let its = home.turns_on("ship").await;
    home.push(&[("ship", "2")]);
    home.looks().await.unwrap();
    let worker = Worker::joins(gateway, 2).id;
    drop(tokio::spawn(gateway.clone().works()));
    loses(gateway, &its.sum);
    let is_cut_off = |is_cut_off| home.repository.there().is_gone = is_cut_off;
    fs::remove_dir_all(gateway.folder().join("clones")).unwrap();
    home.repository.loses_its_history();
    home.push(&[("ship", "2")]);
    is_cut_off(true);
    assert!(!gets(gateway, worker, &its.sum).await);
    home.comes_on(gateway).await;
    assert_eq!(
        home.is("ship").1,
        Some(Review::HasChanged),
        "GitHub may be back"
    );
    is_cut_off(false);
    home.comes_on(gateway).await;
    let (is, review) = home.is("ship");
    assert_eq!(is, SkillIsNow::Off);
    assert!(matches!(review, Some(Review::Again { .. })), "{review:?}");
    home.turns_on("ship").await;
    assert_eq!(home.is("ship"), (SkillIsNow::On, None));
}

#[tokio::test]
async fn whats_removed_goes_with_its_rows_its_job_and_its_files() {
    let home = Home::with_two().await;
    let its = home.turns_on("ship").await;
    let gateway = home.gateway();
    let key = polling::key(&home.from);
    assert!(gateway.index().work.contains_key(&key));
    assert_eq!(copies_of(gateway, &its.sum).len(), 1);
    home.removes();
    assert_eq!(home.sources(), Sources::new());
    assert!(gateway.index().skill_sources.is_empty());
    assert!(!gateway.index().work.contains_key(&key));
    home.looks().await.unwrap();
    assert_eq!(home.sources(), Sources::new(), "a look that ends late");
    polling::tidies(gateway.clone(), String::new())
        .await
        .unwrap();
    for folder in ["copies", "newest"] {
        let sources = fs::read_dir(gateway.folder().join("skills").join(folder)).unwrap();
        let left = sources.flat_map(|its| fs::read_dir(its.unwrap().path()).unwrap());
        assert_eq!(left.count(), 0, "{folder}");
    }
    let again = home.bench.opened_again();
    assert!(again.index().skill_sources.is_empty());
    home.adds();
    home.looks().await.unwrap();
    assert_eq!(home.is("ship"), (SkillIsNow::Off, None), "it's a new start");
}

#[tokio::test]
async fn a_change_is_kept_whole_or_not_at_all() {
    let home = Home::with_two().await;
    let sum = home.shown().skill("ship").unwrap().sum.clone().unwrap();
    let refused = home
        .bench
        .refused_at_each_write(|| at_once(turns(home.gateway(), &home.from, "ship", Some(&sum))));
    assert!(refused > 0);
    let is = home.is("ship").0;
    assert_eq!(is, SkillIsNow::Coming);
}

#[tokio::test]
async fn a_device_hears_of_its_skills_when_they_change_and_when_it_comes_back() {
    let home = Home::with_two().await;
    let gateway = home.gateway();
    let mut worker = Worker::joins(gateway, 2);
    let is_told = |what: &GatewayRequest| matches!(what, GatewayRequest::Skills(_));
    worker.is_asked(is_told).await;
    home.push(&[("ship", "1"), ("tidy", "2")]);
    home.looks().await.unwrap();
    assert!(worker.wasnt_asked(is_told), "none of them is on");
    home.turns_on("ship").await;
    worker.is_asked(is_told).await;
    home.looks().await.unwrap();
    assert!(worker.wasnt_asked(is_told));
    worker.comes_back(gateway);
    worker.is_asked(is_told).await;
}

#[tokio::test]
async fn a_device_hears_all_that_a_skill_says_its_for_and_people_the_start_of_it() {
    let home = Home::new().await;
    let about = "Ships it. ".repeat(50).trim_end().to_owned();
    let sheet = format!("---\nname: ship\ndescription: {about}\n---\n1");
    let file = Committed::File("skills/ship/SKILL.md", &sheet);
    home.repository.commits(&[file]);
    home.looks().await.unwrap();
    home.turns_on("ship").await;
    let worker = Worker::joins(home.gateway(), 2).id;
    let told = home
        .gateway()
        .with(|core| distribution::skills_for_device(&core.view(), worker));
    assert_eq!(told[0].about, about);
    let shown = home.shown().skills[0].about.clone();
    assert!(shown.ends_with('…'), "{shown}");
}

#[tokio::test]
async fn a_damaged_copy_is_fetched_again_and_a_lost_one_too() {
    let home = Home::with_two().await;
    let gateway = home.gateway();
    let its = home.turns_on("ship").await;
    let worker = Worker::joins(gateway, 2).id;
    drop(tokio::spawn(gateway.clone().works()));
    fs::remove_dir_all(gateway.folder().join("skills/newest")).unwrap();
    let copy = copies_of(gateway, &its.sum).remove(0);
    for damages in [
        (|copy: &PathBuf| fs::write(copy, "Else.")) as fn(&PathBuf) -> _,
        |copy| fs::remove_file(copy),
    ] {
        damages(&copy).unwrap();
        assert!(gets(gateway, worker, &its.sum).await);
        assert_eq!(home.is("ship"), (SkillIsNow::On, None));
    }
}

#[test]
fn rows_from_before_lose_what_nobody_reads_now() {
    let database = rusqlite::Connection::open_in_memory().unwrap();
    let before = r#"
        CREATE TABLE kept (kind TEXT, id TEXT, held TEXT);
        INSERT INTO kept VALUES
            ('skills', 'a', '{"is":{"commit":"2"},"as_of_ms":5,"trouble":"no","mark":"a 2"}'),
            ('pr', 'b', '{"mark":"b"}');"#;
    database.execute_batch(before).unwrap();
    database.execute_batch(WITHOUT_MARKS).unwrap();
    let rows = "SELECT group_concat(held, ' ') FROM kept";
    let rows: String = database.query_row(rows, [], |row| row.get(0)).unwrap();
    assert_eq!(rows, r#"{"is":{"commit":"2"},"as_of_ms":5} {"mark":"b"}"#);
}

#[test]
fn what_a_project_brings_is_known_after_a_restart_until_its_gone() {
    let bench = Bench::new();
    let by = reported::By {
        project: ProjectId::made_at(1),
        profile: ProfileId::made_at(1),
    };
    let skill = |name: &str| meh_proto::skills::Skill {
        name: name.to_owned(),
        about: String::new(),
        is_only_here: false,
    };
    let [laptop, gpu] = [2, 3].map(|at| Worker::joins(&bench.gateway, at).id);
    let learns = |gateway: &Gateway, device, own: &[&str]| {
        let mut core = gateway.core();
        let mut found = vec![skill("look")];
        found.extend(own.iter().map(|its| meh_proto::skills::Skill {
            is_only_here: true,
            ..skill(its)
        }));
        let learn = |step: &mut Step| reported::learn(step, by, device, &found);
        core.save(While::ItsTheGateway, Keep::Soon, learn).unwrap();
    };
    let known = |gateway: &Gateway, device, given: &[&str]| {
        let given = given.iter().map(|its| skill(its)).collect();
        let mut core = gateway.core();
        let view = core.view();
        let all = view.mine::<State>().brought.with(by, device, given);
        all.into_iter().map(|its| its.name).collect::<Vec<_>>()
    };
    let mine = "mine";
    learns(&bench.gateway, laptop, &[mine]);
    let none = known(&bench.gateway, Some(laptop), &[]);
    assert!(none.is_empty(), "there's no such project");
    bench.gateway.set(project(by.project, "api")).unwrap();
    let profile = Adds::Profile {
        id: by.profile,
        harness: Harness::Codex,
        account: Account::key("sk-good-4f2a"),
    };
    bench.gateway.set(profile).unwrap();
    learns(&bench.gateway, laptop, &[mine]);
    learns(&bench.gateway, gpu, &["theirs"]);

    let again = bench.opened_again();
    assert_eq!(known(&again, None, &["acme:test"]), ["look", "acme:test"]);
    assert_eq!(known(&again, None, &["look"]), ["look"], "each once");
    assert_eq!(known(&again, Some(laptop), &[]), ["look", mine]);
    learns(&again, gpu, &[]);
    assert_eq!(known(&again, Some(gpu), &[]), ["look"], "it's gone there");
    let device = laptop;
    again.set(RemoveDevice { device }).unwrap();
    assert_eq!(known(&again, Some(laptop), &[]), ["look"]);
    let profile = by.profile;
    again.set(RemoveProfile { profile }).unwrap();
    assert!(known(&again, None, &[]).is_empty());
}

impl Home {
    async fn read_in_a_visit(&self) -> SkillsRead {
        let look = Look::new(self.gateway().clone());
        let github = look.view(|view| view.github().clone());
        let turn = github.waits_for_turn(SignInUse::Never).await.unwrap();
        let reads = async |visited| Ok(SkillsRead::of(&look, ITS, &visited).await.unwrap());
        match github.visit(turn, ITS, reads).await.unwrap() {
            Visit::Read(read) => read,
            _ => panic!("it's there"),
        }
    }

    fn keeps(&self, read: SkillsRead) {
        let kept = self
            .gateway()
            .with(|core| core.save(While::ItsTheGateway, Keep::ForSure, |step| read.keep(step)));
        kept.unwrap();
    }

    fn names(&self) -> Vec<String> {
        let shown = self.shown();
        shown.skills.into_iter().map(|its| its.name).collect()
    }
}

#[tokio::test]
async fn skills_of_a_visit_are_listed_even_if_a_file_cant_be_kept() {
    let home = Home::new().await;
    home.push(&[("ship", "1"), ("tidy", "1")]);
    let read = home.read_in_a_visit().await;
    let sheet = "---\nname: ship\ndescription: For ship\n---\n1";
    let copy = Copy::of(files(&[("SKILL.md", sheet, false)])).unwrap();
    let newest = home.gateway().folder().join("skills/newest");
    let source = fs::read_dir(newest).unwrap().next().unwrap().unwrap();
    let in_its_place = source.path().join(sum_of_all(&copy.sums()));
    fs::create_dir_all(in_its_place.join("a")).unwrap();
    home.keeps(read);
    assert_eq!(home.names(), ["ship", "tidy"]);
    let kept = home.gateway().with(|core| {
        let view = core.view();
        let state = view.mine::<State>();
        let source = &state.sources[&home.from];
        let is_kept = |id| {
            let sum = &source.now(id).unwrap().sum;
            state
                .copies
                .has(&Place::newest(&home.from, &source.mark, sum))
        };
        ["ship", "tidy"].map(is_kept)
    });
    assert_eq!(kept, [false, true]);
    fs::remove_dir_all(in_its_place).unwrap();
    let sum = sum_of_all(&copy.sums());
    let turned = turns(home.gateway(), &home.from, "ship", Some(&sum));
    turned.await.unwrap();
    home.comes_on(home.gateway()).await;
    assert_eq!(home.is("ship").0, SkillIsNow::On);
}

#[tokio::test]
async fn a_visit_updates_a_known_source_unless_it_changed_meanwhile() {
    let home = Home::with_two().await;
    home.push(&[("new", "1")]);
    let read = home.read_in_a_visit().await;
    home.keeps(read);
    assert_eq!(home.names(), ["new"]);
    home.push(&[("older", "1")]);
    let read = home.read_in_a_visit().await;
    home.push(&[("newest", "1")]);
    home.looks().await.unwrap();
    home.keeps(read);
    assert_eq!(home.names(), ["newest"]);
}

#[tokio::test]
async fn several_changes_in_one_save_are_all_kept() {
    let home = Home::with_two().await;
    let changed = home.gateway().with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            settle(step, |all| {
                change_one(all, &home.from, |its| its.is_trusted(true))
            })?;
            settle(step, |all| {
                change_one(all, &home.from, |its| its.takes_all(true))
            })
        })
    });
    changed.unwrap();
    for gateway in [home.gateway(), &home.bench.opened_again()] {
        let shown = home.shown_on(gateway);
        assert_eq!((shown.is_trusted, shown.takes_all), (true, true));
    }
}
