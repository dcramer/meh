use super::{requests::check, *};
use crate::gateway::{
    Gateway, Keep, While,
    base::{kept::KeptKind, work::Next},
    bench::{Adds, Bench, Worker, at_once, project},
};
use crate::now_ms;
use axum::{Router, extract::State as Shared, http::Uri};
use meh_link::api::{
    Scope, What,
    members::RemoveDevice,
    profiles::RemoveProfile,
    settings::{Change, Pick},
    skills::CheckSkills,
    todos::{Repositories, What as Todo},
};
use meh_proto::{
    id::{ProfileId, ProjectId},
    profile::{Account, Harness},
};
use serde_json::json;
use std::{
    fs,
    iter::repeat_with,
    sync::{Arc, Mutex},
};
use tokio::net::TcpListener;

const ITS: &str = "acme/skills";

fn version(commit: &str, is_yours: bool, skills: &[(&str, &str)]) -> Version {
    let skill = |sum: &str| Skill {
        sum: sum.to_owned(),
        ..Skill::default()
    };
    let skills = skills.iter();
    Version {
        commit: commit.to_owned(),
        is_yours,
        skills: skills
            .map(|(n, sum)| ((*n).to_owned(), skill(sum)))
            .collect(),
        ..Version::default()
    }
}

fn only(name: &str) -> Picked {
    Picked::Only([name.to_owned()].into())
}

#[test]
fn someone_elses_change_waits_only_when_its_to_a_skill_thats_on() {
    let before = version("1", false, &[("a", "1"), ("b", "1")]);
    let newest = version("2", false, &[("a", "1"), ("b", "2"), ("c", "1")]);
    let decided = |picked: &Picked| {
        let version = decide(Some(&before), &newest, picked, true);
        let waiting: Vec<_> = version.waiting.into_iter().collect();
        (version.commit, waiting.join(" "))
    };
    assert_eq!(decided(&only("a")), ("2".into(), String::new()));
    assert_eq!(decided(&only("b")), ("1".into(), "b".into()));
    assert_eq!(decided(&Picked::All), ("1".into(), "b c".into()));
    assert_eq!(decided(&Picked::default()), ("2".into(), String::new()));
    let gone = version("3", false, &[("a", "1")]);
    let waits = decide(Some(&before), &gone, &only("b"), true);
    assert_eq!(waits.waiting, ["b".to_owned()].into());
    assert_eq!(shown(&waits, "2", false).gone, ["b"]);
}

#[test]
fn switching_a_skill_off_and_on_doesnt_take_its_change() {
    let before = version("1", false, &[("a", "1"), ("b", "1")]);
    let newest = version("2", false, &[("a", "2"), ("b", "1")]);
    let waits = decide(Some(&before), &newest, &only("a"), true);
    let off = decide(Some(&waits), &newest, &Picked::default(), true);
    assert_eq!((&*off.commit, off.waiting.len()), ("1", 1));
    let on = decide(Some(&off), &newest, &Picked::All, true);
    assert_eq!(on, waits);
    let back = version("3", false, &[("a", "1"), ("b", "2")]);
    assert_eq!(decide(Some(&off), &back, &only("a"), true), back);
}

#[test]
fn the_first_version_and_every_one_of_yours_is_used() {
    let newest = version("2", false, &[("a", "2")]);
    assert_eq!(decide(None, &newest, &Picked::All, true), newest);
    let before = version("1", true, &[("a", "1")]);
    let yours = version("2", true, &[("a", "2")]);
    let decided = decide(Some(&before), &yours, &Picked::All, true);
    assert_eq!(decided, yours);
}

#[test]
fn nothing_changes_by_itself_while_automatic_updates_are_off() {
    let before = version("1", true, &[("a", "1")]);
    let yours = version("2", true, &[("a", "2")]);
    let waits = decide(Some(&before), &yours, &Picked::All, false);
    assert_eq!((&*waits.commit, waits.waiting.len()), ("1", 1));
    assert_eq!(decide(Some(&waits), &yours, &Picked::All, true), yours);
    assert_eq!(decide(None, &yours, &Picked::All, false), yours);
}

