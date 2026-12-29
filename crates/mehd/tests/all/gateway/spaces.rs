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

#[tokio::test(flavor = "multi_thread")]
async fn a_projectless_space_coordinates_work_through_chat_subthreads() {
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
    let space = SpaceId::made_at(2);
    let made = remote
        .app
        .ask(CreateSpace {
            id: space,
            name: "Home".into(),
            owner_device_id: remote.worker,
            group: Some("Personal".into()),
            linked_projects: Default::default(),
            icon: None,
            brief: Some("Keep the house running.".into()),
        })
        .await
        .unwrap();
    let personal_chat = remote
        .net
        .gateway
        .index()
        .state
        .chat_in(&Some("Personal".into()))
        .expect("a space's group gets a chat room");
    let spaces_dir = remote.net.dir.join("gpu-01/spaces").join(space.to_string());
    let agents = fs::read_to_string(spaces_dir.join("AGENTS.md")).unwrap();
    assert!(agents.contains("without `project`"), "{agents}");
    assert!(!agents.contains("## Linked projects"), "{agents}");
    assert!(agents.contains("Keep the house running."), "{agents}");

    let first = SendToSpace {
        space,
        id: MessageId::made_at(1),
        content: vec![Block::text("Plan renovations")],
        profile: Some(remote.profile),
        choice: Some(ModelChoice {
            model: "m".into(),
            effort: None,
        }),
        seen: None,
    };
    let thread = remote.app.ask(first).await.unwrap().thread;
    assert_eq!(thread, made.thread_id);
    let worker = remote.local_device.worker();
    settled(worker).await;
    let is_ready = async || {
        let index = remote.net.gateway.index();
        let has_thread = index.threads.contains_key(&thread);
        let has_chat = remote.local_device.state().chat_for(space) == Some(personal_chat);
        let takes_chat = index
            .workers
            .get(&remote.worker)
            .is_some_and(|info| info.takes_chat(personal_chat));
        has_thread && has_chat && takes_chat
    };
    meh_testing::until(is_ready, |ready| *ready).await;

    fs::write(spaces_dir.join("files/notes.txt"), "Roof quote").unwrap();

    let tools = Tools::new();
    tools.connect(remote.local_device.clone());
    let uses = async |name: &'static str, arguments: Value| {
        let used = soon(tools.run(thread, name, arguments)).await;
        used.unwrap_or_else(|problem| problem.to_string())
    };

    let profiles: Value = serde_json::from_str(&uses("profile_list", json!({})).await).unwrap();
    assert!(
        !profiles["profiles"].as_array().unwrap().is_empty(),
        "{profiles}"
    );
    let devices: Value = serde_json::from_str(&uses("device_list", json!({})).await).unwrap();
    assert!(
        !devices["devices"].as_array().unwrap().is_empty(),
        "{devices}"
    );

    let started = uses(
        "thread_start",
        json!({
            "prompt": "Research roofing contractors",
            "title": "Research roofers",
            "files": ["files/notes.txt"],
        }),
    )
    .await;
    let started: Value = serde_json::from_str(&started).unwrap();
    assert_eq!(started["title"], "Research roofers", "{started}");
    assert!(started.get("project").is_none(), "{started}");
    let child: ThreadId = started["id"].as_str().unwrap().parse().unwrap();

    let index = async || remote.net.gateway.index();
    let has_child = |index: &Index| {
        index.threads.get(&child).is_some_and(|its| {
            its.summary.parent == Some(thread) && its.target == personal_chat.into()
        })
    };
    meh_testing::until(index, has_child).await;
    let hears = async || told(&remote.local_device, thread);
    meh_testing::until(hears, |told| told.contains("SubthreadFinished")).await;

    let listed: Value = serde_json::from_str(&uses("thread_list", json!({})).await).unwrap();
    let rows = listed["threads"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{listed}");
    assert_eq!(rows[0]["title"], "Research roofers", "{listed}");
    assert!(rows[0].get("project").is_none(), "{listed}");

    let read: Value =
        serde_json::from_str(&uses("thread_read", json!({"thread": rows[0]["thread"]})).await)
            .unwrap();
    assert_eq!(read["title"], "Research roofers", "{read}");
    assert!(read.get("project").is_none(), "{read}");

    let found: Value =
        serde_json::from_str(&uses("thread_search", json!({"words": "roofing"})).await).unwrap();
    assert!(found.get("project").is_none(), "{found}");
    let matches = found["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1, "{found}");

    let suggested: Value = serde_json::from_str(
        &uses(
            "thread_suggest",
            json!({
                "title": "Compare quotes",
                "prompt": "Compare the roofing quotes",
                "why": "Needs a side-by-side breakdown.",
                "subthread": true,
            }),
        )
        .await,
    )
    .unwrap();
    assert_eq!(suggested["suggested"], true, "{suggested}");
    assert!(suggested.get("project").is_none(), "{suggested}");

    let suggestion = worker.suggestions(thread).unwrap()[0].id;
    remote
        .app
        .ask(ActOnSuggestion {
            thread,
            suggestion,
            act: SuggestionAct::Start,
        })
        .await
        .unwrap();
    let EventKind::SuggestionOver {
        end:
            SuggestionEnd::Started {
                thread: from_suggestion,
                subthread: true,
            },
        ..
    } = worker.how_it_ended(thread, suggestion).unwrap().unwrap()
    else {
        panic!("expected started subthread from suggestion");
    };
    let index = async || remote.net.gateway.index();
    let has_suggested = |index: &Index| {
        index.threads.get(&from_suggestion).is_some_and(|its| {
            its.summary.parent == Some(thread) && its.target == personal_chat.into()
        })
    };
    meh_testing::until(index, has_suggested).await;

    let standalone = ThreadId::made_at(99);
    remote
        .app
        .ask(StartThread {
            id: standalone,
            on: Where::Computer { id: remote.worker },
            target: personal_chat.into(),
            profile: remote.profile,
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            content: vec![Block::text("Check gutter cleaning options")],
            parent: None,
            sender: None,
            title: Some("Gutter cleaning".into()),
            notes: Default::default(),
            message: None,
            may_wait: false,
            habitat: None,
            prompt_source: None,
        })
        .await
        .unwrap();
    settled(worker).await;
    let index = async || remote.net.gateway.index();
    let has_standalone = |index: &Index| index.threads.contains_key(&standalone);
    meh_testing::until(index, has_standalone).await;

    let found_other: Value =
        serde_json::from_str(&uses("thread_search", json!({"words": "gutter"})).await).unwrap();
    let other_matches = found_other["matches"].as_array().unwrap();
    assert_eq!(other_matches.len(), 1, "{found_other}");
    let read_other: Value = serde_json::from_str(
        &uses("thread_read", json!({"thread": other_matches[0]["thread"]})).await,
    )
    .unwrap();
    assert_eq!(read_other["title"], "Gutter cleaning", "{read_other}");
    assert!(read_other.get("project").is_none(), "{read_other}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_space_sends_files_to_a_remote_chat_subthread() {
    let remote = remote().await;
    remote.net.works();
    remote.ready().await;
    let own = remote.net.own_local_device();
    let own_id = own.own();
    remote.is_signed_in(own_id).await;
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
    let space = SpaceId::made_at(3);
    remote
        .app
        .ask(CreateSpace {
            id: space,
            name: "Trips".into(),
            owner_device_id: remote.worker,
            group: None,
            linked_projects: Default::default(),
            icon: None,
            brief: None,
        })
        .await
        .unwrap();
    let first = SendToSpace {
        space,
        id: MessageId::made_at(1),
        content: vec![Block::text("Plan Kyoto")],
        profile: Some(remote.profile),
        choice: Some(ModelChoice {
            model: "m".into(),
            effort: None,
        }),
        seen: None,
    };
    let thread = remote.app.ask(first).await.unwrap().thread;
    settled(remote.local_device.worker()).await;
    let chat = remote.net.gateway.index().state.chat_in(&None).unwrap();
    let ready = async || {
        let index = remote.net.gateway.index();
        index.threads.contains_key(&thread)
            && index
                .workers
                .get(&own_id)
                .is_some_and(|info| info.online && info.takes_chat(chat))
            && remote.local_device.state().chat_for(space) == Some(chat)
    };
    meh_testing::until(ready, |ready| *ready).await;

    let spaces_dir = remote.net.dir.join("gpu-01/spaces").join(space.to_string());
    fs::write(spaces_dir.join("files/itinerary.txt"), "Day 1: Arashiyama").unwrap();

    let tools = Tools::new();
    tools.connect(remote.local_device.clone());
    let own_name = remote.net.gateway.index().state.device_name(own_id);
    let started = soon(tools.run(
        thread,
        "thread_start",
        json!({
            "prompt": "Book trains",
            "title": "Train tickets",
            "on": own_name,
        }),
    ))
    .await
    .unwrap();
    let started: Value = serde_json::from_str(&started).unwrap();
    let child: ThreadId = started["id"].as_str().unwrap().parse().unwrap();
    let is_remote = async || {
        let index = remote.net.gateway.index();
        index
            .threads
            .get(&child)
            .is_some_and(|its| its.worker == own_id && !its.summary.now().is_running())
    };
    meh_testing::until(is_remote, |done| *done).await;

    let sent = soon(tools.run(
        thread,
        "thread_send",
        json!({
            "thread": child.to_string(),
            "message": "Use this itinerary",
            "files": ["files/itinerary.txt"],
        }),
    ))
    .await
    .unwrap();
    let sent: Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent["sent"], true, "{sent}");
    settled(own.worker()).await;
    let saw_file = async || told(&own, child).contains("itinerary.txt");
    meh_testing::until(saw_file, |saw| *saw).await;
}
