use super::*;
use meh_link::{api::threads::SearchThreads, search::Searched};

struct Two {
    remote: Remote,
    own: Outpost,
    news: Stream<News>,
    index: Index,
}

async fn two() -> Two {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let own = remote.net.own_outpost();
    let id = own.own();
    let online = |index: &Index| index.workers.get(&id).is_some_and(|w| w.online);
    until(&mut news, &mut index, online).await;
    finds_accounts(&remote.app, id).await;
    let path = remote.net.dir.join("repo");
    checks_out(&remote.app, id, remote.project, &path).await;
    let is_ready = |index: &Index| {
        let info = &index.workers[&id];
        info.projects.has.contains(&remote.project)
            && info.agents.profiles.contains(&remote.profile)
    };
    until(&mut news, &mut index, is_ready).await;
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

    async fn start_in(&mut self, project: ProjectId, on: DeviceId, text: &str) -> ThreadId {
        let start = StartThread {
            id: ThreadId::made_at(1),
            on: Where::Computer { id: on },
            project,
            profile: self.remote.profile,
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            content: vec![Block::text(text)],
            parent: None,
            sender: None,
            title: Some(format!("On {text}")),
            notes: Default::default(),
            message: None,
            may_wait: false,
            habitat: None,
        };
        let id = start.id;
        let app = &self.remote.app;
        app.ask(start).await.unwrap();
        let its = [&self.own, &self.remote.outpost].map(Outpost::worker);
        let its = its.into_iter().find(|its| its.summary(id).is_ok());
        settled(its.unwrap()).await;
        let is_listed = |index: &Index| index.threads.contains_key(&id);
        until(&mut self.news, &mut self.index, is_listed).await;
        id
    }

    async fn search(&self, words: &str) -> Searched {
        let search = SearchThreads {
            words: words.into(),
            project: None,
            file: None,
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

    two.remote.link.abort();
    let worker = two.remote.worker;
    let is_off = |index: &Index| !index.workers[&worker].online;
    until(&mut two.news, &mut two.index, is_off).await;
    let searched = two.search("sqlx").await;
    assert_eq!(threads(&searched), [here]);
    assert_eq!(searched.no_answer, [worker]);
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

    let found = use_tool("thread_search", json!({"words": "sqlx"})).await;
    let found = found.unwrap();
    assert!(found.contains(" \"On sqlx there\", "), "{found}");
    assert!(!found.contains("On sqlx here"), "not itself: {found}");
    let (name, rest) = found.split_once(' ').unwrap();
    let at = rest.split_once(", at ").unwrap().1.split_once(':').unwrap();
    let at: u64 = at.0.parse().unwrap();
    let read = json!({"thread": name, "at": at, "limit": 1});
    let read = use_tool("thread_read", read).await.unwrap();
    assert!(read.contains("sqlx there"), "{read}");

    let nothing = use_tool("thread_search", json!({"words": "cookie"})).await;
    assert_eq!(nothing.unwrap(), "Nothing found.");
    let nothing = use_tool("thread_search", json!({"file": "due.rs"})).await;
    assert_eq!(nothing.unwrap(), "Nothing found.");
    let refused = use_tool("thread_search", json!({"words": " - "})).await;
    assert_eq!(refused.unwrap_err().exit, Exit::Usage);

    two.remote.link.abort();
    let is_off = |index: &Index| !index.workers[&two.remote.worker].online;
    until(&mut two.news, &mut two.index, is_off).await;
    let found = use_tool("thread_search", json!({"words": "sqlx"})).await;
    let expected = "Nothing found.\nNot searched, as they're offline or didn't answer: gpu-01";
    assert_eq!(found.unwrap(), expected, "{there} is off");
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
    let refused = |answer: Result<String, Problem>| answer.unwrap_err().text;
    let link = format!("meh://thread/{there}");

    let projects = use_tool("project_list", json!({})).await.unwrap();
    assert!(projects.contains("\nweb ("), "{projects}");
    for (tool, asked) in [
        ("thread_list", json!({"scope": "project"})),
        ("thread_search", json!({"words": "sqlx there"})),
    ] {
        let own = use_tool(tool, asked.clone()).await.unwrap();
        assert!(!own.contains("On sqlx there"), "only its own: {own}");
        let mut its = asked;
        its["project"] = json!("Web");
        let its = use_tool(tool, its).await.unwrap();
        assert!(its.contains("\"On sqlx there\""), "{its}");
        assert!(
            its.ends_with("Give the same project to read or message one."),
            "{its}"
        );
    }
    let listed = use_tool("thread_list", json!({"project": "web"})).await;
    let listed = listed.unwrap();
    let name = listed.split_once(' ').unwrap().0;

    let unknown = use_tool("thread_read", json!({"thread": name})).await;
    assert!(refused(unknown).starts_with("no thread in this project is called"));
    let by_name = json!({"thread": name, "project": "web"});
    for asked in [by_name, json!({"thread": link})] {
        let read = use_tool("thread_read", asked).await.unwrap();
        assert!(read.contains("Asked: sqlx there"), "{read}");
        let place = "It runs on gpu-01. It's in the project web, so its branch and files aren't";
        assert!(read.contains(place), "{read}");
    }
    let nowhere = json!({"thread": name, "project": "app"});
    let nowhere = refused(use_tool("thread_read", nowhere).await);
    assert_eq!(nowhere, "no project here is called app");

    let asks = json!({"thread": link, "message": "Which port?"});
    assert_eq!(
        use_tool("thread_send", asks.clone()).await.unwrap(),
        "Sent."
    );
    let its_worker = two.remote.outpost.worker();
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
    let waits = use_tool("wait", json!({"on": [link]})).await.unwrap();
    assert!(waits.contains("Waiting for \"On sqlx there\""), "{waits}");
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
    let read = use_tool("thread_read", read).await.unwrap();
    assert!(read.contains("It's in the project web"), "{read}");
    let (home, worker) = (two.remote.net.dir.join("again"), two.own.worker().clone());
    std::fs::create_dir_all(&home).unwrap();
    let echoes = two.remote.net.echoes.clone();
    let user = home.clone();
    let started_again =
        Outpost::new(near, Home(home), user, worker, echoes.clone(), echoes).unwrap();
    let unsure = mehd::tools::find_here(&started_again, here, beside).unwrap_err();
    assert_eq!(unsure.kind, FailureKind::Unreachable, "it isn't gone");

    let group = Some("Work".to_owned());
    let of = Grouped::Project(web);
    change(&two.remote.app, [Asks::Set(Change::Group { of, group })]).await;
    let own = two.own.clone();
    let has_moved = async || own.state().projects[&web].group.is_some();
    meh_testing::until(has_moved, |has_moved| *has_moved).await;
    let gone = mehd::tools::find_here(&two.own, here, beside).unwrap_err();
    assert_eq!(gone.kind, FailureKind::NoThread);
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

    two.remote.link.abort();
    let is_off = |index: &Index| !index.workers[&far].online;
    until(&mut two.news, &mut two.index, is_off).await;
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
    let deliver_notifications =
        |outpost: &Outpost| tokio::spawn(outpost.clone().deliver_subthread_notifications());
    deliver_notifications(&two.remote.outpost);
    let own_delivery = deliver_notifications(&two.own);
    let parent = two.start(near, "Parent").await;
    let tools = Tools::new();
    tools.connect(two.own.clone());
    let use_tool = |name: &'static str, arguments: Value| {
        let tools = tools.clone();
        async move { soon(tools.run(parent, name, arguments)).await }
    };
    let folder = two.own.worker().habitat(parent).unwrap().runs_in();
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

    for (title, on, outpost) in [
        ("Beside", "this", &two.own),
        ("Far", "gpu-01", &two.remote.outpost),
    ] {
        let mut asked = json!({
            "prompt": "Add the page", "title": title, "project": "web", "files": ["notes"],
        });
        if on != "this" {
            asked["on"] = json!(on);
        }
        let started = use_tool("thread_start", asked).await.unwrap();
        let start = format!("Started \"{title}\" in the project web");
        assert!(started.starts_with(&start), "{started}");
        let all = outpost.worker().all().unwrap();
        let its = all.iter().find(|(_, (_, its))| its.title == title);
        let (&child, (project, its)) = its.unwrap();
        assert_eq!((*project, its.parent), (web, Some(parent)));
        let runs_in = outpost.worker().habitat(child).unwrap().runs_in();
        assert!(runs_in.join("only-in-web").exists(), "web's own branch");
        let first = outpost.worker().after(child, 0, 1000).unwrap();
        let first = format!("{first:?}");
        assert!(first.contains("notes"), "it gets the file: {first}");

        meh_testing::until(told, |told| told.iter().any(|its| its == title)).await;
        let name = started.split_once(" as ").unwrap().1;
        let name = name.split_once(". ").unwrap().0;
        let listed = use_tool("thread_list", json!({})).await.unwrap();
        let line = format!("{name} \"{title}\": finished, in the project web");
        assert!(listed.contains(&line), "{listed}");
        let sent = json!({"thread": name, "message": "Again"});
        assert_eq!(use_tool("thread_send", sent).await.unwrap(), "Sent.");
        settled(outpost.worker()).await;
        if on == "this" {
            two.remote.send(parent, "So far").await.unwrap();
            let has_heard =
                |said: &Option<String>| said.as_ref().is_some_and(|said| said.contains("So far"));
            meh_testing::until(said, has_heard).await;
            settled(two.own.worker()).await;
            assert!(two.own.worker().hold_turns());
            let sent = json!({"thread": name, "message": "Which page is it?"});
            use_tool("thread_send", sent).await.unwrap();
            let waits = use_tool("wait", json!({"on": [name]})).await.unwrap();
            assert!(waits.contains("Waiting for"), "{waits}");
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
            assert_eq!(waits.len(), 1, "it goes on until the news is there");
            deliver_notifications(&two.own);
            let has_all = |said: &Option<String>| {
                let its = ["Your subthread \"Beside\" finished: ", place];
                said.as_ref()
                    .is_some_and(|said| its.iter().all(|it| said.contains(it)))
            };
            meh_testing::until(said, has_all).await;
        }
        let stopped = use_tool("thread_stop", json!({"thread": name})).await;
        assert_eq!(stopped.unwrap_err().text, "nothing is running");
    }
    let called = |outpost: &Outpost, title: &str| {
        let all = outpost.worker().all().unwrap().into_iter();
        let mut its = all.filter(|(_, (_, its))| its.title == title);
        its.next().unwrap().0
    };
    let run_on = async |outpost: &Outpost, thread: ThreadId, asked: Value| {
        let tools = Tools::new();
        tools.connect(outpost.clone());
        soon(tools.run(thread, "thread_start", asked)).await
    };
    let own_name = two.index.state.devices[&near].name.clone();
    let asked = json!({"prompt": "Check it", "title": "Lowest", "on": own_name});
    let far_child = called(&two.remote.outpost, "Far");
    run_on(&two.remote.outpost, far_child, asked).await.unwrap();
    let listed = async || use_tool("thread_list", json!({})).await.unwrap();
    meh_testing::until(listed, |listed| listed.contains("\"Lowest\"")).await;
    let asked = json!({"prompt": "Check it", "project": "api"});
    let refused = run_on(&two.own, called(&two.own, "Lowest"), asked).await;
    let refused = refused.unwrap_err().text;
    assert!(refused.contains("nested too deep"), "{refused}");

    two.remote.send(parent, "Go on").await.unwrap();
    let was_told = |said: &Option<String>| said.as_ref().is_some_and(|it| it.contains("Go on"));
    let said = meh_testing::until(said, was_told).await.unwrap();
    assert!(said.contains(place), "{said}");

    let group = Some("Work".to_owned());
    let of = Grouped::Project(web);
    change(&two.remote.app, [Asks::Set(Change::Group { of, group })]).await;
    let own = two.own.clone();
    let has_moved = async || own.state().projects[&web].group.is_some();
    meh_testing::until(has_moved, |has_moved| *has_moved).await;
    let beside = called(&two.own, "Beside");
    settled(two.own.worker()).await;
    let heard = told().await;
    two.remote.send(beside, "Once more").await.unwrap();
    let is_unread = async || two.own.worker().summary(beside).unwrap().unread.is_some();
    meh_testing::until(is_unread, |is_unread| *is_unread).await;
    assert_eq!(told().await, heard, "only the person hears of it now");
    assert_eq!(use_tool("thread_list", json!({})).await.unwrap(), "None.");
    let refused = json!({"prompt": "Add the page", "project": "web"});
    let refused = use_tool("thread_start", refused).await.unwrap_err();
    assert_eq!(refused.text, "no project here is called web");
}
