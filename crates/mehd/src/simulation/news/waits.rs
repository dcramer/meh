use super::*;
use meh_link::api::{Report, gateway_rpc};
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
    its.simulation.until_delivered(its.parent, 2).await;
    let delivered = its
        .simulation
        .runtime
        .delivered_to(its.parent)
        .pop()
        .unwrap();
    assert_eq!(
        delivered.matches("subthread \"Far\"").count(),
        1,
        "{delivered}"
    );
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
    its.simulation.until_delivered(its.parent, 2).await;
    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;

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
    its.simulation
        .tell(LOCAL_DEVICE, its.parent, "carry on")
        .await;
    its.ends().await;
    its.hears(1).await;
    its.worker().set_most_turns(Some(1)).unwrap();
    let woken = its.worker().wake(its.child, "The checks failed.".into());
    woken.await.unwrap();
    let tools = Tools::new();
    tools.connect(its.simulation.devices[LOCAL_DEVICE].clone());
    let threads = json!({"on": [its.child]});
    let answer = tools.run(its.parent, "wait", threads).await.unwrap();
    let summary = its.worker().summary(its.child).unwrap();
    assert!(summary.goes_on_by_itself(), "it's in line: {answer:?}");
}

#[tokio::test]
async fn a_wait_for_two_ends_when_one_needs_someone_to_resume_it() {
    let its = Family::new().await;
    let slow = its
        .simulation
        .thread(LOCAL_DEVICE, "Slow", Some(its.parent))
        .await;
    let tools = Tools::new();
    tools.connect(its.simulation.devices[LOCAL_DEVICE].clone());
    let both = json!({"on": [its.child, slow]});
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
    its.simulation.until_delivered(its.parent, 2).await;
}

#[tokio::test]
async fn a_wait_for_two_goes_on_when_what_one_needed_was_answered_since() {
    let its = Family::new().await;
    let slow = its
        .simulation
        .thread(LOCAL_DEVICE, "Slow", Some(its.parent))
        .await;
    its.simulation
        .tell(LOCAL_DEVICE, its.parent, "carry on")
        .await;
    let asked = its
        .worker()
        .ask_user(its.child, "Blue or green?".into(), vec![], None);
    asked.await.unwrap();
    its.ends().await;
    its.simulation.tell(LOCAL_DEVICE, its.child, "Blue").await;
    its.ends().await;
    its.hears(2).await;
    let tools = Tools::new();
    tools.connect(its.simulation.devices[LOCAL_DEVICE].clone());
    let both = json!({"on": [its.child, slow]});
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
    let (session, mut answers) = its.simulation.devices[LOCAL_DEVICE].open(None).await;
    let mut says = async |waits, are| {
        let thread = its.parent;
        let order = gateway_rpc::GatewayEnvelope {
            id: 1,
            device: None,
            traceparent: None,
            what: gateway_rpc::Others { thread, waits, are }.into(),
        };
        session.handle_request(order).await;
        while !matches!(answers.recv().await.unwrap(), Report::Answer { .. }) {}
        meh_testing::comes_to_rest().await;
    };
    let waits = || its.worker().summary(its.parent).unwrap().waits.len();
    says(vec![earlier], [(far, None)].into()).await;
    assert_eq!(waits(), 1, "that was about another wait");
    says(vec![now], BTreeMap::new()).await;
    assert_eq!(waits(), 1, "nobody knows yet how the other one is");
    says(vec![now], [(far, None)].into()).await;
    its.simulation
        .until("the wait is over", || waits() == 0)
        .await;
}

#[tokio::test]
async fn automatic_subthread_wait_batches_clean_finishes_and_ignores_human_follow_ups() {
    let its = Family::new().await;
    let second = its
        .simulation
        .thread(LOCAL_DEVICE, "Second", Some(its.parent))
        .await;
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait(its.child, "Child"),
        )
        .await
        .unwrap();
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait(second, "Second"),
        )
        .await
        .unwrap();
    let waits = its.worker().summary(its.parent).unwrap().waits;
    assert_eq!(waits.len(), 1);
    assert!(waits[0].is_automatic);
    assert_eq!(
        waits[0].what,
        Awaited::Threads {
            threads: vec![its.child, second]
        }
    );

    its.ends().await;
    its.hears(1).await;
    its.worker().settled().await;
    meh_testing::comes_to_rest().await;
    assert_eq!(
        its.simulation.runtime.delivered_to(its.parent).len(),
        1,
        "does not wake while second sibling still runs"
    );

    its.simulation.ends(LOCAL_DEVICE, second, "Second").await;
    its.simulation.until_delivered(its.parent, 2).await;
    let delivered = its
        .simulation
        .runtime
        .delivered_to(its.parent)
        .pop()
        .unwrap();
    assert!(delivered.contains("Child"), "{delivered}");
    assert!(delivered.contains("Second"), "{delivered}");
    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;
    assert!(its.worker().summary(its.parent).unwrap().waits.is_empty());

    its.simulation
        .tell(LOCAL_DEVICE, its.child, "human follow-up")
        .await;
    its.ends().await;
    its.simulation.settles().await;
    assert_eq!(
        its.simulation.runtime.delivered_to(its.parent).len(),
        2,
        "human follow-up in finished child does not wake parent"
    );
}

