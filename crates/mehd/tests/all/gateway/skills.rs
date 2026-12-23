use super::*;
use axum::{
    Router,
    body::Body,
    extract::State as Shared,
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::get,
};
use flate2::{Compression, write::GzEncoder};
use meh_link::api::settings::Pick;
use meh_link::api::{
    KnownSkills, SkillsThere, Whose,
    guide::{GetGuideFile, GetGuidePart, GetProjectGuide, ProjectGuide},
    mismatches::{FoundMismatch, Mismatch, Was},
    notifications::ListNotifications,
    skills::{
        CheckSkills, GetProjectSkills, GetSkill, GetSkillFile, GetThreadSkills, On, UpdateSkills,
    },
    todos::{PutOff, What},
    work::{Key, Kind},
};
use meh_link::servers::CONNECTORS;
use meh_link::shared::SkillsFrom;
use meh_proto::skills::Picked;
use mehd::worker::{Cleanup, OnUnsaved};
use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    pin::Pin,
    task::{Context, Poll, ready},
};
use tokio::sync::watch;

type Files = &'static [(&'static str, &'static str)];

const FIRST: Files = &[
    (
        "skills/ship/SKILL.md",
        "---\nname: ship\ndescription: Ships it\n---\n1",
    ),
    ("skills/ship/more/how.md", "How."),
    ("skills/test/SKILL.md", "Test."),
];
const SHIP_CHANGED: Files = &[
    ("skills/ship/SKILL.md", "---\nname: ship\n---\n2"),
    ("skills/test/SKILL.md", "Test."),
];

fn acme() -> SkillsFrom {
    SkillsFrom::Repository("acme/skills".into())
}

async fn found_in(remote: &Remote) -> FoundMismatch {
    let all = async || {
        remote.net.gateway.tick(super::ages::now_ms());
        let asked = ListNotifications {
            mismatches: true,
            ..ListNotifications::default()
        };
        remote.app.ask(asked).await.unwrap().mismatches
    };
    let mut all = meh_testing::until(all, |all| !all.is_empty()).await;
    assert_eq!(all.len(), 1);
    all.remove(0)
}

const SHIP: &str = "acme-skills:ship";
const NOT_COMMITTED: &str = "uncommitted:not-committed";
const SMALL: Files = &[("skills/small/SKILL.md", "Small.")];

#[derive(Default)]
struct How {
    files: Files,
    commit: char,
    is_yours: bool,
    is_gone: bool,
    is_cut: bool,
    archives: u32,
    looks_at_small: u32,
}

#[derive(Clone, Default)]
struct Repository(Arc<Mutex<How>>, Arc<watch::Sender<bool>>);

impl Repository {
    async fn start() -> (Self, String) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        let repository = Self::default();
        repository.push('1', FIRST);
        let router = Router::new()
            .route("/repos/{*rest}", get(answer))
            .with_state(repository.clone());
        tokio::spawn(async move { axum::serve(listener, router).await });
        (repository, at)
    }

    fn push(&self, commit: char, files: Files) {
        let mut how = self.0.lock().unwrap();
        (how.commit, how.files) = (commit, files);
    }

    fn archives(&self) -> u32 {
        self.0.lock().unwrap().archives
    }
}

struct Slow {
    goes_on: Pin<Box<dyn Future<Output = ()> + Send>>,
    archive: Option<Vec<u8>>,
}

impl futures_core::Stream for Slow {
    type Item = std::io::Result<Vec<u8>>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.archive.is_some() {
            ready!(self.goes_on.as_mut().poll(cx));
        }
        Poll::Ready(self.archive.take().map(Ok))
    }
}

struct Cut;

impl futures_core::Stream for Cut {
    type Item = std::io::Result<Vec<u8>>;

    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(Some(Err(std::io::Error::other("cut"))))
    }
}

fn archive(files: Files) -> Vec<u8> {
    let mut archive = tar::Builder::new(GzEncoder::new(vec![], Compression::fast()));
    for (path, content) in files {
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o644);
        header.set_size(content.len() as u64);
        let path = format!("acme-skills-1/{path}");
        archive
            .append_data(&mut header, path, content.as_bytes())
            .unwrap();
    }
    archive.into_inner().unwrap().finish().unwrap()
}

