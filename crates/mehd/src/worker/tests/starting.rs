use super::*;
use WaitsForYou::{Archived as WasArchived, Failed, YouStoppedIt};
use tokio::sync::Notify;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Meanwhile {
    Hangs,
    Succeeds,
    Fails,
    NeedsASignIn,
}

impl Meanwhile {
    const ALL: [Self; 4] = [Self::Hangs, Self::Succeeds, Self::Fails, Self::NeedsASignIn];
}

impl Bench {
    fn starts_slowly(&self) -> Arc<Notify> {
        let mut script = self.fake.0.lock().unwrap();
        script.starts_after.get_or_insert_default().clone()
    }

    fn starts_at_once(&self) {
        let mut script = self.fake.0.lock().unwrap();
        (script.starts_after, script.broken, script.signed_out) = (None, false, false);
    }

    async fn is_starting(&self, launches: usize) {
        let launched = async || self.launches().len();
        meh_testing::until(launched, |launched| *launched == launches).await;
    }

    async fn thread_that_starts(&self) -> ThreadId {
        self.starts_slowly();
        let thread = self.thread("one").await;
        self.is_starting(1).await;
        thread
    }

    fn at_that_moment(&self, meanwhile: Meanwhile) {
        let starts = self.starts_slowly();
        let mut script = self.fake.0.lock().unwrap();
        script.broken = meanwhile == Meanwhile::Fails;
        script.signed_out = meanwhile == Meanwhile::NeedsASignIn;
        drop(script);
        if meanwhile != Meanwhile::Hangs {
            starts.notify_one();
        }
    }

    pub fn agents_left(&self) -> usize {
        let script = self.fake.0.lock().unwrap();
        let runs = script.say.as_ref().is_some_and(|say| !say.is_closed());
        script.starting + usize::from(runs)
    }

    fn doing(&self, thread: ThreadId) -> Doing {
        self.worker.summary(thread).unwrap().now().doing
    }
}

#[tokio::test]
async fn stopping_an_agent_that_starts_ends_it_and_keeps_the_message() {
    for meanwhile in Meanwhile::ALL {
        let mut bench = Bench::new();
        let thread = bench.thread_that_starts().await;
        assert_eq!(bench.doing(thread), Doing::Starting);
        bench.at_that_moment(meanwhile);
        meh_testing::soon(bench.worker.interrupt(thread)).await.ok();
        bench.is_settled().await;
        let had_begun = !bench.fake.heard().is_empty();
        let is_left = bench.agents_left() > 0;
        assert!(!is_left || had_begun, "{meanwhile:?}");
        let summary = bench.worker.summary(thread).unwrap();
        assert!(!summary.goes_on_by_itself(), "{meanwhile:?}: {summary:?}");
        if meanwhile == Meanwhile::Hangs {
            assert_eq!(summary.waits_for_you, Some(YouStoppedIt));
            assert_eq!(bench.fake.heard(), [""; 0]);
        }
        bench.starts_at_once();
        bench.restart();
        bench.is_settled().await;
        assert_eq!(bench.agents_left(), 0, "{meanwhile:?} starts by itself");
        bench.say_as_a_person(thread, "two").await;
        bench.started().await;
        bench.is_settled().await;
        let has = bench.fake.its_session_has().join(" ");
        for once in ["one", "two"] {
            assert_eq!(has.matches(once).count(), 1, "{meanwhile:?}: {has}");
        }
    }
}

#[tokio::test]
async fn archiving_a_thread_whose_agent_starts_ends_it_and_keeps_the_message() {
    for meanwhile in Meanwhile::ALL {
        let mut bench = Bench::new();
        let thread = bench.thread_that_starts().await;
        bench.at_that_moment(meanwhile);
        let archived = bench.worker.archive(thread, Archived::ByHand);
        meh_testing::soon(archived).await.unwrap();
        bench.is_settled().await;
        assert_eq!(bench.agents_left(), 0, "{meanwhile:?}");
        assert_eq!(bench.doing(thread), Doing::Archived, "{meanwhile:?}");
        bench.starts_at_once();
        bench.worker.restore(thread).await.unwrap();
        bench.is_settled().await;
        assert_eq!(bench.agents_left(), 0, "{meanwhile:?} starts by itself");
        if meanwhile == Meanwhile::Hangs {
            let held = bench.worker.summary(thread).unwrap().waits_for_you;
            assert_eq!(held, Some(WasArchived));
        }
        bench.say_as_a_person(thread, "two").await;
        bench.started().await;
        bench.is_settled().await;
        let has = bench.fake.its_session_has().join(" ");
        for once in ["one", "two"] {
            assert_eq!(has.matches(once).count(), 1, "{meanwhile:?}: {has}");
        }
    }
}