#[tokio::test]
async fn automatic_subthread_wait_wakes_early_on_failure_and_keeps_running_siblings() {
    let its = Family::new().await;
    let slow = its
        .simulation
        .thread(LOCAL_DEVICE, "Slow", Some(its.parent))
        .await;
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait(its.child, "Child"),
        )
        .await
        .unwrap();
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait(slow, "Slow"),
        )
        .await
        .unwrap();

    its.says(turn_ends(TurnEnd::Failed {
        error: "boom".into(),
    }));
    its.simulation.until_delivered(its.parent, 2).await;
    let delivered = its
        .simulation
        .runtime
        .delivered_to(its.parent)
        .pop()
        .unwrap();
    assert!(delivered.contains("boom"), "{delivered}");
    assert!(delivered.contains("still running"), "{delivered}");
    let waits = its.worker().summary(its.parent).unwrap().waits;
    assert_eq!(waits.len(), 1);
    assert!(waits[0].is_automatic);
    assert_eq!(
        waits[0].what,
        Awaited::Threads {
            threads: vec![slow]
        }
    );

    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;
    its.simulation.ends(LOCAL_DEVICE, slow, "Slow").await;
    its.simulation.until_delivered(its.parent, 3).await;
    let delivered = its
        .simulation
        .runtime
        .delivered_to(its.parent)
        .pop()
        .unwrap();
    assert!(delivered.contains("Slow"), "{delivered}");
}

#[tokio::test]
async fn automatic_subthread_wait_wakes_on_parent_question_and_waits_on_secret() {
    let its = Family::new().await;
    let other = its
        .simulation
        .thread(LOCAL_DEVICE, "Other", Some(its.parent))
        .await;
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait(its.child, "Child"),
        )
        .await
        .unwrap();
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait(other, "Other"),
        )
        .await
        .unwrap();

    its.worker()
        .ask_secret(
            its.child,
            "API_KEY".into(),
            "needed for test".into(),
            30,
            None,
        )
        .await
        .unwrap();
    its.ends().await;
    its.hears(1).await;
    its.worker().settled().await;
    meh_testing::comes_to_rest().await;
    assert_eq!(
        its.simulation.runtime.delivered_to(its.parent).len(),
        1,
        "secret request needs a person, so parent does not wake early"
    );

    its.worker()
        .ask_user(other, "Use SQLite?".into(), vec!["Yes".into()], Some(0))
        .await
        .unwrap();
    its.simulation.ends(LOCAL_DEVICE, other, "Other").await;
    its.simulation.until_delivered(its.parent, 2).await;
    let delivered = its
        .simulation
        .runtime
        .delivered_to(its.parent)
        .pop()
        .unwrap();
    assert!(delivered.contains("Use SQLite?"), "{delivered}");
    let waits = its.worker().summary(its.parent).unwrap().waits;
    assert_eq!(waits.len(), 1);
    assert_eq!(
        waits[0].what,
        Awaited::Threads {
            threads: vec![its.child, other]
        }
    );
    assert!(waits[0].auto_track.asked.contains_key(&other));
}

#[tokio::test]
async fn detaching_a_subthread_cancels_automatic_wait_silently() {
    let its = Family::new().await;
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait(its.child, "Child"),
        )
        .await
        .unwrap();
    its.worker().set_parent(its.child, None).await.unwrap();
    its.simulation
        .until("automatic wait cancelled", || {
            its.worker().summary(its.parent).unwrap().waits.is_empty()
        })
        .await;
    its.worker().settled().await;
    meh_testing::comes_to_rest().await;
    assert_eq!(
        its.simulation.runtime.delivered_to(its.parent).len(),
        1,
        "parent does not wake when its only subthread is detached"
    );
}

