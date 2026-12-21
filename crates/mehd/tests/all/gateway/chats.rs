use super::*;
use meh_link::api::{
    SkillsThere,
    skills::{GetProjectSkills, On},
};
use mehd::{
    runner::SessionSetup as _,
    worker::{Cleanup, OnUnsaved},
};
use std::{fs, time::SystemTime};

struct Chats {
    remote: Remote,
    project: ProjectId,
}

async fn chats() -> Chats {
    let mut remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let project = index.state.chats_of(remote.profile).unwrap();
    let can_have = |index: &Index| {
        index.workers[&remote.worker]
            .projects
            .has
            .contains(&project)
    };
    until(&mut news, &mut index, can_have).await;
    remote.project = project;
    Chats { remote, project }
}

impl Chats {
    fn worker(&self) -> &Worker {
        self.remote.desk.worker()
    }

    async fn start(&self, text: &str) -> (ThreadId, PathBuf) {
        let chat = self.remote.start(text).await;
        settled(self.worker()).await;
        (chat, self.folder(chat))
    }

    fn folder(&self, chat: ThreadId) -> PathBuf {
        self.worker().local(chat).unwrap().worktree.path
    }

    fn repository(&self, chat: ThreadId) -> PathBuf {
        self.worker().local(chat).unwrap().repo
    }

    fn tools(&self) -> Arc<Tools> {
        let tools = Tools::new();
        tools.connect(self.remote.desk.clone());
        tools
    }

    async fn skills(&self) -> SkillsThere {
        let of = GetProjectSkills {
            project: self.project,
            profile: self.remote.profile,
            on: On(Where::Computer {
                id: self.remote.worker,
            }),
            wait: true,
        };
        self.remote.app.ask(of).await.unwrap()
    }

    async fn clean(&self, chat: ThreadId, on_unsaved: OnUnsaved) -> Cleanup {
        let cleaned = self.worker().clean(chat, None, None, on_unsaved).await;
        cleaned.unwrap()
    }
}

