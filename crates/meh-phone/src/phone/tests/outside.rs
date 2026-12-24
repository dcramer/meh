use super::*;

fn answers(thread: ThreadId, question: QuestionId, text: &str) -> Value {
    json!({"ask": "answer", "thread": thread, "question": question, "text": text})
}

#[test]
fn an_old_notification_never_answers_what_the_thread_asks_now() {
    let mut bench = bench();
    let (before, now) = (QuestionId::made_at(1), QuestionId::made_at(2));
    let thread = bench.thread(Some(now));
    bench.ask(answers(thread, before, "Yes"));
    assert!(!bench.actor.board.answers().is_going(now));
    assert_eq!(bench.typed(&thread.to_string()), Some("Yes"));
    bench.ask(json!({"ask": "answer", "thread": thread, "text": "No"}));
    assert!(!bench.actor.board.answers().is_going(now), "it can't tell");
}

#[test]
fn an_answer_from_a_notification_that_failed_is_in_the_composer() {
    let mut bench = bench();
    let question = QuestionId::made_at(1);
    let thread = bench.thread(Some(question));
    let key = thread.to_string();
    bench.ask(answers(thread, question, "Yes"));
    assert_eq!(bench.typed(&key), None);
    bench.ask(answers(thread, question, "No"));
    assert_eq!(bench.typed(&key), Some("No"), "one at a time");
    bench.cant_answer(thread);
    assert_eq!(bench.typed(&key), Some("Yes\n\nNo"));
}

#[test]
fn an_answer_from_a_notification_leaves_what_you_were_writing() {
    let mut bench = bench();
    let question = QuestionId::made_at(1);
    let thread = bench.thread(Some(question));
    let key = thread.to_string();
    bench.ask(json!({"ask": "draft", "key": key, "text": "Yes, and more"}));
    bench.ask(answers(thread, question, "Yes"));
    assert!(bench.actor.board.answers().is_going(question));
    assert_eq!(bench.typed(&key), Some("Yes, and more"));
}

#[test]
fn an_answer_to_a_phone_that_sleeps_wakes_it_and_waits_until_its_back() {
    let mut bench = bench();
    let _inside = bench._runtime.handle().clone();
    let question = QuestionId::made_at(1);
    let thread = bench.thread(Some(question));
    bench.ask(json!({"ask": "in_back"}));
    bench.ask(json!({"ask": "falls_asleep"}));
    bench.ask(answers(thread, question, "Yes"));
    assert!(bench.actor.news.is_some(), "it listens again");
    assert!(!bench.actor.board.answers().is_going(question));
    let index = Box::new(bench.actor.board.index.clone());
    bench.actor.told(Told::News(News::All { index }));
    assert!(bench.actor.board.answers().is_going(question));
}

fn just_started() -> (Bench, ThreadId, QuestionId, Told) {
    let mut bench = bench();
    let question = QuestionId::made_at(1);
    let thread = bench.thread(Some(question));
    let index = Box::new(bench.actor.board.index.clone());
    bench.actor.board.hears(News::All {
        index: Box::default(),
    });
    bench.actor.has_synced = false;
    bench.actor.standing = Standing::Connecting;
    (bench, thread, question, Told::News(News::All { index }))
}

#[test]
fn an_answer_to_a_phone_that_just_started_goes_once_it_knows_the_question() {
    let (mut bench, thread, question, all) = just_started();
    let key = thread.to_string();
    bench.ask(answers(thread, question, "Yes"));
    assert!(!bench.heard().iter().any(|said| said["heard"] == "reply"));
    let kept = bench.on_disk(&key);
    assert_eq!(
        kept.as_deref(),
        Some("Yes"),
        "it's kept if the phone stops here"
    );
    bench.actor.told(Told::Offline("no network".into()));
    assert!(!bench.actor.board.answers().is_going(question));
    bench.actor.told(all);
    assert!(bench.actor.board.answers().is_going(question));
    assert_eq!(bench.typed(&key), None);
}

#[test]
fn an_answer_that_waited_is_yours_to_send_if_its_no_longer_asked_or_you_changed_it() {
    let (mut bench, thread, _, all) = just_started();
    let key = thread.to_string();
    bench.ask(answers(thread, QuestionId::made_at(9), "Yes"));
    bench.actor.told(all);
    assert_eq!(bench.typed(&key), Some("Yes"));
    let heard = bench.heard();
    let reply = heard.iter().find(|said| said["heard"] == "reply");
    assert!(reply.expect("a reply")["error"].is_string());

    let (mut bench, thread, question, all) = just_started();
    let key = thread.to_string();
    bench.ask(answers(thread, question, "Yes"));
    bench.ask(json!({"ask": "draft", "key": key, "text": "No"}));
    bench.actor.told(all);
    assert!(!bench.actor.board.answers().is_going(question));
    assert_eq!(bench.typed(&key), Some("No"));
}
