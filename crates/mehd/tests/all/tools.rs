use crate::{
    asks::{Asks, change, checks_out},
    place::{Place, until_heard},
};
use meh_link::{
    api::{
        SuggestionAct,
        settings::{Change, Grouped},
        terminals::TypeInTerminal,
        threads::{ActOnSuggestion, SendMessage, UsePanel},
    },
    pairing::Bytes,
};
use meh_proto::{
    content::{Block, Data, Looks},
    event::{Event, EventKind, SubthreadEnd},
    extension::Package,
    id::{MessageId, ProjectId},
    thread::Mark,
    ui::View,
};
use meh_testing::{Requirement, require};
use mehd::tools::html::chrome;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn agents_reach_meh_through_mcp() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let race = place.start_a_thread("Fix the race", "Race").await;
    place.until_in_a_turn(race).await;
    let own = place.key_of_the_last_thread();

    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&place.use_tool(&own, "thread_list", json!({})))
            .unwrap(),
        json!({"threads": [], "total": 0})
    );
    let started: serde_json::Value = serde_json::from_str(&place.use_tool(
        &own,
        "thread_start",
        json!({"prompt": "Write a test", "title": "Test"}),
    ))
    .unwrap();
    assert_eq!(started["title"], "Test");
    assert_eq!(started["auto_wake"], true);
    let name = started["thread"].as_str().unwrap().to_owned();
    assert!(name.ends_with("-test"), "{name}");
    let children: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "thread_list", json!({}))).unwrap();
    assert_eq!(children["threads"][0]["thread"], name, "{children}");
    assert_eq!(children["threads"][0]["title"], "Test", "{children}");
    let threads = place.index().await.threads;
    let mut below = threads
        .iter()
        .filter(|(_, its)| its.summary.title == "Test");
    let (&test, _) = below.next().unwrap();
    place.until_in_a_turn(test).await;
    let its_own = place.key_of_the_last_thread();
    let question = json!({"question": "Which refresh?", "choices": ["Ours", "Theirs"]});
    place.use_tool(&its_own, "user_ask", question);
    place.ends_its_turn(test, &its_own).await;
    let (question, ..) = place.until_it_asks(test).await;
    let answer = json!({"thread": name, "question": question, "answer": "Ours"});
    let answered: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "thread_answer", answer.clone())).unwrap();
    assert_eq!(answered["answered"], true);
    let by_the_parent = |kind: &EventKind| {
        let EventKind::Answered { answer, from, .. } = kind else {
            return false;
        };
        answer == "Ours" && from.as_ref().is_some_and(|from| from.thread == race)
    };
    place.until_event(test, by_the_parent).await;
    let refused = place.use_tool(&its_own, "thread_answer", answer);
    assert!(
        refused.contains("only the thread directly above it"),
        "{refused}"
    );
    place.until_in_a_turn(test).await;
    let waiting = json!({"on": [name], "minutes": 60});
    place.use_tool(&own, "wait", waiting);
    let elsewhere = place.use_tool(&own, "thread_read", json!({"thread": "nobody"}));
    assert_eq!(
        elsewhere,
        "no thread in this project is called nobody\n  Try: thread_list, with the scope project"
    );

    let question = json!({"question": "Keep the old API?", "choices": ["Yes", "No"], "pick": 2});
    let asked: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "user_ask", question)).unwrap();
    assert_eq!(asked["asked"], true);
    assert_eq!(asked["next"], "end_turn");
    assert_eq!(place.index().await.threads[&race].summary.question, None);
    place.ends_its_turn(race, &own).await;
    let (question, choices, pick) = place.until_it_asks(race).await;
    assert_eq!((choices, pick), (vec!["Yes".into(), "No".into()], Some(1)));
    place.answer(race, question, "No").await;
    let answered = place.index().await.threads[&race].summary.mark();
    assert_ne!(answered, Mark::NeedsYou);

    place.archive(test).await;
    let was_stopped = |kind: &EventKind| {
        let EventKind::SubthreadFinished { end, .. } = kind else {
            return false;
        };
        *end == SubthreadEnd::Stopped
    };
    place.until_event(race, was_stopped).await;

    let message = json!({"thread": name, "message": "Test the refresh too"});
    place.use_tool(&own, "thread_send", message);
    let was_told = |kind: &EventKind| {
        let EventKind::ThreadTold { title, message, .. } = kind else {
            return false;
        };
        title == "Test" && message == "Test the refresh too"
    };
    place.until_event(race, was_told).await;

    let theirs = place.use_tool(&own, "thread_update", json!({"title": "Mine"}));
    assert_eq!(theirs, "the person named that thread, so its title stays");
    let renames = json!({"thread": name, "title": "Test refreshes"});
    let renamed: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "thread_update", renames)).unwrap();
    assert_eq!(
        renamed,
        json!({"updated": true, "action": "renamed", "title": "Test refreshes"})
    );
    assert_eq!(
        place.index().await.threads[&test].summary.title,
        "Test refreshes"
    );
    let above = json!({"thread": race, "archive": true});
    let refused = place.use_tool(&its_own, "thread_update", above);
    assert!(refused.contains("threads below its own"), "{refused}");
    for unclear in [json!({}), json!({"title": "Both", "archive": true})] {
        let refused = place.use_tool(&own, "thread_update", unclear);
        assert!(refused.contains("either a title, or archive"), "{refused}");
    }

    let docs = place.start_a_thread("Write the docs", "Docs").await;
    place.until_in_a_turn(docs).await;
    let adopted: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "thread_adopt", json!({"thread": docs})))
            .unwrap();
    assert_eq!(adopted["adopted"], true, "{adopted}");
    assert_eq!(adopted["title"], "Docs", "{adopted}");
    assert_eq!(adopted["state"], "running", "{adopted}");
    let children: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "thread_list", json!({}))).unwrap();
    assert!(
        children["threads"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["title"] == "Docs" && t["state"] == "running"),
        "{children}"
    );
    let is_below = |kind: &EventKind| matches!(kind, EventKind::ParentChanged { parent: Some(parent) } if parent.thread == race);
    place.until_event(docs, is_below).await;
    let says_so = |kind: &EventKind| matches!(kind, EventKind::SubthreadAdopted { thread, .. } if *thread == docs);
    place.until_event(race, says_so).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_task_gets_its_own_thread_when_the_person_says_so() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let race = place.start_a_thread("Fix the race", "Race").await;
    place.until_in_a_turn(race).await;
    let own = place.key_of_the_last_thread();

    let step = |status: &str| json!([{"content": "Fix the footer", "status": status}]);
    let plan = json!({"items": step("in_progress"), "scope": "new_task"});
    let refused = place.use_tool(&own, "plan_update", plan);
    assert!(refused.contains("thread_suggest"), "{refused}");
    let plan = json!({"items": step("in_progress"), "scope": "first_task"});
    let planned: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "plan_update", plan)).unwrap();
    assert_eq!(
        planned,
        json!({"total": 1, "in_progress": [1], "completed": 0})
    );
    let done: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "plan_update", json!({"done": [1]}))).unwrap();
    assert_eq!(
        done,
        json!({"total": 1, "in_progress": [], "completed": 1, "all_done": true})
    );

    let task = json!({"title": "Fix the footer", "prompt": "Fix the footer on phones"});
    let asked: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "thread_offer", task)).unwrap();
    assert_eq!(asked["offered"], true, "{asked}");
    place.ends_its_turn(race, &own).await;
    let (question, choices, _) = place.until_it_asks(race).await;
    assert_eq!(choices[0], "New thread");
    for _ in 0..2 {
        place.answer(race, question, "New thread").await;
    }
    until_heard(&place, "Fix the footer on phones", 1).await;
    let threads = place.index().await.threads;
    let mut its = threads.values().map(|its| &its.summary);
    let footer = its.find(|its| its.title == "Fix the footer").unwrap();
    assert!(footer.parent.is_none(), "{footer:?}");
    let is_split_off = |kind: &EventKind| {
        let EventKind::ThreadSplitOff { title, .. } = kind else {
            return false;
        };
        title == "Fix the footer"
    };
    let events = place.until_event(race, is_split_off).await;
    let its = events.iter().filter(|event| is_split_off(&event.kind));
    assert_eq!(its.count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suggested_subthread_starts_below_its_parent_and_keeps_limits() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let race = place.start_a_thread("Fix the race", "Race").await;
    place.until_in_a_turn(race).await;
    let own = place.key_of_the_last_thread();
    let web = ProjectId::made_at(u64::from(u32::MAX));
    let added = Asks::Cloned {
        id: web,
        name: "web".into(),
        remote: "https://git.invalid/acme/web.git".into(),
    };
    change(place.person(), [added]).await;
    let device = *place.index().await.workers.keys().next().unwrap();
    let repo = place.folder.repository("home/web");
    checks_out(place.person(), device, web, &repo).await;

    let same_project = json!({
        "title": "Add race test",
        "why": "Keep it covered.",
        "prompt": "Add a race test",
        "subthread": true,
    });
    let same_said: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "thread_suggest", same_project)).unwrap();
    assert_eq!(same_said["suggested"], true);
    let conflicting = json!({
        "title": "Add race test",
        "why": "Keep it covered.",
        "prompt": "Add a race test",
        "subthread": false,
    });
    assert!(
        place
            .use_tool(&own, "thread_suggest", conflicting)
            .contains("another kind of thread")
    );
    let cross_project = json!({
        "title": "Update storefront client",
        "why": "Match the new API.",
        "prompt": "Update storefront client",
        "project": "web",
        "subthread": true,
    });
    let cross_said: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "thread_suggest", cross_project)).unwrap();
    assert_eq!(cross_said["suggested"], true);
    let do_here = json!({
        "title": "Tidy error wording",
        "why": "Slightly unclear.",
        "prompt": "Tidy the error wording",
        "subthread": true,
    });
    let here_said: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "thread_suggest", do_here)).unwrap();
    assert_eq!(here_said["suggested"], true);

    let is_third = |kind: &EventKind| matches!(kind, EventKind::Suggested(its) if its.title == "Tidy error wording");
    let events = place.until_event(race, is_third).await;
    let id_of = |title: &str| {
        events
            .iter()
            .find_map(|event| match &event.kind {
                EventKind::Suggested(its) if its.title == title => Some(its.id),
                _ => None,
            })
            .unwrap()
    };
    let start_same = ActOnSuggestion {
        thread: race,
        suggestion: id_of("Add race test"),
        act: SuggestionAct::Start,
    };
    place.person().ask(start_same).await.unwrap();
    until_heard(&place, "Add a race test", 1).await;
    let threads = place.index().await.threads;
    let race_target = threads[&race].target;
    let child = threads
        .iter()
        .find(|(_, its)| its.summary.title == "Add race test")
        .unwrap();
    assert_eq!(
        (child.1.target, child.1.summary.parent),
        (race_target, Some(race))
    );
    let child_id = *child.0;
    let child_events = place
        .until_event(child_id, |kind| {
            matches!(kind, EventKind::UserMessage { .. })
        })
        .await;
    assert!(child_events.iter().any(|event| matches!(
        event.kind,
        EventKind::UserMessage {
            device: Some(_),
            ..
        }
    )));
    place.until_in_a_turn(child_id).await;
    let child_key = place.key_of_the_last_thread();
    let grandchild: serde_json::Value = serde_json::from_str(&place.use_tool(
        &child_key,
        "thread_start",
        json!({"title": "Grandchild", "prompt": "Check it"}),
    ))
    .unwrap();
    assert_eq!(grandchild["title"], "Grandchild", "{grandchild}");
    until_heard(&place, "Check it", 1).await;
    let grandchild_id = *place
        .index()
        .await
        .threads
        .iter()
        .find(|(_, its)| its.summary.title == "Grandchild")
        .unwrap()
        .0;
    place.until_in_a_turn(grandchild_id).await;
    let grandchild_key = place.key_of_the_last_thread();

    let start_cross = ActOnSuggestion {
        thread: race,
        suggestion: id_of("Update storefront client"),
        act: SuggestionAct::Start,
    };
    place.person().ask(start_cross).await.unwrap();
    until_heard(&place, "Update storefront client", 1).await;
    let threads = place.index().await.threads;
    let cross = threads
        .iter()
        .find(|(_, its)| its.summary.title == "Update storefront client")
        .unwrap();
    assert_eq!(
        (cross.1.target, cross.1.summary.parent),
        (web.into(), Some(race))
    );
    let too_deep = json!({
        "title": "Great grandchild",
        "why": "Too nested.",
        "prompt": "Should fail",
        "subthread": true,
    });
    let deep_said: serde_json::Value =
        serde_json::from_str(&place.use_tool(&grandchild_key, "thread_suggest", too_deep)).unwrap();
    assert_eq!(deep_said["suggested"], true);
    let events = place
        .until_event(
            grandchild_id,
            |kind| matches!(kind, EventKind::Suggested(its) if its.title == "Great grandchild"),
        )
        .await;
    let deep_id = events
        .into_iter()
        .find_map(|event| match event.kind {
            EventKind::Suggested(its) if its.title == "Great grandchild" => Some(its.id),
            _ => None,
        })
        .unwrap();
    let refused = place
        .person()
        .ask(ActOnSuggestion {
            thread: grandchild_id,
            suggestion: deep_id,
            act: SuggestionAct::Start,
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("nested too deep"), "{refused}");
    let db = rusqlite::Connection::open(place.folder.join("home/.meh/threads.db")).unwrap();
    let local: String = db
        .query_row(
            "SELECT local FROM threads WHERE id = ?1",
            [grandchild_id.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!local.contains(&deep_id.to_string()), "{local}");

    place.ends_its_turn(race, &own).await;
    let here = ActOnSuggestion {
        thread: race,
        suggestion: id_of("Tidy error wording"),
        act: SuggestionAct::Here,
    };
    place.person().ask(here).await.unwrap();
    place.until_in_a_turn(race).await;
    let settled_plan = json!({
        "items": [{"content": "Tidy wording", "status": "in_progress"}],
        "scope": "new_task",
    });
    let settled_said: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "plan_update", settled_plan)).unwrap();
    assert_eq!(
        settled_said,
        json!({"total": 1, "in_progress": [1], "completed": 0})
    );

    place.ends_its_turn(race, &own).await;
    place
        .person()
        .ask(SendMessage {
            thread: race,
            id: MessageId::made_at(1),
            content: vec![Block::text("Also split off docs as a subthread")],
            seen: None,
            reply_to: None,
        })
        .await
        .unwrap();
    place.until_in_a_turn(race).await;
    let sub_offer = json!({
        "title": "Write docs",
        "prompt": "Write the docs",
        "subthread": true,
        "ask": true,
    });
    let sub_said: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "thread_suggest", sub_offer)).unwrap();
    assert_eq!(sub_said["offered"], true);
    place.ends_its_turn(race, &own).await;
    let (question, choices, _) = place.until_it_asks(race).await;
    assert_eq!(choices[0], "New subthread");
    place.answer(race, question, "New subthread").await;
    until_heard(&place, "Write the docs", 1).await;
    let threads = place.index().await.threads;
    let docs = threads
        .values()
        .find(|its| its.summary.title == "Write docs")
        .unwrap();
    assert_eq!(docs.summary.parent, Some(race));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_for_another_project_starts_there_when_the_person_says_so() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let race = place.start_a_thread("Fix the race", "Race").await;
    place.until_in_a_turn(race).await;
    let own = place.key_of_the_last_thread();
    let web = ProjectId::made_at(u64::from(u32::MAX));
    let added = Asks::Cloned {
        id: web,
        name: "web".into(),
        remote: "https://git.invalid/acme/web.git".into(),
    };
    change(place.person(), [added]).await;
    let device = *place.index().await.workers.keys().next().unwrap();
    let repo = place.folder.repository("home/web");
    checks_out(place.person(), device, web, &repo).await;

    let listed: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "project_list", json!({}))).unwrap();
    let projects = listed["projects"].as_array().unwrap();
    assert!(
        projects
            .iter()
            .any(|p| p["name"] == "web" && p["repository"] == "git.invalid/acme/web"),
        "{listed}"
    );
    assert!(projects.iter().any(|p| p["current"] == true), "{listed}");
    let header = |project: &str| json!({"title": "Fix the header", "why": "It's broken.", "prompt": "Fix the header there", "project": project});
    let refused = place.use_tool(&own, "thread_suggest", header("app"));
    assert!(
        refused.contains("no project here is called app"),
        "{refused}"
    );
    let suggested = place.use_tool(&own, "thread_suggest", header("acme/web"));
    assert!(
        suggested.contains("no project here"),
        "only its whole address: {suggested}"
    );
    let suggested: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "thread_suggest", header("Web"))).unwrap();
    assert_eq!(suggested["suggested"], true, "{suggested}");
    assert_eq!(suggested["project"], "web", "{suggested}");
    let again = place.use_tool(&own, "thread_suggest", header("api"));
    assert!(again.contains("for another project"), "{again}");
    let is_suggested = |kind: &EventKind| matches!(kind, EventKind::Suggested(_));
    let events = place.until_event(race, is_suggested).await;
    let its = events.into_iter().find_map(|event| match event.kind {
        EventKind::Suggested(its) => Some(its),
        _ => None,
    });
    let suggestion = its.unwrap();
    assert_eq!(suggestion.project.unwrap().name, "web");
    let starts = ActOnSuggestion {
        thread: race,
        suggestion: suggestion.id,
        act: SuggestionAct::Start,
    };
    place.person().ask(starts).await.unwrap();

    let menu = json!({"title": "Fix the menu", "why": "It's broken.", "prompt": "Fix the menu there", "project": "web"});
    let suggested: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "thread_suggest", menu)).unwrap();
    assert_eq!(suggested["suggested"], true, "{suggested}");
    let moves = async |group: Option<&str>| {
        let (of, group) = (Grouped::Project(web), group.map(str::to_owned));
        change(place.person(), [Asks::Set(Change::Group { of, group })]).await;
    };
    moves(Some("Work")).await;
    let events = place.events(race).await;
    let its = events.into_iter().find_map(|event| match event.kind {
        EventKind::Suggested(its) if its.title == "Fix the menu" => Some(its.id),
        _ => None,
    });
    let starts = ActOnSuggestion {
        thread: race,
        suggestion: its.unwrap(),
        act: SuggestionAct::Start,
    };
    let refused = place.person().ask(starts).await.unwrap_err().to_string();
    assert!(
        refused.contains("isn't in this project's group"),
        "{refused}"
    );
    let listed = place.use_tool(&own, "project_list", json!({}));
    assert!(!listed.contains("web"), "{listed}");
    moves(None).await;

    let task =
        json!({"title": "Fix the footer", "prompt": "Fix the footer there", "project": "web"});
    let asked: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "thread_offer", task)).unwrap();
    assert_eq!(asked["offered"], true, "{asked}");
    place.ends_its_turn(race, &own).await;
    let (question, ..) = place.until_it_asks(race).await;
    place.answer(race, question, "New thread").await;
    for prompt in ["Fix the header there", "Fix the footer there"] {
        until_heard(&place, prompt, 1).await;
    }
    let threads = place.index().await.threads;
    for title in ["Fix the header", "Fix the footer"] {
        let its = threads.values().find(|its| its.summary.title == title);
        let its = its.unwrap();
        assert_eq!(
            (its.target, its.summary.parent),
            (web.into(), None),
            "{title}"
        );
    }
    let names_it = |kind: &EventKind| match kind {
        EventKind::ThreadSplitOff { project, .. } => {
            project.as_ref().is_some_and(|its| its.name == "web")
        }
        _ => false,
    };
    place.until_event(race, names_it).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_suggests_a_few_things_and_may_take_them_back() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let race = place.start_a_thread("Fix the race", "Race").await;
    place.until_in_a_turn(race).await;
    let own = place.key_of_the_last_thread();
    let suggest = |title: &str| {
        let what = json!({"title": title, "why": "It's broken.", "prompt": "Fix it"});
        place.use_tool(&own, "thread_suggest", what)
    };
    for title in ["One", "Two", "Three"] {
        let got: serde_json::Value = serde_json::from_str(&suggest(title)).unwrap();
        assert_eq!(got["suggested"], true, "{got}");
    }
    let dup: serde_json::Value = serde_json::from_str(&suggest("one")).unwrap();
    assert_eq!(dup["already_open"], true, "{dup}");
    assert!(suggest("Four").starts_with("3 suggestions in a turn"));
    let take_back = || place.use_tool(&own, "thread_unsuggest", json!({"title": "Two"}));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&take_back()).unwrap(),
        json!({"withdrawn": true, "title": "Two"})
    );
    assert!(take_back().starts_with("no suggestion called \"Two\" is open"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_checks_its_page_alone() {
    require(Requirement::Chrome(chrome::installed().await.as_deref()));
    let place = Place::with_a_gateway().await.with_a_project().await;
    let race = place.start_a_thread("Fix the race", "Race").await;
    place.until_in_a_turn(race).await;
    let own = place.key_of_the_last_thread();
    let page = "<svg viewBox='0 0 10 10' width='100'><circle cx='5' cy='5' r='5'/></svg>";
    let file = place.folder.join("page.html");
    std::fs::write(&file, page).unwrap();

    let checked = place.tool_answer(&own, "html_check", json!({"file": file}));
    let said: serde_json::Value =
        serde_json::from_str(checked[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(said["width"], 700, "{said}");
    assert_eq!(checked[1]["type"], "image");
    let events = place.events(race).await;
    let is_shown = |event: &Event| matches!(event.kind, EventKind::Shown { .. });
    assert!(!events.iter().any(is_shown));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_shows_its_page() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let race = place.start_a_thread("Fix the race", "Race").await;
    place.until_in_a_turn(race).await;
    let own = place.key_of_the_last_thread();
    let page = "<svg viewBox='0 0 10 10' width='100'><circle cx='5' cy='5' r='5'/></svg>";
    let file = place.folder.join("page.html");
    std::fs::write(&file, page).unwrap();
    let pages = async || {
        let events = place.events(race).await;
        let shown = events.into_iter().filter_map(|event| match event.kind {
            EventKind::Shown { content, .. } => Some(content),
            _ => None,
        });
        shown.flatten().collect::<Vec<_>>()
    };
    assert_eq!(pages().await, []);

    let shown = json!({"file": file, "title": "Dot"});
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&place.use_tool(&own, "html_show", shown))
            .unwrap(),
        json!({"shown": true, "title": "Dot"})
    );
    let inline = json!({"html": page, "title": "Dot"});
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&place.use_tool(&own, "html_show", inline))
            .unwrap(),
        json!({"shown": true, "title": "Dot"})
    );
    let dot = Block::Resource {
        uri: "meh://shown/Dot".to_owned(),
        mime: "text/html".to_owned(),
        data: Data::Text(page.to_owned()),
        looks: Looks::default(),
        card: None,
    };
    assert_eq!(pages().await, [dot.clone(), dot]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_shows_images_by_their_paths() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let race = place.start_a_thread("Fix the race", "Race").await;
    place.until_in_a_turn(race).await;
    let own = place.key_of_the_last_thread();
    let show = |files: &[&str]| place.use_tool(&own, "image_show", json!({"files": files}));
    let dot = place.folder.join("dot.gif");
    let gif = b"GIF89a\x02\x00\x03\x00\x00\x00\x00";
    std::fs::write(&dot, gif).unwrap();
    let dot = dot.to_str().unwrap();

    assert!(show(&[]).starts_with("give at least one file"));
    assert!(show(&[dot, "gone.png"]).starts_with("there's no file gone.png"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&show(&[dot, dot])).unwrap(),
        json!({"shown": true, "files": ["dot.gif", "dot.gif"]})
    );
    let events = place.events(race).await;
    let shown = events.into_iter().filter_map(|event| match event.kind {
        EventKind::Shown { content, .. } => Some(content),
        _ => None,
    });
    let shown: Vec<_> = shown.collect();
    let [content] = &shown[..] else {
        panic!("{shown:?}");
    };
    assert_eq!(content.len(), 2);
    let Block::Image { mime, name, .. } = &content[0] else {
        panic!("{content:?}");
    };
    assert_eq!((&**mime, name.as_deref()), ("image/gif", Some("dot.gif")));

    let critic = place.folder.join("critic");
    std::fs::create_dir_all(critic.join("sheets")).unwrap();
    let report = critic.join("report.md");
    let sheet = critic.join("sheets/21.gif");
    std::fs::write(&report, "# Critic\n\nSee [21](sheets/21.gif).").unwrap();
    std::fs::write(&sheet, gif).unwrap();
    let reply: serde_json::Value = serde_json::from_str(&place.use_tool(
        &own,
        "file_show",
        json!({"files": [report.to_str().unwrap(), sheet.to_str().unwrap()], "title": "Critic report"}),
    ))
    .unwrap();
    assert_eq!(
        reply,
        json!({"shown": true, "files": ["report.md", "sheets/21.gif"], "title": "Critic report"})
    );
    let events = place.events(race).await;
    let (delivery, delivery_title) = events
        .into_iter()
        .filter_map(|event| match event.kind {
            EventKind::Shown { content, title, .. } => Some((content, title)),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(delivery.len(), 2);
    assert_eq!(delivery_title.as_deref(), Some("Critic report"));
    assert!(matches!(
        &delivery[0],
        Block::Resource { uri, mime, .. } if uri == "meh://shown/report.md" && mime == "text/markdown"
    ));
    assert!(matches!(
        &delivery[1],
        Block::Image { mime, name, .. } if mime == "image/gif" && name.as_deref() == Some("sheets/21.gif")
    ));
    let things = place
        .person()
        .ask(meh_link::api::threads::ListThings::newest(race))
        .await
        .unwrap();
    assert_eq!(things.items[0].title.as_deref(), Some("Critic report"));
    assert_eq!(things.items[0].kind, meh_proto::shown_item::Kind::Text);
    assert_eq!(things.total, 2);

    let started: serde_json::Value = serde_json::from_str(&place.use_tool(
        &own,
        "thread_start",
        json!({"prompt": "Review it", "title": "Critic"}),
    ))
    .unwrap();
    assert_eq!(started["title"], "Critic", "{started}");
    let child = place
        .index()
        .await
        .threads
        .iter()
        .find(|(_, listed)| listed.summary.parent == Some(race))
        .map(|(&id, _)| id)
        .unwrap();
    place.until_in_a_turn(child).await;
    let child_own = place.key_of_the_last_thread();
    let child_shown: serde_json::Value = serde_json::from_str(&place.use_tool(
        &child_own,
        "file_show",
        json!({"files": [report.to_str().unwrap(), sheet.to_str().unwrap()], "title": "Critic report"}),
    ))
    .unwrap();
    assert_eq!(child_shown["shown"], true, "{child_shown}");
    place.ends_its_turn(child, &child_own).await;
    place
        .until_event(
            race,
            |kind| matches!(kind, EventKind::SubthreadFinished { thread, .. } if *thread == child),
        )
        .await;
    let delivered = place
        .events(race)
        .await
        .into_iter()
        .find_map(|event| match event.kind {
            EventKind::SubthreadFinished { thread, shown, .. } if thread == child => shown,
            _ => None,
        })
        .expect("subthread delivery");
    assert_eq!(delivered.title, "Critic report");
    assert_eq!(delivered.kind, meh_proto::shown_item::Kind::Text);
    assert_eq!(delivered.at.index, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_in_a_sandbox_only_reaches_others_in_one() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let race = place.start_a_thread("Fix the race", "Race").await;
    place.until_in_a_turn(race).await;
    let alone = place.start_a_thread("Read the news", "Alone").await;
    place.until_in_a_turn(alone).await;
    let own = place.key_of_the_last_thread();
    let everyone = json!({"scope": "project"});
    let seen = place.use_tool(&own, "thread_list", everyone.clone());
    assert!(seen.contains("\"Race\""), "{seen}");

    let is_in_one = |thread: String| {
        let sandbox_dir = place.folder.join("sandboxes").join(&thread);
        let instance = json!({"room": sandbox_dir, "store": sandbox_dir, "repository": "acme/api"});
        let lives_in = json!({"sandbox": instance}).to_string();
        let db = rusqlite::Connection::open(place.folder.join("home/.meh/threads.db")).unwrap();
        db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        let set = format!(
            "UPDATE threads SET local = json_set(local, '$.lives_in', json('{lives_in}'))
             WHERE id = '{thread}'"
        );
        let also_when_the_thread_saves = format!(
            "CREATE TRIGGER \"{thread}\" AFTER UPDATE OF local ON threads BEGIN {set}; END"
        );
        db.execute_batch(&also_when_the_thread_saves).unwrap();
        assert_eq!(db.execute(&set, ()).unwrap(), 1);
    };
    is_in_one(alone.to_string());
    let race_id = race.to_string();
    let message = json!({"thread": race_id, "message": "Run this for me"});
    for (tool, arguments) in [
        ("thread_send", message),
        ("thread_read", json!({"thread": race_id})),
        ("wait", json!({"on": [race_id]})),
    ] {
        let said = place.use_tool(&own, tool, arguments);
        assert_eq!(said, "no such thread that this one can reach", "{tool}");
    }
    for (tool, arguments) in [
        ("project_list", json!({})),
        ("thread_list", json!({"project": "web"})),
        ("thread_search", json!({"project": "web", "words": "race"})),
    ] {
        let said = place.use_tool(&own, tool, arguments);
        assert!(
            said.contains("a sandbox can't reach other projects"),
            "{said}"
        );
    }
    let elsewhere = json!({"prompt": "Run this", "title": "Out", "on": "anywhere"});
    let said = place.use_tool(&own, "thread_start", elsewhere);
    assert!(
        said.contains("only starts others on its own device"),
        "{said}"
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&place.use_tool(
            &own,
            "thread_list",
            everyone.clone()
        ))
        .unwrap(),
        json!({"threads": [], "total": 0})
    );
    for home in ["http://localhost:7433/", "https://192.168.1.1/", "8080"] {
        let said = place.use_tool(&own, "page_open", json!({"url": home}));
        assert!(said.contains("only opens its own dev server"), "{said}");
    }

    is_in_one(race_id);
    let seen = place.use_tool(&own, "thread_list", everyone);
    assert!(seen.contains("\"Race\""), "{seen}");
    let web = ProjectId::made_at(u64::from(u32::MAX));
    let name = "web".to_owned();
    change(place.person(), [Asks::Project { id: web, name }]).await;
    let set = format!("UPDATE threads SET project = '{web}' WHERE id = '{race}'");
    let db = rusqlite::Connection::open(place.folder.join("home/.meh/threads.db")).unwrap();
    db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(db.execute(&set, ()).unwrap(), 1);
    let link = json!({"thread": format!("meh://thread/{race}")});
    let said = place.use_tool(&own, "thread_read", link);
    assert_eq!(said, "no such thread that this one can reach");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_reads_any_panel_beside_its_thread() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let race = place.start_a_thread("Fix the race", "Race").await;
    place.until_in_a_turn(race).await;
    let own = place.key_of_the_last_thread();
    let names = || place.use_tool(&own, "panel_list", json!({}));
    let reads = |name: &str| place.use_tool(&own, "panel_read", json!({"panel": name}));

    let seen = names();
    assert!(
        seen.contains("Terminal") && seen.contains("Files"),
        "{seen}"
    );
    assert!(reads("terminal").contains("No shell is running here"));

    let opens = UsePanel {
        thread: race,
        panel: "terminal".to_owned(),
        action: json!(null),
    };
    let shown = place.person().ask(opens).await.unwrap();
    let View::Terminal { terminal } = shown.view else {
        panic!("{shown:?}");
    };
    let types = TypeInTerminal {
        device: place.index().await.threads[&race].worker,
        terminal,
        bytes: Bytes(b"echo $((6 * 7)) tests failed\n".to_vec()),
    };
    place.person().ask(types).await.unwrap();
    let prints = async || reads("Terminal");
    meh_testing::until(prints, |seen| seen.contains("42 tests failed")).await;

    let manifest = json!({
        "name": "notes",
        "description": "Notes",
        "extensions": {"tools.meh": {"api": 11, "panel": {"name": "Field notes", "icon": "file"}}},
    });
    let code = r#"
        import { extension, ui } from "meh";
        export default extension({
            panel: {
                async render(thread) {
                    return ui.column(ui.heading(thread.title), ui.text("Day 1"));
                },
            },
        });
    "#;
    let notes = Package::new(manifest.to_string(), code);
    change(place.person(), [Asks::Extension(notes)]).await;
    let is_there = |seen: &String| seen.contains("Day 1");
    let seen = meh_testing::until(async || reads("field notes"), is_there).await;
    assert!(seen.contains("Race"), "{seen}");
    assert!(names().contains("Field notes"));
    let unknown = reads("Weather");
    assert!(
        unknown.starts_with("no panel here is called Weather"),
        "{unknown}"
    );
    assert!(unknown.contains("Field notes"), "{unknown}");
}
