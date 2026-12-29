use super::*;
use axum::{
    Router,
    body::Bytes,
    extract::State as Shared,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use meh_link::api::{
    Scope, SkillsThere, Whose,
    background_jobs::{JobKey, JobKind},
    flags::FlagEntry,
    members::TurnScope,
    notifications::ListNotifications,
    project_guide::{GetGuideFile, GetGuidePart, GetProjectGuide, ProjectGuide},
    skill_sources::{
        ReadSkill, ReadSkillFile, Review, SetSkills, SetSource, SkillIsNow, SkillSource,
    },
    skills::{CheckSkills, GetProjectSkills, GetThreadSkills, On},
    todos::{PutOff, What},
};
use meh_link::shared::SkillOrigin;
use meh_testing::{Committed, GitQuery, GitServer};
use mehd::worker::{Cleanup, OnUnsaved};
use std::{os::unix::fs::PermissionsExt, path::Path};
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

fn acme() -> SkillOrigin {
    SkillOrigin::Repository("acme/skills".into())
}

async fn flagged(remote: &Remote, on: DeviceId, title: &str) -> Vec<FlagEntry> {
    let all = async || {
        remote.net.gateway.tick(super::ages::now_ms());
        let asked = ListNotifications {
            flags: true,
            ..ListNotifications::default()
        };
        remote.app.ask(asked).await.unwrap().flags
    };
    let is_it = |its: &FlagEntry| its.flag.on == on && its.flag.title == title;
    let all = meh_testing::until(all, |all| all.iter().any(is_it)).await;
    all.into_iter().filter(is_it).collect()
}

const SHIP: &str = "acme-skills:ship";
const NOT_COMMITTED: &str = "uncommitted:not-committed";
const SMALL: Files = &[("skills/small/SKILL.md", "Small.")];

#[derive(Default)]
struct How {
    commit: String,
    is_gone: bool,
    is_cut: bool,
    fetches: u32,
    looks_at_small: u32,
}

#[derive(Clone)]
struct Repository {
    how: Arc<Mutex<How>>,
    slow: Arc<watch::Sender<bool>>,
    folder: Arc<meh_testing::TestDir>,
}

impl Repository {
    async fn start() -> (Self, String) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        let repository = Self {
            how: Arc::default(),
            slow: Arc::default(),
            folder: Arc::new(meh_testing::TestDir::new()),
        };
        repository.push(FIRST);
        repository.commits("acme/small", SMALL);
        let router = Router::new()
            .fallback(answer)
            .with_state(repository.clone());
        tokio::spawn(async move { axum::serve(listener, router).await });
        (repository, at)
    }

    fn server(&self) -> GitServer {
        GitServer::of(&**self.folder)
    }

    fn commits(&self, name: &str, files: Files) -> String {
        let files = files.iter().map(|(path, text)| Committed::File(path, text));
        self.server().commit(name, &files.collect::<Vec<_>>())
    }

    fn push(&self, files: Files) {
        let commit = self.commits("Acme/skills", files);
        self.how.lock().unwrap().commit = commit;
    }

    fn fetches(&self) -> u32 {
        self.how.lock().unwrap().fetches
    }
}

