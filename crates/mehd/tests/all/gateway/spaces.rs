use super::*;
use meh_link::api::{
    SpaceSummary,
    spaces::{
        CreateSpace, DeleteSpace, GetSpaceBrief, GetSpaceFiles, GetSpaceMemory, PutSpaceBrief,
        PutSpaceFile, PutSpaceMemory, SendToSpace, SpaceFiles,
    },
};
use meh_link::shared::limits::LimitChange;
use meh_proto::id::SpaceId;
use mehd::runner::SessionSetup as _;
use std::fs;

struct Spaces {
    remote: Remote,
    space: SpaceId,
    made: SpaceSummary,
}

impl Spaces {
    async fn new() -> Self {
        let remote = remote().await;
        remote.net.works();
        remote.ready().await;
        tokio::spawn(remote.local_device.clone().follow());
        tokio::spawn(remote.local_device.clone().bring_facts_to_threads());
        tokio::spawn(
            remote
                .local_device
                .clone()
                .deliver_subthread_notifications(),
        );
        let enable = Change::Advanced {
            limit: LimitChange::Spaces(true),
            from: None,
        };
        change(&remote.app, [Asks::Set(enable)]).await;
        let space = SpaceId::made_at(1);
        let made = remote.app.ask(CreateSpace {
            id: space,
            name: "Launch".into(),
            owner_device_id: remote.worker,
            group: None,
            linked_projects: [remote.project].into(),
            icon: None,
            brief: Some("Ship it".into()),
        });
        let made = made.await.unwrap();
        Self {
            remote,
            space,
            made,
        }
    }

    fn at(&self, path: &str) -> PathBuf {
        let spaces = self.remote.net.dir.join("gpu-01/spaces");
        spaces.join(self.space.to_string()).join(path)
    }

    fn message(&self, text: &str) -> SendToSpace {
        SendToSpace {
            space: self.space,
            id: MessageId::made_at(1),
            content: vec![Block::text(text)],
            profile: Some(self.remote.profile),
            choice: Some(ModelChoice {
                model: "m".into(),
                effort: None,
            }),
            seen: None,
        }
    }

    async fn says(&self, message: SendToSpace) -> ThreadId {
        let id = format!("{:?}", message.id);
        let thread = self.remote.app.ask(message).await.unwrap().thread;
        meh_testing::until(async || self.told(), |told| told.contains(&id)).await;
        let worker = self.remote.local_device.worker();
        settled(worker).await;
        let has_done = async || {
            let there = worker.summary(thread).unwrap();
            let index = self.remote.net.gateway.index();
            let heard = index.threads.get(&thread).map(|its| its.summary.seq);
            heard == Some(there.seq) && !there.now().is_running()
        };
        meh_testing::until(has_done, |has_done| *has_done).await;
        thread
    }

