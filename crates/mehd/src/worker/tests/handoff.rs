use super::*;
use crate::{store::Local, worker::actor::AgentGone};
use meh_proto::{event::ModelChoice, id::ProfileId, profile::Model};

const NOTE: &str = "Keep the blue paint on the shed.";

fn other_account() -> ProfileId {
    ProfileId::made_at(2)
}

fn other_choice() -> ModelChoice {
    ModelChoice {
        model: "n".into(),
        effort: Some("high".into()),
    }
}

fn model(id: &str, efforts: &[&str]) -> Model {
    Model {
        id: id.into(),
        name: id.to_uppercase(),
        description: String::new(),
        efforts: efforts.iter().map(|it| (*it).to_owned()).collect(),
        default_effort: None,
        is_default: true,
        is_older: false,
    }
}

fn handed_off(bench: &Bench, thread: ThreadId) -> Vec<EventKind> {
    let log = bench.worker.after(thread, 0, 1000).unwrap();
    log.into_iter()
        .filter_map(|event| match event.kind {
            kind @ EventKind::HandedOff { .. } => Some(kind),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn hands_off_to_another_account_and_model_with_the_note_once() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let old_choice = bench.worker.summary(thread).unwrap().choice.clone();
    let target = other_account();
    bench
        .worker
        .hand_off(thread, target, other_choice(), Some(NOTE.into()))
        .await
        .unwrap();
    let started = bench.started().await;
    assert_eq!(started.profile, target);
    assert_eq!(started.choice, other_choice());
    assert_eq!(started.mark(), Mark::Running);
    let handed = handed_off(&bench, thread);
    assert_eq!(handed.len(), 1);
    assert!(matches!(
        &handed[0],
        EventKind::HandedOff {
            from,
            from_choice,
            account,
            choice,
        } if *from == bench.profile
            && *from_choice == old_choice
            && *account == target
            && *choice == other_choice()
    ));
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.contains("old agent"), "{heard}");
    assert!(heard.contains(NOTE), "{heard}");
    assert_eq!(heard.matches(NOTE).count(), 1, "{heard}");
    assert!(heard.contains("The person: one"), "{heard}");
    assert!(
        heard.contains("You worked on this thread before"),
        "{heard}"
    );
    let local = bench.worker.local(thread).unwrap();
    assert_eq!(local.session.as_deref(), Some("session-2"));
    assert!(!local.must_forget_secrets);

    bench.says("Done.").await;
    bench.finish().await;
    let turns = bench.worker.used_after(0, 9).unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].profile, bench.profile);
    assert_eq!(turns[0].choice.model, "m");
    assert_eq!(turns[1].profile, target);
    assert_eq!(turns[1].choice, other_choice());
}

#[tokio::test]
async fn without_a_note_nothing_starts_until_a_message_comes() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let heard_before = bench.fake.heard();
    let account = other_account();
    bench
        .worker
        .hand_off(thread, account, other_choice(), None)
        .await
        .unwrap();
    bench.is_settled().await;
    assert_eq!(bench.launches().len(), 1, "no agent started by itself");
    assert_eq!(
        bench.fake.heard(),
        [heard_before, vec!["close ".to_owned()]].concat()
    );
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.profile, account);
    assert_eq!(summary.choice, other_choice());
    assert!(!summary.goes_on_by_itself());
    assert_eq!(bench.worker.local(thread).unwrap().session, None);

    bench.say_as_a_person(thread, "two").await;
    let started = bench.started().await;
    assert_eq!(started.profile, account);
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.ends_with("+two"), "{heard}");
    assert!(
        heard.contains("You worked on this thread before"),
        "{heard}"
    );
    assert_eq!(
        bench.worker.local(thread).unwrap().session.as_deref(),
        Some("session-2")
    );
}

#[tokio::test]
async fn hands_off_and_back_again() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let account = other_account();
    bench
        .worker
        .hand_off(thread, account, other_choice(), Some("Go there.".into()))
        .await
        .unwrap();
    bench.started().await;
    bench.says("There.").await;
    bench.finish().await;
    bench
        .worker
        .hand_off(
            thread,
            bench.profile,
            ModelChoice {
                model: "m".into(),
                effort: None,
            },
            Some("Come back.".into()),
        )
        .await
        .unwrap();
    let started = bench.started().await;
    assert_eq!(started.profile, bench.profile);
    assert_eq!(started.choice.model, "m");
    assert_eq!(handed_off(&bench, thread).len(), 2);
    assert_eq!(
        bench.worker.local(thread).unwrap().session.as_deref(),
        Some("session-3")
    );
    bench.says("Back.").await;
    bench.finish().await;
    let turns = bench.worker.used_after(0, 9).unwrap();
    let profiles: Vec<_> = turns.iter().map(|turn| turn.profile).collect();
    assert_eq!(profiles, [bench.profile, account, bench.profile]);
}