#[tokio::test]
async fn open_user_question_holds_subthread_auto_wake_until_person_answers() {
    let its = Family::new().await;
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait(its.child, "Child"),
        )
        .await
        .unwrap();
    its.worker()
        .ask_user(
            its.parent,
            "Ship now?".into(),
            vec!["Yes".into(), "No".into()],
            Some(0),
        )
        .await
        .unwrap();
    let question = its.worker().summary(its.parent).unwrap().question.unwrap();

    its.ends().await;
    its.hears(1).await;
    its.simulation
        .until("automatic wait finished", || {
            its.worker().summary(its.parent).unwrap().waits.is_empty()
        })
        .await;
    its.worker().settled().await;
    meh_testing::comes_to_rest().await;
    assert_eq!(
        its.simulation.runtime.delivered_to(its.parent).len(),
        1,
        "parent stays quiet while user_ask is open"
    );
    assert!(!its.worker().summary(its.parent).unwrap().as_stored().due);

    its.worker()
        .answer(
            its.parent,
            question,
            "Yes".into(),
            DeviceId::made_at(1),
            None,
        )
        .await
        .unwrap();
    its.simulation.until_delivered(its.parent, 2).await;
    let delivered = its
        .simulation
        .runtime
        .delivered_to(its.parent)
        .pop()
        .unwrap();
    assert!(delivered.contains("Yes"), "{delivered}");
    assert!(delivered.contains("Child"), "{delivered}");
}

#[tokio::test]
async fn open_goal_does_not_spin_while_auto_enrolled_subthread_runs() {
    let simulation = Simulation::new(1);
    let parent = simulation
        .thread(LOCAL_DEVICE, "/goal Ship everything cleanly", None)
        .await;
    let child = simulation.thread(LOCAL_DEVICE, "Child", Some(parent)).await;
    let worker = simulation.devices[LOCAL_DEVICE].worker();
    worker
        .wait(
            parent,
            crate::local_device::waits::automatic_wait(child, "Child"),
        )
        .await
        .unwrap();
    simulation.ends(LOCAL_DEVICE, parent, "Parent").await;
    worker.settled().await;
    meh_testing::comes_to_rest().await;
    assert_eq!(
        simulation.runtime.delivered_to(parent).len(),
        1,
        "goal does not spin while automatic wait is open"
    );

    simulation.ends(LOCAL_DEVICE, child, "Child").await;
    simulation.until_delivered(parent, 2).await;
    let delivered = simulation.runtime.delivered_to(parent).pop().unwrap();
    assert!(delivered.contains("Child"), "{delivered}");
}

#[tokio::test]
async fn open_question_still_allows_thread_send_and_explicit_waits() {
    let its = Family::new().await;
    its.worker()
        .ask_user(its.parent, "Ship now?".into(), vec!["Yes".into()], Some(0))
        .await
        .unwrap();
    let timer = Wait {
        id: WaitId::made_at(now_ms()),
        what: Awaited::Time,
        text: "a second".into(),
        until_ms: 0,
        has_deadline: true,
        is_automatic: false,
        auto_track: Default::default(),
    };
    its.worker().wait(its.parent, timer).await.unwrap();
    its.simulation.until_delivered(its.parent, 2).await;
    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;

    its.worker()
        .ask_user(its.child, "Which?".into(), vec!["A".into()], Some(0))
        .await
        .unwrap();
    its.ends().await;
    let tools = Tools::new();
    tools.connect(its.simulation.devices[LOCAL_DEVICE].clone());
    let sent = tools
        .run(
            its.parent,
            "thread_send",
            json!({"thread": its.child, "message": "Use A"}),
        )
        .await
        .unwrap();
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent["sent"], true, "{sent}");
    its.simulation.until_delivered(its.child, 2).await;
}

#[tokio::test]
async fn finished_child_reaches_parent_while_sibling_runs_and_human_follow_up_does_not_delay_batch()
{
    let its = Family::new().await;
    let second = its
        .simulation
        .thread(LOCAL_DEVICE, "Second", Some(its.parent))
        .await;
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait(its.child, "Child"),
        )
        .await
        .unwrap();
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait(second, "Second"),
        )
        .await
        .unwrap();

    its.ends().await;
    its.hears(1).await;
    its.simulation
        .until("finished child dropped from automatic wait", || {
            let waits = its.worker().summary(its.parent).unwrap().waits;
            waits.len() == 1
                && waits[0].what
                    == Awaited::Threads {
                        threads: vec![second],
                    }
        })
        .await;

    let words = its.next_words_to(its.parent).await;
    assert!(
        words.contains("Child"),
        "finished child is delivered when person writes while sibling runs: {words}"
    );
    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;

    its.simulation
        .tell(LOCAL_DEVICE, its.child, "human follow-up while second runs")
        .await;
    its.simulation.ends(LOCAL_DEVICE, second, "Second").await;
    its.simulation.until_delivered(its.parent, 3).await;
    let delivered = its
        .simulation
        .runtime
        .delivered_to(its.parent)
        .pop()
        .unwrap();
    assert!(delivered.contains("Second"), "{delivered}");
}

