use super::*;

fn told_it_finished(bench: &mut Bench) {
    let thread = bench.thread(None);
    let is = json!({
        "id": "one", "thread": thread, "at_ms": 1, "came_ms": 1, "what": {"is": "finished"},
    });
    let is = serde_json::from_value(is).expect("a notification");
    bench.actor.board.index.beneath(|index| {
        let listed = index.threads.get_mut(&thread).expect("it's there");
        listed.summary.unread = Some(1);
        index.notifications.unread.insert(thread, is);
    });
}

#[test]
fn reading_a_notification_shows_at_once_and_stays_when_the_gateway_is_away() {
    let mut bench = bench();
    told_it_finished(&mut bench);
    assert_eq!(viewed(&mut bench)["unread"][0]["icon"], "circle-check");
    bench.ask(json!({"ask": "read_notifications", "ids": ["one"]}));
    assert_eq!(viewed(&mut bench)["unread"], json!([]));
    bench.happens();
    bench.flush();
    assert!(bench.actor.board.index.notifications.unread.is_empty());
}

#[test]
fn clearing_every_notification_shows_at_once() {
    let mut bench = bench();
    told_it_finished(&mut bench);
    bench.ask(json!({"ask": "history", "on": true}));
    let history = &viewed(&mut bench)["history"];
    assert_eq!(history["days"][0]["lines"][0]["id"], "one");
    assert_eq!(history["can_clear"], true);
    bench.ask(json!({"ask": "clear_notifications", "ids": ["one"]}));
    let view = viewed(&mut bench);
    assert_eq!(view["unread"], json!([]));
    assert_eq!(view["history"]["days"], json!([]));
    assert_eq!(view["history"]["can_clear"], false);
}

#[test]
fn a_security_entry_opens_and_is_read_with_one_tap() {
    let mut bench = bench();
    let flag = json!({"id": "a", "at_ms": 5, "times": 1, "flag": {
        "title": "The skill ship was changed", "icon": "files", "did": "Restored",
        "on": DeviceId::made_at(1),
    }});
    let flag: meh_link::api::flags::FlagEntry = serde_json::from_value(flag).unwrap();
    bench.actor.board.index.beneath(|index| {
        index.notifications.flags = vec![flag];
    });
    let view = viewed(&mut bench);
    let line = &view["unread"][0];
    assert_eq!(
        (&line["icon"], &line["security"]["summary"]),
        (&json!("file-diff"), &json!("Restored"))
    );
    assert_eq!(line["takes_a_click"], true);
    bench.ask(json!({"ask": "history", "on": true, "security": true}));
    assert_eq!(viewed(&mut bench)["history"]["is_security"], true);
    bench.ask(json!({"ask": "turn_security", "entry": "a"}));
    assert_eq!(viewed(&mut bench)["unread"], json!([]));
}

#[test]
fn a_page_thats_open_says_so_when_the_gateway_goes_away() {
    let mut bench = bench();
    let index = Box::default();
    bench.actor.told(Told::News(News::All { index }));
    bench.ask(json!({"ask": "history", "on": true}));
    bench.actor.flush();
    bench.heard();
    bench.actor.told(Told::Offline("nothing answered".into()));
    assert!(bench.actor.dirty);
    let view = viewed(&mut bench);
    let words = view["history"]["ends_with"].as_str();
    assert!(words.is_some_and(|words| words.starts_with("Can't reach ")));
}

#[test]
fn an_alert_offers_only_the_choices_of_what_its_thread_asks_now() {
    let mut bench = bench();
    let question = QuestionId::made_at(1);
    let thread = bench.thread(Some(question));
    let mut alerts = |change: fn(&mut Summary)| {
        bench.actor.board.index.beneath(|index| {
            let listed = index.threads.get_mut(&thread).expect("it's there");
            listed.changes(change);
        });
        bench.actor.told(Told::News(News::Alert {
            thread,
            why: Why::NeedsYou,
            text: "Which?".into(),
            threads: vec![],
        }));
        let heard = bench.heard().into_iter();
        let mut alerts = heard.filter(|said| said["heard"] == "alert");
        let alert = alerts.next().expect("it's heard at once");
        ["question", "choices"].map(|what| alert[what].clone())
    };
    let choices = |it: &mut Summary| it.choices = vec!["Now".into()];
    let asks = [json!(question), json!(["Now"])];
    assert_eq!(alerts(choices), asks);
    let signed_out = |it: &mut Summary| it.sign_in = Some("Sign in".into());
    assert_eq!(alerts(signed_out), [json!(null), json!([])]);
    let out_of_turns = |it: &mut Summary| {
        (it.sign_in, it.question) = (None, None);
        it.waits_for_you = Some(WaitsForYou::OutOfTurns);
    };
    assert_eq!(alerts(out_of_turns), [json!(null), json!([])]);
}

#[test]
fn threads_that_finished_together_are_one_alert_about_all_of_them() {
    let mut bench = bench();
    let threads = [1, 2].map(ThreadId::made_at);
    bench.actor.told(Told::News(News::Alert {
        thread: threads[0],
        why: Why::Finished,
        text: "Fix it, Try it".into(),
        threads: threads.to_vec(),
    }));
    let heard = bench.heard();
    let alert = heard.iter().find(|said| said["heard"] == "alert");
    let alert = alert.expect("it's heard");
    assert_eq!(alert["threads"], json!(threads));
    assert_eq!(alert["title"], "2 threads finished");
    assert_eq!(alert["text"], "Fix it, Try it");
}

