use super::*;
use meh_link::api::{Report, order};
use std::collections::BTreeMap;

#[tokio::test]
async fn two_waits_that_end_at_once_tell_the_same_news_once() {
    let its = Family::new().await;
    let (far, other) = (ThreadId::made_at(7), ThreadId::made_at(8));
    let one = wait_for(Awaited::Threads { threads: vec![far] });
    let both = wait_for(Awaited::Threads {
        threads: vec![far, other],
    });
    let ids = [one.id, both.id];
    for wait in [one, both] {
        its.worker().wait(its.parent, wait).await.unwrap();
    }
    its.worker()
        .put_news(from_elsewhere(far, its.parent, Some(5)), None)
        .unwrap();
    its.hears(1).await;
    let ended = are_over(&ids, &[(far, 5), (other, 9)]);
    its.worker().know(its.parent, ended).await.unwrap();
    its.world.until_heard(its.parent, 2).await;
    let heard = its.world.crowd.heard_by(its.parent).pop().unwrap();
    assert_eq!(heard.matches("subthread \"Far\"").count(), 1, "{heard}");
}

#[tokio::test]
async fn an_older_device_tells_again_after_a_wait_that_took_in_its_first_news() {
    let its = Family::new().await;
    let far = ThreadId::made_at(7);
    let wait = wait_for(Awaited::Threads { threads: vec![far] });
    let id = wait.id;
    its.worker().wait(its.parent, wait).await.unwrap();
    let news = || from_elsewhere(far, its.parent, None);
    its.worker().put_news(news(), None).unwrap();
    its.hears(1).await;
    let ended = are_over(&[id], &[(far, 5)]);
    its.worker().know(its.parent, ended).await.unwrap();
    its.world.until_heard(its.parent, 2).await;
    its.world.ends(HERE, its.parent, "Parent").await;

    let again = Finished {
        summary: "it went on, and this is new".into(),
        ..news()
    };
    its.worker().put_news(again, None).unwrap();
    its.hears(2).await;
    let words = its.next_words_to(its.parent).await;
    assert!(words.contains("this is new"), "{words}");
}

#[tokio::test]
async fn a_woken_subthread_in_line_isnt_over() {
    let its = Family::new().await;
    its.world.tell(HERE, its.parent, "carry on").await;
    its.ends().await;
    its.hears(1).await;
    its.worker().set_most_turns(Some(1)).unwrap();
    let woken = its.worker().wake(its.child, "The checks failed.".into());
    woken.await.unwrap();
    let tools = Tools::new();
    tools.connect(its.world.devices[HERE].clone());
    let threads = json!({"for": "threads", "threads": [its.child]});
    let answer = tools.run(its.parent, "wait", threads).await.unwrap();
    let summary = its.worker().summary(its.child).unwrap();
    assert!(summary.goes_on_by_itself(), "it's in line: {answer:?}");
}

#[tokio::test]
async fn a_wait_for_two_ends_when_one_needs_someone_to_resume_it() {
    let its = Family::new().await;
    let slow = its.world.thread(HERE, "Slow", Some(its.parent)).await;
    let tools = Tools::new();
    tools.connect(its.world.devices[HERE].clone());
    let both = json!({"for": "threads", "threads": [its.child, slow]});
    tools.run(its.parent, "wait", both).await.unwrap();
    its.says(EventKind::Paused {
        window: String::new(),
        until_ms: u64::MAX,
        auto_resume: false,
        tries_again: false,
        cut_off: None::<CutOff>,
    });
    its.says(turn_ends(TurnEnd::Interrupted));
    let news = its.hears(1).await;
    assert!(news[0].1, "{news:?}");
    its.world.until_heard(its.parent, 2).await;
}

#[tokio::test]
async fn a_wait_for_two_ends_when_one_has_no_turns_left() {
    let its = Family::new().await;
    let slow = its.world.thread(HERE, "Slow", Some(its.parent)).await;
    its.ends().await;
    for turn in 0..8 {
        let woken = its.worker().wake(its.child, "Checks failed.".into());
        woken.await.unwrap();
        its.world.until_heard(its.child, turn + 2).await;
        its.ends().await;
    }
    let tools = Tools::new();
    tools.connect(its.world.devices[HERE].clone());
    let both = json!({"for": "threads", "threads": [its.child, slow]});
    tools.run(its.parent, "wait", both).await.unwrap();
    let is_waiting = || !its.worker().summary(its.parent).unwrap().waits.is_empty();
    assert!(is_waiting(), "nothing needs anyone yet");
    let woken = its.worker().wake(its.child, "Checks failed.".into());
    woken.await.unwrap();
    its.world.until_heard(its.parent, 2).await;
    let heard = its.world.crowd.heard_by(its.parent).pop().unwrap();
    assert!(heard.contains("You were waiting for"), "{heard}");
}

#[tokio::test]
async fn a_wait_for_two_goes_on_when_what_one_needed_was_answered_since() {
    let its = Family::new().await;
    let slow = its.world.thread(HERE, "Slow", Some(its.parent)).await;
    its.world.tell(HERE, its.parent, "carry on").await;
    let asked = its
        .worker()
        .ask_user(its.child, "Blue or green?".into(), vec![], None);
    asked.await.unwrap();
    its.ends().await;
    its.world.tell(HERE, its.child, "Blue").await;
    its.ends().await;
    its.hears(2).await;
    let tools = Tools::new();
    tools.connect(its.world.devices[HERE].clone());
    let both = json!({"for": "threads", "threads": [its.child, slow]});
    let answer = tools.run(its.parent, "wait", both).await.unwrap();
    let summary = its.worker().summary(its.parent).unwrap();
    assert_eq!(summary.waits.len(), 1, "nothing needs anyone: {answer:?}");
}

#[tokio::test]
async fn what_was_said_for_an_earlier_wait_doesnt_end_a_new_one() {
    let its = Family::new().await;
    let far = ThreadId::made_at(7);
    let both = wait_for(Awaited::Threads {
        threads: vec![its.child, far],
    });
    let (earlier, now) = (WaitId::made_at(1), both.id);
    its.worker().wait(its.parent, both).await.unwrap();
    its.ends().await;
    let (session, mut answers) = its.world.devices[HERE].open(None);
    let mut says = async |waits, are| {
        let thread = its.parent;
        let order = order::Order {
            id: 1,
            device: None,
            traceparent: None,
            what: order::Others { thread, waits, are }.into(),
        };
        session.take(order).await;
        while !matches!(answers.recv().await.unwrap(), Report::Answer { .. }) {}
        meh_testing::comes_to_rest().await;
    };
    let waits = || its.worker().summary(its.parent).unwrap().waits.len();
    says(vec![earlier], [(far, None)].into()).await;
    assert_eq!(waits(), 1, "that was about another wait");
    says(vec![now], BTreeMap::new()).await;
    assert_eq!(waits(), 1, "nobody knows yet how the other one is");
    says(vec![now], [(far, None)].into()).await;
    its.world.until("the wait is over", || waits() == 0).await;
}