#[tokio::test]
async fn mehd_can_stop_while_an_agent_starts_and_starts_it_again_later() {
    for meanwhile in Meanwhile::ALL {
        let mut bench = Bench::new();
        let thread = bench.thread_that_starts().await;
        bench.at_that_moment(meanwhile);
        meh_testing::soon(bench.worker.stop()).await;
        assert_eq!(bench.agents_left(), 0, "{meanwhile:?}");
        bench.starts_at_once();
        bench.restart();
        bench.is_settled().await;
        let was_told = matches!(meanwhile, Meanwhile::Fails | Meanwhile::NeedsASignIn);
        if was_told && bench.agents_left() == 0 {
            bench.say_as_a_person(thread, "two").await;
            bench.is_settled().await;
        }
        let has = bench.fake.its_session_has().join(" ");
        assert_eq!(has.matches("one").count(), 1, "{meanwhile:?}: {has}");
    }
}

#[tokio::test]
async fn what_comes_while_an_agent_starts_goes_with_what_it_starts_for() {
    let mut bench = Bench::new();
    let thread = bench.thread_that_starts().await;
    meh_testing::soon(bench.say_as_a_person(thread, "two")).await;
    meh_testing::soon(bench.tell(thread, "three")).await;
    assert_eq!(bench.doing(thread), Doing::Starting);
    bench.starts_slowly().notify_one();
    bench.started().await;
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one+two+three"]);
    assert_eq!(bench.launches(), [None]);
    assert_eq!(bench.waiting(thread), 0);
}

#[tokio::test]
async fn what_you_write_after_stopping_a_start_begins_another_with_all_of_it() {
    let mut bench = Bench::new();
    let thread = bench.thread_that_starts().await;
    bench.worker.interrupt(thread).await.unwrap();
    bench.say_as_a_person(thread, "two").await;
    bench.is_starting(2).await;
    bench.starts_slowly().notify_one();
    bench.started().await;
    assert_eq!(bench.fake.heard(), ["send one+two"]);

    bench.fake.0.lock().unwrap().starts_after = None;
    bench.runs("make").await;
    bench.fake.0.lock().unwrap().say = None;
    bench.started().await;
    bench.is_settled().await;
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.contains("in the middle of: make."), "{heard}");
}

#[tokio::test]
async fn an_agent_with_nothing_left_to_hear_stops_starting_and_gives_its_place_back() {
    for script in [None, Some("true".to_owned())] {
        let mut bench = Bench::new();
        bench.restart_with(one_turn());
        bench.setup.script = script;
        let thread = bench.thread_that_starts().await;
        let log = bench.worker.after(thread, 0, 100).unwrap();
        let said = log.iter().find_map(|event| match event.kind {
            EventKind::UserMessage { id, .. } => Some(id),
            _ => None,
        });
        bench.worker.remove(thread, said.unwrap()).await.unwrap();
        bench.is_settled().await;
        assert_eq!(bench.agents_left(), 0);
        let summary = bench.worker.summary(thread).unwrap();
        assert_eq!(
            (summary.now().doing, summary.now().failed),
            (Doing::Over, false)
        );
        bench.starts_at_once();
        bench.setup.script = None;
        bench.thread("another").await;
        bench.started().await;
        bench.is_settled().await;
        assert_eq!(bench.fake.heard(), ["send another"]);
    }
}

#[tokio::test]
async fn an_agent_that_never_starts_is_given_up_and_can_be_tried_again() {
    let mut bench = Bench::new();
    let thread = bench.thread_that_starts().await;
    passes(STARTS_WITHIN).await;
    bench.until(is_over).await;
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    let said = summary.said.clone().unwrap_or_default();
    assert!(said.contains("after 15 minutes"), "{said}");
    assert_eq!(summary.waits_for_you, Some(Failed));
    assert_eq!(bench.agents_left(), 0);
    bench.starts_at_once();
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.fake.heard(), ["send one+two"]);
}

#[tokio::test]
async fn stopping_after_setup_while_the_agent_starts_ends_the_turn() {
    let mut bench = Bench::new();
    bench.setup.script = Some("true".into());
    let thread = bench.thread_that_starts().await;
    assert!(bench.worker.summary(thread).unwrap().now().is_in_a_turn());
    meh_testing::soon(bench.worker.interrupt(thread))
        .await
        .unwrap();
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.now().doing, Doing::Over);
    assert_eq!(summary.waits_for_you, Some(YouStoppedIt));
    assert_eq!(bench.agents_left(), 0);
    bench.starts_at_once();
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.fake.heard(), ["send one+two"]);
}

#[tokio::test]
async fn an_agent_that_starts_after_setup_is_told_as_the_first_thing() {
    let mut bench = Bench::new();
    bench.fake.0.lock().unwrap().steerable = true;
    bench.setup.script = Some("true".into());
    bench.thread_that_starts().await;
    bench.starts_slowly().notify_one();
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one"]);
    assert_eq!(bench.finish().await.mark(), Mark::Idle);
}