#[test]
fn an_alert_flushes_unread_before_ringing() {
    let mut bench = bench();
    let question = QuestionId::made_at(1);
    let thread = bench.thread(Some(question));
    let note = meh_link::api::notifications::Notification {
        id: "n1".into(),
        thread,
        what: meh_link::api::notifications::Happened::NeedsYou {
            text: "Which?".into(),
            sign_in: false,
        },
        at_ms: 1,
        came_ms: 1,
        read_ms: None,
    };
    bench.actor.told(Told::News(News::Notified {
        thread,
        notification: Some(Box::new(note)),
    }));
    bench.actor.settle();
    bench.actor.told(Told::News(News::Alert {
        thread,
        why: Why::NeedsYou,
        text: "Which?".into(),
        threads: vec![],
    }));
    let heard = bench.heard();
    let view_at = heard
        .iter()
        .position(|said| {
            said["heard"] == "view"
                && said["unread"]
                    .as_array()
                    .is_some_and(|all| all.iter().any(|row| row["thread"] == json!(thread)))
        })
        .expect("a view with the unread notification");
    let alert_at = heard
        .iter()
        .position(|said| said["heard"] == "alert")
        .expect("the alert");
    assert!(view_at < alert_at, "view must arrive before alert");
}

fn permission() -> (Bench, ThreadId, meh_proto::id::PermissionId) {
    let mut bench = bench();
    bench.ask(json!({"ask": "mock", "scenario": "permissions", "instant": true}));
    let news = bench.actor.news.as_mut().unwrap();
    let told = bench
        .actor
        .runtime
        .block_on(meh_testing::soon(news.news.recv()));
    bench.actor.told(told.unwrap());
    let title = "Add Postgres from acme/tools?";
    let index = &bench.actor.board.index;
    let (&id, request) = index
        .permissions
        .iter()
        .find(|(_, it)| it.title == title)
        .unwrap();
    let thread = request.thread;
    (bench, thread, id)
}

#[test]
fn a_permission_names_what_needs_you_and_never_offers_notification_answers() {
    let (mut bench, thread, id) = permission();
    let row = bench.actor.board.permission(id).unwrap();
    let title = row.title.as_str();
    assert!(row.can_decline && !row.can_review);
    assert_eq!(
        row.where_to_answer.as_deref(),
        Some(meh_client::permissions::APPROVE_ELSEWHERE)
    );

    let view = viewed(&mut bench);
    let sections = view["sections"].as_array().unwrap().iter();
    let mut rows = sections.flat_map(|section| section["rows"].as_array().unwrap());
    let row = rows.find(|row| row["thread"] == json!(thread)).unwrap();
    assert_eq!(row["state"], "needs_you");
    assert_eq!(row["asks"], title);
    assert!(
        row["aloud"]
            .as_str()
            .unwrap()
            .ends_with(&format!("needs you, {title}"))
    );
    assert!(view["waiting"].as_array().unwrap().contains(&json!(thread)));
    assert_eq!(view["news"], "needs_you");
    let mut unread = view["unread"].as_array().unwrap().iter();
    let line = unread.find(|line| line["thread"] == json!(thread)).unwrap();
    assert_eq!(line["words"], title);
    assert!(line["aloud"].as_str().unwrap().contains(title));

    bench.actor.board.index.beneath(|index| {
        let listed = index.threads.get_mut(&thread).unwrap();
        listed.summary.question = Some(QuestionId::made_at(1));
        listed.summary.choices = vec!["Yes".into(), "No".into()];
    });
    bench.actor.told(Told::News(News::Alert {
        thread,
        why: Why::NeedsYou,
        text: title.into(),
        threads: vec![thread],
    }));
    let heard = bench.heard();
    let alert = heard.iter().find(|said| said["heard"] == "alert").unwrap();
    assert_eq!(alert["threads"], json!([thread]));
    assert_eq!(alert["text"], title);
    assert_eq!(alert["question"], Value::Null);
    assert_eq!(alert["choices"], json!([]));
}

#[test]
fn only_the_open_unlocked_conversation_can_decline_even_offline() {
    let (mut bench, thread, permission) = permission();
    bench.show(thread);
    let decline = json!({"call": "declinePermission", "permission": permission});
    let review = json!({"call": "reviewPermission", "permission": permission});
    says(&mut bench, thread, review);
    bench.ask(json!({"ask": "open_link", "url": format!("meh://thread/{thread}")}));
    bench.ask(json!({"ask": "page_said", "of": "html", "said": decline}));
    bench.ask(json!({"ask": "choose_lock", "on": true}));
    bench.ask(json!({"ask": "lock"}));
    says(&mut bench, thread, decline.clone());
    bench.ask(json!({"ask": "unlock"}));
    let can_decline = |bench: &Bench| {
        bench
            .actor
            .board
            .permission(permission)
            .is_some_and(|row| row.can_decline)
    };
    assert!(can_decline(&bench));
    bench.actor.mock.as_ref().unwrap().go_offline("away");
    bench.actor.told(Told::Offline("away".into()));
    says(&mut bench, thread, decline);
    assert!(!can_decline(&bench));
}