async fn answer(
    Shared(repository): Shared<Repository>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    assert!(!headers.contains_key("authorization"));
    let about = |id: u64, name: &str| {
        let about =
            json!({"id": id, "full_name": name, "default_branch": "main", "private": false});
        about.to_string().into_response()
    };
    let asks_for = |commit: &str| {
        let asked = String::from_utf8_lossy(&body);
        asked.contains(&format!("want {commit}")) && asked.contains("done")
    };
    let is_slow = {
        let mut how = repository.how.lock().unwrap();
        match &*uri.path().to_ascii_lowercase() {
            _ if how.is_gone => return StatusCode::NOT_FOUND.into_response(),
            "/repos/acme/skills" | "/repositories/7" => return about(7, "Acme/skills"),
            "/repos/acme/small" | "/repositories/8" => return about(8, "acme/small"),
            path if !path.contains(".git/") => return StatusCode::NOT_FOUND.into_response(),
            _ if asks_for(&how.commit) => {
                how.fetches += 1;
                if how.is_cut {
                    return StatusCode::BAD_GATEWAY.into_response();
                }
                true
            }
            path => {
                let lists_refs = String::from_utf8_lossy(&body).contains("command=ls-refs");
                how.looks_at_small += u32::from(lists_refs && path.starts_with("/acme/small"));
                false
            }
        }
    };
    if is_slow {
        let mut slow = repository.slow.subscribe();
        drop(slow.wait_for(|slow| !slow).await);
    }
    let header = |name: &str| {
        let value = headers.get(name).map(|value| value.to_str().unwrap());
        value.unwrap_or_default().to_owned()
    };
    let path = uri.path().replacen("/acme/skills", "/Acme/skills", 1);
    let reply = repository.server().answer(GitQuery {
        method: method.as_str(),
        path: &path,
        query: uri.query().unwrap_or_default(),
        header: &header,
        body: body.to_vec(),
    });
    github::as_response(reply)
}

fn adds(repository: &str) -> [Asks; 1] {
    [Asks::Set(Change::AddSkills {
        repository: repository.to_owned(),
        group: None,
    })]
}

fn removes(repository: &str) -> [Asks; 1] {
    let repository = repository.to_owned();
    [Asks::Set(Change::RemoveSkills { repository })]
}

fn source<'a>(index: &'a Index, repository: &str) -> Option<&'a SkillSource> {
    index.skill_source(&SkillOrigin::Repository(repository.to_owned()))
}

fn known(index: &Index) -> Option<&SkillSource> {
    source(index, "acme/skills").filter(|its| !its.skills.is_empty())
}

fn has_changed(index: &Index, skill: &str) -> bool {
    let its = known(index).and_then(|its| its.skill(skill));
    its.is_some_and(|its| its.review == Some(Review::HasChanged) && its.is == SkillIsNow::On)
}

fn newest(index: &Index, skill: &str) -> String {
    let its = known(index).unwrap().skill(skill).unwrap();
    its.sum.clone().unwrap()
}

async fn turns(remote: &Remote, on: &[&str], off: &[&str]) {
    let index = async || remote.net.gateway.index();
    let index = meh_testing::until(index, |index| known(index).is_some()).await;
    let ids = |all: &[&str]| all.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
    let asked = SetSkills {
        from: acme(),
        yes: ids(on)
            .into_iter()
            .map(|id| (id.clone(), newest(&index, &id)))
            .collect(),
        off: ids(off).into_iter().collect(),
    };
    remote.app.ask(asked).await.unwrap();
}

async fn adds_with(remote: &Remote, on: &[&str]) {
    change(&remote.app, adds("acme/skills")).await;
    turns(remote, on, &[]).await;
}

fn trouble(index: &Index, name: &str) -> Option<String> {
    index.look_at_skills_of(name).trouble
}

fn checked_ms(index: &Index, name: &str) -> u64 {
    index.look_at_skills_of(name).last_ms.unwrap_or_default()
}