#[tokio::test]
async fn parent_wakes_when_person_answers_child_question_left_to_them() {
    let its = Family::new().await;
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait(its.child, "Child"),
        )
        .await
        .unwrap();
    its.worker()
        .ask_user(
            its.child,
            "Which DB?".into(),
            vec!["SQLite".into()],
            Some(0),
        )
        .await
        .unwrap();
    its.ends().await;
    let q = its.worker().summary(its.child).unwrap().question.unwrap();
    its.simulation.until_delivered(its.parent, 2).await;
    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;

    its.worker()
        .answer(its.child, q, "SQLite".into(), DeviceId::made_at(1), None)
        .await
        .unwrap();
    its.simulation.until_delivered(its.child, 2).await;
    its.ends().await;
    its.simulation.until_delivered(its.parent, 3).await;
    let delivered = its
        .simulation
        .runtime
        .delivered_to(its.parent)
        .pop()
        .unwrap();
    assert!(delivered.contains("Child"), "{delivered}");
}

#[tokio::test]
async fn after_seq_waits_for_queued_delegation_before_waking_parent() {
    let its = Family::new().await;
    its.ends().await;
    its.hears(1).await;
    let stale_seq = its.worker().summary(its.child).unwrap().seq;
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait_after(its.child, "Child", Some(stale_seq)),
        )
        .await
        .unwrap();
    its.worker().settled().await;
    meh_testing::comes_to_rest().await;
    assert_eq!(
        its.simulation.runtime.delivered_to(its.parent).len(),
        1,
        "does not wake on stale summary at or before after_seq"
    );

    its.simulation
        .tell(LOCAL_DEVICE, its.child, "queued work arrived")
        .await;
    its.ends().await;
    its.simulation.until_delivered(its.parent, 2).await;
    let delivered = its
        .simulation
        .runtime
        .delivered_to(its.parent)
        .pop()
        .unwrap();
    assert!(delivered.contains("Child"), "{delivered}");
}

#[tokio::test]
async fn thread_send_to_failed_child_in_line_keeps_auto_wake_until_retry_finishes() {
    let its = Family::new().await;
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait(its.child, "Child"),
        )
        .await
        .unwrap();
    its.says(turn_ends(TurnEnd::Failed {
        error: "boom".into(),
    }));
    its.simulation.until_delivered(its.parent, 2).await;

    its.worker().set_most_turns(Some(1)).unwrap();
    let tools = Tools::new();
    tools.connect(its.simulation.devices[LOCAL_DEVICE].clone());
    let sent = tools
        .run(
            its.parent,
            "thread_send",
            json!({"thread": its.child, "message": "try again"}),
        )
        .await
        .unwrap();
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent["sent"], true, "{sent}");
    its.worker().settled().await;
    meh_testing::comes_to_rest().await;
    assert_eq!(
        its.worker().summary(its.parent).unwrap().waits.len(),
        1,
        "child waiting in line stays tracked while failed flag is still set"
    );
    assert_eq!(its.simulation.runtime.delivered_to(its.parent).len(), 2);

    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;
    its.simulation.until_delivered(its.child, 2).await;
    its.ends().await;
    its.simulation.until_delivered(its.parent, 3).await;
    let delivered = its
        .simulation
        .runtime
        .delivered_to(its.parent)
        .pop()
        .unwrap();
    assert!(delivered.contains("Child"), "{delivered}");
}

#[tokio::test]
async fn thread_send_to_asking_child_does_not_re_wake_parent_with_same_question() {
    let its = Family::new().await;
    its.worker()
        .wait(
            its.parent,
            crate::local_device::waits::automatic_wait(its.child, "Child"),
        )
        .await
        .unwrap();
    its.worker()
        .ask_user(
            its.child,
            "Which DB?".into(),
            vec!["SQLite".into()],
            Some(0),
        )
        .await
        .unwrap();
    its.ends().await;
    its.simulation.until_delivered(its.parent, 2).await;

    let tools = Tools::new();
    tools.connect(its.simulation.devices[LOCAL_DEVICE].clone());
    let sent = tools
        .run(
            its.parent,
            "thread_send",
            json!({"thread": its.child, "message": "Use SQLite"}),
        )
        .await
        .unwrap();
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent["sent"], true, "{sent}");
    its.simulation.until_delivered(its.child, 2).await;
    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;
    its.worker().settled().await;
    meh_testing::comes_to_rest().await;
    assert_eq!(
        its.simulation.runtime.delivered_to(its.parent).len(),
        2,
        "parent is not re-woken for the same already-reported question"
    );

    its.ends().await;
    its.worker().settled().await;
    meh_testing::comes_to_rest().await;
    assert_eq!(
        its.simulation.runtime.delivered_to(its.parent).len(),
        2,
        "still does not re-wake with the same unanswered question"
    );
}