#[test]
fn what_waits_says_since_when_and_anew_when_more_does() {
    let bench = Bench::new();
    adds(&bench);
    let changed_ms = |newest: &Version| {
        finds(&bench, newest);
        bench.gateway.index().skills[ITS].changed_ms
    };
    assert_eq!(
        changed_ms(&version("1", false, &[("a", "1"), ("b", "1")])),
        0
    );
    let first = version("2", false, &[("a", "2"), ("b", "1")]);
    let since = changed_ms(&first);
    assert!(since > 0);
    assert!(repeat_with(now_ms).any(|now| now > since));
    assert_eq!(changed_ms(&first), since);
    assert!(changed_ms(&version("3", false, &[("a", "2"), ("b", "2")])) > since);
    let asks = || {
        let todos = bench.gateway.index().todos;
        todos.iter().map(|its| its.what).collect::<Vec<_>>()
    };
    let picks = |pick: Pick| {
        let repository = ITS.to_owned();
        let picked = Change::Skills { repository, pick };
        bench.gateway.set(picked).unwrap();
    };
    let review = Todo::RepositorySkills {
        skills_in: Repositories::GitHub,
    };
    assert_eq!(asks(), [review]);
    let again = changed_ms(&version("3", false, &[("a", "2"), ("b", "2")]));
    assert!(repeat_with(now_ms).any(|now| now > again));
    let more = changed_ms(&version("3.1", false, &[("a", "2.1"), ("b", "2")]));
    assert!(more > again, "the same skill changed once more");
    picks(Pick::Nothing);
    assert_eq!(asks(), [], "what's off needs no review");
    picks(Pick::All);
    assert_eq!(asks(), [review]);
    assert_eq!(
        changed_ms(&version("4", true, &[("a", "3"), ("b", "2")])),
        0
    );
    assert!(bench.gateway.index().todos.is_empty());
}

fn adds(bench: &Bench) {
    let repository = || ITS.to_owned();
    let added = Change::AddSkills {
        repository: repository(),
        group: None,
    };
    let picked = Change::Skills {
        repository: repository(),
        pick: Pick::All,
    };
    for change in [added, picked] {
        bench.gateway.set(change).unwrap();
    }
}

fn removes(bench: &Bench) {
    let repository = ITS.to_owned();
    let gateway = &bench.gateway;
    gateway.set(Change::RemoveSkills { repository }).unwrap();
}

fn finds(bench: &Bench, newest: &Version) {
    let newest = newest.clone();
    let mut core = bench.gateway.core();
    core.save(While::ItsTheGateway, Keep::Soon, |step| {
        settle(step, |known| {
            known.newest.entry(ITS.into()).or_default().is = Some(newest);
        })
    })
    .unwrap();
    changed_versions(&mut core.view());
}

fn known(bench: &Bench) -> Known {
    bench.gateway.core().view().mine::<State>().known.clone()
}

#[test]
fn when_it_cant_be_read_whats_in_use_the_newest_waits_until_someone_says_so() {
    let bench = Bench::new();
    adds(&bench);
    finds(&bench, &version("1", false, &[("a", "1")]));
    finds(&bench, &version("2", false, &[("a", "2")]));
    let database = rusqlite::Connection::open(bench.database()).unwrap();
    let change = "UPDATE kept SET held = '{' WHERE kind = 'skills in use'";
    assert_eq!(database.execute(change, []).unwrap(), 1);
    let again = bench.opened_again();
    again
        .set(project(ProjectId::made_at(9), "another"))
        .unwrap();
    let its = again.index().skills[ITS].clone();
    assert_eq!((&*its.newest, &*its.changed), ("2", &["a".to_owned()][..]));
    assert!(its.gone.is_empty());
    assert!(its.skills.is_empty());
    let worker = Worker::joins(&again, 5);
    let core = &mut again.core();
    assert_eq!(packs_for(&core.view(), worker.id), Packs::new());
}