async fn rests(remote: &Remote, repository: &str) {
    let key = JobKey::new(JobKind::Skills, repository);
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

async fn loads(
    local_device: &LocalDevice,
    thread: ThreadId,
    skill: &str,
) -> Result<String, String> {
    let skill = json!({"skill": format!("acme-skills:{skill}")});
    mehs(local_device, thread, "skill_load", skill).await
}

async fn has(local_device: &LocalDevice, thread: ThreadId, skill: &str) -> Option<String> {
    loads(local_device, thread, skill).await.ok()
}

fn folder_in(said: &str) -> PathBuf {
    let parsed: Value = serde_json::from_str(said).unwrap();
    parsed["dir"].as_str().unwrap().into()
}

fn instructions_of(said: &str) -> String {
    let parsed: Value = serde_json::from_str(said).unwrap();
    parsed["instructions"].as_str().unwrap().to_owned()
}

async fn has_in_time(
    local_device: &LocalDevice,
    thread: ThreadId,
    skill: &str,
    is_wanted: impl Fn(Option<&String>) -> bool,
) {
    let look = async || has(local_device, thread, skill).await;
    meh_testing::until(look, |has| is_wanted(has.as_ref())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_anywhere_has_the_skills_that_were_approved_and_changes_wait() {
    let (repository, at) = Repository::start().await;
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let gateway = &remote.net.gateway;
    let watching = tokio::spawn(gateway.clone().works());
    let app = &remote.app;
    let thread = remote.start("one").await;
    assert!(remote.local_device.skills(thread).await.is_empty());

    change(app, adds("acme/skills")).await;
    until(&mut news, &mut index, |index| known(index).is_some()).await;
    let its = known(&index).unwrap();
    assert_eq!(its.name, "Acme/skills");
    let abouts = its.skills.iter();
    let abouts: Vec<_> = abouts
        .map(|its| (its.name.as_str(), its.about.as_str()))
        .collect();
    assert_eq!(abouts, [("ship", "Ships it"), ("test", "")]);
    assert!(
        remote.local_device.skills(thread).await.is_empty(),
        "none is on"
    );
    let whole = |skill: &str| ReadSkill {
        from: acme(),
        id: skill.into(),
    };
    let ship = app.ask(whole("ship")).await.unwrap();
    assert_eq!((&*ship.about, &*ship.sheet), ("Ships it", FIRST[0].1));
    let paths: Vec<_> = ship.files.iter().map(|file| &*file.path).collect();
    assert_eq!(paths, ["SKILL.md", "more/how.md"]);
    let file = |path: &str| ReadSkillFile {
        from: acme(),
        id: "ship".into(),
        sum: ship.sum.clone(),
        path: path.into(),
    };
    assert_eq!(app.ask(file("more/how.md")).await.unwrap().text, "How.");
    assert!(refusal(app.ask(file("../test/SKILL.md")).await).contains("it has no"));
    let missing = refusal(app.ask(whole("nope")).await);
    assert!(missing.contains("doesn't have that skill"), "{missing}");

    turns(&remote, &["ship"], &[]).await;
    has_in_time(&remote.local_device, thread, "ship", |ship| {
        ship.is_some_and(|ship| instructions_of(ship).ends_with('1'))
    })
    .await;
    assert_eq!(has(&remote.local_device, thread, "test").await, None);
    assert_eq!(repository.fetches(), 1);

    let stand_in = remote.local_device.skills(thread).await[0].join("skills/ship/SKILL.md");
    let stand_in = std::fs::read_to_string(stand_in).unwrap();
    assert!(stand_in.contains("description: \"Ships it"), "{stand_in}");
    assert!(stand_in.contains(r#"{"skill":"acme/skills:ship"}"#));
    let none: [&str; 0] = [];
    assert_eq!(
        remote.local_device.mcp_servers(thread),
        none,
        "no connector is on"
    );
    let said = loads(&remote.local_device, thread, "ship").await.unwrap();
    let parsed: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(
        parsed["source"].as_str().unwrap().to_lowercase(),
        "the repository acme/skills",
        "{said}"
    );
    let first = folder_in(&said);
    let how = first.join("more/how.md");
    assert_eq!(std::fs::read_to_string(&how).unwrap(), "How.");
    std::fs::set_permissions(&how, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(&how, "Changed by an agent").unwrap();
    let again = loads(&remote.local_device, thread, "ship").await.unwrap();
    assert_eq!(folder_in(&again), first);
    assert_eq!(std::fs::read_to_string(&how).unwrap(), "How.");
    let own = remote.local_device.own();
    let found = flagged(&remote, own, "The skill ship was changed").await;
    let [is] = &found[..] else {
        panic!("once: {found:?}");
    };
    assert_eq!(is.flag.thread, Some(thread));
    assert_eq!(is.flag.did.as_deref(), Some("Put back"));
    let [its] = &is.flag.evidence[..] else {
        panic!("one file: {is:?}");
    };
    assert_eq!((&*its.name, &*its.word), ("more/how.md", "Changed"));
    assert_eq!(its.text, ["- How.", "+ Changed by an agent"]);

    repository.push(SHIP_CHANGED);
    look_again(&remote, "acme/skills").await;
    until(&mut news, &mut index, |index| has_changed(index, "ship")).await;
    let old = has(&remote.local_device, thread, "ship").await.unwrap();
    assert!(instructions_of(&old).ends_with('1'), "{old}");
    let approves = |sum: &str| SetSkills {
        from: acme(),
        yes: [("ship".to_owned(), sum.to_owned())].into(),
        off: [].into(),
    };
    let stale = refusal(app.ask(approves(&ship.sum)).await);
    assert!(stale.contains("changed just now"), "{stale}");
    let new = newest(&index, "ship");
    let by_worker = remote.client.ask(approves(&new)).await;
    assert!(refusal(by_worker).contains("only a client can"));
    app.ask(approves(&new)).await.unwrap();
    let old = app.ask(file("SKILL.md")).await;
    assert!(refusal(old).contains("changed just now"));
    let is_new = |said: &Result<String, String>| {
        said.as_ref()
            .is_ok_and(|it| instructions_of(it).ends_with('2'))
    };
    let more = async || loads(&remote.local_device, thread, "ship").await;
    let said = meh_testing::until(more, is_new).await.unwrap();
    assert!(said.contains("name: ship"), "the whole skill again: {said}");
    assert_eq!(std::fs::read_to_string(how).unwrap(), "How.");
    let second = folder_in(&has(&remote.local_device, thread, "ship").await.unwrap());
    assert_ne!(first, second, "each version stays whole");

    repository.how.lock().unwrap().is_gone = true;
    look_again(&remote, "acme/skills").await;
    let has_trouble = |index: &Index| trouble(index, "acme/skills").is_some();
    until(&mut news, &mut index, has_trouble).await;
    assert_eq!(known(&index).unwrap().skills.len(), 2);
    assert!(has(&remote.local_device, thread, "ship").await.is_some());

    change(app, removes("acme/skills")).await;
    until(&mut news, &mut index, |index| known(index).is_none()).await;
    has_in_time(&remote.local_device, thread, "ship", |ship| ship.is_none()).await;
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_asks_once_for_a_skill_of_a_repository_that_isnt_on() {
    let (_repository, at) = Repository::start().await;
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let watching = tokio::spawn(remote.net.gateway.clone().works());
    let (app, local_device) = (&remote.app, &remote.local_device);
    let thread = remote.start("one").await;
    adds_with(&remote, &["ship"]).await;
    has_in_time(local_device, thread, "ship", |ship| ship.is_some()).await;

    let what = What::Skills {
        skills_from: acme().as_mark(),
    };
    let is_wanted = |index: &Index| index.todos.iter().any(|its| its.what == what);
    let said = loads(local_device, thread, "nope").await.unwrap_err();
    assert!(said.contains("there's no skill called"), "{said}");
    let said = loads(local_device, thread, "test").await.unwrap_err();
    assert!(
        said.contains("acme-skills:test isn't on. The person has been asked"),
        "{said}"
    );
    until(&mut news, &mut index, is_wanted).await;
    app.ask(PutOff { what }).await.unwrap();
    until(&mut news, &mut index, |index| !is_wanted(index)).await;
    let said = loads(local_device, thread, "test").await.unwrap_err();
    assert!(said.contains("was asked before"), "{said}");
    assert!(!is_wanted(&remote.net.gateway.index()));

    turns(&remote, &["test"], &[]).await;
    has_in_time(local_device, thread, "test", |test| {
        test.is_some_and(|test| instructions_of(test).ends_with("Test."))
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
    adds_with(&remote, &["ship"]).await;
    has_in_time(&remote.local_device, thread, "ship", |ship| ship.is_some()).await;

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
    let worker = remote.local_device.worker();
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
    turns(&remote, &["test"], &["ship"]).await;
    let picked_since = ["look", NOT_COMMITTED, "acme-skills:test"];
    let has_it = async || names(ask(&phone, &new, true).await.unwrap());
    meh_testing::until(has_it, |now| *now == picked_since).await;
    let can_turn_on = async || {
        let there = ask(&phone, &new, false).await.unwrap();
        let names = there.off.into_iter().map(|its| its.name);
        names.collect::<Vec<_>>()
    };
    let turns = |on| TurnScope {
        device: phone.paired().device,
        scope: Scope::Manage,
        on,
    };
    assert_eq!(can_turn_on().await, [SHIP]);
    remote.app.ask(turns(false)).await.unwrap();
    assert!(can_turn_on().await.is_empty(), "it may not");
    remote.app.ask(turns(true)).await.unwrap();
    assert_eq!(can_turn_on().await, [SHIP]);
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
    let _without = remote.net.own_local_device();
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
async fn a_client_can_check_now_and_sees_when_skills_were_checked() {
    let (repository, at) = Repository::start().await;
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let watching = tokio::spawn(remote.net.gateway.clone().works());
    let app = &remote.app;
    let check = async |by: &Client, only: Option<&str>| {
        let repository = only.map(str::to_owned);
        by.ask(CheckSkills { repository }).await
    };
    adds_with(&remote, &["ship"]).await;
    let last = |index: &Index| checked_ms(index, "acme/skills");
    let is_on = |index: &Index| {
        let its = known(index).and_then(|its| its.skill("ship"));
        its.is_some_and(|its| its.is == SkillIsNow::On) && last(index) > 0
    };
    until(&mut news, &mut index, is_on).await;
    let first = known(&index).unwrap().clone();
    let at_first = last(&index);

    check(app, Some("acme/skills")).await.unwrap();
    let checked_again = |index: &Index| last(index) > at_first;
    until(&mut news, &mut index, checked_again).await;
    assert_eq!(*known(&index).unwrap(), first, "nothing else changed");

    rests(&remote, "acme/skills").await;
    repository.push(SHIP_CHANGED);
    check(app, Some("acme/other")).await.unwrap();
    assert!(!has_changed(&remote.net.gateway.index(), "ship"));
    check(app, None).await.unwrap();
    until(&mut news, &mut index, |index| has_changed(index, "ship")).await;

    let phone = access::phone(&remote.net, app).await;
    for (by, why) in [(&phone, "a phone can't"), (&remote.client, "only a client")] {
        assert!(refusal(check(by, None).await).contains(why));
    }
    let trusts = SetSource {
        from: acme(),
        is_trusted: Some(true),
        takes_all: None,
        yes: [].into(),
        off: [].into(),
    };
    let why = refusal(phone.ask(trusts).await);
    assert!(why.contains("a phone can't"), "{why}");

    repository.how.lock().unwrap().is_gone = true;
    let before = last(&index);
    look_again(&remote, "acme/skills").await;
    until(&mut news, &mut index, |index| {
        trouble(index, "acme/skills").is_some() && last(index) > before
    })
    .await;
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn trusted_ones_follow_by_themselves_and_a_gateway_fetches_what_it_damaged() {
    let (repository, at) = Repository::start().await;
    let remote = remote_in(Net::with_github(&at).await).await;
    let gateway = &remote.net.gateway;
    let watching = tokio::spawn(gateway.clone().works());
    remote.ready().await;
    let thread = remote.start("one").await;
    change(&remote.app, adds("acme/skills")).await;
    let trusts = SetSource {
        from: acme(),
        is_trusted: Some(true),
        takes_all: Some(true),
        yes: [].into(),
        off: [].into(),
    };
    remote.app.ask(trusts).await.unwrap();
    has_in_time(&remote.local_device, thread, "test", |test| test.is_some()).await;
    repository.push(SHIP_CHANGED);
    look_again(&remote, "acme/skills").await;
    has_in_time(&remote.local_device, thread, "ship", |ship| {
        ship.is_some_and(|ship| instructions_of(ship).ends_with('2'))
    })
    .await;
    let before = repository.fetches();
    let everywhere = [gateway.folder(), &remote.local_device.home().0];
    for folder in everywhere.map(|home| home.join("skills")) {
        damages_all_in(&folder);
    }
    let again = remote.start("two").await;
    has_in_time(&remote.local_device, again, "ship", |ship| {
        ship.is_some_and(|ship| instructions_of(ship).ends_with('2'))
    })
    .await;
    assert_eq!(repository.fetches(), before, "its clone has it");
    let copy = "A damaged copy of the skill ship wasn't used";
    for on in [gateway.id(), remote.local_device.own()] {
        flagged(&remote, on, copy).await;
    }
    watching.abort();
}

fn damages_all_in(folder: &Path) {
    for one in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = one.path();
        match path.is_dir() {
            true => damages_all_in(&path),
            false => {
                let name = path.file_name().unwrap();
                if name.len() == 64 {
                    std::fs::remove_file(&path).unwrap();
                    std::fs::write(&path, "").unwrap();
                }
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_that_cant_be_used_says_why() {
    let (repository, at) = Repository::start().await;
    repository.push(&[("README.md", "hello")]);
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let watching = tokio::spawn(remote.net.gateway.clone().works());
    let both = ["acme/skills", "acme/private"].into_iter();
    change(&remote.app, both.flat_map(adds)).await;
    let all = ["acme/skills", "acme/private"];
    let said = |index: &Index| all.iter().all(|name| trouble(index, name).is_some());
    until(&mut news, &mut index, said).await;
    let why = all.map(|name| trouble(&index, name).unwrap());
    assert!(why[0].contains("no skills"), "{why:?}");
    assert!(
        why[1].contains("git on the gateway's computer can't read"),
        "{why:?}"
    );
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
    adds_with(&remote, &["ship", "test"]).await;
    has_in_time(&remote.local_device, thread, "ship", |ship| ship.is_some()).await;

    let sum = newest(&gateway.index(), "ship");
    let copy = format!("/link/skills/{sum}");
    remote.client.bytes(&copy).await.unwrap();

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
    let why = remote.client.bytes(&copy).await.unwrap_err().to_string();
    assert!(why.contains("doesn't use that skill"), "{why}");
    has_in_time(&remote.local_device, thread, "ship", |ship| ship.is_none()).await;

    let together = Asks::Set(Change::Group {
        of: Grouped::Device(worker),
        group: group("acme"),
    });
    change(&remote.app, [together]).await;
    has_in_time(&remote.local_device, thread, "ship", |ship| ship.is_some()).await;
    remote.client.bytes(&copy).await.unwrap();
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_that_failed_isnt_started_again_right_away() {
    let (repository, at) = Repository::start().await;
    repository.how.lock().unwrap().is_cut = true;
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let watching = tokio::spawn(remote.net.gateway.clone().works());
    let app = &remote.app;
    let has_trouble = |name: &'static str| move |index: &Index| trouble(index, name).is_some();
    change(app, adds("acme/skills")).await;
    until(&mut news, &mut index, has_trouble("acme/skills")).await;
    let for_extensions = JobKey::new(JobKind::ExtensionRepositories, "acme/skills");
    let has_looked = |index: &Index| {
        let looked = index.work.get(&for_extensions);
        looked.is_some_and(|its| its.trouble.is_some())
    };
    until(&mut news, &mut index, has_looked).await;
    for name in ["acme/one", "acme/two", "acme/three"] {
        change(app, adds(name)).await;
        until(&mut news, &mut index, has_trouble(name)).await;
    }
    assert_eq!(
        repository.fetches(),
        2,
        "for its skills, and its extensions"
    );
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
    adds_with(&remote, &["ship", "test"]).await;
    has_in_time(&remote.local_device, thread, "ship", |ship| ship.is_some()).await;
    remote.link.abort();

    let again = remote.net.local_device(remote.worker, "gpu-01");
    assert!(!again.is_linked());
    assert!(has(&again, thread, "ship").await.is_some());
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_repository_holds_up_only_itself() {
    let (repository, at) = Repository::start().await;
    repository.slow.send_replace(true);
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let gateway = &remote.net.gateway;
    let watching = tokio::spawn(gateway.clone().works());
    let app = &remote.app;
    let is_known = |index: &Index, name: &str| {
        let its = source(index, name);
        its.is_some_and(|its| !its.skills.is_empty())
    };
    change(app, adds("acme/skills")).await;
    meh_testing::until(async || repository.fetches(), |fetches| *fetches == 1).await;

    change(app, adds("acme/small")).await;
    until(&mut news, &mut index, |index| is_known(index, "acme/small")).await;
    assert!(!is_known(&index, "acme/skills"));
    for _ in 0..3 {
        let looks = || repository.how.lock().unwrap().looks_at_small;
        let before = looks();
        look_again(&remote, "acme/small").await;
        meh_testing::until(async || looks(), |looks| *looks > before).await;
    }
    repository.slow.send_replace(false);
    until(&mut news, &mut index, |index| {
        is_known(index, "acme/skills")
    })
    .await;
    assert_eq!(repository.fetches(), 1);
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_removed_while_its_checked_stays_away() {
    let (repository, at) = Repository::start().await;
    repository.slow.send_replace(true);
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let gateway = &remote.net.gateway;
    let watching = tokio::spawn(gateway.clone().works());
    let app = &remote.app;
    change(app, adds("acme/skills")).await;
    meh_testing::until(async || repository.fetches(), |fetches| *fetches == 1).await;
    change(app, removes("acme/skills")).await;
    until(&mut news, &mut index, |index| {
        source(index, "acme/skills").is_none()
    })
    .await;
    repository.slow.send_replace(false);
    let kept = || {
        let database = rusqlite::Connection::open(remote.net.dir.join("atlas/gateway.db")).unwrap();
        let rows = "SELECT count(*) FROM kept WHERE kind LIKE 'skill%'";
        database
            .query_row(rows, [], |row| row.get::<_, u32>(0))
            .unwrap()
    };
    meh_testing::until(async || kept(), |kept| *kept == 0).await;
    assert!(gateway.index().skill_sources.is_empty());
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_repository_doesnt_hold_up_a_check_of_all() {
    let (repository, at) = Repository::start().await;
    repository.slow.send_replace(true);
    let remote = remote_in(Net::with_github(&at).await).await;
    let (mut news, mut index) = remote.ready().await;
    let watching = tokio::spawn(remote.net.gateway.clone().works());
    let app = &remote.app;
    let both = ["acme/skills", "acme/small"];
    change(app, both.into_iter().flat_map(adds)).await;
    let is_checked = |index: &Index, name: &str| checked_ms(index, name) > 0;
    let all = CheckSkills { repository: None };
    let checking = app.ask(all);
    let small_is_checked = async {
        until(&mut news, &mut index, |index| {
            is_checked(index, "acme/small")
        })
        .await;
        assert!(!is_checked(&index, "acme/skills"));
        repository.slow.send_replace(false);
    };
    let (checked, ()) = tokio::join!(checking, small_is_checked);
    checked.unwrap();
    until(&mut news, &mut index, |index| {
        is_checked(index, "acme/skills")
    })
    .await;
    watching.abort();
}