    fn told(&self) -> String {
        told(&self.remote.local_device, self.made.thread_id)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn spaces_are_off_by_default() {
    let remote = remote().await;
    remote.net.works();
    remote.ready().await;
    assert!(!remote.net.gateway.index().state.advanced.spaces);
    let asked = CreateSpace {
        id: SpaceId::made_at(1),
        name: "Launch".into(),
        owner_device_id: remote.worker,
        group: None,
        linked_projects: Default::default(),
        icon: None,
        brief: None,
    };
    let why = refusal(remote.app.ask(asked).await);
    assert_eq!(why, "Spaces are off. Turn them on in Settings → Advanced.");
    assert!(remote.net.gateway.index().spaces.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_space_from_its_first_message_to_its_last() {
    let s = Spaces::new().await;
    let app = &s.remote.app;
    let agents = || fs::read_to_string(s.at("AGENTS.md")).unwrap();
    for part in ["# Launch", "- api", "Ship it"] {
        assert!(agents().contains(part), "{part}");
    }
    let first = s.message("Plan it");
    let (one, two) = tokio::join!(app.ask(first.clone()), app.ask(first.clone()));
    assert_eq!(one.unwrap().thread, two.unwrap().thread);
    assert_eq!(s.says(first).await, s.made.thread_id);
    assert_eq!(s.told().matches("UserMessage").count(), 1, "{}", s.told());

    let is_there = async || s.remote.net.gateway.index();
    let begun = |index: &Index| {
        let listed = index.threads.get(&s.made.thread_id);
        index.spaces[&s.space].has_begun && listed.is_some_and(|its| its.target == s.space.into())
    };
    meh_testing::until(is_there, begun).await;

    let brief = app.ask(GetSpaceBrief { space: s.space }).await.unwrap();
    assert_eq!(brief.rendered_preview, agents());
    let changed = PutSpaceBrief {
        space: s.space,
        text: "Ship it on Friday".into(),
        expected_hash: brief.content_hash,
    };
    app.ask(changed).await.unwrap();
    let knows = async || {
        s.says(s.message("Go on")).await;
        agents()
    };
    meh_testing::until(knows, |its| its.contains("Ship it on Friday")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_memory_is_read_live_and_goes_on_without_its_device() {
    let s = Spaces::new().await;
    let app = &s.remote.app;
    s.says(s.message("Plan it")).await;
    fs::write(s.at("MEMORY.md"), "Fridays").unwrap();
    let memory = app.ask(GetSpaceMemory { space: s.space }).await.unwrap();
    assert!(memory.is_live && memory.text == "Fridays");
    s.says(s.message("Go on")).await;
    let changes = async || s.told().matches("MemoryChanged").count();
    meh_testing::until(changes, |count| *count == 1).await;

    let puts = |text: &str, expected_hash: &str| PutSpaceMemory {
        space: s.space,
        text: text.into(),
        expected_hash: expected_hash.into(),
    };
    let refused = app.ask(puts("Mondays", "another")).await.unwrap_err();
    assert!(refused.to_string().contains("changed since you opened it"));
    app.ask(puts("Mondays", &memory.content_hash))
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(s.at("MEMORY.md")).unwrap(), "Mondays");
    let file = PutSpaceFile {
        space: s.space,
        path: "plan/a.md".into(),
        bytes: Bytes(b"One".into()),
    };
    app.ask(file).await.unwrap();
    let read = GetSpaceFiles {
        space: s.space,
        path: "plan/a.md".into(),
    };
    let SpaceFiles::File { bytes, .. } = app.ask(read).await.unwrap() else {
        panic!("it's a file");
    };
    assert_eq!(bytes.0, b"One");

    s.remote.link.abort();
    s.remote.is_offline().await;
    let last = async || app.ask(GetSpaceMemory { space: s.space }).await.unwrap();
    let last = meh_testing::until(last, |its| its.text == "Mondays").await;
    assert!(!last.is_live && last.as_of_ms.is_some());
    let content = vec![Block::text("Without a gateway")];
    let worker = s.remote.local_device.worker();
    worker.send(s.made.thread_id, content, None).await.unwrap();
    settled(worker).await;
    assert!(s.told().contains("Without a gateway"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_memory_cant_be_changed_while_the_agent_works() {
    let s = Spaces::new().await;
    let app = &s.remote.app;
    app.ask(s.message("wait for connector form")).await.unwrap();
    let thread = s.made.thread_id;
    let is_working = async || {
        let index = s.remote.net.gateway.index();
        let listed = index.threads.get(&thread);
        listed.is_some_and(|its| its.summary.now().is_running())
    };
    meh_testing::until(is_working, |its| *its).await;
    let memory = app.ask(GetSpaceMemory { space: s.space }).await.unwrap();
    let puts = PutSpaceMemory {
        space: s.space,
        text: "Mondays".into(),
        expected_hash: memory.content_hash,
    };
    let refused = app.ask(puts).await.unwrap_err().to_string();
    assert!(refused.contains("while the space is working"), "{refused}");
    assert_eq!(fs::read_to_string(s.at("MEMORY.md")).unwrap(), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_space_leaves_no_folder_and_no_thread() {
    let s = Spaces::new().await;
    s.says(s.message("Plan it")).await;
    let deletes = DeleteSpace {
        space: s.space,
        delete_children: false,
        expected_children: None,
    };
    s.remote.app.ask(deletes).await.unwrap();
    let index = async || s.remote.net.gateway.index();
    let is_gone = |index: &Index| index.spaces.is_empty() && index.threads.is_empty();
    meh_testing::until(index, is_gone).await;
    assert!(!s.at("").exists());
    let restarted = s.remote.net.after_a_restart();
    assert!(restarted.spaces.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_in_a_space_works_through_threads_of_projects() {
    let s = Spaces::new().await;
    let thread = s.says(s.message("Plan it")).await;
    let local_device = &s.remote.local_device;
    let tools = Tools::new();
    tools.connect(local_device.clone());
    assert!(tools.instructions(thread).contains("in a Space"));
    let uses = async |name: &'static str, arguments: Value| {
        let used = soon(tools.run(thread, name, arguments)).await;
        used.unwrap_or_else(|problem| problem.to_string())
    };
    let plan = json!({"scope": "new_task", "items": [
        {"content": "Look at the code", "status": "in_progress"},
    ]});
    let planned: Value = serde_json::from_str(&uses("plan_update", plan).await).unwrap();
    assert_eq!(
        planned,
        json!({"total": 1, "in_progress": [1], "completed": 0})
    );
    let offer = json!({"title": "Fix it", "prompt": "Fix it", "subthread": false, "ask": true});
    let refused = uses("thread_suggest", offer).await;
    assert!(refused.contains("thread_start"), "{refused}");
    let pr = json!({"title": "Fix it", "body": "It was broken"});
    let refused = uses("pr_open", pr).await;
    assert!(refused.contains("a space has no repository"), "{refused}");
    let listed: Value = serde_json::from_str(&uses("project_list", json!({})).await).unwrap();
    assert_eq!(listed["projects"][0]["name"], "api", "{listed}");
    let start = |more: Value| {
        let mut start = json!({"prompt": "Write a test", "title": "Test"});
        let more = more.as_object().unwrap().clone();
        start.as_object_mut().unwrap().extend(more);
        start
    };
    let refused = uses("thread_start", start(json!({}))).await;
    assert!(refused.contains("project_list"), "{refused}");
    let started = uses("thread_start", start(json!({"project": "api"}))).await;
    let started: Value = serde_json::from_str(&started).unwrap();
    assert_eq!(started["title"], "Test", "{started}");
    assert_eq!(started["project"], "api", "{started}");
    let index = async || s.remote.net.gateway.index();
    let has_child = |index: &Index| {
        let mut all = index.threads.values();
        all.any(|its| its.summary.parent == Some(thread) && its.target == s.remote.project.into())
    };
    meh_testing::until(index, has_child).await;
    let hears = async || s.told();
    meh_testing::until(hears, |told| told.contains("SubthreadFinished")).await;
}
