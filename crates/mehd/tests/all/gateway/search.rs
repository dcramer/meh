use super::*;
use meh_link::{api::threads::SearchThreads, search::Searched};

struct Two {
    remote: Remote,
    own: LocalDevice,
    news: Stream<News>,
    index: Index,
}

async fn two() -> Two {
    let remote = remote().await;
    remote.ready().await;
    let own = remote.net.own_local_device();
    let path = remote.net.dir.join("repo");
    let (news, index) = remote.has_a_checkout(own.own(), &path).await;
    Two {
        remote,
        own,
        news,
        index,
    }
}

impl Two {
    async fn start(&mut self, on: DeviceId, text: &str) -> ThreadId {
        self.start_in(self.remote.project, on, text).await
    }

    async fn start_in(
        &mut self,
        project: impl Into<ThreadTarget>,
        on: DeviceId,
        text: &str,
    ) -> ThreadId {
        let start = StartThread {
            on: Where::Computer { id: on },
            target: project.into(),
            title: Some(format!("On {text}")),
            ..self.remote.new_thread(text)
        };
        let id = start.id;
        let app = &self.remote.app;
        app.ask(start).await.unwrap();
        let its = [&self.own, &self.remote.local_device].map(LocalDevice::worker);
        let its = its.into_iter().find(|its| its.summary(id).is_ok());
        settled(its.unwrap()).await;
        let is_listed = |index: &Index| index.threads.contains_key(&id);
        until(&mut self.news, &mut self.index, is_listed).await;
        id
    }

    async fn search(&self, words: &str) -> Searched {
        let search = SearchThreads {
            chat: None,
            knows_chats: true,
            words: words.into(),
            project: None,
            space: None,
            kind: None,
            file: None,
            knows_spaces: true,
        };
        let mut answers = self.remote.app.follow(search).await.unwrap();
        let mut searched = Searched::default();
        soon(async {
            while !searched.is_done {
                searched.take(answers.next().await.unwrap());
            }
        })
        .await;
        searched
    }
}