pub fn was_made_yesterday(folder: &std::path::Path) {
    let yesterday = SystemTime::now() - Duration::from_secs(24 * 60 * 60);
    let folder = fs::File::open(folder).unwrap();
    folder.set_modified(yesterday).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn each_chat_has_an_empty_folder_and_a_repository_of_its_own() {
    let c = chats().await;
    let working = tokio::spawn(c.remote.net.gateway.clone().works());
    assert!(c.skills().await.is_all, "it says what it has anywhere");
    working.abort();
    let (one, its) = c.start("Compare these phones").await;
    let (_, other) = c.start("Plan a trip").await;
    let all = c.remote.net.dir.join("gpu-01/chats");
    assert_eq!(
        (its.parent(), other.parent()),
        (Some(&*all), Some(&*all)),
        "chats have a folder beside worktrees"
    );
    assert_eq!(git(&its, "ls-files --cached --others"), "");
    git(&its, "remote add origin https://example.com/a.git");
    assert_eq!(git(&other, "remote"), "");
    assert_eq!(
        git(&other, "branch --format '%(refname)'").lines().count(),
        2
    );
    assert_eq!(c.worker().project(one).unwrap(), c.project);
}

#[tokio::test(flavor = "multi_thread")]
async fn where_meh_keeps_chats_cant_be_changed_or_removed() {
    let c = chats().await;
    let id = c.project;
    let name = "Mine".to_owned();
    let group = Some("Work".to_owned());
    for op in [
        Asks::Set(Change::Name {
            of: Named::Project(id),
            name,
        }),
        Asks::RemoveProject(id),
        Asks::Set(Change::Group {
            of: Grouped::Project(id),
            group,
        }),
    ] {
        let refused = refusal(op.by(&c.remote.app).await);
        assert_eq!(
            refused,
            "that's where meh keeps chats, so it can't be changed"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_can_start_a_chat() {
    let mut c = chats().await;
    c.remote.app = c.remote.net.join("phone", DeviceKind::App).await;
    let (_, folder) = c.start("Compare these phones").await;
    assert!(folder.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_group_gets_chats_that_only_its_profiles_can_use() {
    let c = chats().await;
    let group = Some("Work".to_owned());
    let id = c.remote.profile;
    change(
        &c.remote.app,
        [Asks::Set(Change::Group {
            of: Grouped::Profile(id),
            group,
        })],
    )
    .await;
    let state = c.remote.net.gateway.index().state.clone();
    let of_work = state.chats_of(id).unwrap();
    assert_ne!(of_work, c.project);
    assert_eq!(state.projects[&of_work].group.as_deref(), Some("Work"));
    assert_eq!(state.projects[&of_work].name, "Chats in Work");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_archived_chats_files_are_saved_restored_and_then_forgotten() {
    let c = chats().await;
    let (chat, folder) = c.start("Compare these phones").await;
    let repository = c.repository(chat);
    fs::write(folder.join("phones.csv"), "a,b").unwrap();
    let worker = c.worker();
    let archive = async || worker.archive(chat, Archived::ByHand).await.unwrap();
    archive().await;
    assert_eq!(c.clean(chat, OnUnsaved::Keep).await, Cleanup::Kept);
    assert_eq!(c.clean(chat, OnUnsaved::Save).await, Cleanup::Removed);
    assert!(!folder.exists());
    was_made_yesterday(&repository);
    c.remote.desk.clean_chats().await.unwrap();
    assert!(repository.exists(), "its files can still come back");

    c.remote.send(chat, "Go on").await.unwrap();
    settled(worker).await;
    let back = fs::read_to_string(folder.join("phones.csv"));
    assert_eq!(back.unwrap(), "a,b");

    archive().await;
    assert_eq!(c.clean(chat, OnUnsaved::Save).await, Cleanup::Removed);
    let month = 30 * 24 * 60 * 60 * 1000;
    let archived_at = worker.summary(chat).unwrap().archived_at_ms.unwrap();
    let forget = async |now_ms| worker.forget_folder(chat, now_ms).await.unwrap();
    forget(archived_at + month - 1).await;
    c.remote.desk.clean_chats().await.unwrap();
    assert!(repository.exists(), "too early");
    forget(archived_at + month).await;
    c.remote.desk.clean_chats().await.unwrap();
    assert!(!repository.exists());

    c.remote.send(chat, "And again").await.unwrap();
    settled(worker).await;
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1, "only .git");
    assert_eq!(git(&folder, "status --porcelain"), "");
    let said = worker.last_message(chat).unwrap().unwrap();
    assert!(
        said.contains("meh deleted what was in its folder"),
        "{said}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_chat_leaves_nothing_behind() {
    let c = chats().await;
    let (chat, folder) = c.start("Compare these phones").await;
    let repository = c.repository(chat);
    fs::write(folder.join("phones.csv"), "a,b").unwrap();
    c.worker().delete(chat).await.unwrap();
    c.remote.desk.clean_chats().await.unwrap();
    assert!(
        repository.exists(),
        "a new one may be of a chat that's starting"
    );
    was_made_yesterday(&repository);
    c.remote.desk.clean_chats().await.unwrap();
    assert!(!folder.exists() && !repository.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chats_subthread_starts_with_its_files() {
    let c = chats().await;
    let (chat, folder) = c.start("Compare these phones").await;
    fs::write(folder.join("phones.csv"), "a,b").unwrap();
    let start = json!({"prompt": "Check the prices"});
    let started = soon(c.tools().run(chat, "thread_start", start)).await;
    assert!(started.unwrap().contains("Check the prices"));
    let all = c.worker().all().unwrap();
    let below = all.iter().find(|(_, (_, it))| it.parent == Some(chat));
    let below = *below.unwrap().0;
    assert_eq!(c.repository(below), c.repository(chat));
    let its = fs::read_to_string(c.folder(below).join("phones.csv"));
    assert_eq!(its.unwrap(), "a,b");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_is_told_its_in_a_chat_and_opens_no_pull_requests() {
    let c = chats().await;
    let (chat, _) = c.start("Compare these phones").await;
    let tools = c.tools();
    assert!(tools.instructions(chat).contains("in a chat"));
    let why_not = async |name: &'static str, arguments: Value| {
        let refused = soon(tools.run(chat, name, arguments)).await;
        refused.unwrap_err().to_string()
    };
    let open = json!({"title": "Phones", "body": "A list"});
    assert_eq!(
        why_not("pr_open", open).await,
        "a chat has no repository to open a pull request in"
    );
    let panels = ListPanels { thread: chat };
    let tabs = c.remote.app.ask(panels).await.unwrap();
    let ids: Vec<_> = tabs.iter().map(|tab| &*tab.id).collect();
    assert!(ids.contains(&"terminal"), "{ids:?}");
    assert!(!ids.contains(&"pull_request"), "{ids:?}");
    let offer = json!({"title": "Trip", "prompt": "Plan a trip", "why": "It's something else"});
    assert_eq!(
        why_not("thread_offer", offer).await,
        "a chat can be about anything. Do it here"
    );
}
