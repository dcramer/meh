use super::*;
use meh_link::api::{
    SkillsThere,
    projects::{DiscoverProjectIcon, SetProjectIcon},
    skills::{GetChatSkills, GetProjectSkills, On},
};
use mehd::{
    runner::SessionSetup as _,
    worker::{Cleanup, UnsavedPolicy},
};
use std::{fs, time::SystemTime};

struct Chats {
    remote: Remote,
    chat: ChatId,
}

async fn chats() -> Chats {
    let mut remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let chat = index.state.chat_of(remote.profile).unwrap();
    let can_have = |index: &Index| index.workers[&remote.worker].takes_chat(chat);
    until(&mut news, &mut index, can_have).await;
    remote.chat = Some(chat);
    Chats { remote, chat }
}

impl Chats {
    fn worker(&self) -> &Worker {
        self.remote.local_device.worker()
    }

    async fn start(&self, text: &str) -> (ThreadId, PathBuf) {
        let chat = self.remote.start(text).await;
        settled(self.worker()).await;
        (chat, self.folder(chat))
    }

    fn folder(&self, chat: ThreadId) -> PathBuf {
        self.worker().habitat(chat).unwrap().work_dir()
    }

    fn repository(&self, chat: ThreadId) -> PathBuf {
        self.worker().local(chat).unwrap().repo
    }

    fn tools(&self) -> Arc<Tools> {
        let tools = Tools::new();
        tools.connect(self.remote.local_device.clone());
        tools
    }

    async fn skills(&self) -> SkillsThere {
        let of = GetChatSkills {
            chat: self.chat,
            profile: self.remote.profile,
            on: On(Where::Computer {
                id: self.remote.worker,
            }),
            wait: true,
        };
        self.remote.app.ask(of).await.unwrap()
    }

    async fn clean(&self, chat: ThreadId, unsaved_policy: UnsavedPolicy) -> Cleanup {
        let cleaned = self.worker().clean(chat, None, unsaved_policy).await;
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
    assert_eq!(c.worker().target(one).unwrap(), c.chat.into());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_app_starts_a_chat_and_sets_its_extension_choice() {
    let mut c = chats().await;
    let project = c.chat.as_project();
    c.remote.chat = None;
    c.remote.project = project;
    let working = tokio::spawn(c.remote.net.gateway.clone().works());
    let skills = GetProjectSkills {
        project,
        profile: c.remote.profile,
        on: On(Where::Computer {
            id: c.remote.worker,
        }),
        wait: true,
    };
    assert!(c.remote.app.ask(skills).await.unwrap().is_all);
    working.abort();
    let (thread, _) = c.start("Plan a trip").await;
    let choice = Change::ProjectChoice {
        project,
        by: "own:notes".into(),
        choice: Some(json!("country")),
    };
    change(&c.remote.app, [Asks::Set(choice)]).await;
    let index = c.remote.net.gateway.index();
    let known = meh_extensions::Thread::from_listed(thread, &index.threads[&thread], &index.state);
    assert!(known.is_chat);
    assert_eq!(known.project, "Chats");
    assert_eq!(known.choices["own:notes"], json!("country"));
    assert_eq!(c.worker().target(thread).unwrap(), c.chat.into());
}

#[tokio::test(flavor = "multi_thread")]
async fn where_meh_keeps_chats_cant_be_changed_or_removed() {
    let c = chats().await;
    let id = c.chat.as_project();
    let name = "Mine".to_owned();
    let group = Some("Work".to_owned());
    let app = &c.remote.app;
    let why = "that's where meh keeps chats, so it can't be changed";
    let set = SetProjectIcon {
        project: id,
        bytes: Bytes(vec![]),
    };
    let find = DiscoverProjectIcon {
        project: id,
        expected: None,
    };
    assert_eq!(refusal(app.ask(set).await), why);
    assert_eq!(refusal(app.ask(find).await), why);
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
        assert_eq!(refusal(op.by(app).await), why);
    }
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
    let of_work = state.chat_of(id).unwrap();
    assert_ne!(of_work, c.chat);
    assert_eq!(state.chats[&of_work].group.as_deref(), Some("Work"));
    assert_eq!(state.chats[&of_work].name(), "Chats in Work");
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
    assert_eq!(
        c.clean(chat, UnsavedPolicy::BestEffort).await,
        Cleanup::Removed
    );
    assert!(!folder.exists());
    was_made_yesterday(&repository);
    c.remote.local_device.clean_chats().await.unwrap();
    assert!(repository.exists(), "its files can still come back");

    c.remote.send(chat, "Go on").await.unwrap();
    settled(worker).await;
    let back = fs::read_to_string(folder.join("phones.csv"));
    assert_eq!(back.unwrap(), "a,b");

    archive().await;
    assert_eq!(
        c.clean(chat, UnsavedPolicy::SaveAll).await,
        Cleanup::Removed
    );
    worker.forget_folder(chat).await.unwrap();
    c.remote.local_device.clean_chats().await.unwrap();
    assert!(repository.exists(), "it's only archived");
    let archived_at = worker.summary(chat).unwrap().archived_at_ms.unwrap();
    worker.expire(chat, archived_at).await.unwrap();
    worker.forget_folder(chat).await.unwrap();
    c.remote.local_device.clean_chats().await.unwrap();
    assert!(!repository.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_chat_leaves_nothing_behind() {
    let c = chats().await;
    let (chat, folder) = c.start("Compare these phones").await;
    let repository = c.repository(chat);
    fs::write(folder.join("phones.csv"), "a,b").unwrap();
    c.worker().delete(chat).await.unwrap();
    c.remote.local_device.clean_chats().await.unwrap();
    assert!(
        repository.exists(),
        "a new one may be of a chat that's starting"
    );
    was_made_yesterday(&repository);
    c.remote.local_device.clean_chats().await.unwrap();
    assert!(!folder.exists() && !repository.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_thread_can_adopt_a_standalone_chat_from_thread_list() {
    let mut c = chats().await;
    c.remote.net.works();
    let (chat, folder) = c.start("Compare these phones").await;
    c.remote.chat = None;
    let parent = c.remote.start("Build the comparison page").await;
    settled(c.worker()).await;
    let tools = c.tools();
    let run = async |name, args| {
        let reply = soon(tools.run(parent, name, args)).await.unwrap();
        serde_json::from_str::<Value>(&reply).unwrap()
    };

    let chats = run("thread_list", json!({"scope": "chats"})).await;
    let id = &chats["threads"][0]["thread"];
    assert_eq!(*id, json!(chat));
    let adopted = run("thread_adopt", json!({"thread": id})).await;
    assert_eq!(adopted["adopted"], true, "{adopted}");

    let children = run("thread_list", json!({})).await;
    assert_eq!(children["threads"][0]["thread"], *id);
    assert_eq!(children["threads"][0]["chat"], true);
    meh_testing::until(
        async || c.worker().summary(chat).unwrap().parent,
        |above| *above == Some(parent),
    )
    .await;
    assert_eq!(c.folder(chat), folder);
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
    let offer = json!({"title": "Trip", "prompt": "Plan a trip"});
    assert_eq!(
        why_not("thread_offer", offer).await,
        "a chat can be about anything. Do it here"
    );
}