async fn answer(Shared(repository): Shared<Repository>, headers: HeaderMap, uri: Uri) -> Response {
    assert!(!headers.contains_key("authorization"));
    let mut how = repository.0.lock().unwrap();
    let commit = how.commit.to_string().repeat(40);
    match uri.path() {
        _ if how.is_gone => StatusCode::NOT_FOUND.into_response(),
        "/repos/acme/skills" => {
            let push = json!({"push": how.is_yours});
            let about =
                json!({"full_name": "Acme/skills", "default_branch": "main", "permissions": push});
            about.to_string().into_response()
        }
        "/repos/acme/skills/commits/main" => commit.into_response(),
        path if path == format!("/repos/acme/skills/tarball/{commit}") => {
            how.archives += 1;
            if how.is_cut {
                return Body::from_stream(Cut).into_response();
            }
            let mut is_slow = repository.1.subscribe();
            let goes_on = async move { drop(is_slow.wait_for(|slow| !slow).await) };
            let slow = Slow {
                goes_on: Box::pin(goes_on),
                archive: Some(archive(how.files)),
            };
            Body::from_stream(slow).into_response()
        }
        "/repos/acme/small" => {
            how.looks_at_small += 1;
            json!({"full_name": "acme/small"})
                .to_string()
                .into_response()
        }
        "/repos/acme/small/commits/HEAD" => commit.into_response(),
        path if path == format!("/repos/acme/small/tarball/{commit}") => {
            archive(SMALL).into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

fn skills(repository: &str, picked: Option<Picked>) -> Vec<Asks> {
    let repository = || repository.to_owned();
    let Some(picked) = picked else {
        let repository = repository();
        return vec![Asks::Set(Change::RemoveSkills { repository })];
    };
    let picks = match picked {
        Picked::All => vec![Pick::All],
        Picked::Only(some) => {
            let some = some.into_iter().map(Pick::Also);
            [Pick::Nothing].into_iter().chain(some).collect()
        }
    };
    let adds = Change::AddSkills {
        repository: repository(),
        group: None,
    };
    let picks = picks.into_iter().map(|pick| Change::Skills {
        repository: repository(),
        pick,
    });
    [adds].into_iter().chain(picks).map(Asks::Set).collect()
}

fn only(skill: &str) -> Picked {
    Picked::Only([skill.to_owned()].into())
}

fn known(index: &Index) -> Option<&KnownSkills> {
    index.skills.get("acme/skills")
}

fn trouble(index: &Index, name: &str) -> Option<String> {
    index.look_at_skills_of(name).trouble
}

fn checked_ms(index: &Index, name: &str) -> u64 {
    index.look_at_skills_of(name).last_ms.unwrap_or_default()
}

async fn rests(remote: &Remote, repository: &str) {
    let key = Key::new(Kind::Skills, repository);
    let since_ms = async || {
        let index = remote.net.gateway.index();
        index.work.get(&key).and_then(|doing| doing.since_ms)
    };
    meh_testing::until(since_ms, Option::is_none).await;
}

async fn look_again(remote: &Remote, once_it_rests: &str) {
    rests(remote, once_it_rests).await;
    let all = CheckSkills { repository: None };
    remote.app.ask(all).await.unwrap();
}

async fn asks(desk: &Desk, thread: ThreadId, method: &str, params: serde_json::Value) -> String {
    let asked = desk.proxy().agent(desk, thread, CONNECTORS, method, params);
    asked.await.unwrap().to_string()
}

async fn loads(desk: &Desk, thread: ThreadId, skill: &str) -> Result<String, String> {
    let skill = format!("acme-skills:{skill}");
    let asked = json!({"name": "skill_load", "arguments": {"skill": skill}});
    let answer = asks(desk, thread, "tools/call", asked).await;
    let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
    let said = answer["content"][0]["text"].as_str().unwrap().to_owned();
    match answer["isError"] == true {
        true => Err(said),
        false => Ok(said),
    }
}

async fn has(desk: &Desk, thread: ThreadId, skill: &str) -> Option<String> {
    loads(desk, thread, skill).await.ok()
}

fn folder_in(said: &str) -> PathBuf {
    let (_, rest) = said.split_once("All its files are in ").unwrap();
    rest.split_once(". They're read-only").unwrap().0.into()
}

async fn has_in_time(
    desk: &Desk,
    thread: ThreadId,
    skill: &str,
    is_wanted: impl Fn(Option<&String>) -> bool,
) {
    let look = async || has(desk, thread, skill).await;
    meh_testing::until(look, |has| is_wanted(has.as_ref())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_anywhere_has_the_skills_you_picked_and_others_changes_wait() {
    let (repository, at) = Repository::start().await;
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let gateway = &remote.net.gateway;
    let watching = tokio::spawn(gateway.clone().works());
    let app = &remote.app;
    let thread = remote.start("one").await;
    assert!(remote.desk.skills(thread).await.is_empty());

    change(app, skills("acme/skills", Some(Picked::default()))).await;
    let is_known = |index: &Index| known(index).is_some_and(|its| !its.skills.is_empty());
    until(&mut news, &mut index, is_known).await;
    let its = known(&index).unwrap();
    assert_eq!(its.name, "Acme/skills");
    let abouts = its.skills.iter();
    let abouts: Vec<_> = abouts
        .map(|its| (its.name.as_str(), its.about.as_str()))
        .collect();
    assert_eq!(abouts, [("ship", "Ships it"), ("test", "")]);
    assert!(remote.desk.skills(thread).await.is_empty(), "none is on");
    let whole = |skill: &str| GetSkill {
        repository: "acme/skills".into(),
        skill: skill.into(),
    };
    let ship = app.ask(whole("ship")).await.unwrap();
    assert_eq!((&*ship.about, &*ship.sheet), ("Ships it", FIRST[0].1));
    let paths: Vec<_> = ship.files.iter().map(|file| &*file.path).collect();
    assert_eq!(paths, ["SKILL.md", "more/how.md"]);
    let file = |path: &str| GetSkillFile {
        repository: "acme/skills".into(),
        skill: "ship".into(),
        sum: ship.sum.clone(),
        path: path.into(),
    };
    assert_eq!(app.ask(file("more/how.md")).await.unwrap().text, "How.");
    assert!(refusal(app.ask(file("../test/SKILL.md")).await).contains("it has no"));
    assert!(refusal(app.ask(whole("nope")).await).contains("doesn't have that skill"));

    change(app, skills("acme/skills", Some(only("ship")))).await;
    has_in_time(&remote.desk, thread, "ship", |ship| {
        ship.is_some_and(|ship| ship.ends_with('1'))
    })
    .await;
    assert_eq!(has(&remote.desk, thread, "test").await, None);
    assert_eq!(repository.archives(), 1);

    let stand_in = remote.desk.skills(thread).await[0].join("skills/ship/SKILL.md");
    let stand_in = std::fs::read_to_string(stand_in).unwrap();
    assert!(stand_in.contains("From the repository acme/skills. Ships it"));
    assert!(stand_in.contains(r#"{"skill":"acme/skills:ship"}"#));
    assert_eq!(remote.desk.mcp_servers(thread), [CONNECTORS]);
    let since = remote.start("since").await;
    let tools = asks(&remote.desk, since, "tools/list", json!({})).await;
    for tool in ["skill_load", "skill_list"] {
        assert!(tools.contains(tool), "also without a connector: {tools}");
    }
    let said = loads(&remote.desk, thread, "ship").await.unwrap();
    assert!(
        said.starts_with("From the repository acme/skills."),
        "{said}"
    );
    let first = folder_in(&said);
    let how = first.join("more/how.md");
    assert_eq!(std::fs::read_to_string(&how).unwrap(), "How.");
    std::fs::set_permissions(&how, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(&how, "Changed by an agent").unwrap();
    let again = loads(&remote.desk, thread, "ship").await.unwrap();
    assert_eq!(folder_in(&again), first);
    assert_eq!(std::fs::read_to_string(&how).unwrap(), "How.");
    let changed = [("more/how.md".to_owned(), Was::Changed)];
    let found = found_in(&remote).await;
    assert_eq!(
        (found.on, found.what),
        (
            remote.desk.own(),
            Mismatch::of_files(acme(), "ship", changed)
        )
    );

    repository.push('2', SHIP_CHANGED);
    look_again(&remote, "acme/skills").await;
    let has_changed = |index: &Index| known(index).is_some_and(|its| its.changed == ["ship"]);
    until(&mut news, &mut index, has_changed).await;
    assert!(
        has(&remote.desk, thread, "ship")
            .await
            .unwrap()
            .ends_with('1')
    );
    let update = |to: char| UpdateSkills {
        repository: "acme/skills".into(),
        to: to.to_string().repeat(40),
    };
    let stale = app.ask(update('1')).await;
    assert!(refusal(stale).contains("changed again"));
    let by_worker = remote.client.ask(update('2')).await;
    assert!(refusal(by_worker).contains("only a client can"));
    let still = app.ask(whole("ship")).await.unwrap();
    assert_eq!(still.sum, ship.sum, "what threads have now");
    app.ask(update('2')).await.unwrap();
    let old = app.ask(file("SKILL.md")).await;
    assert!(refusal(old).contains("changed just now"));
    let is_new = |said: &Result<String, String>| said.as_ref().is_ok_and(|it| it.ends_with('2'));
    let more = async || loads(&remote.desk, thread, "ship").await;
    let said = meh_testing::until(more, is_new).await.unwrap();
    assert!(said.contains("name: ship"), "the whole skill again: {said}");
    assert_eq!(std::fs::read_to_string(how).unwrap(), "How.");
    let second = folder_in(&has(&remote.desk, thread, "ship").await.unwrap());
    assert_ne!(first, second, "each version stays whole");

    repository.0.lock().unwrap().is_gone = true;
    look_again(&remote, "acme/skills").await;
    let has_trouble = |index: &Index| trouble(index, "acme/skills").is_some();
    until(&mut news, &mut index, has_trouble).await;
    assert_eq!(known(&index).unwrap().skills.len(), 2);
    assert!(has(&remote.desk, thread, "ship").await.is_some());

    change(app, skills("acme/skills", None)).await;
    until(&mut news, &mut index, |index| known(index).is_none()).await;
    has_in_time(&remote.desk, thread, "ship", |ship| ship.is_none()).await;
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_asks_once_for_a_skill_of_a_repository_that_isnt_on() {
    let (_repository, at) = Repository::start().await;
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let watching = tokio::spawn(remote.net.gateway.clone().works());
    let (app, desk) = (&remote.app, &remote.desk);
    let thread = remote.start("one").await;
    change(app, skills("acme/skills", Some(only("ship")))).await;
    has_in_time(desk, thread, "ship", |ship| ship.is_some()).await;

    let what = What::WantedSkills {
        wanted_from: SkillsFrom::Repository("acme/skills".into()).as_mark(),
    };
    let is_wanted = |index: &Index| index.todos.iter().any(|its| its.what == what);
    let said = loads(desk, thread, "nope").await.unwrap_err();
    assert!(said.contains("there's no skill called"), "{said}");
    let said = loads(desk, thread, "test").await.unwrap_err();
    assert!(
        said.contains("acme-skills:test isn't on. The person has been asked"),
        "{said}"
    );
    until(&mut news, &mut index, is_wanted).await;
    app.ask(PutOff { what }).await.unwrap();
    until(&mut news, &mut index, |index| !is_wanted(index)).await;
    let said = loads(desk, thread, "test").await.unwrap_err();
    assert!(said.contains("was asked before"), "{said}");
    assert!(!is_wanted(&remote.net.gateway.index()));

    change(app, skills("acme/skills", Some(Picked::All))).await;
    has_in_time(desk, thread, "test", |test| {
        test.is_some_and(|test| test.ends_with("Test."))
    })
    .await;
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_gateway_says_which_skills_an_agent_has_in_a_thread_or_a_new_one() {
    let (_repository, at) = Repository::start().await;
    let remote = remote_in(Net::with_github(&at).await).await;
    remote.ready().await;
    let watching = tokio::spawn(remote.net.gateway.clone().works());
    let thread = remote.start("one").await;
    change(&remote.app, skills("acme/skills", Some(only("ship")))).await;
    has_in_time(&remote.desk, thread, "ship", |ship| ship.is_some()).await;

    let phone = access::phone(&remote.net, &remote.app).await;
    let names = |there: SkillsThere| {
        assert!(there.skills.iter().all(|its| its.about.len() < 1000));
        let names = there.skills.into_iter().map(|its| its.name);
        names.collect::<Vec<_>>()
    };
    let ask = async |by: &Client, of: &Whose, wait| match of.clone() {
        Whose::Thread { thread } => by.ask(GetThreadSkills { thread, wait }).await,
        Whose::New {
            project,
            profile,
            on,
        } => {
            let on = On(on);
            let new = GetProjectSkills {
                project,
                profile,
                on,
                wait,
            };
            by.ask(new).await
        }
    };
    let new = Whose::New {
        project: remote.project,
        profile: remote.profile,
        on: Where::Computer { id: remote.worker },
    };
    let anywhere = Whose::New {
        project: remote.project,
        profile: remote.profile,
        on: Where::Anywhere,
    };
    let repository = remote.net.repository();
    has_a_skill(&repository, "look");
    git(&repository, "add .");
    git(&repository, "commit -q -m Look");
    has_a_skill(&repository, "not-committed");
    let cleaned = remote.start("two").await;
    let worker = remote.desk.worker();
    let worktree = |thread| worker.habitat(thread).unwrap().runs_in();
    has_a_skill(&worktree(thread), "own");
    has_a_skill(&worktree(cleaned), "back");
    git(&worktree(cleaned), "add .");
    git(&worktree(cleaned), "commit -q -m Back");
    settled(worker).await;
    worker.archive(cleaned, Archived::ByHand).await.unwrap();
    let clean = worker.clean(cleaned, None, OnUnsaved::Save).await;
    assert_eq!(clean.unwrap(), Cleanup::Removed);
    assert!(!worktree(cleaned).exists());
    for by in [&remote.app, &phone] {
        let there = ask(by, &new, true).await.unwrap();
        assert!(there.is_all && !there.is_looking);
        assert_eq!(names(there), [SHIP, "look", NOT_COMMITTED]);
        let there = ask(by, &anywhere, true).await.unwrap();
        assert!(!there.is_all, "it may start on another device");
        assert_eq!(names(there), [SHIP, "look", NOT_COMMITTED]);
        let its = Whose::Thread { thread };
        let in_its_worktree = names(ask(by, &its, true).await.unwrap());
        assert_eq!(
            in_its_worktree,
            [SHIP, "own", NOT_COMMITTED],
            "it started before"
        );
        let its = Whose::Thread { thread: cleaned };
        let as_it_comes_back = names(ask(by, &its, true).await.unwrap());
        assert_eq!(as_it_comes_back, [SHIP, "back", "look", NOT_COMMITTED]);
    }
    let by_worker = ask(&remote.client, &new, false).await.unwrap_err();
    assert!(by_worker.to_string().contains("only a client can"));
    let thread = ThreadId::made_at(9);
    let nowhere = ask(&phone, &Whose::Thread { thread }, false).await;
    let nowhere = nowhere.unwrap_err().to_string();
    assert!(nowhere.contains("no such thread"), "{nowhere}");

    remote.link.abort();
    let is_off = async || !remote.net.gateway.index().workers[&remote.worker].online;
    meh_testing::until(is_off, |is_off| *is_off).await;
    for of in [&new, &Whose::Thread { thread: cleaned }] {
        let there = ask(&phone, of, true).await.unwrap();
        assert!(!there.is_all && !there.is_looking);
        assert_eq!(names(there), ["look", NOT_COMMITTED, SHIP], "as last known");
    }
    let there = ask(&phone, &anywhere, true).await.unwrap();
    assert_eq!(names(there), ["look", SHIP], "what any device would have");
    change(&remote.app, skills("acme/skills", Some(only("test")))).await;
    let there = ask(&phone, &new, true).await.unwrap();
    let picked_since = ["look", NOT_COMMITTED, "acme-skills:test"];
    assert_eq!(names(there), picked_since);
    watching.abort();
}

fn has_a_skill(folder: &Path, name: &str) {
    let skill = folder.join(".agents/skills").join(name);
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(skill.join("SKILL.md"), name).unwrap();
}

async fn reads_the_guide(remote: &Remote) {
    let project = remote.project;
    let guide = remote.app.ask(GetProjectGuide { project }).await.unwrap();
    let ProjectGuide {
        sum,
        instructions,
        skills,
    } = guide;
    assert_eq!(instructions[0].path, "AGENTS.md");
    assert_eq!(instructions[0].headings, ["Commands"]);
    assert_eq!(skills[0].name, "look");
    let part = GetGuidePart {
        project,
        sum: sum.clone(),
        path: skills[0].path.clone(),
    };
    let its = remote.app.ask(part).await.unwrap();
    assert_eq!((&its.sum, &*its.sheet), (&sum, "look"));
    let file = |sum: &str| GetGuideFile {
        project,
        sum: sum.to_owned(),
        path: skills[0].path.clone(),
        file: its.files[0].path.clone(),
    };
    assert_eq!(remote.app.ask(file(&sum)).await.unwrap().text, "look");
    let older = remote.app.ask(file(&"0".repeat(16))).await.unwrap_err();
    assert!(older.to_string().contains("changed just now"), "{older}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_without_a_clone_has_the_skills_another_found_in_its_own() {
    let net = Net::new().await;
    let repository = net.repository();
    has_a_skill(&repository, "look");
    std::fs::write(repository.join("AGENTS.md"), "# Api\n## Commands\n").unwrap();
    git(&repository, "add .");
    git(&repository, "commit -q -m Look");
    let remote = remote_of(net, Some(repository.display().to_string())).await;
    let working = tokio::spawn(remote.net.gateway.clone().works());
    let _without = remote.net.own_desk();
    let without = remote.net.gateway.id();
    let its = async || remote.net.gateway.index().workers.get(&without).cloned();
    let is_online = |its: &Option<WorkerInfo>| its.as_ref().is_some_and(|its| its.online);
    meh_testing::until(its, is_online).await;
    finds_accounts(&remote.app, without).await;
    let is_ready = |its: &Option<WorkerInfo>| {
        let its = its.as_ref().unwrap();
        its.agents.profiles.contains(&remote.profile)
    };
    meh_testing::until(its, is_ready).await;

    let ask = async || {
        let of = GetProjectSkills {
            project: remote.project,
            profile: remote.profile,
            on: On(Where::Computer { id: without }),
            wait: true,
        };
        let there = remote.app.ask(of).await.unwrap();
        assert!(!there.is_all && !there.is_looking);
        let names = there.skills.into_iter().map(|its| its.name);
        names.collect::<Vec<_>>()
    };
    assert!(ask().await.is_empty(), "nobody has cloned it");
    let project = remote.project;
    let guide = remote.app.ask(GetProjectGuide { project }).await;
    assert!(guide.unwrap_err().to_string().contains("no device has"));
    remote.ready().await;
    reads_the_guide(&remote).await;
    has_a_skill(&repository, "only-there");
    assert_eq!(ask().await, ["look"]);
    remote.link.abort();
    remote.is_offline().await;
    assert_eq!(
        ask().await,
        ["look"],
        "also when the one with a clone is off"
    );
    let has = its().await.unwrap().projects.has;
    assert!(!has.contains(&remote.project), "nothing was cloned");
    working.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_can_check_now_and_sees_when_skills_were_checked_and_updated() {
    let (repository, at) = Repository::start().await;
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let watching = tokio::spawn(remote.net.gateway.clone().works());
    let app = &remote.app;
    let check = async |by: &Client, only: Option<&str>| {
        let repository = only.map(str::to_owned);
        by.ask(CheckSkills { repository }).await
    };
    change(app, skills("acme/skills", Some(Picked::All))).await;
    check(app, None).await.unwrap();
    let last = |index: &Index| checked_ms(index, "acme/skills");
    let is_known = |index: &Index| known(index).is_some() && last(index) > 0;
    until(&mut news, &mut index, is_known).await;
    let first = known(&index).unwrap().clone();
    let at_first = last(&index);
    assert!(at_first >= first.updated_ms);

    check(app, Some("acme/skills")).await.unwrap();
    let checked_again = |index: &Index| last(index) > at_first;
    until(&mut news, &mut index, checked_again).await;
    assert_eq!(*known(&index).unwrap(), first, "nothing else changed");

    rests(&remote, "acme/skills").await;
    repository.push('2', SHIP_CHANGED);
    check(app, Some("acme/other")).await.unwrap();
    assert!(
        remote.net.gateway.index().skills["acme/skills"]
            .changed
            .is_empty()
    );
    check(app, None).await.unwrap();
    until(&mut news, &mut index, |index| {
        known(index).unwrap().changed == ["ship"]
    })
    .await;
    assert_eq!(known(&index).unwrap().updated_ms, first.updated_ms);
    let update = UpdateSkills {
        repository: "acme/skills".into(),
        to: "2".repeat(40),
    };
    app.ask(update).await.unwrap();
    let is_updated = |index: &Index| known(index).unwrap().updated_ms > first.updated_ms;
    until(&mut news, &mut index, is_updated).await;

    let phone = access::phone(&remote.net, app).await;
    for (by, why) in [(&phone, "a phone can't"), (&remote.client, "only a client")] {
        assert!(refusal(check(by, None).await).contains(why));
    }

    let updated = known(&index).unwrap().clone();
    change(app, skills("acme/skills", Some(only("test")))).await;
    repository.push('3', FIRST);
    check(app, None).await.unwrap();
    until(&mut news, &mut index, |index| {
        known(index).unwrap().commit.starts_with('3')
    })
    .await;
    let its = known(&index).unwrap().clone();
    assert_eq!(
        its.updated_ms, updated.updated_ms,
        "only one that's off changed"
    );

    repository.0.lock().unwrap().is_gone = true;
    let before = last(&index);
    look_again(&remote, "acme/skills").await;
    until(&mut news, &mut index, |index| {
        trouble(index, "acme/skills").is_some() && last(index) > before
    })
    .await;
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn yours_follow_by_themselves_and_a_gateway_fetches_what_it_damaged() {
    let (repository, at) = Repository::start().await;
    repository.0.lock().unwrap().is_yours = true;
    let remote = remote_in(Net::with_github(&at).await).await;
    let gateway = &remote.net.gateway;
    let watching = tokio::spawn(gateway.clone().works());
    let thread = {
        remote.ready().await;
        remote.start("one").await
    };
    change(&remote.app, skills("acme/skills", Some(Picked::All))).await;
    has_in_time(&remote.desk, thread, "test", |test| test.is_some()).await;
    repository.push('2', SHIP_CHANGED);
    look_again(&remote, "acme/skills").await;
    let packs = remote.net.dir.join("atlas/skills/packs");
    meh_testing::until(
        async || gateway.index().skills["acme/skills"].commit.clone(),
        |commit| commit.starts_with('2'),
    )
    .await;
    for pack in std::fs::read_dir(&packs).unwrap() {
        std::fs::write(pack.unwrap().path(), "").unwrap();
    }
    has_in_time(&remote.desk, thread, "ship", |ship| {
        ship.is_some_and(|ship| ship.ends_with('2'))
    })
    .await;
    assert_eq!(repository.archives(), 3, "one more for what was damaged");
    let copy = Mismatch::Copy {
        from: acme(),
        name: None,
    };
    let found = found_in(&remote).await;
    assert_eq!((found.on, found.what), (gateway.id(), copy));
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_that_cant_be_used_says_why() {
    let (repository, at) = Repository::start().await;
    repository.push('1', &[("README.md", "hello")]);
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let watching = tokio::spawn(remote.net.gateway.clone().works());
    let add = |name: &str| skills(name, Some(Picked::default()));
    change(
        &remote.app,
        ["acme/skills", "acme/private"].into_iter().flat_map(add),
    )
    .await;
    let all = ["acme/skills", "acme/private"];
    let said = |index: &Index| all.iter().all(|name| trouble(index, name).is_some());
    until(&mut news, &mut index, said).await;
    let why = all.map(|name| trouble(&index, name).unwrap());
    assert!(why[0].contains("no skills"), "{why:?}");
    assert!(why[1].contains("GitHub isn't signed in"), "{why:?}");
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_gets_only_the_skills_its_projects_use() {
    let (_repository, at) = Repository::start().await;
    let remote = remote_in(Net::with_github(&at).await).await;
    let gateway = &remote.net.gateway;
    let watching = tokio::spawn(gateway.clone().works());
    remote.ready().await;
    let thread = remote.start("one").await;
    change(&remote.app, skills("acme/skills", Some(Picked::All))).await;
    has_in_time(&remote.desk, thread, "ship", |ship| ship.is_some()).await;

    let packs = remote.net.dir.join("atlas/skills/packs");
    let pack = std::fs::read_dir(packs).unwrap().next().unwrap().unwrap();
    let pack = format!("/link/skills/{}", pack.file_name().to_str().unwrap());
    remote.client.bytes(&pack).await.unwrap();

    let group = |name: &str| Some(name.to_owned());
    let (project, worker) = (remote.project, remote.worker);
    let apart = [
        Asks::Set(Change::Group {
            of: Grouped::Project(project),
            group: group("acme"),
        }),
        Asks::Set(Change::Group {
            of: Grouped::Device(worker),
            group: group("home"),
        }),
    ];
    change(&remote.app, apart).await;
    let why = remote.client.bytes(&pack).await.unwrap_err().to_string();
    assert!(why.contains("doesn't use those skills"), "{why}");
    has_in_time(&remote.desk, thread, "ship", |ship| ship.is_none()).await;

    let together = Asks::Set(Change::Group {
        of: Grouped::Device(worker),
        group: group("acme"),
    });
    change(&remote.app, [together]).await;
    has_in_time(&remote.desk, thread, "ship", |ship| ship.is_some()).await;
    remote.client.bytes(&pack).await.unwrap();
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_that_failed_isnt_started_again_right_away() {
    let (repository, at) = Repository::start().await;
    repository.0.lock().unwrap().is_cut = true;
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let watching = tokio::spawn(remote.net.gateway.clone().works());
    let app = &remote.app;
    let has_trouble = |name: &'static str| move |index: &Index| trouble(index, name).is_some();
    change(app, skills("acme/skills", Some(Picked::All))).await;
    until(&mut news, &mut index, has_trouble("acme/skills")).await;
    for name in ["acme/one", "acme/two", "acme/three"] {
        change(app, skills(name, Some(Picked::All))).await;
        until(&mut news, &mut index, has_trouble(name)).await;
    }
    assert_eq!(repository.archives(), 1);
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn whose_repository_it_is_can_change_without_a_download() {
    let (repository, at) = Repository::start().await;
    let remote = remote_in(Net::with_github(&at).await).await;
    let gateway = &remote.net.gateway;
    let watching = tokio::spawn(gateway.clone().works());
    remote.ready().await;
    let thread = remote.start("one").await;
    change(&remote.app, skills("acme/skills", Some(Picked::All))).await;
    has_in_time(&remote.desk, thread, "ship", |ship| ship.is_some()).await;
    repository.push('2', SHIP_CHANGED);
    look_again(&remote, "acme/skills").await;
    let known = async || gateway.index().skills["acme/skills"].clone();
    meh_testing::until(known, |its| its.changed == ["ship"]).await;

    repository.0.lock().unwrap().is_yours = true;
    look_again(&remote, "acme/skills").await;
    meh_testing::until(known, |its| its.changed.is_empty()).await;
    has_in_time(&remote.desk, thread, "ship", |ship| {
        ship.is_some_and(|ship| ship.ends_with('2'))
    })
    .await;
    assert_eq!(repository.archives(), 2);
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_started_again_has_its_skills_before_its_gateway() {
    let (_repository, at) = Repository::start().await;
    let remote = remote_in(Net::with_github(&at).await).await;
    let gateway = &remote.net.gateway;
    let watching = tokio::spawn(gateway.clone().works());
    remote.ready().await;
    let thread = remote.start("one").await;
    change(&remote.app, skills("acme/skills", Some(Picked::All))).await;
    has_in_time(&remote.desk, thread, "ship", |ship| ship.is_some()).await;
    remote.link.abort();

    let again = remote.net.desk(remote.worker, "gpu-01");
    assert!(!again.is_linked());
    assert!(has(&again, thread, "ship").await.is_some());
    watching.abort();
}

fn packs(remote: &Remote) -> Vec<String> {
    let folder = std::fs::read_dir(remote.net.dir.join("atlas/skills/packs"));
    let files = folder.into_iter().flatten().flatten();
    let names = files.map(|file| file.file_name().into_string().unwrap());
    names.collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_repository_holds_up_only_itself() {
    let (repository, at) = Repository::start().await;
    repository.1.send_replace(true);
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let gateway = &remote.net.gateway;
    let watching = tokio::spawn(gateway.clone().works());
    let app = &remote.app;
    let is_coming = |packs: &Vec<String>| packs.iter().any(|name| name.starts_with("coming-"));
    let is_known = |index: &Index, name: &str| {
        let its = index.skills.get(name);
        its.is_some_and(|its| !its.skills.is_empty())
    };
    change(app, skills("acme/skills", Some(Picked::All))).await;
    meh_testing::until(async || packs(&remote), is_coming).await;

    change(app, skills("acme/small", Some(Picked::All))).await;
    until(&mut news, &mut index, |index| is_known(index, "acme/small")).await;
    assert!(!is_known(&index, "acme/skills"));
    for _ in 0..3 {
        let looks = || repository.0.lock().unwrap().looks_at_small;
        let before = looks();
        look_again(&remote, "acme/small").await;
        meh_testing::until(async || looks(), |looks| *looks > before).await;
    }
    assert!(is_coming(&packs(&remote)));

    repository.1.send_replace(false);
    until(&mut news, &mut index, |index| {
        is_known(index, "acme/skills")
    })
    .await;
    assert_eq!(repository.archives(), 1);
    let both = |packs: &Vec<String>| packs.len() == 2 && !is_coming(packs);
    meh_testing::until(async || packs(&remote), both).await;
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_removed_while_its_checked_stays_away() {
    let (repository, at) = Repository::start().await;
    repository.1.send_replace(true);
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let gateway = &remote.net.gateway;
    let watching = tokio::spawn(gateway.clone().works());
    let app = &remote.app;
    change(app, skills("acme/skills", Some(Picked::All))).await;
    meh_testing::until(async || packs(&remote), |packs| packs.len() == 1).await;
    change(app, skills("acme/skills", None)).await;
    until(&mut news, &mut index, |index| known(index).is_none()).await;
    repository.1.send_replace(false);
    meh_testing::until(async || packs(&remote), Vec::is_empty).await;
    let kept = || {
        let database = rusqlite::Connection::open(remote.net.dir.join("atlas/gateway.db")).unwrap();
        let rows = "SELECT count(*) FROM kept WHERE kind LIKE 'skills%'";
        database
            .query_row(rows, [], |row| row.get::<_, u32>(0))
            .unwrap()
    };
    meh_testing::until(async || kept(), |kept| *kept == 0).await;
    assert!(known(&gateway.index()).is_none());
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_repository_doesnt_hold_up_a_check_of_all() {
    let (repository, at) = Repository::start().await;
    repository.1.send_replace(true);
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let watching = tokio::spawn(remote.net.gateway.clone().works());
    let app = &remote.app;
    let both = ["acme/skills", "acme/small"];
    change(
        app,
        both.into_iter()
            .flat_map(|its| skills(its, Some(Picked::All))),
    )
    .await;
    let is_checked = |index: &Index, name: &str| checked_ms(index, name) > 0;
    let all = CheckSkills { repository: None };
    let checking = app.ask(all);
    let small_is_checked = async {
        until(&mut news, &mut index, |index| {
            is_checked(index, "acme/small")
        })
        .await;
        assert!(!is_checked(&index, "acme/skills"));
        repository.1.send_replace(false);
    };
    let (checked, ()) = tokio::join!(checking, small_is_checked);
    checked.unwrap();
    until(&mut news, &mut index, |index| {
        is_checked(index, "acme/skills")
    })
    .await;
    watching.abort();
}