#[test]
fn rows_from_before_are_read_as_they_were() {
    let bench = Bench::new();
    adds(&bench);
    let its = version("1", false, &[("a", "1")]);
    let newest = version("2", false, &[("a", "2")]);
    let waits = Version {
        waiting: ["a".to_owned()].into(),
        since_ms: 7,
        ..its
    };
    let before = json!({
        "is": newest, "as_of_ms": 5, "trouble": "couldn't reach GitHub", "mark": "acme/skills 2 false",
    });
    {
        let core = bench.gateway.core();
        core.store
            .keep(KeptKind::SkillsInUse, &ITS, Some(&waits))
            .unwrap();
        core.store
            .keep(KeptKind::SkillsNewest, &ITS, Some(&before))
            .unwrap();
    }
    let again = bench.opened_again();
    let mut core = again.core();
    let known = core.view().mine::<State>().known.clone();
    assert_eq!(known.in_use[ITS], waits);
    let its = Newest {
        is: Some(newest),
        as_of_ms: 5,
        refused: None,
    };
    assert_eq!(known.newest[ITS], its);
    let shown = &core.index.skills[ITS];
    assert_eq!((&*shown.commit, &*shown.newest), ("1", "2"));
    assert_eq!(
        (&shown.changed, shown.updated_ms),
        (&vec!["a".to_owned()], 7)
    );
    let doing = &core.index.work[&key(ITS)];
    assert_eq!((doing.last_ms, doing.trouble.as_ref()), (Some(5), None));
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
fn whats_no_longer_shared_goes_with_its_rows_and_its_job() {
    let bench = Bench::new();
    adds(&bench);
    finds(&bench, &version("1", false, &[("a", "1")]));
    assert!(bench.gateway.index().work.contains_key(&key(ITS)));
    removes(&bench);
    assert_eq!(known(&bench), Known::default());
    let index = bench.gateway.index();
    assert!(index.skills.is_empty() && index.work.is_empty());
    let again = bench.opened_again();
    let saved = again.core().view().mine::<State>().known.clone();
    assert_eq!(saved, Known::default());
    finds(&bench, &version("2", false, &[]));
    assert_eq!(known(&bench), Known::default(), "a look that ends late");
}

#[test]
fn whats_kept_is_all_or_nothing() {
    let bench = Bench::new();
    adds(&bench);
    finds(&bench, &version("1", false, &[("a", "1")]));
    let before = bench.everything();
    let database = bench.refuse_write(2);
    let mut core = bench.gateway.core();
    let newest = version("2", true, &[("a", "2")]);
    let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
        settle(step, |known| {
            known.newest.get_mut(ITS).unwrap().is = Some(newest);
        })
    });
    drop(core);
    crate::gateway::bench::allow_writes(&database);
    assert!(saved.is_err());
    assert_eq!(bench.everything(), before);
}

#[tokio::test]
async fn a_device_hears_of_its_packs_when_they_change_and_when_it_comes_back() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    gateway.set(project(ProjectId::made_at(1), "meh")).unwrap();
    adds(&bench);
    let mut worker = Worker::joins(gateway, 2);
    let is_told = |what: &What| matches!(what, What::Skills(_));
    worker.is_asked(is_told).await;
    finds(&bench, &version("1", false, &[("a", "1")]));
    worker.is_asked(is_told).await;
    finds(&bench, &version("1", false, &[("a", "1")]));
    assert!(worker.wasnt_asked(is_told));
    worker.comes_back(gateway);
    worker.is_asked(is_told).await;
}

