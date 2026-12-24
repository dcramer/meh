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
        "title": "The skill ship was changed", "icon": "files", "did": "Put back",
        "on": DeviceId::made_at(1),
    }});
    let flag: meh_link::api::flags::FlagEntry = serde_json::from_value(flag).unwrap();
    bench.actor.board.index.beneath(|index| {
        index.notifications.flags = vec![flag];
    });
    let view = viewed(&mut bench);
    let line = &view["unread"][0];
    assert_eq!(
        (&line["icon"], &line["in_short"]),
        (&json!("file-diff"), &json!("Put back"))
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
    bench.actor.flush();
    let heard = bench.heard();
    let view = heard.iter().find(|said| said["heard"] == "view");
    let words = view.expect("a view")["history"]["ends_with"].as_str();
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