fn threads(searched: &Searched) -> Vec<ThreadId> {
    searched.hits.iter().map(|hit| hit.thread).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_device_is_searched_and_one_thats_off_is_named() {
    let mut two = two().await;
    let there = two.start(two.remote.worker, "sqlx there").await;
    let here = two.start(two.own.own(), "sqlx here").await;

    let searched = two.search("sqlx").await;
    assert_eq!(threads(&searched), [here, there], "newest first");
    assert_eq!(searched.no_answer, []);
    assert_eq!(threads(&two.search("sqlx the").await), [there]);
    assert_eq!(two.search("cookie").await.hits, []);

    load::leaves(&two.remote, &mut two.news, &mut two.index).await;
    let searched = two.search("sqlx").await;
    assert_eq!(threads(&searched), [here]);
    assert_eq!(searched.no_answer, [two.remote.worker]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_finds_what_was_tried_and_reads_around_it() {
    let mut two = two().await;
    let there = two.start(two.remote.worker, "sqlx there").await;
    let here = two.start(two.own.own(), "sqlx here").await;
    let tools = Tools::new();
    tools.connect(two.own.clone());
    let use_tool = |name: &'static str, arguments: Value| {
        let tools = tools.clone();
        async move { soon(tools.run(here, name, arguments)).await }
    };

    let found: Value = serde_json::from_str(
        &use_tool("thread_search", json!({"words": "sqlx"}))
            .await
            .unwrap(),
    )
    .unwrap();
    let matches = found["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1, "{found}");
    assert_eq!(matches[0]["title"], "On sqlx there", "{found}");
    let name = matches[0]["thread"].as_str().unwrap();
    let at = matches[0]["at"].as_u64().unwrap();
    let read = json!({"thread": name, "at": at, "limit": 1});
    let read: Value = serde_json::from_str(&use_tool("thread_read", read).await.unwrap()).unwrap();
    assert!(
        read["messages"][0]["text"]
            .as_str()
            .unwrap()
            .contains("sqlx there"),
        "{read}"
    );

    let nothing: Value = serde_json::from_str(
        &use_tool("thread_search", json!({"words": "cookie"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(nothing, json!({"matches": []}));
    let nothing: Value = serde_json::from_str(
        &use_tool("thread_search", json!({"file": "due.rs"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(nothing, json!({"matches": []}));
    let refused = use_tool("thread_search", json!({"words": " - "})).await;
    assert_eq!(refused.unwrap_err().exit, ExitCode::Usage);

    load::leaves(&two.remote, &mut two.news, &mut two.index).await;
    let found: Value = serde_json::from_str(
        &use_tool("thread_search", json!({"words": "sqlx"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        found,
        json!({"matches": [], "unsearched_devices": ["gpu-01"]}),
        "{there} is off"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_reaches_the_threads_of_another_project_in_its_group() {
    let mut two = two().await;
    let web = ProjectId::made_at(2);
    let name = "web".to_owned();
    change(&two.remote.app, [Asks::Project { id: web, name }]).await;
    let (far, near) = (two.remote.worker, two.own.own());
    let checkout = two.remote.net.dir.repository("web");
    checks_out(&two.remote.app, far, web, &checkout).await;
    let is_there = |index: &Index| index.workers[&far].projects.has.contains(&web);
    until(&mut two.news, &mut two.index, is_there).await;
    let there = two.start_in(web, far, "sqlx there").await;
    let here = two.start(near, "sqlx here").await;
    let tools = Tools::new();
    tools.connect(two.own.clone());
    let use_tool = |name: &'static str, arguments: Value| {
        let tools = tools.clone();
        async move { soon(tools.run(here, name, arguments)).await }
    };
    let refused = |answer: Result<String, CliError>| answer.unwrap_err().text;
    let link = format!("meh://thread/{there}");

    let projects: Value =
        serde_json::from_str(&use_tool("project_list", json!({})).await.unwrap()).unwrap();
    assert!(
        projects["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "web"),
        "{projects}"
    );
    for (tool, asked) in [
        ("thread_list", json!({"scope": "project"})),
        ("thread_search", json!({"words": "sqlx there"})),
    ] {
        let own = use_tool(tool, asked.clone()).await.unwrap();
        assert!(!own.contains("On sqlx there"), "only its own: {own}");
        let mut its = asked;
        its["project"] = json!("Web");
        let its: Value = serde_json::from_str(&use_tool(tool, its).await.unwrap()).unwrap();
        assert!(its.to_string().contains("\"On sqlx there\""), "{its}");
        assert_eq!(its["project"], "web", "{its}");
    }
    let listed: Value = serde_json::from_str(
        &use_tool("thread_list", json!({"project": "web"}))
            .await
            .unwrap(),
    )
    .unwrap();
    let name = listed["threads"][0]["thread"].as_str().unwrap().to_owned();

    let unknown = use_tool("thread_read", json!({"thread": name})).await;
    assert!(refused(unknown).starts_with("no thread in this project is called"));
    let by_name = json!({"thread": name, "project": "web"});
    for asked in [by_name, json!({"thread": link})] {
        let read: Value =
            serde_json::from_str(&use_tool("thread_read", asked).await.unwrap()).unwrap();
        assert_eq!(read["messages"][0]["role"], "user", "{read}");
        assert!(
            read["messages"][0]["text"]
                .as_str()
                .unwrap()
                .contains("sqlx there"),
            "{read}"
        );
        assert_eq!(read["device"], "gpu-01", "{read}");
        assert_eq!(read["project"], "web", "{read}");
    }
    let nowhere = json!({"thread": name, "project": "app"});
    let nowhere = refused(use_tool("thread_read", nowhere).await);
    assert_eq!(nowhere, "no project here is called app");

    let asks = json!({"thread": link, "message": "Which port?"});
    let sent: Value =
        serde_json::from_str(&use_tool("thread_send", asks.clone()).await.unwrap()).unwrap();
    assert_eq!(sent["sent"], true, "{sent}");
    let its_worker = two.remote.local_device.worker();
    let answers = format!(
        "in the project api, not the person. To answer, use thread_send with \
         meh://thread/{here}.\n\nWhich port?"
    );
    let heard = async || {
        let events = its_worker.after(there, 0, 1000).unwrap();
        format!("{events:?}")
    };
    let answers = format!("{answers:?}");
    let answers = answers.trim_matches('"').to_owned();
    meh_testing::until(heard, |heard| heard.contains(&answers)).await;
    settled(its_worker).await;

    tokio::spawn(two.own.clone().bring_facts_to_threads());
    let waits: Value =
        serde_json::from_str(&use_tool("wait", json!({"on": [link]})).await.unwrap()).unwrap();
    assert_eq!(
        waits["waiting_for"],
        json!(["\"On sqlx there\""]),
        "{waits}"
    );
    let said = async || two.own.worker().last_message(here).unwrap().unwrap();
    let was_told = |said: &String| said.contains("You were waiting for \"On sqlx there\".");
    let waited = meh_testing::until(said, was_told).await;
    assert!(waited.contains("It's in the project web"), "{waited}");
    settled(two.own.worker()).await;

    checks_out(&two.remote.app, near, web, &checkout).await;
    let is_here = |index: &Index| index.workers[&near].projects.has.contains(&web);
    until(&mut two.news, &mut two.index, is_here).await;
    let beside = two.start_in(web, near, "sqlx beside").await;
    let read = json!({"thread": beside});
    let read: Value = serde_json::from_str(&use_tool("thread_read", read).await.unwrap()).unwrap();
    assert_eq!(read["project"], "web", "{read}");
    let (home, worker) = (two.remote.net.dir.join("again"), two.own.worker().clone());
    std::fs::create_dir_all(&home).unwrap();
    let echoes = two.remote.net.echoes.clone();
    let user = home.clone();
    let started_again =
        LocalDevice::new(near, Home(home), user, worker, echoes.clone(), echoes).unwrap();
    let unsure = mehd::tools::find_here(&started_again, here, beside).unwrap_err();
    assert_eq!(unsure.kind, RpcErrorKind::Unreachable, "it isn't gone");

    let group = Some("Work".to_owned());
    let of = Grouped::Project(web);
    change(&two.remote.app, [Asks::Set(Change::Group { of, group })]).await;
    let own = two.own.clone();
    let has_moved = async || own.state().projects[&web].group.is_some();
    meh_testing::until(has_moved, |has_moved| *has_moved).await;
    let gone = mehd::tools::find_here(&two.own, here, beside).unwrap_err();
    assert_eq!(gone.kind, RpcErrorKind::NoThread);
    let read = json!({"thread": link});
    let alike = "no such thread that this one can reach";
    for (tool, asked) in [
        ("thread_read", &read),
        ("thread_send", &asks),
        ("wait", &json!({"on": [link]})),
    ] {
        let gone = refused(use_tool(tool, asked.clone()).await);
        assert_eq!(gone, alike, "{tool}");
    }
    let hidden = refused(use_tool("thread_list", json!({"project": "web"})).await);
    assert_eq!(hidden, "no project here is called web");

    load::leaves(&two.remote, &mut two.news, &mut two.index).await;
    let away = refused(use_tool("thread_read", read).await);
    assert!(
        !away.contains("gpu-01"),
        "never which device has it: {away}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_starts_threads_in_another_project_of_its_group() {
    let mut two = two().await;
    let web = ProjectId::made_at(2);
    let name = "web".to_owned();
    change(&two.remote.app, [Asks::Project { id: web, name }]).await;
    let (far, near) = (two.remote.worker, two.own.own());
    let checkout = two.remote.net.dir.repository("web");
    std::fs::write(checkout.join("only-in-web"), "yes").unwrap();
    git(
        &checkout,
        "add only-in-web && git -c user.name=T -c user.email=t@example.com -c commit.gpgsign=false commit -qm web",
    );
    for device in [near, far] {
        checks_out(&two.remote.app, device, web, &checkout).await;
        let has_it = |index: &Index| index.workers[&device].projects.has.contains(&web);
        until(&mut two.news, &mut two.index, has_it).await;
    }
    let deliver_notifications = |local_device: &LocalDevice| {
        tokio::spawn(local_device.clone().deliver_subthread_notifications())
    };
    deliver_notifications(&two.remote.local_device);
    let own_delivery = deliver_notifications(&two.own);
    let parent = two.start(near, "Parent").await;
    let tools = Tools::new();
    tools.connect(two.own.clone());
    let use_tool = |name: &'static str, arguments: Value| {
        let tools = tools.clone();
        async move { soon(tools.run(parent, name, arguments)).await }
    };
    let folder = two.own.worker().habitat(parent).unwrap().work_dir();
    std::fs::write(folder.join("notes"), "for web").unwrap();
    let told = async || {
        let events = two.own.worker().after(parent, 0, 1000).unwrap();
        let ends = events.into_iter().filter_map(|event| match event.kind {
            EventKind::SubthreadFinished { title, .. } => Some(title),
            _ => None,
        });
        ends.collect::<Vec<_>>()
    };

    let place = "It's in the project web, so its branch and files aren't in your folder.";
    let said = async || two.own.worker().last_message(parent).unwrap();
    tokio::spawn(two.own.clone().bring_facts_to_threads());

    for (title, on, local_device) in [
        ("Beside", "this", &two.own),
        ("Far", "gpu-01", &two.remote.local_device),
    ] {
        let mut asked = json!({
            "prompt": "Add the page", "title": title, "project": "web", "files": ["notes"],
        });
        if on != "this" {
            asked["on"] = json!(on);
        }
        let started: Value =
            serde_json::from_str(&use_tool("thread_start", asked).await.unwrap()).unwrap();
        assert_eq!(started["title"], title, "{started}");
        assert_eq!(started["project"], "web", "{started}");
        let all = local_device.worker().all().unwrap();
        let its = all.iter().find(|(_, (_, its))| its.title == title);
        let (&child, (target, its)) = its.unwrap();
        assert_eq!((*target, its.parent), (web.into(), Some(parent)));
        let runs_in = local_device.worker().habitat(child).unwrap().work_dir();
        assert!(runs_in.join("only-in-web").exists(), "web's own branch");
        let first = local_device.worker().after(child, 0, 1000).unwrap();
        let first = format!("{first:?}");
        assert!(first.contains("notes"), "it gets the file: {first}");

        meh_testing::until(told, |told| told.iter().any(|its| its == title)).await;
        let name = started["thread"].as_str().unwrap();
        let listed: Value =
            serde_json::from_str(&use_tool("thread_list", json!({})).await.unwrap()).unwrap();
        assert!(
            listed["threads"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["thread"] == name
                    && t["title"] == title
                    && t["state"] == "finished"
                    && t["project"] == "web"),
            "{listed}"
        );
        let sent = json!({"thread": name, "message": "Again"});
        let sent_reply: Value =
            serde_json::from_str(&use_tool("thread_send", sent).await.unwrap()).unwrap();
        assert_eq!(sent_reply["sent"], true, "{sent_reply}");
        settled(local_device.worker()).await;
        if on == "this" {
            meh_testing::until(told, |told| {
                told.iter().filter(|its| *its == "Beside").count() == 2
            })
            .await;
            let no_waits = async || two.own.worker().summary(parent).unwrap().waits.is_empty();
            meh_testing::until(no_waits, |done| *done).await;
            settled(two.own.worker()).await;
            two.remote.send(parent, "So far").await.unwrap();
            let has_heard =
                |said: &Option<String>| said.as_ref().is_some_and(|said| said.contains("So far"));
            meh_testing::until(said, has_heard).await;
            settled(two.own.worker()).await;
            assert!(two.own.worker().hold_turns());
            let sent = json!({"thread": name, "message": "Which page is it?"});
            use_tool("thread_send", sent).await.unwrap();
            let waits: Value =
                serde_json::from_str(&use_tool("wait", json!({"on": [name]})).await.unwrap())
                    .unwrap();
            assert_eq!(waits["next"], "end_turn", "{waits}");
            own_delivery.abort();
            two.own.worker().let_turns();
            let is_at_rest = async || {
                let its = two.own.worker().after(child, 0, 1000).unwrap();
                let ends = |event: &&Event| matches!(event.kind, EventKind::TurnFinished { .. });
                its.iter().filter(ends).count()
            };
            meh_testing::until(is_at_rest, |ends| *ends == 3).await;
            settled(two.own.worker()).await;
            let waits = two.own.worker().summary(parent).unwrap().waits;
            assert_eq!(
                waits.iter().filter(|wait| !wait.is_automatic).count(),
                1,
                "it goes on until the news is there"
            );
            assert!(
                waits.iter().any(|wait| wait.is_automatic),
                "automatic wait also goes on until the news is there"
            );
            deliver_notifications(&two.own);
            let has_all = |said: &Option<String>| {
                let its = ["Your subthread \"Beside\" finished: ", place];
                said.as_ref()
                    .is_some_and(|said| its.iter().all(|it| said.contains(it)))
            };
            meh_testing::until(said, has_all).await;
        } else {
            meh_testing::until(told, |told| {
                told.iter().filter(|its| *its == "Far").count() == 2
            })
            .await;
            let has_all = |said: &Option<String>| {
                let its = ["\"Far\"", place];
                said.as_ref()
                    .is_some_and(|said| its.iter().all(|it| said.contains(it)))
            };
            meh_testing::until(said, has_all).await;
        }
        let stopped = use_tool("thread_stop", json!({"thread": name})).await;
        assert_eq!(stopped.unwrap_err().text, "nothing is running");
    }
    let called = |local_device: &LocalDevice, title: &str| {
        let all = local_device.worker().all().unwrap().into_iter();
        let mut its = all.filter(|(_, (_, its))| its.title == title);
        its.next().unwrap().0
    };
    let run_on = async |local_device: &LocalDevice, thread: ThreadId, asked: Value| {
        let tools = Tools::new();
        tools.connect(local_device.clone());
        soon(tools.run(thread, "thread_start", asked)).await
    };
    let own_name = two.index.state.devices[&near].name.clone();
    let asked = json!({"prompt": "Check it", "title": "Lowest", "on": own_name});
    let far_child = called(&two.remote.local_device, "Far");
    run_on(&two.remote.local_device, far_child, asked)
        .await
        .unwrap();
    let listed = async || use_tool("thread_list", json!({})).await.unwrap();
    meh_testing::until(listed, |listed| listed.contains("\"Lowest\"")).await;
    let asked = json!({"prompt": "Check it", "project": "api"});
    let refused = run_on(&two.own, called(&two.own, "Lowest"), asked).await;
    let refused = refused.unwrap_err().text;
    assert!(refused.contains("nested too deep"), "{refused}");

    let group = Some("Work".to_owned());
    let of = Grouped::Project(web);
    change(&two.remote.app, [Asks::Set(Change::Group { of, group })]).await;
    let own = two.own.clone();
    let has_moved = async || own.state().projects[&web].group.is_some();
    meh_testing::until(has_moved, |has_moved| *has_moved).await;
    let beside = called(&two.own, "Beside");
    settled(two.own.worker()).await;
    let before = two.own.worker().summary(beside).unwrap().seq;
    let heard = told().await;
    two.remote.send(beside, "Once more").await.unwrap();
    let is_done = async || {
        let summary = two.own.worker().summary(beside).unwrap();
        let sent = two.own.worker().letters().unwrap().next.is_empty();
        summary.seq > before && !summary.goes_on_by_itself() && sent
    };
    meh_testing::until(is_done, |done| *done).await;
    assert_eq!(two.own.worker().summary(beside).unwrap().unread, None);
    assert_eq!(told().await, heard, "parent in another group does not hear");
    assert_eq!(
        serde_json::from_str::<Value>(&use_tool("thread_list", json!({})).await.unwrap()).unwrap(),
        json!({"threads": [], "total": 0})
    );
    let refused = json!({"prompt": "Add the page", "project": "web"});
    let refused = use_tool("thread_start", refused).await.unwrap_err();
    assert_eq!(refused.text, "no project here is called web");
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_access_follows_the_room_even_after_the_profile_moves_or_is_removed() {
    let mut two = two().await;
    let (far, near) = (two.remote.worker, two.own.own());
    let profile = two.remote.profile;
    let group = |group| {
        Asks::Set(Change::Group {
            of: Grouped::Profile(profile),
            group,
        })
    };
    let personal = two.index.state.chat_of(profile).unwrap();
    let private = two.start_in(personal, far, "sqlx personal").await;
    change(&two.remote.app, [group(Some("Work".into()))]).await;
    let moved = |index: &Index| {
        index
            .state
            .chat_of(profile)
            .is_some_and(|room| room != personal)
    };
    until(&mut two.news, &mut two.index, moved).await;
    let work = two.index.state.chat_of(profile).unwrap();
    let there = two.start_in(work, far, "sqlx work").await;
    let here = two.start_in(work, near, "review").await;
    let tools = Tools::new();
    tools.connect(two.own.clone());
    let run = |name: &'static str, arguments: Value| {
        let tools = tools.clone();
        async move { soon(tools.run(here, name, arguments)).await }
    };
    let check_access = async || {
        for (name, query) in [
            ("thread_list", json!({"scope":"project"})),
            ("thread_search", json!({"words":"sqlx"})),
        ] {
            let found = run(name, query).await.unwrap();
            assert!(found.contains("sqlx work"), "{found}");
            assert!(!found.contains("sqlx personal"), "{found}");
        }
        let link = format!("meh://thread/{private}");
        for (name, query) in [
            ("thread_read", json!({"thread":link})),
            ("wait", json!({"on":[link]})),
        ] {
            assert_eq!(
                run(name, query).await.unwrap_err().text,
                "no such thread that this one can reach"
            );
        }
        let read = run(
            "thread_read",
            json!({"thread":format!("meh://thread/{there}")}),
        )
        .await
        .unwrap();
        assert!(read.contains("sqlx work"), "{read}");
    };
    check_access().await;
    change(&two.remote.app, [group(None)]).await;
    let current = async || two.own.state().chat_of(profile);
    meh_testing::until(current, |id| *id == Some(personal)).await;
    run("thread_start", json!({"prompt":"check work"}))
        .await
        .unwrap();
    let worker = two.own.worker();
    settled(worker).await;
    let all = worker.all().unwrap();
    let (target, child) = all
        .values()
        .find(|(_, it)| it.parent == Some(here))
        .unwrap();
    assert_eq!(child.profile, profile);
    assert_eq!(*target, work.into());
    change(&two.remote.app, [Asks::RemoveProfile(profile)]).await;
    let deleted = async || !two.own.state().profiles.contains_key(&profile);
    meh_testing::until(deleted, |removed| *removed).await;
    check_access().await;
    let wait = run("wait", json!({"on":[format!("meh://thread/{there}")]}))
        .await
        .unwrap();
    assert!(wait.contains("sqlx work"), "{wait}");
}