#[tokio::test]
async fn a_device_hears_all_that_a_skill_says_its_for_and_people_the_start_of_it() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    gateway.set(project(ProjectId::made_at(1), "meh")).unwrap();
    adds(&bench);
    let picks = [Pick::Nothing, Pick::Also("a".into())];
    for pick in picks {
        let repository = ITS.to_owned();
        gateway.set(Change::Skills { repository, pick }).unwrap();
    }
    let about = "Ships it. ".repeat(50);
    let mut its = version("1", false, &[("a", "1"), ("b", "1")]);
    its.skills.get_mut("a").unwrap().about.clone_from(&about);
    finds(&bench, &its);
    let mut worker = Worker::joins(gateway, 2);
    let told = loop {
        if let What::Skills(told) = worker.next_order().await.what {
            break told;
        }
    };
    let only_a = BTreeMap::from([("a".to_owned(), about)]);
    assert_eq!(told.skills, BTreeMap::from([(ITS.to_owned(), only_a)]));
    let shown = &gateway.index().skills[ITS].skills[0];
    assert!(shown.about.ends_with('…'), "{}", shown.about);
}

#[tokio::test]
async fn what_was_kept_with_short_descriptions_is_downloaded_once_more() {
    let (repository, at) = Repository::starts().await;
    repository.push('1', "skills/ship/SKILL.md");
    let bench = Bench::with_github(&at);
    adds(&bench);
    let look = async || {
        looking::look(bench.gateway.clone(), ITS.into())
            .await
            .unwrap()
    };
    look().await;
    look().await;
    assert_eq!(repository.archives(), 1);
    let from_before = Version {
        has_whole_abouts: false,
        ..known(&bench).in_use[ITS].clone()
    };
    finds(&bench, &from_before);
    look().await;
    look().await;
    assert_eq!(repository.archives(), 2);
    assert!(known(&bench).in_use[ITS].has_whole_abouts);
}

#[tokio::test]
async fn only_what_no_version_names_is_tidied_away() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    adds(&bench);
    let its = Version {
        sum: "named".into(),
        ..version("1", false, &[])
    };
    finds(&bench, &its);
    let folder = gateway.folder().join("skills/packs");
    fs::create_dir_all(&folder).unwrap();
    for file in ["named", "old", "coming-1", "coming-2"] {
        fs::write(folder.join(file), "").unwrap();
    }
    let long_ago = std::time::SystemTime::now() - 2 * CLOSED;
    let left = fs::File::create(folder.join("coming-2")).unwrap();
    left.set_modified(long_ago).unwrap();
    let its_done = gateway.core().view().mine::<State>().tidied.clone();
    assert_eq!(its_done, None);
    let next = packs::tidy(gateway.clone(), String::new()).await.unwrap();
    assert!(matches!(next, Next::At(_)), "a download may still come");
    let mut left: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["coming-1", "named"]);
}

#[derive(Clone, Default)]
struct Repository(Arc<Mutex<(char, String, u32, bool)>>);

impl Repository {
    async fn starts() -> (Self, String) {
        let repository = Self::default();
        let router = Router::new()
            .fallback(answers)
            .with_state(repository.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await });
        (repository, at)
    }

    fn push(&self, commit: char, file: &str) {
        let mut its = self.0.lock().unwrap();
        (its.0, its.1) = (commit, file.to_owned());
    }

    fn is_yours(&self) {
        self.0.lock().unwrap().3 = true;
    }

    fn archives(&self) -> u32 {
        self.0.lock().unwrap().2
    }
}

async fn answers(Shared(repository): Shared<Repository>, uri: Uri) -> Vec<u8> {
    let (commit, file, archives, is_yours) = &mut *repository.0.lock().unwrap();
    match uri.path() {
        "/repos/acme/skills" => json!({ "permissions": { "push": is_yours } })
            .to_string()
            .into_bytes(),
        "/repos/acme/skills/commits/HEAD" => commit.to_string().repeat(40).into_bytes(),
        _ => {
            *archives += 1;
            archive::tests::archive(&[archive::tests::Item::File(file, "")])
        }
    }
}