#[tokio::test]
async fn refuses_while_a_turn_is_running_and_changes_nothing() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let before = bench.worker.summary(thread).unwrap();
    let local = bench.worker.local(thread).unwrap();
    let err = bench
        .worker
        .hand_off(thread, other_account(), other_choice(), Some(NOTE.into()))
        .await
        .unwrap_err();
    assert!(err.contains("working"), "{err}");
    let after = bench.worker.summary(thread).unwrap();
    assert_eq!(after.profile, before.profile);
    assert_eq!(after.choice, before.choice);
    assert_eq!(bench.worker.local(thread).unwrap().session, local.session);
    assert!(handed_off(&bench, thread).is_empty());
    assert_eq!(bench.fake.heard(), ["send one"]);
    bench.finish().await;
}

#[tokio::test]
async fn refuses_while_the_agent_is_starting_and_changes_nothing() {
    let mut bench = Bench::new();
    let starts = Arc::new(Notify::new());
    bench.fake.0.lock().unwrap().starts_after = Some(starts.clone());
    let thread = bench.thread("one").await;
    meh_testing::until(
        || async { bench.fake.0.lock().unwrap().starting },
        |starting| *starting > 0,
    )
    .await;
    let err = bench
        .worker
        .hand_off(thread, other_account(), other_choice(), Some(NOTE.into()))
        .await
        .unwrap_err();
    assert!(err.contains("starting"), "{err}");
    assert!(handed_off(&bench, thread).is_empty());
    starts.notify_one();
    bench.started().await;
    bench.finish().await;
}

#[tokio::test]
async fn refuses_an_old_runner_and_missing_targets_without_changing_the_thread() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let before = bench.worker.summary(thread).unwrap();
    let local = bench.worker.local(thread).unwrap();
    let account = other_account();
    let unchanged = |bench: &Bench| {
        let summary = bench.worker.summary(thread).unwrap();
        assert_eq!(summary.profile, before.profile);
        assert_eq!(summary.choice, before.choice);
        assert_eq!(bench.worker.local(thread).unwrap().session, local.session);
        assert!(handed_off(bench, thread).is_empty());
    };

    bench
        .fake
        .0
        .lock()
        .unwrap()
        .old_runners
        .push("runner-1".into());
    let err = bench
        .worker
        .hand_off(thread, account, other_choice(), None)
        .await
        .unwrap_err();
    assert!(err.contains("too old"), "{err}");
    unchanged(&bench);
    bench.fake.0.lock().unwrap().old_runners.clear();

    bench.worker.agents_are_off(BTreeSet::from([account]));
    let err = bench
        .worker
        .hand_off(thread, account, other_choice(), None)
        .await
        .unwrap_err();
    assert!(err.contains("off"), "{err}");
    unchanged(&bench);
    bench.worker.agents_are_off(BTreeSet::new());

    bench.fake.0.lock().unwrap().has_no_accounts = true;
    let err = bench
        .worker
        .hand_off(thread, account, other_choice(), None)
        .await
        .unwrap_err();
    assert!(err.contains("signed in"), "{err}");
    unchanged(&bench);
    bench.fake.0.lock().unwrap().has_no_accounts = false;

    bench
        .fake
        .0
        .lock()
        .unwrap()
        .models
        .insert(account, vec![model("m", &["high"])]);
    let err = bench
        .worker
        .hand_off(thread, account, other_choice(), None)
        .await
        .unwrap_err();
    assert!(err.contains("model"), "{err}");
    unchanged(&bench);
    let wrong_effort = ModelChoice {
        model: "m".into(),
        effort: Some("low".into()),
    };
    let err = bench
        .worker
        .hand_off(thread, account, wrong_effort, None)
        .await
        .unwrap_err();
    assert!(err.contains("model"), "{err}");
    unchanged(&bench);
    let right = ModelChoice {
        model: "m".into(),
        effort: Some("high".into()),
    };
    bench
        .worker
        .hand_off(thread, account, right, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_held_message_is_released_to_the_new_agent() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let message = MessageId::made_at(11);
    let said = Said {
        id: Some(message),
        ..Said::new(vec![Block::text("two")], Some(DeviceId::made_at(1)))
    };
    bench.worker.hear(thread, said).await.unwrap();
    bench
        .worker
        .begin_edit(thread, message, EditId::made_at(1))
        .await
        .unwrap();
    bench.finish().await;
    bench.is_settled().await;
    bench
        .worker
        .hand_off(thread, other_account(), other_choice(), Some(NOTE.into()))
        .await
        .unwrap();
    bench.started().await;
    let all = bench.fake.heard();
    let (heard, old) = all.split_last().unwrap();
    assert!(heard.contains("two"), "{heard}");
    assert!(heard.contains(NOTE), "{heard}");
    assert_eq!(heard.matches("two").count(), 1, "{heard}");
    assert!(old.iter().all(|it| !it.contains("two")), "{old:?}");
    assert_eq!(
        bench.worker.local(thread).unwrap().session.as_deref(),
        Some("session-2")
    );
}