#[tokio::test]
async fn an_agent_that_dies_before_its_told_anything_failed_to_start() {
    let bench = Bench::new();
    bench.fake.0.lock().unwrap().dies_at_once = true;
    let thread = bench.thread("one").await;
    bench.is_settled().await;
    assert_eq!(bench.launches(), [None]);
    let summary = bench.worker.summary(thread).unwrap();
    assert!(summary.now().failed);
    assert_eq!(summary.waits_for_you, Some(Failed));
}

fn says_the_account_is_signed_out(updates: &mut broadcast::Receiver<Update>) -> bool {
    std::iter::from_fn(|| updates.try_recv().ok())
        .any(|update| matches!(update, Update::SignIn { works: false, .. }))
}

#[tokio::test]
async fn an_agent_that_began_to_start_before_someone_signed_in_starts_again() {
    let mut bench = Bench::new();
    let mut updates = bench.worker.updates();
    let thread = bench.thread_that_starts().await;
    bench.worker.signed_in(BTreeSet::from([bench.profile]));
    bench.at_that_moment(Meanwhile::NeedsASignIn);
    bench.is_starting(2).await;
    assert_eq!(bench.doing(thread), Doing::Starting);
    bench.at_that_moment(Meanwhile::Succeeds);
    bench.started().await;
    assert_eq!(bench.fake.heard(), ["send one"]);
    assert_eq!(bench.times(thread, needs_sign_in), 0);
    assert!(!says_the_account_is_signed_out(&mut updates));
}

#[tokio::test]
async fn an_agent_that_starts_again_after_a_sign_in_can_still_need_one() {
    let mut bench = Bench::new();
    let mut updates = bench.worker.updates();
    bench.thread_that_starts().await;
    bench.worker.signed_in(BTreeSet::from([bench.profile]));
    bench.at_that_moment(Meanwhile::NeedsASignIn);
    bench.is_starting(2).await;
    bench.at_that_moment(Meanwhile::NeedsASignIn);
    bench.until(needs_sign_in).await;
    bench.is_settled().await;
    assert_eq!(bench.launches().len(), 2);
    assert!(says_the_account_is_signed_out(&mut updates));
}

#[tokio::test]
async fn a_sign_in_while_nothing_can_be_written_down_still_counts() {
    let bench = Bench::new();
    let mut updates = bench.worker.updates();
    bench.thread_that_starts().await;
    let locked = Arc::new(AtomicBool::new(true));
    let is_still = locked.clone();
    let breaks = move || is_still.load(Ordering::SeqCst).then(is_locked);
    let store = &bench.worker.shared.store;
    store.with(|store| store.breaks_when(Box::new(breaks)));
    bench.at_that_moment(Meanwhile::NeedsASignIn);
    bench.is_settled().await;
    bench.worker.signed_in(BTreeSet::from([bench.profile]));
    bench.is_settled().await;
    bench.starts_at_once();
    locked.store(false, Ordering::SeqCst);
    bench.writes_again().await;
    assert_eq!(bench.fake.heard(), ["send one"]);
    assert!(!says_the_account_is_signed_out(&mut updates));
}

#[tokio::test]
async fn an_agent_that_started_with_an_older_sign_in_tries_the_newer_one() {
    let mut bench = Bench::new();
    let mut updates = bench.worker.updates();
    let thread = bench.thread_that_starts().await;
    bench.worker.signed_in(BTreeSet::from([bench.profile]));
    bench.at_that_moment(Meanwhile::Succeeds);
    bench.started().await;
    bench.starts_at_once();
    sign_in_dies(&bench);
    bench.started().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!((summary.sign_in, bench.launches().len()), (None, 2));
    assert!(!says_the_account_is_signed_out(&mut updates));

    sign_in_dies(&bench);
    bench.until(needs_sign_in).await;
    bench.is_settled().await;
    assert_eq!(bench.launches().len(), 2, "that was the newest");
    assert!(says_the_account_is_signed_out(&mut updates));
}

#[tokio::test]
async fn deleting_a_thread_whose_agent_starts_ends_it() {
    let bench = Bench::new();
    let thread = bench.thread_that_starts().await;
    meh_testing::soon(bench.worker.delete(thread))
        .await
        .unwrap();
    assert_eq!(bench.agents_left(), 0);
}

#[tokio::test]
async fn an_agent_that_refused_its_first_message_has_ended_before_the_next_starts() {
    let mut bench = Bench::new();
    let ends = Arc::new(Notify::new());
    bench.fake.0.lock().unwrap().ends_after = Some(ends.clone());
    bench.wont_listen(Some(refused()));
    let thread = bench.thread("one").await;
    bench
        .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
        .await;
    bench.wont_listen(None);
    bench.say_as_a_person(thread, "two").await;
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert_eq!(bench.launches().len(), 1);
    ends.notify_one();
    bench.started().await;
    assert_eq!(bench.launches().len(), 2);
}