#[tokio::test]
async fn whats_refused_is_downloaded_again_only_once_its_new_or_somebody_asks() {
    let (repository, at) = Repository::starts().await;
    repository.push('1', "README.md");
    let bench = Bench::with_github(&at);
    let gateway = &bench.gateway;
    adds(&bench);
    let look = async |gateway: &crate::gateway::Gateway| {
        let did = looking::look(gateway.clone(), ITS.into()).await;
        did.map_err(|failed| {
            assert_eq!(failed.next, Some(Next::Usual), "it isn't tried sooner");
            failed.why.words
        })
    };
    for _ in 0..3 {
        assert_eq!(look(gateway).await, Err("it has no skills".into()));
        let again = bench.opened_again();
        assert_eq!(look(&again).await, Err("it has no skills".into()));
        assert_eq!(repository.archives(), 1);
    }
    let itself = gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap();
    let checks = check(gateway.clone(), itself, CheckSkills::default());
    at_once(checks).unwrap();
    assert!(look(gateway).await.is_err());
    assert_eq!(repository.archives(), 2, "somebody asked");

    repository.push('2', "skills/ship/SKILL.md");
    assert_eq!(look(gateway).await, Ok(Next::Usual));
    assert_eq!(repository.archives(), 3, "there's a new one");
    repository.push('3', "README.md");
    assert!(look(gateway).await.is_err());
    let its = known(&bench).newest[ITS].clone();
    assert!(its.is.unwrap().commit.starts_with('2') && its.refused.is_some());
    repository.push('2', "skills/ship/SKILL.md");
    assert_eq!(look(gateway).await, Ok(Next::Usual));
    assert_eq!(repository.archives(), 4, "that version is still here");
}

#[tokio::test]
async fn only_what_will_be_used_by_itself_shows_that_its_updating() {
    let (repository, at) = Repository::starts().await;
    let bench = Bench::with_github(&at);
    let gateway = &bench.gateway;
    adds(&bench);
    let (_, mut news) = gateway.news();
    let mut shows = async |commit: char| {
        repository.push(commit, "skills/ship/SKILL.md");
        looking::look(gateway.clone(), ITS.into()).await.unwrap();
        let told = std::iter::from_fn(|| news.try_recv().ok());
        let is_coming =
            |its: &News| matches!(its, News::Skills { skills } if skills[ITS].is_coming);
        told.filter(|(_, its)| is_coming(its)).count() > 0
    };
    assert!(!shows('1').await, "it's read for the first time");
    assert!(!shows('2').await, "someone else's could have to wait");
    repository.is_yours();
    assert!(shows('3').await);
    assert!(!gateway.index().skills[ITS].is_coming);
    let off = Change::AutomaticUpdates { on: false };
    gateway.set(off).unwrap();
    assert!(!shows('4').await);
}

#[tokio::test]
async fn a_pack_that_comes_too_late_is_tidied_away() {
    let (repository, at) = Repository::starts().await;
    repository.push('1', "skills/ship/SKILL.md");
    let bench = Bench::with_github(&at);
    let gateway = &bench.gateway;
    adds(&bench);
    let tidied = || gateway.core().view().mine::<State>().tidied.clone();
    looking::look(gateway.clone(), ITS.into()).await.unwrap();
    packs::tidy(gateway.clone(), String::new()).await.unwrap();
    assert_eq!(tidied(), Some(known(&bench).packs()));
    removes(&bench);
    packs::tidy(gateway.clone(), String::new()).await.unwrap();
    looking::look(gateway.clone(), ITS.into()).await.unwrap();
    assert_eq!(tidied(), None, "it's wanted again");
}

#[test]
fn what_a_project_brings_is_known_after_a_restart_until_its_gone() {
    let bench = Bench::new();
    let by = brought::By {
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
        let mut found = vec![skill("look"), skill("acme:ship")];
        found.extend(own.iter().map(|its| meh_proto::skills::Skill {
            is_only_here: true,
            ..skill(its)
        }));
        let learn = |step: &mut Step| brought::learn(step, by, device, &found, &found[1..2]);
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