#[tokio::test]
async fn a_refusal_after_the_close_clears_background_and_resumes_the_old_session() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let background = EventKind::Background {
        tasks: vec![tests_in_the_background()],
    };
    bench.fake.say(background.clone());
    bench.until(|kind| *kind == background).await;
    let wake_ups = EventKind::WakeUps {
        wake_ups: vec![WakeUp {
            id: "c1".into(),
            text: "Look again".into(),
            at_ms: Some(u64::MAX),
        }],
    };
    bench.fake.say(wake_ups.clone());
    bench.until(|kind| *kind == wake_ups).await;
    bench.fake.0.lock().unwrap().leaves_process_running = true;
    let err = bench
        .worker
        .hand_off(thread, other_account(), other_choice(), Some(NOTE.into()))
        .await
        .unwrap_err();
    assert!(err.contains("processes"), "{err}");
    let summary = bench.worker.summary(thread).unwrap();
    assert!(summary.background.is_empty(), "{summary:?}");
    assert!(summary.wake_ups.is_empty(), "{summary:?}");
    let local = bench.worker.local(thread).unwrap();
    assert_eq!(local.session.as_deref(), Some("session-1"));
    assert!(handed_off(&bench, thread).is_empty());
    assert!(bench.fake.heard().iter().all(|it| !it.contains(NOTE)));
    bench.fake.0.lock().unwrap().leaves_process_running = false;
    bench.say_as_a_person(thread, "again").await;
    bench.started().await;
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.contains("send again"), "{heard}");
    assert!(
        !heard.contains("You worked on this thread before"),
        "{heard}"
    );
    assert_eq!(bench.launches().last(), Some(&Some("session-1".to_owned())));
}

#[tokio::test]
async fn a_failed_handoff_save_changes_nothing_and_resumes_the_old_session() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    assert_eq!(
        bench.worker.close_agent_for_handoff(thread).await,
        AgentGone::Gone
    );
    let before = bench.worker.summary(thread).unwrap();
    let local = bench.worker.local(thread).unwrap();
    let mut fail = true;
    bench.worker.shared.store.with(|store| {
        store.breaks_when(Box::new(move || {
            if !fail {
                return None;
            }
            fail = false;
            Some(StoreError::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_READONLY),
                None,
            )))
        }))
    });
    let err = bench
        .worker
        .hand_off(thread, other_account(), other_choice(), Some(NOTE.into()))
        .await
        .unwrap_err();
    assert!(err.contains("save"), "{err}");
    bench
        .worker
        .shared
        .store
        .with(|store| store.breaks_when(Box::new(|| None)));
    let after = bench.worker.summary(thread).unwrap();
    assert_eq!(after.profile, before.profile);
    assert_eq!(after.choice, before.choice);
    assert_eq!(bench.worker.local(thread).unwrap().session, local.session);
    assert!(handed_off(&bench, thread).is_empty());
    assert!(bench.worker.waiting_for_an_agent(thread).is_empty());

    bench.say_as_a_person(thread, "again").await;
    let started = bench.started().await;
    assert_eq!(started.profile, before.profile);
    let heard = bench.fake.heard().pop().unwrap();
    assert_eq!(heard, "send again");
    assert_eq!(bench.launches().last(), Some(&Some("session-1".to_owned())));
}

#[tokio::test]
async fn an_open_session_probe_about_the_old_session_ends_with_it() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let answers = Arc::new(Notify::new());
    bench.fake.0.lock().unwrap().answers_after = Some(answers.clone());
    bench.say_as_a_person(thread, "two").await;
    meh_testing::until(
        || async { bench.worker.local(thread).unwrap().just_heard },
        |just_heard| !just_heard.is_empty(),
    )
    .await;
    let run_id = bench.fake.0.lock().unwrap().run_id.clone();
    bench.fake.end_session(&run_id);
    meh_testing::until(
        || async { bench.fake.0.lock().unwrap().asked.len() },
        |asked| *asked == 1,
    )
    .await;
    while bench.updates.try_recv().is_ok() {}
    let account = other_account();
    bench
        .worker
        .hand_off(thread, account, other_choice(), None)
        .await
        .unwrap();
    let started = bench.started().await;
    assert_eq!(started.profile, account);
    let before = bench.fake.heard();
    let heard = before.last().unwrap();
    assert!(heard.contains("two"), "{heard}");
    assert_eq!(heard.matches("two").count(), 1, "{heard}");
    assert!(heard.contains("You may already have had"), "{heard}");
    answers.notify_one();
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), before);
    assert_eq!(
        bench.worker.local(thread).unwrap().session.as_deref(),
        Some("session-2")
    );
}

#[tokio::test]
async fn old_secrets_are_forgotten_on_handoff_and_on_restart_before_anything_else() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let files = Files::new(bench.dir.join("files"));
    let path = files.secret(thread, "KEY");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "old secret").unwrap();
    let mut local: Local = bench.worker.local(thread).unwrap();
    local.must_forget_secrets = true;
    bench.restart_with_its(thread, local);
    bench.is_settled().await;
    assert!(!path.exists(), "restart forgot the old secret");
    assert!(!bench.worker.local(thread).unwrap().must_forget_secrets);

    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "old secret again").unwrap();
    bench
        .worker
        .hand_off(thread, other_account(), other_choice(), None)
        .await
        .unwrap();
    assert!(!path.exists(), "handoff forgot the old secret");
    assert!(!bench.worker.local(thread).unwrap().must_forget_secrets);
}
