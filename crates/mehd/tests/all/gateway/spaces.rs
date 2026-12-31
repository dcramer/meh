use super::*;
use meh_link::api::{
    SpaceSummary,
    spaces::{
        CreateSpace, DeleteSpace, GetSpaceBrief, GetSpaceFiles, GetSpaceMemory, PutSpaceBrief,
        PutSpaceFile, PutSpaceMemory, SendToSpace, SpaceFiles,
    },
};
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
            reply_to: None,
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
        reply_to: None,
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
            artifact: None,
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
        reply_to: None,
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

#[tokio::test(flavor = "multi_thread")]
async fn a_space_lists_searches_looks_up_and_adopts_standalone_chats_and_spaces() {
    use meh_link::api::settings::Grouped;
    use meh_link::api::threads::{ArchiveThread, DetachThread};
    use std::collections::BTreeSet;

    let s = Spaces::new().await;
    let app = &s.remote.app;
    let launch_thread = s.says(s.message("Plan Launch")).await;

    let design = SpaceId::made_at(2);
    let design_made = app
        .ask(CreateSpace {
            id: design,
            name: "Design".into(),
            owner_device_id: s.remote.worker,
            group: None,
            linked_projects: Default::default(),
            icon: None,
            brief: Some("Design notes".into()),
        })
        .await
        .unwrap();
    app.ask(SendToSpace {
        space: design,
        id: MessageId::made_at(2),
        content: vec![Block::text("Design syx roadmap")],
        profile: Some(s.remote.profile),
        choice: Some(ModelChoice {
            model: "m".into(),
            effort: None,
        }),
        seen: None,
        reply_to: None,
    })
    .await
    .unwrap();
    let worker = s.remote.local_device.worker();
    settled(worker).await;
    let design_thread = design_made.thread_id;

    let work_profile = ProfileId::made_at(99);
    change(
        app,
        [
            Asks::Profile {
                id: work_profile,
                harness: Harness::Codex,
                account: Account::Subscription {
                    email: Some("work@acme.dev".into()),
                    plan: None,
                    organization: None,
                },
            },
            Asks::Set(Change::Group {
                of: Grouped::Profile(work_profile),
                group: Some("Work".into()),
            }),
        ],
    )
    .await;
    let work_space = SpaceId::made_at(3);
    let work_made = app
        .ask(CreateSpace {
            id: work_space,
            name: "Work Space".into(),
            owner_device_id: s.remote.worker,
            group: Some("Work".into()),
            linked_projects: Default::default(),
            icon: None,
            brief: None,
        })
        .await
        .unwrap();
    let index_now = s.remote.net.gateway.index();
    let work_chat = index_now.state.chat_of(work_profile).unwrap();
    let own_chat = *index_now
        .state
        .chats
        .iter()
        .find(|(_, its)| its.group.is_none())
        .unwrap()
        .0;

    let start_thread = async |target: ThreadTarget, profile: ProfileId, title: &str, text: &str| {
        let start = StartThread {
            on: Where::Computer {
                id: s.remote.worker,
            },
            target,
            profile,
            title: Some(title.into()),
            ..s.remote.new_thread(text)
        };
        let id = start.id;
        app.ask(start).await.unwrap();
        settled(worker).await;
        meh_testing::until(
            async || s.remote.net.gateway.index(),
            |index| index.threads.contains_key(&id),
        )
        .await;
        id
    };

    let songs = start_thread(
        own_chat.into(),
        s.remote.profile,
        "songs-of-syx",
        "Review syx save file",
    )
    .await;
    let old_chat = start_thread(
        own_chat.into(),
        s.remote.profile,
        "archived-syx",
        "Older syx notes",
    )
    .await;
    app.ask(ArchiveThread { thread: old_chat }).await.unwrap();
    meh_testing::until(
        async || s.remote.net.gateway.index(),
        |index| index.threads[&old_chat].summary.archived.is_some(),
    )
    .await;
    let api_thread = start_thread(
        s.remote.project.into(),
        s.remote.profile,
        "Fix syx",
        "Fix syx in api",
    )
    .await;
    let _work_thread = start_thread(
        work_chat.into(),
        work_profile,
        "Secret work chat",
        "Work syx secret",
    )
    .await;

    meh_testing::until(
        async || s.remote.local_device.state(),
        |state| {
            state.spaces.contains_key(&design)
                && state.spaces.contains_key(&work_space)
                && state.chats.contains_key(&work_chat)
        },
    )
    .await;

    let tools = Tools::new();
    tools.connect(s.remote.local_device.clone());
    let run = |from: ThreadId, name: &'static str, arguments: Value| {
        let tools = tools.clone();
        Box::pin(async move { soon(tools.run(from, name, arguments)).await })
    };

    let chats: Value = serde_json::from_str(
        &run(launch_thread, "thread_list", json!({"scope": "chats"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(chats["scope"], "chats", "{chats}");
    let chat_rows = chats["threads"].as_array().unwrap();
    assert_eq!(chat_rows.len(), 1, "{chats}");
    assert_eq!(chat_rows[0]["title"], "songs-of-syx", "{chats}");
    assert_eq!(chat_rows[0]["chat"], true, "{chats}");
    assert_eq!(chat_rows[0]["thread"], songs.to_string(), "{chats}");

    let spaces: Value = serde_json::from_str(
        &run(launch_thread, "thread_list", json!({"scope": "spaces"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(spaces["scope"], "spaces", "{spaces}");
    let space_rows = spaces["threads"].as_array().unwrap();
    assert_eq!(space_rows.len(), 1, "{spaces}");
    assert_eq!(space_rows[0]["space"], "Design", "{spaces}");
    assert_eq!(
        space_rows[0]["thread"],
        design_thread.to_string(),
        "{spaces}"
    );
    assert!(!spaces.to_string().contains("Work Space"), "{spaces}");

    let all: Value = serde_json::from_str(
        &run(launch_thread, "thread_list", json!({"scope": "all"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(all["total"], 3, "{all}");
    assert!(!all.to_string().contains("Secret work chat"), "{all}");
    assert!(!all.to_string().contains("Work Space"), "{all}");

    let by_device: Value = serde_json::from_str(
        &run(launch_thread, "thread_list", json!({"device": "gpu-01"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(by_device["device"], "gpu-01", "{by_device}");
    assert_eq!(by_device["scope"], "all", "{by_device}");
    assert_eq!(by_device["total"], 3, "{by_device}");

    let phone_refused = run(launch_thread, "thread_list", json!({"device": "laptop"}))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        phone_refused.contains("no device is called laptop"),
        "{phone_refused}"
    );

    let compat_list: Value = serde_json::from_str(
        &run(
            launch_thread,
            "thread_list",
            json!({"project": "api", "scope": "children"}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(compat_list["project"], "api", "{compat_list}");
    assert_eq!(compat_list["total"], 1, "{compat_list}");

    let chats_with_scope: Value = serde_json::from_str(
        &run(
            launch_thread,
            "thread_list",
            json!({"project": "chats", "scope": "chats"}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(chats_with_scope["total"], 1, "{chats_with_scope}");

    let read_chat: Value = serde_json::from_str(
        &run(
            launch_thread,
            "thread_read",
            json!({"thread": "songs-of-syx"}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(read_chat["title"], "songs-of-syx", "{read_chat}");
    assert_eq!(read_chat["chat"], true, "{read_chat}");

    let read_space: Value = serde_json::from_str(
        &run(launch_thread, "thread_read", json!({"thread": "Design"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(read_space["space"], "Design", "{read_space}");

    let adopted: Value = serde_json::from_str(
        &run(
            launch_thread,
            "thread_adopt",
            json!({"thread": "songs-of-syx"}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(adopted["adopted"], true, "{adopted}");
    assert_eq!(adopted["title"], "songs-of-syx", "{adopted}");
    meh_testing::until(
        async || s.remote.net.gateway.index(),
        |index| index.threads[&songs].summary.parent == Some(launch_thread),
    )
    .await;

    let children: Value =
        serde_json::from_str(&run(launch_thread, "thread_list", json!({})).await.unwrap()).unwrap();
    let child_rows = children["threads"].as_array().unwrap();
    assert_eq!(child_rows.len(), 1, "{children}");
    assert_eq!(child_rows[0]["title"], "songs-of-syx", "{children}");
    assert_eq!(child_rows[0]["chat"], true, "{children}");

    let refuse_space_adopt = run(launch_thread, "thread_adopt", json!({"thread": "Design"}))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refuse_space_adopt.contains("a space can't be adopted"),
        "{refuse_space_adopt}"
    );

    let sent: Value = serde_json::from_str(
        &run(
            launch_thread,
            "thread_send",
            json!({"thread": "songs-of-syx", "message": "Check save version"}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(sent["sent"], true, "{sent}");
    assert_eq!(sent["auto_wake"], true, "{sent}");
    settled(worker).await;
    meh_testing::until(async || s.told(), |told| told.contains("SubthreadFinished")).await;

    app.ask(DetachThread {
        thread: songs,
        was: Some(launch_thread),
    })
    .await
    .unwrap();
    meh_testing::until(
        async || s.remote.net.gateway.index(),
        |index| index.threads[&songs].summary.parent.is_none(),
    )
    .await;

    let search_all: Value = serde_json::from_str(
        &run(launch_thread, "thread_search", json!({"words": "syx"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(search_all["scope"], "all", "{search_all}");
    let all_titles: BTreeSet<&str> = search_all["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["title"].as_str().unwrap())
        .collect();
    assert!(all_titles.contains("songs-of-syx"), "{search_all}");
    assert!(all_titles.contains("archived-syx"), "{search_all}");
    assert!(all_titles.contains("Fix syx"), "{search_all}");
    assert!(all_titles.contains("Design"), "{search_all}");
    assert!(!all_titles.contains("Secret work chat"), "{search_all}");

    let search_chats: Value = serde_json::from_str(
        &run(
            launch_thread,
            "thread_search",
            json!({"words": "syx", "scope": "chats"}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(search_chats["scope"], "chats", "{search_chats}");
    let chat_titles: BTreeSet<&str> = search_chats["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        chat_titles,
        BTreeSet::from(["songs-of-syx", "archived-syx"]),
        "{search_chats}"
    );

    let search_spaces: Value = serde_json::from_str(
        &run(
            launch_thread,
            "thread_search",
            json!({"words": "syx", "scope": "spaces"}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(search_spaces["scope"], "spaces", "{search_spaces}");
    let space_matches = search_spaces["matches"].as_array().unwrap();
    assert_eq!(space_matches.len(), 1, "{search_spaces}");
    assert_eq!(space_matches[0]["space"], "Design", "{search_spaces}");

    let from_project_list: Value = serde_json::from_str(
        &run(api_thread, "thread_list", json!({"scope": "chats"}))
            .await
            .unwrap(),
    )
    .unwrap();
    let chat_id = from_project_list["threads"][0]["thread"].as_str().unwrap();
    assert_eq!(chat_id, songs.to_string());
    let read_from_project: Value = serde_json::from_str(
        &run(api_thread, "thread_read", json!({"thread": chat_id}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(read_from_project["chat"], true, "{read_from_project}");
    let by_chat_project: Value = serde_json::from_str(
        &run(
            api_thread,
            "thread_read",
            json!({"thread": "songs-of-syx", "project": "chats"}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        by_chat_project["title"], "songs-of-syx",
        "{by_chat_project}"
    );
    let _ = work_made;
}

#[tokio::test(flavor = "multi_thread")]
async fn meh_spaces_mcp_server_is_only_registered_on_space_threads_and_updates_end_to_end() {
    use meh_link::servers::SPACES;
    use mehd::runner::{CallContext, HostCall as _};

    let s = Spaces::new().await;
    let app = &s.remote.app;
    let local_device = &s.remote.local_device;
    let worker = local_device.worker();

    let space_thread = s.says(s.message("Plan Launch")).await;

    let own_chat = *s
        .remote
        .net
        .gateway
        .index()
        .state
        .chats
        .iter()
        .find(|(_, its)| its.group.is_none())
        .unwrap()
        .0;

    let start_thread = async |target: ThreadTarget, title: &str| {
        let start = StartThread {
            on: Where::Computer {
                id: s.remote.worker,
            },
            target,
            profile: s.remote.profile,
            title: Some(title.into()),
            ..s.remote.new_thread("Hello")
        };
        let id = start.id;
        app.ask(start).await.unwrap();
        settled(worker).await;
        id
    };

    let project_thread = start_thread(s.remote.project.into(), "Project work").await;
    let chat_thread = start_thread(own_chat.into(), "Chat work").await;

    assert!(
        local_device
            .mcp_servers(space_thread)
            .contains(&SPACES.to_owned())
    );
    assert!(
        !local_device
            .mcp_servers(project_thread)
            .contains(&SPACES.to_owned())
    );
    assert!(
        !local_device
            .mcp_servers(chat_thread)
            .contains(&SPACES.to_owned())
    );

    let tools = Tools::new();
    tools.connect(local_device.clone());
    assert!(tools.servers(space_thread).contains(&SPACES.to_owned()));
    assert!(!tools.servers(project_thread).contains(&SPACES.to_owned()));
    assert!(!tools.servers(chat_thread).contains(&SPACES.to_owned()));

    for non_space in [project_thread, chat_thread] {
        let err = soon(tools.ask_server(
            non_space,
            CallContext::default(),
            SPACES.to_owned(),
            "tools/list".to_owned(),
            json!({}),
        ))
        .await
        .unwrap_err();
        assert!(err.message.contains("only available in a Space"), "{err:?}");
    }

    let hello = soon(tools.ask_server(
        space_thread,
        CallContext::default(),
        SPACES.to_owned(),
        "initialize".to_owned(),
        json!({"protocolVersion": "2025-11-25"}),
    ))
    .await
    .unwrap();
    assert_eq!(hello["serverInfo"]["name"], SPACES);
    assert_eq!(
        hello["instructions"],
        meh_spaces::instructions(Some("Launch"))
    );

    let listed = soon(tools.ask_server(
        space_thread,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/list".to_owned(),
        json!({}),
    ))
    .await
    .unwrap();
    let tool_names: Vec<_> = listed["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        tool_names,
        ["space_context", "space_file_read", "space_update"]
    );
    assert!(listed["tools"][0].get("_meta").is_none());
    assert!(listed["tools"][1].get("_meta").is_none());
    assert!(listed["tools"][2].get("_meta").is_none());

    let claude_profile = ProfileId::made_at(77);
    app.ask(AddProfile {
        id: claude_profile,
        group: None,
        from: ProfileSource::Key {
            device: s.remote.worker,
            harness: Harness::ClaudeCode,
            key: Hidden("sk-good-4f2a".into()),
        },
    })
    .await
    .unwrap();
    meh_testing::until(
        async || {
            let has_state = local_device.state().profiles.contains_key(&claude_profile);
            let index = s.remote.net.gateway.index();
            let signed_in = index
                .workers
                .get(&s.remote.worker)
                .is_some_and(|info| info.agents.profiles.contains(&claude_profile));
            has_state && signed_in
        },
        |ready| *ready,
    )
    .await;
    let claude_space = SpaceId::made_at(9);
    let claude_made = app
        .ask(CreateSpace {
            id: claude_space,
            name: "Claude Space".into(),
            owner_device_id: s.remote.worker,
            group: None,
            linked_projects: Default::default(),
            icon: None,
            brief: None,
        })
        .await
        .unwrap();
    app.ask(SendToSpace {
        space: claude_space,
        id: MessageId::made_at(77),
        content: vec![Block::text("Hi")],
        profile: Some(claude_profile),
        choice: Some(ModelChoice {
            model: "m".into(),
            effort: None,
        }),
        seen: None,
        reply_to: None,
    })
    .await
    .unwrap();
    settled(worker).await;
    let claude_listed = soon(tools.ask_server(
        claude_made.thread_id,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/list".to_owned(),
        json!({}),
    ))
    .await
    .unwrap();
    assert_eq!(
        claude_listed["tools"][0]["_meta"],
        json!({"anthropic/alwaysLoad": true})
    );
    assert!(claude_listed["tools"][1].get("_meta").is_none());
    assert_eq!(
        claude_listed["tools"][2]["_meta"],
        json!({"anthropic/alwaysLoad": true})
    );

    let call_id = "call-space-update-1".to_owned();
    let result = soon(tools.ask_server(
        space_thread,
        CallContext {
            call_id: Some(call_id.clone()),
            ..CallContext::default()
        },
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({
            "name": "space_update",
            "arguments": {
                "name": "Q3 Launch",
                "brief": "Ship the v2 API on Friday.",
                "unlink_projects": ["api"],
                "icon": {"tint": 4, "glyph": "rocket"},
            },
        }),
    ))
    .await
    .unwrap();
    assert_eq!(result["isError"], false, "{result}");
    let body: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["updated"], true);
    assert_eq!(body["name"], "Q3 Launch");
    assert_eq!(body["linked_projects"], json!([]));
    assert_eq!(body["brief_updated"], true);
    assert_eq!(body["agents_md_updated"], true);
    assert_eq!(body["icon"], json!({"tint": 4, "glyph": "rocket"}));

    let agents = fs::read_to_string(s.at("AGENTS.md")).unwrap();
    assert!(agents.contains("# Q3 Launch"), "{agents}");
    assert!(agents.contains("Ship the v2 API on Friday."), "{agents}");
    assert!(!agents.contains("## Linked projects"), "{agents}");

    assert_eq!(worker.summary(space_thread).unwrap().title, "Q3 Launch");
    let gateway_space = &s.remote.net.gateway.index().spaces[&s.space];
    assert_eq!(gateway_space.name, "Q3 Launch");
    assert!(gateway_space.linked_projects.is_empty());
    assert_eq!(
        gateway_space.icon.as_ref().and_then(|i| i.glyph.as_deref()),
        Some("rocket")
    );
    let rev_after = gateway_space.inputs_rev;
    assert!(rev_after > 1);

    let replayed = soon(tools.ask_server(
        space_thread,
        CallContext {
            call_id: Some(call_id),
            replayed: true,
            ..CallContext::default()
        },
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({
            "name": "space_update",
            "arguments": {"name": "Should Not Run"},
        }),
    ))
    .await
    .unwrap();
    assert_eq!(replayed, result);
    assert_eq!(
        s.remote.net.gateway.index().spaces[&s.space].name,
        "Q3 Launch"
    );
    assert_eq!(
        s.remote.net.gateway.index().spaces[&s.space].inputs_rev,
        rev_after
    );

    fs::write(
        s.at("files/custom-icon.svg"),
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><circle cx="32" cy="32" r="28" fill="#e05a2b"/></svg>"##,
    )
    .unwrap();
    let uploaded = soon(tools.ask_server(
        space_thread,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({
            "name": "space_update",
            "arguments": {
                "icon": {"image": "files/custom-icon.svg"},
            },
        }),
    ))
    .await
    .unwrap();
    assert_eq!(uploaded["isError"], false, "{uploaded}");
    let uploaded_body: Value =
        serde_json::from_str(uploaded["content"][0]["text"].as_str().unwrap()).unwrap();
    let sum = uploaded_body["icon"]["image"]["sum"]
        .as_str()
        .expect("uploaded icon hash");
    assert!(!sum.is_empty());
    let gateway_index = s.remote.net.gateway.index();
    let gateway_icon = gateway_index.spaces[&s.space]
        .icon
        .as_ref()
        .and_then(|icon| icon.base.image.as_ref());
    assert_eq!(gateway_icon.map(|icon| icon.sum.as_str()), Some(sum));

    let same_brief = soon(tools.ask_server(
        space_thread,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({
            "name": "space_update",
            "arguments": {"brief": "Ship the v2 API on Friday."},
        }),
    ))
    .await
    .unwrap();
    assert_eq!(same_brief["isError"], false, "{same_brief}");
    let same_brief_body: Value =
        serde_json::from_str(same_brief["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        same_brief_body.get("brief_updated"),
        None,
        "{same_brief_body}"
    );
    assert_eq!(same_brief_body["agents_md_updated"], false);
    assert_eq!(
        worker.local(space_thread).unwrap().told_of_space.inputs_rev,
        rev_after
    );

    let current_brief = app.ask(GetSpaceBrief { space: s.space }).await.unwrap();
    app.ask(PutSpaceBrief {
        space: s.space,
        text: "Updated externally by person.".into(),
        expected_hash: current_brief.content_hash,
    })
    .await
    .unwrap();
    let rev_external = s.remote.net.gateway.index().spaces[&s.space].inputs_rev;
    assert_eq!(rev_external, rev_after + 1);

    let icon_only = soon(tools.ask_server(
        space_thread,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({
            "name": "space_update",
            "arguments": {"icon": {"tint": 1, "glyph": "sparkles"}},
        }),
    ))
    .await
    .unwrap();
    assert_eq!(icon_only["isError"], false, "{icon_only}");
    let icon_only_body: Value =
        serde_json::from_str(icon_only["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(icon_only_body["agents_md_updated"], false);
    assert_eq!(
        worker.local(space_thread).unwrap().told_of_space.inputs_rev,
        rev_after
    );

    let auto_thread = ThreadId::made_at(201);
    let auto_dir = s.remote.net.dir.join("auto-run");
    fs::create_dir_all(&auto_dir).unwrap();
    worker
        .create(mehd::worker::NewThread {
            id: auto_thread,
            title: Some("Nightly check".into()),
            target: s.remote.project.into(),
            profile: s.remote.profile,
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            repo: auto_dir,
            is_chat: false,
            opens: Some(mehd::habitat::HabitatLocation::Folder),
            root: PathBuf::new(),
            from: String::new(),
            sandbox: None,
            parent: None,
            sender: None,
            artifact: None,
            message: Some(MessageId::made_at(201)),
            content: vec![Block::text("Check status")],
            device: None,
            setup: Default::default(),
            notes: Default::default(),
            not_fetched: None,
            automation: Some(meh_link::api::automations::AutomationRunContext {
                automation: meh_proto::id::AutomationId::made_at(1),
                run: meh_proto::id::AutomationRunId::made_at(1),
                owner: s.space.into(),
                unattended: true,
            }),
        })
        .await
        .unwrap();
    let sandbox_thread = ThreadId::made_at(202);
    let sandbox_dir = s.remote.net.dir.join("sandbox-child");
    fs::create_dir_all(&sandbox_dir).unwrap();
    let sandbox_instance = mehd::habitat::SandboxInstance {
        layout: mehd::habitat::sandbox::layout::SandboxLayout::for_thread(
            &sandbox_dir,
            sandbox_thread,
        ),
        store: sandbox_dir.clone(),
        repository: String::new(),
    };
    worker
        .create(mehd::worker::NewThread {
            id: sandbox_thread,
            title: Some("Sandboxed subthread".into()),
            target: s.remote.project.into(),
            profile: s.remote.profile,
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            repo: sandbox_dir,
            is_chat: false,
            opens: Some(mehd::habitat::HabitatLocation::Sandbox(sandbox_instance)),
            root: PathBuf::new(),
            from: String::new(),
            sandbox: None,
            parent: Some(space_thread),
            sender: None,
            artifact: None,
            message: Some(MessageId::made_at(202)),
            content: vec![Block::text("Inspect")],
            device: None,
            setup: Default::default(),
            notes: Default::default(),
            not_fetched: None,
            automation: None,
        })
        .await
        .unwrap();
    settled(worker).await;
    meh_testing::until(
        async || {
            s.remote
                .net
                .gateway
                .index()
                .threads
                .contains_key(&sandbox_thread)
        },
        |ready| *ready,
    )
    .await;

    for (restricted, expected_err) in [(auto_thread, "unattended"), (sandbox_thread, "sandboxed")] {
        let refused = soon(tools.ask_server(
            restricted,
            CallContext::default(),
            SPACES.to_owned(),
            "tools/call".to_owned(),
            json!({
                "name": "space_update",
                "arguments": {"brief": "Should be blocked"},
            }),
        ))
        .await
        .unwrap();
        assert_eq!(refused["isError"], true, "{refused}");
        let err_text = refused["content"][0]["text"].as_str().unwrap();
        assert!(
            err_text.contains(expected_err),
            "expected {expected_err:?} in {err_text:?}"
        );
    }

    let sandbox_ctx = soon(tools.ask_server(
        sandbox_thread,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({"name": "space_context", "arguments": {}}),
    ))
    .await
    .unwrap();
    assert_eq!(sandbox_ctx["isError"], false, "{sandbox_ctx}");
}

#[tokio::test(flavor = "multi_thread")]
async fn meh_spaces_is_uniform_across_space_subthreads_and_remote_workers() {
    use meh_link::servers::SPACES;
    use mehd::runner::{CallContext, HostCall as _};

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
    tokio::spawn(own.clone().follow());
    tokio::spawn(own.clone().bring_facts_to_threads());
    tokio::spawn(own.clone().deliver_subthread_notifications());

    let space = SpaceId::made_at(42);
    let made = remote
        .app
        .ask(CreateSpace {
            id: space,
            name: "Launch".into(),
            owner_device_id: remote.worker,
            group: None,
            linked_projects: [remote.project].into(),
            icon: None,
            brief: Some("Ship v2 API on Friday.".into()),
        })
        .await
        .unwrap();
    let space_thread = made.thread_id;

    let first = SendToSpace {
        space,
        id: MessageId::made_at(1),
        content: vec![Block::text("Coordinate launch")],
        profile: Some(remote.profile),
        choice: Some(ModelChoice {
            model: "m".into(),
            effort: None,
        }),
        seen: None,
        reply_to: None,
    };
    remote.app.ask(first).await.unwrap();
    settled(remote.local_device.worker()).await;

    let own_chat = remote.net.gateway.index().state.chat_in(&None).unwrap();
    let own_name = remote.net.gateway.index().state.device_name(own_id);
    let remote_name = remote.net.gateway.index().state.device_name(remote.worker);
    meh_testing::until(
        async || {
            let index = remote.net.gateway.index();
            index.threads.contains_key(&space_thread)
                && index
                    .workers
                    .get(&own_id)
                    .is_some_and(|info| info.online && info.takes_chat(own_chat))
                && own.state().spaces.get(&space).and_then(|s| s.thread_id) == Some(space_thread)
                && remote.local_device.state().chat_for(space) == Some(own_chat)
        },
        |ready| *ready,
    )
    .await;

    let mem = remote.app.ask(GetSpaceMemory { space }).await.unwrap();
    remote
        .app
        .ask(PutSpaceMemory {
            space,
            text: "Standing decision: ship on Fridays.\nKeep rollouts staged.".into(),
            expected_hash: mem.content_hash,
        })
        .await
        .unwrap();
    remote
        .app
        .ask(PutSpaceFile {
            space,
            path: "notes.md".into(),
            bytes: Bytes(b"Release checklist\n- green tests".to_vec()),
        })
        .await
        .unwrap();
    remote
        .app
        .ask(PutSpaceFile {
            space,
            path: "specs/v2.md".into(),
            bytes: Bytes("αβγδε".as_bytes().to_vec()),
        })
        .await
        .unwrap();
    remote
        .app
        .ask(PutSpaceFile {
            space,
            path: "logo.png".into(),
            bytes: Bytes(vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00]),
        })
        .await
        .unwrap();

    let remote_tools = Tools::new();
    remote_tools.connect(remote.local_device.clone());
    let own_tools = Tools::new();
    own_tools.connect(own.clone());

    let child_same_res = soon(remote_tools.run(
        space_thread,
        "thread_start",
        json!({
            "prompt": "Audit API",
            "title": "API audit",
            "on": remote_name,
        }),
    ))
    .await
    .unwrap();
    let child_same: ThreadId = serde_json::from_str::<Value>(&child_same_res).unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let child_remote_res = soon(remote_tools.run(
        space_thread,
        "thread_start",
        json!({
            "prompt": "Draft release notes",
            "title": "Release notes",
            "on": own_name,
        }),
    ))
    .await
    .unwrap();
    let child_remote: ThreadId = serde_json::from_str::<Value>(&child_remote_res).unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    meh_testing::until(
        async || {
            let index = remote.net.gateway.index();
            index.threads.contains_key(&child_same)
                && index
                    .threads
                    .get(&child_remote)
                    .is_some_and(|its| its.worker == own_id)
        },
        |ready| *ready,
    )
    .await;

    let grandchild_res = soon(remote_tools.run(
        child_same,
        "thread_start",
        json!({
            "prompt": "Check edge cases",
            "title": "Edge cases",
            "on": own_name,
        }),
    ))
    .await
    .unwrap();
    let grandchild: ThreadId = serde_json::from_str::<Value>(&grandchild_res).unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let unrelated_chat_start = StartThread {
        on: Where::Computer { id: own_id },
        target: own_chat.into(),
        profile: remote.profile,
        title: Some("Random chat".into()),
        ..remote.new_thread("Just chatting")
    };
    let unrelated_chat = unrelated_chat_start.id;
    remote.app.ask(unrelated_chat_start).await.unwrap();

    let unrelated_project_start = StartThread {
        on: Where::Computer { id: remote.worker },
        target: remote.project.into(),
        profile: remote.profile,
        title: Some("Random project".into()),
        ..remote.new_thread("Fix typo")
    };
    let unrelated_project = unrelated_project_start.id;
    remote.app.ask(unrelated_project_start).await.unwrap();

    meh_testing::until(
        async || {
            let index = remote.net.gateway.index();
            index.threads.contains_key(&grandchild)
                && index.threads.contains_key(&unrelated_chat)
                && index.threads.contains_key(&unrelated_project)
        },
        |ready| *ready,
    )
    .await;

    let unrelated_chat_child_res = soon(own_tools.run(
        unrelated_chat,
        "thread_start",
        json!({"prompt": "Subtask", "title": "Chat subtask", "on": own_name}),
    ))
    .await
    .unwrap();
    let unrelated_chat_child: ThreadId = serde_json::from_str::<Value>(&unrelated_chat_child_res)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let unrelated_project_child_res = soon(remote_tools.run(
        unrelated_project,
        "thread_start",
        json!({"prompt": "Subtask", "title": "Project subtask", "on": remote_name}),
    ))
    .await
    .unwrap();
    let unrelated_project_child: ThreadId =
        serde_json::from_str::<Value>(&unrelated_project_child_res).unwrap()["id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();

    settled(remote.local_device.worker()).await;
    settled(own.worker()).await;
    meh_testing::until(
        async || {
            let index = remote.net.gateway.index();
            index.threads.contains_key(&unrelated_chat_child)
                && index.threads.contains_key(&unrelated_project_child)
        },
        |ready| *ready,
    )
    .await;

    assert!(
        remote
            .local_device
            .mcp_servers(space_thread)
            .contains(&SPACES.to_owned())
    );
    assert!(
        remote
            .local_device
            .mcp_servers(child_same)
            .contains(&SPACES.to_owned())
    );
    assert!(own.mcp_servers(child_remote).contains(&SPACES.to_owned()));
    assert!(own.mcp_servers(grandchild).contains(&SPACES.to_owned()));

    assert!(
        !remote
            .local_device
            .mcp_servers(unrelated_project)
            .contains(&SPACES.to_owned())
    );
    assert!(
        !remote
            .local_device
            .mcp_servers(unrelated_project_child)
            .contains(&SPACES.to_owned())
    );
    assert!(!own.mcp_servers(unrelated_chat).contains(&SPACES.to_owned()));
    assert!(
        !own.mcp_servers(unrelated_chat_child)
            .contains(&SPACES.to_owned())
    );

    for (tools_host, non_space) in [
        (&remote_tools, unrelated_project),
        (&remote_tools, unrelated_project_child),
        (&own_tools, unrelated_chat),
        (&own_tools, unrelated_chat_child),
    ] {
        let err = soon(tools_host.ask_server(
            non_space,
            CallContext::default(),
            SPACES.to_owned(),
            "tools/list".to_owned(),
            json!({}),
        ))
        .await
        .unwrap_err();
        assert!(err.message.contains("only available in a Space"), "{err:?}");
    }

    let root_tools = soon(remote_tools.ask_server(
        space_thread,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/list".to_owned(),
        json!({}),
    ))
    .await
    .unwrap();
    for thread in [child_remote, grandchild] {
        let hello = soon(own_tools.ask_server(
            thread,
            CallContext::default(),
            SPACES.to_owned(),
            "initialize".to_owned(),
            json!({"protocolVersion": "2025-11-25"}),
        ))
        .await
        .unwrap();
        assert_eq!(
            hello["instructions"],
            meh_spaces::instructions(Some("Launch"))
        );
        let listed = soon(own_tools.ask_server(
            thread,
            CallContext::default(),
            SPACES.to_owned(),
            "tools/list".to_owned(),
            json!({}),
        ))
        .await
        .unwrap();
        assert_eq!(listed, root_tools, "toolset must be identical across roles");
    }

    let ctx_reply = soon(own_tools.ask_server(
        grandchild,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({"name": "space_context", "arguments": {}}),
    ))
    .await
    .unwrap();
    assert_eq!(ctx_reply["isError"], false, "{ctx_reply}");
    let ctx: Value =
        serde_json::from_str(ctx_reply["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ctx["name"], "Launch");
    assert_eq!(ctx["brief"], "Ship v2 API on Friday.");
    assert_eq!(
        ctx["memory"],
        "Standing decision: ship on Fridays.\nKeep rollouts staged."
    );
    assert_eq!(ctx["memory_live"], true);
    assert_eq!(ctx["memory_truncated"], false);
    assert_eq!(ctx["linked_projects"][0]["name"], "api");
    let file_names: Vec<_> = ctx["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["name"].as_str().unwrap(),
                f["is_folder"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        file_names,
        [("specs", true), ("logo.png", false), ("notes.md", false)]
    );

    let paged_mem_reply = soon(own_tools.ask_server(
        grandchild,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({"name": "space_context", "arguments": {"memory_offset": 0, "memory_limit": 17}}),
    ))
    .await
    .unwrap();
    assert_eq!(paged_mem_reply["isError"], false, "{paged_mem_reply}");
    let paged_mem: Value =
        serde_json::from_str(paged_mem_reply["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(paged_mem["memory"], "Standing decision");
    assert_eq!(paged_mem["memory_truncated"], true);
    assert_eq!(paged_mem["next_offset"], 17);

    let note_reply = soon(own_tools.ask_server(
        child_remote,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({"name": "space_file_read", "arguments": {"path": "notes.md"}}),
    ))
    .await
    .unwrap();
    assert_eq!(note_reply["isError"], false, "{note_reply}");
    let note_body: Value =
        serde_json::from_str(note_reply["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(note_body["content"], "Release checklist\n- green tests");
    assert_eq!(note_body["truncated"], false);

    let paged = soon(own_tools.ask_server(
        grandchild,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({"name": "space_file_read", "arguments": {"path": "specs/v2.md", "offset": 0, "limit": 5}}),
    ))
    .await
    .unwrap();
    assert_eq!(paged["isError"], false, "{paged}");
    let paged_body: Value =
        serde_json::from_str(paged["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(paged_body["content"], "αβ");
    assert_eq!(paged_body["truncated"], true);
    assert_eq!(paged_body["next_offset"], 4);

    for (bad_path, expected) in [
        ("../MEMORY.md", "isn't one in the space's files"),
        ("specs", "folder, not a file"),
        ("missing.md", "no file at that path"),
        ("logo.png", "binary file"),
    ] {
        let bad = soon(own_tools.ask_server(
            child_remote,
            CallContext::default(),
            SPACES.to_owned(),
            "tools/call".to_owned(),
            json!({"name": "space_file_read", "arguments": {"path": bad_path}}),
        ))
        .await
        .unwrap();
        assert_eq!(bad["isError"], true, "expected error for {bad_path}: {bad}");
        let text = bad["content"][0]["text"].as_str().unwrap();
        assert!(text.contains(expected), "expected {expected:?} in {text:?}");
    }

    let updated = soon(own_tools.ask_server(
        child_remote,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({"name": "space_update", "arguments": {"brief": "Ship v2 API on Monday."}}),
    ))
    .await
    .unwrap();
    assert_eq!(updated["isError"], false, "{updated}");
    let updated_body: Value =
        serde_json::from_str(updated["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(updated_body["updated"], true);
    assert_eq!(updated_body["agents_md_updated"], false);
    assert!(
        updated_body["note"]
            .as_str()
            .unwrap()
            .contains("owner device")
    );
    let brief = remote.app.ask(GetSpaceBrief { space }).await.unwrap();
    assert_eq!(brief.text, "Ship v2 API on Monday.");

    soon(remote_tools.run(
        space_thread,
        "thread_adopt",
        json!({"thread": unrelated_chat.to_string()}),
    ))
    .await
    .unwrap();
    meh_testing::until(
        async || own.mcp_servers(unrelated_chat).contains(&SPACES.to_owned()),
        |has| *has,
    )
    .await;
    let adopted_ctx = soon(own_tools.ask_server(
        unrelated_chat,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({"name": "space_context", "arguments": {}}),
    ))
    .await
    .unwrap();
    assert_eq!(adopted_ctx["isError"], false, "{adopted_ctx}");

    remote
        .app
        .ask(meh_link::api::threads::DetachThread {
            thread: unrelated_chat,
            was: Some(space_thread),
        })
        .await
        .unwrap();
    meh_testing::until(
        async || !own.mcp_servers(unrelated_chat).contains(&SPACES.to_owned()),
        |gone| *gone,
    )
    .await;
    let detached_err = soon(own_tools.ask_server(
        unrelated_chat,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/list".to_owned(),
        json!({}),
    ))
    .await
    .unwrap_err();
    assert!(
        detached_err.message.contains("only available in a Space"),
        "{detached_err:?}"
    );

    let gateway_db = remote.net.gateway.folder().join("gateway.db");
    meh_testing::until(
        async || {
            let db = rusqlite::Connection::open_with_flags(
                &gateway_db,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .ok()?;
            db.query_row(
                "SELECT text FROM space_memory_snapshots WHERE space_id = ?1 ORDER BY seq DESC LIMIT 1",
                [space.to_string()],
                |row| row.get::<_, String>(0),
            )
            .ok()
        },
        |latest| {
            latest.as_deref()
                == Some("Standing decision: ship on Fridays.\nKeep rollouts staged.")
        },
    )
    .await;

    remote.link.abort();
    remote.is_offline().await;

    let offline_reply = soon(own_tools.ask_server(
        child_remote,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({"name": "space_context", "arguments": {}}),
    ))
    .await
    .unwrap();
    assert_eq!(offline_reply["isError"], false, "{offline_reply}");
    let offline_ctx: Value =
        serde_json::from_str(offline_reply["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(offline_ctx["name"], "Launch");
    assert_eq!(offline_ctx["brief"], "Ship v2 API on Monday.");
    assert_eq!(
        offline_ctx["memory"],
        "Standing decision: ship on Fridays.\nKeep rollouts staged."
    );
    assert_eq!(offline_ctx["memory_live"], false);
    assert!(offline_ctx["memory_as_of_ms"].is_u64());
    assert!(
        offline_ctx["memory_note"]
            .as_str()
            .unwrap()
            .contains("cached MEMORY.md snapshot")
    );
    assert_eq!(offline_ctx["files"], json!([]));
    assert_eq!(offline_ctx["files_unavailable"], true);

    let offline_file = soon(own_tools.ask_server(
        child_remote,
        CallContext::default(),
        SPACES.to_owned(),
        "tools/call".to_owned(),
        json!({"name": "space_file_read", "arguments": {"path": "notes.md"}}),
    ))
    .await
    .unwrap();
    assert_eq!(offline_file["isError"], true, "{offline_file}");
}
