use super::*;

#[test]
fn a_locked_phone_sends_answers_and_shows_nothing_until_its_you() {
    let (mut bench, thread, question) = locked();
    let answer = json!({
        "ask": "answer", "thread": thread, "question": question, "text": "Yes",
    });
    for ask in [
        answer.clone(),
        json!({"ask": "say", "thread": thread, "text": "Delete it"}),
        json!({"ask": "tell", "thread": thread, "command": {"do": "archive"}}),
        json!({"ask": "choose_lock", "on": false}),
        json!({"ask": "forget"}),
    ] {
        bench.ask(ask.clone());
        let heard = bench.heard();
        let reply = heard.iter().find(|said| said["heard"] == "reply");
        assert_eq!(reply.expect("a reply")["error"], "meh is locked", "{ask}");
    }
    assert_eq!(bench.actor.board.waiting(), 0);
    assert!(!bench.actor.board.answers().is_going(question));

    bench.ask(json!({"ask": "unlock"}));
    bench.ask(answer);
    assert!(bench.actor.board.answers().is_going(question));
}

#[test]
fn what_someone_taps_in_a_locked_conversation_isnt_done_once_its_you() {
    let (mut bench, thread, question) = locked();
    let answer = json!({"call": "answer", "question": question, "text": "Yes"});
    says(&mut bench, thread, answer.clone());
    bench.ask(json!({"ask": "unlock"}));
    assert!(!bench.actor.board.answers().is_going(question));
    says(&mut bench, thread, answer);
    assert!(bench.actor.board.answers().is_going(question));
}

#[test]
fn what_waits_for_you_is_answered_if_the_phone_leaves_its_gateway_first() {
    let (mut bench, thread, _) = locked();
    bench.ask(json!({"ask": "open", "thread": thread}));
    bench.ask(json!({"ask": "served", "path": "/nothing"}));
    assert!(bench.heard().is_empty());
    bench.actor.finished(Done::Forgot(None));
    let heard = bench.heard().into_iter();
    let replies: Vec<_> = heard.filter(|said| said["heard"] == "reply").collect();
    let left = json!("This phone left its gateway");
    assert_eq!(replies.len(), 2);
    assert!(replies.iter().all(|said| said["error"] == left));
    assert!(bench.actor.lock.waits.is_empty());
}

#[test]
fn a_page_that_loads_while_its_locked_is_ready_once_its_you() {
    let (mut bench, ..) = locked();
    bench.ask(json!({"ask": "page_said", "said": {"call": "ready"}}));
    assert!(!bench.heard().iter().any(|said| said["heard"] == "page"));
    bench.ask(json!({"ask": "unlock"}));
    bench.last_told("start");
}

#[test]
fn a_thread_opened_while_its_locked_shows_once_its_you() {
    let (mut bench, shown, _) = locked();
    let wanted = bench.thread(None);
    bench.ask(json!({"ask": "open", "thread": wanted}));
    assert_eq!(bench.actor.page.thread(), Some(shown));
    bench.ask(json!({"ask": "unlock"}));
    assert_eq!(bench.actor.page.thread(), Some(wanted));
}

#[test]
fn a_link_and_a_search_from_while_its_locked_go_on_once_its_you() {
    let (mut bench, ..) = locked();
    let old = ThreadId::made_at(9);
    bench.ask(json!({"ask": "open_link", "url": meh_client::link_to(old)}));
    bench.ask(json!({"ask": "jump", "typed": "login"}));
    let went_on = |bench: &Bench| {
        let heard = bench.heard().into_iter();
        let heard = heard.map(|said| said["heard"].clone());
        let mut of_them = heard.filter(|what| what == "go" || what == "found");
        [of_them.next(), of_them.next()]
    };
    assert_eq!(went_on(&bench), [None, None]);
    bench.ask(json!({"ask": "unlock"}));
    assert_eq!(went_on(&bench), [Some(json!("go")), Some(json!("found"))]);
}

#[test]
fn a_sign_in_you_left_meh_for_and_what_loads_meanwhile_wait_until_its_you() {
    let (mut bench, thread, _) = locked();
    let on = bench.gateway();
    let asks = [
        json!({"ask": "start_agent_sign_in", "device": on, "harness": "nothing"}),
        json!({"ask": "end_agent_sign_in"}),
        json!({"ask": "finish_chat_gpt_sign_in", "device": on, "back": "?code=1"}),
        json!({"ask": "picture", "thread": thread, "path": "a.png"}),
        json!({"ask": "frame", "path": "/nothing"}),
        json!({"ask": "served", "path": "/nothing"}),
    ];
    for ask in &asks {
        bench.ask(ask.clone());
    }
    assert_eq!(bench.heard(), [json!(null); 0], "nothing is refused");
    assert_eq!(bench.actor.lock.waits.len(), asks.len());
    bench.ask(json!({"ask": "unlock"}));
    assert!(bench.actor.lock.waits.is_empty());
    let replies = |said: &Value| said["heard"] == "reply" && said["error"] != "meh is locked";
    assert!(bench.heard().iter().filter(|said| replies(said)).count() > 1);
}

#[test]
fn a_locked_phone_in_front_reads_nothing_for_you() {
    let (mut bench, ..) = locked();
    bench.ask(json!({"ask": "in_front"}));
    assert!(!bench.actor.is_looked_at());
    bench.ask(json!({"ask": "unlock"}));
    assert!(bench.actor.is_looked_at());
}

#[test]
fn a_lock_is_offered_once_its_paired_and_only_until_you_choose() {
    let last = |bench: &Bench| {
        let heard = bench.heard();
        heard.into_iter().rfind(|said| said["heard"] == "lock")
    };
    let mut bench = bench();
    bench.actor.lock = Lock::load(crate::lock::file(&bench.home));
    bench.actor.tell_lock();
    assert_eq!(last(&bench).expect("it's told")["is_unasked"], true);
    bench.ask(json!({"ask": "choose_lock", "on": false}));
    let chosen = json!({"heard": "lock", "is_on": false, "is_locked": false, "is_unasked": false});
    assert_eq!(last(&bench), Some(chosen));
    bench.ask(json!({"ask": "covered", "on": false}));
    assert_eq!(last(&bench), None, "it's only told when it changes");
}
