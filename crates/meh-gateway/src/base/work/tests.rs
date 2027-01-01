use super::*;
use meh_testing::soon;
use proptest::{collection::vec, option, prelude::*};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use tokio::task::JoinHandle;

const START: u64 = 1_000_000_000;
const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const USUAL: Every = Every {
    open: Some(Duration::from_secs(5 * 60)),
    closed: Some(Duration::from_secs(60 * 60)),
};

type Runs = Arc<AtomicUsize>;

#[derive(Default)]
struct Office {
    work: Work<Runs>,
    runs: Runs,
    now_ms: u64,
}

fn key(which: &str) -> JobKey {
    JobKey::new(JobKind::Skills, which)
}

fn job(which: &str, last_ms: Option<u64>) -> Job {
    Job {
        key: key(which),
        every: USUAL,
        last_ms,
        limit: Duration::from_secs(60),
        is_shown: true,
    }
}

async fn counts(runs: Runs, _: String) -> Did {
    runs.fetch_add(1, Relaxed);
    Ok(Next::Usual)
}

fn failed() -> Did {
    Err(RpcError::from("no").into())
}

#[tokio::test]
async fn what_failed_says_why_only_until_its_tried_again() {
    let mut office = Office::new();
    office.wants("a", None);
    assert_eq!(office.begins(), ["a"]);
    assert_eq!(office.work.rests_because(&key("a")), None);
    office.work.ended(&key("a"), End::Did(failed()), START);
    assert_eq!(office.work.rests_because(&key("a")), Some("no"));
    office.work.again(&key("a"));
    assert_eq!(office.work.rests_because(&key("a")), None);
}

impl Office {
    fn new() -> Self {
        Self {
            now_ms: START,
            ..Self::default()
        }
    }

    fn wants(&mut self, which: &str, last_ms: Option<u64>) {
        self.work.want(job(which, last_ms), counts);
    }

    fn begins(&mut self) -> Vec<String> {
        let begun = self.work.begin(&self.runs, self.now_ms);
        begun.into_iter().map(|its| its.key.which).collect()
    }

    fn ends(&mut self, which: &str, did: Did) {
        self.work.ended(&key(which), End::Did(did), self.now_ms);
    }

    fn waits(&self) -> Option<u64> {
        self.work.rests(self.now_ms).map(ms)
    }

    fn doing(&self, which: &str) -> JobStatus {
        self.work.slots[&key(which)].doing().unwrap()
    }

    fn goes_on(&mut self, which: &str) -> JoinHandle<()> {
        let task = tokio::spawn(std::future::pending());
        self.work.began(&key(which), task.abort_handle());
        task
    }
}

#[test]
fn without_jobs_its_still() {
    let mut office = Office::new();
    assert_eq!((office.begins().len(), office.waits()), (0, None));
    office.wants("a", Some(START));
    assert!(office.waits().is_some());
    office.work.stop(&key("a"));
    assert_eq!(office.waits(), None);
    let asked = Job {
        every: Every::ONLY_WHEN_ASKED,
        ..job("b", None)
    };
    office.work.want(asked, counts);
    assert_eq!((office.begins().len(), office.waits()), (0, None));
    office.work.again(&key("b"));
    assert_eq!(office.begins(), ["b"]);
    office.ends("b", Ok(Next::Usual));
    assert_eq!((office.begins().len(), office.waits()), (0, None));
}

#[test]
fn one_is_due_from_when_it_last_ran_and_more_often_while_an_app_is_open() {
    let mut office = Office::new();
    office.wants("a", Some(START - 6 * MINUTE));
    office.wants("b", Some(START));
    office.wants("never", None);
    assert_eq!(office.begins(), ["never"]);
    assert_eq!(office.waits(), Some(MINUTE), "a computer may sleep");
    office.work.apps_are_open(true);
    assert_eq!(office.begins(), ["a"]);
    office.now_ms += 5 * MINUTE - 10;
    assert_eq!((office.begins().len(), office.waits()), (0, Some(10)));
    office.now_ms += 10;
    assert_eq!(office.begins(), ["b"]);
}

#[test]
fn a_key_runs_once_at_a_time_and_once_more_if_asked_meanwhile() {
    let mut office = Office::new();
    office.wants("a", None);
    assert_eq!(office.begins(), ["a"]);
    for _ in 0..10 {
        office.wants("a", None);
        office.work.again(&key("a"));
        assert!(office.begins().is_empty());
    }
    office.ends("a", Ok(Next::Usual));
    assert_eq!(office.begins(), ["a"]);
    office.ends("a", Ok(Next::Usual));
    assert!(office.begins().is_empty());
}

#[test]
fn a_run_knows_if_somebody_asked_for_it() {
    let mut office = Office::new();
    let asks = |office: &mut Office| drop(office.work.now(&key("a"), office.now_ms));
    let is_asked_for = |office: &Office| office.work.is_asked_for(&key("a"));
    office.wants("a", None);
    assert_eq!(office.begins(), ["a"]);
    assert!(!is_asked_for(&office), "it was due");
    assert_eq!(office.work.asked_ms(&key("a")), None);
    asks(&mut office);
    assert!(is_asked_for(&office), "they joined it");
    assert_eq!(office.work.asked_ms(&key("a")), Some(START));
    office.ends("a", Ok(Next::Usual));

    office.work.again(&key("a"));
    assert_eq!(office.begins(), ["a"]);
    office.work.again(&key("a"));
    asks(&mut office);
    assert!(!is_asked_for(&office), "they wait for the next one");
    office.ends("a", Ok(Next::Usual));
    assert_eq!(office.begins(), ["a"]);
    assert!(is_asked_for(&office));

    office.work.stop(&key("a"));
    office.ends("a", Ok(Next::Usual));
    office.wants("a", None);
    assert_eq!(office.begins(), ["a"]);
    assert!(!is_asked_for(&office), "the one they asked for was stopped");
}

#[test]
fn a_few_run_at_once_and_a_slow_one_doesnt_hold_up_others() {
    let mut office = Office::new();
    let all = ["a", "b", "c", "d", "e", "f"];
    all.iter().for_each(|which| office.wants(which, None));
    assert_eq!(office.begins(), all[..4]);
    assert!(office.begins().is_empty());
    office.ends("b", Ok(Next::Usual));
    assert_eq!(office.begins(), ["e"]);
    office.ends("c", failed());
    assert_eq!(office.begins(), ["f"]);
    let other = Job {
        key: JobKey::new(JobKind::SkillPacks, "x"),
        ..job("", None)
    };
    office.work.want(other, counts);
    assert_eq!(office.begins(), ["x"], "another kind has its own room");
}

#[test]
fn polls_for_events_neither_take_nor_wait_for_the_room_others_share() {
    let mut office = Office::new();
    let wants = |office: &mut Office, of, which: &str| {
        let key = JobKey::new(of, which);
        office.work.want(
            Job {
                key,
                ..job("", None)
            },
            counts,
        );
    };
    for which in ["p1", "p2", "p3", "p4", "p5"] {
        wants(&mut office, JobKind::EventPolls, which);
    }
    assert_eq!(office.begins(), ["p1", "p2", "p3", "p4"]);
    for which in ["a", "b", "c", "d"] {
        wants(&mut office, JobKind::Skills, which);
        wants(&mut office, JobKind::SignIns, which);
    }
    assert_eq!(office.begins().len(), MOST_AT_ONCE, "polls take none of it");
    let (by_hand, done) = (JobKey::new(JobKind::EventPolls, "p5"), "p1");
    drop(office.work.now(&by_hand, START));
    assert!(office.begins().is_empty(), "nobody gets a fifth");
    let done = JobKey::new(JobKind::EventPolls, done);
    office.work.ended(&done, End::Did(Ok(Next::Usual)), START);
    assert_eq!(office.begins(), ["p5"], "and it waits for none of theirs");
}

#[tokio::test]
async fn whoever_asks_by_hand_goes_first_and_waits_for_the_same_run() {
    let mut office = Office::new();
    let all = ["a", "b", "c", "d", "e", "f"];
    all.iter().for_each(|which| office.wants(which, None));
    let (one, same) = (
        office.work.now(&key("f"), START),
        office.work.now(&key("f"), START + 1),
    );
    let doing = office.doing("f");
    assert_eq!(doing.since_ms, Some(START), "it shows before there's room");
    assert_eq!(office.begins(), ["f", "a", "b", "c"]);
    let joins = office.work.now(&key("f"), START + 2);
    office.ends("f", failed());
    for asking in [one, same, joins] {
        let why = soon(asking.ends()).await.unwrap_err();
        assert_eq!(why.words, "no");
    }
    let gone = office.work.now(&key("gone"), START);
    assert!(soon(gone.ends()).await.is_err());
}

#[tokio::test]
async fn whoever_asks_after_something_changed_waits_for_the_run_that_knows_it() {
    let mut office = Office::new();
    office.wants("a", None);
    assert_eq!(office.begins(), ["a"]);
    let before = office.work.now(&key("a"), START);
    office.work.again(&key("a"));
    let [after, same] = [1, 2].map(|later| office.work.now(&key("a"), START + later));
    office.ends("a", failed());
    assert!(soon(before.ends()).await.is_err());
    assert_eq!(office.begins(), ["a"]);
    office.ends("a", Ok(Next::Usual));
    for asking in [after, same] {
        soon(asking.ends()).await.unwrap();
    }
}

#[test]
fn what_fails_waits_longer_each_time_and_starts_over_once_it_works() {
    let mut office = Office::new();
    office.wants("a", None);
    for minutes in [1, 2, 4, 8, 16, 32, 60, 60] {
        assert_eq!(office.begins(), ["a"]);
        office.ends("a", failed());
        let doing = office.doing("a");
        assert_eq!(doing.trouble.as_deref(), Some("no"));
        assert_eq!(doing.again_ms, Some(office.now_ms + minutes * MINUTE));
        office.now_ms += minutes * MINUTE - 1;
        assert!(office.begins().is_empty());
        office.now_ms += 1;
    }
    assert_eq!(office.begins(), ["a"]);
    office.ends("a", Ok(Next::Usual));
    let doing = office.doing("a");
    assert_eq!((doing.trouble, doing.again_ms), (None, None));
    office.now_ms += HOUR;
    assert_eq!(office.begins(), ["a"]);
    office.ends("a", failed());
    assert_eq!(office.doing("a").again_ms, Some(office.now_ms + MINUTE));
}

#[test]
fn asking_by_hand_doesnt_change_when_a_failed_one_is_tried_again() {
    let mut office = Office::new();
    office.wants("a", None);
    office.begins();
    office.ends("a", failed());
    let again_ms = office.doing("a").again_ms;
    for _ in 0..5 {
        drop(office.work.now(&key("a"), office.now_ms));
        assert_eq!(office.begins(), ["a"]);
        office.ends("a", failed());
        assert_eq!(office.doing("a").again_ms, again_ms);
    }
    office.work.again(&key("a"));
    assert_eq!(office.begins(), ["a"], "something changed since");
}

#[test]
fn a_failure_by_hand_is_tried_again_soon_if_nothing_else_is_planned() {
    let mut office = Office::new();
    office.wants("a", Some(START - 59 * MINUTE));
    drop(office.work.now(&key("a"), START));
    office.begins();
    office.ends("a", failed());
    assert_eq!(office.doing("a").again_ms, Some(START + MINUTE));
}

#[test]
fn slow_ones_leave_room_for_whoever_asks_by_hand() {
    let mut office = Office::new();
    let all = ["a", "b", "c", "d", "e", "f"];
    all.iter().for_each(|which| office.wants(which, None));
    assert_eq!(office.begins(), all[..4]);
    drop(office.work.now(&key("f"), START));
    assert_eq!(office.begins(), ["f"]);
    assert!(office.doing("f").is_asked && !office.doing("a").is_asked);
    drop(office.work.now(&key("a"), START));
    assert!(office.doing("a").is_asked, "somebody waits for it now");
}

#[test]
fn two_that_share_one_look_are_due_at_the_same_time_again() {
    let mut office = Office::new();
    for which in ["a", "b"] {
        office.wants(which, None);
    }
    office.begins();
    office.ends("a", Ok(Next::UsualSince(START)));
    office.now_ms += MINUTE;
    let failed = Failed {
        why: "too big".into(),
        then: Then::Next(Next::UsualSince(START)),
    };
    office.ends("b", Err(failed));
    office.now_ms = START + HOUR - 1;
    assert!(office.begins().is_empty());
    office.now_ms += 1;
    assert_eq!(office.begins(), ["a", "b"]);
}

#[test]
fn a_run_may_say_when_the_next_is_or_that_there_is_none() {
    let mut office = Office::new();
    office.wants("a", None);
    office.begins();
    let at = START + 20 * MINUTE;
    office.ends("a", Ok(Next::At(at)));
    office.now_ms = at - 1;
    assert!(office.begins().is_empty());
    office.now_ms = at;
    assert_eq!(office.begins(), ["a"]);
    let failed = Failed {
        why: "too big".into(),
        then: Then::Next(Next::Usual),
    };
    office.ends("a", Err(failed));
    let doing = office.doing("a");
    assert_eq!(
        (doing.trouble.as_deref(), doing.again_ms),
        (Some("too big"), None)
    );
    office.now_ms += HOUR;
    assert_eq!(office.begins(), ["a"]);
    office.ends("a", Ok(Next::Never));
    assert!(office.work.slots.is_empty());
}

#[test]
fn what_seems_to_be_from_the_future_is_due() {
    let mut office = Office::new();
    office.wants("a", Some(START + HOUR));
    assert_eq!(office.begins(), ["a"]);
    office.ends("a", Ok(Next::At(START + 9 * HOUR)));
    office.now_ms -= HOUR;
    assert_eq!(office.begins(), ["a"]);
}

#[test]
fn whats_only_done_at_a_set_time_is_due_too_if_the_clock_goes_back() {
    let mut office = Office::new();
    let job = Job {
        every: Every::ONLY_WHEN_ASKED,
        ..job("a", None)
    };
    office.work.want(job, counts);
    office.work.at(&key("a"), START + 9 * HOUR, START);
    assert!(office.begins().is_empty());
    office.now_ms -= HOUR;
    assert_eq!(office.begins(), ["a"]);
}

#[tokio::test]
async fn one_thats_stopped_is_broken_off_and_can_be_wanted_again() {
    let mut office = Office::new();
    office.wants("a", None);
    office.wants("b", Some(START));
    office.begins();
    let run = office.goes_on("a");
    office.work.keep_only(JobKind::Skills, &[key("b")].into());
    assert!(soon(run).await.unwrap_err().is_cancelled());
    assert_eq!(
        office.work.news().last().unwrap(),
        &(key("b"), Some(office.doing("b")))
    );
    office.wants("a", None);
    assert!(office.begins().is_empty(), "the run hasn't ended yet");
    office.work.ended(&key("a"), End::Stopped, office.now_ms);
    assert_eq!(office.begins(), ["a"]);
    office.goes_on("a");
    office.work.stop(&key("a"));
    office.wants("a", Some(START));
    office.ends("a", Ok(Next::Usual));
    assert_eq!(office.begins(), ["a"], "that run was for the one before");
    office.goes_on("a");
    office.work.stop(&key("a"));
    office.work.ended(&key("a"), End::Stopped, office.now_ms);
    assert!(!office.work.slots.contains_key(&key("a")));
    assert_eq!(office.work.news(), [(key("a"), None)]);
}

#[tokio::test]
async fn held_still_none_begins_and_only_some_may_finish() {
    let mut office = Office::new();
    office.wants("a", None);
    let lasting = JobKey::new(JobKind::SkillPacks, "x");
    let other = Job {
        key: lasting.clone(),
        ..job("", None)
    };
    office.work.want(other, counts);
    office.begins();
    let run = office.goes_on("a");
    let lasts = tokio::spawn(std::future::pending::<()>());
    office.work.began(&lasting, lasts.abort_handle());
    let still = office.work.hold_still(&[JobKind::SkillPacks]);
    assert!(soon(run).await.unwrap_err().is_cancelled());
    let stands = tokio::spawn(still.stands());
    office.work.ended(&key("a"), End::Stopped, office.now_ms);
    meh_testing::comes_to_rest().await;
    assert!(!stands.is_finished() && !lasts.is_finished());
    office
        .work
        .ended(&lasting, End::Did(Ok(Next::Usual)), office.now_ms);
    let still = soon(stands).await.unwrap();
    office.wants("b", None);
    assert!(office.begins().is_empty());
    drop(still);
    assert_eq!(office.begins(), ["a", "b"]);
}

#[tokio::test]
async fn the_same_question_is_asked_once() {
    let mut office = Office::new();
    let who = JobKey::new(JobKind::AgentSkills, "who");
    let limit = Duration::from_secs(1);
    let asks = || std::future::ready(Ok::<(), RpcError>(()));
    let one = office.work.once(who.clone(), limit, asks(), START);
    let same = office.work.once(who.clone(), limit, asks(), START);
    assert_eq!(office.begins(), ["who"]);
    let joins = office.work.once(who.clone(), limit, asks(), START);
    let end = End::Did(Ok(Next::Never));
    office.work.ended(&who, end, office.now_ms);
    for asking in [one, same, joins] {
        assert_eq!(soon(asking.ends()).await, Ok(()));
    }
    assert!(office.work.slots.is_empty());
    assert!(office.work.news().iter().all(|(_, doing)| doing.is_none()));
}

#[test]
fn downloads_wait_for_room_and_devices_that_may_never_answer_take_none() {
    let mut office = Office::new();
    let mut asks = |of: JobKind| {
        for at in 0..20 {
            let ask = std::future::ready(Ok::<(), RpcError>(()));
            let key = JobKey::new(of, at.to_string());
            drop(office.work.once(key, Duration::from_secs(1), ask, START));
        }
        office.begins().len()
    };
    assert_eq!(asks(JobKind::AgentSkills), 20);
    assert_eq!(asks(JobKind::SkillPacks), 2);
    office.wants("a", None);
    assert_eq!(office.begins(), ["a"]);
}

#[test]
fn a_kind_thats_held_waits_while_others_go_on() {
    let mut office = Office::new();
    office.wants("a", None);
    let other = Job {
        key: JobKey::new(JobKind::SkillPacks, "x"),
        ..job("", None)
    };
    office.work.want(other, counts);
    let still = office.work.hold(&[JobKind::Skills]);
    let another = office.work.hold(&[JobKind::Skills]);
    assert_eq!(office.begins(), ["x"]);
    drop(still);
    assert!(office.begins().is_empty(), "both have to let go");
    drop(another);
    assert_eq!(office.begins(), ["a"]);
}

#[test]
fn one_thats_asked_for_by_hand_goes_on_while_its_kind_is_held() {
    let mut office = Office::new();
    office.wants("a", None);
    office.wants("b", None);
    let _still = office.work.hold(&[JobKind::Skills]);
    let _asked = office.work.now(&key("b"), START);
    assert_eq!(office.begins(), ["b"]);
}

#[test]
fn one_thats_only_done_once_waits_while_its_kind_is_held() {
    let mut office = Office::new();
    let still = office.work.hold(&[JobKind::Skills]);
    let does = std::future::ready(Ok::<(), RpcError>(()));
    let _asked = office
        .work
        .once(key("a"), Duration::from_secs(1), does, START);
    assert!(office.begins().is_empty());
    drop(still);
    assert_eq!(office.begins(), ["a"]);
}

#[test]
fn one_can_be_put_off_to_a_time_before_it_ever_ran() {
    let mut office = Office::new();
    office.wants("a", None);
    let later = START + 7 * MINUTE;
    office.work.at(&key("a"), later, START);
    office.work.at(&key("nobody wants it"), later, START);
    assert!(office.begins().is_empty());
    office.now_ms = later;
    assert_eq!(office.begins(), ["a"]);
    let at = START + 20 * MINUTE;
    office.ends("a", Ok(Next::At(at)));
    office.work.at(&key("a"), later + MINUTE, later);
    office.now_ms = later + MINUTE;
    assert_eq!(office.begins(), ["a"]);
}

#[test]
fn a_service_that_says_when_can_only_put_it_off() {
    let mut office = Office::new();
    office.wants("a", None);
    let not_before = |at_ms| {
        Err(Failed {
            why: "slow down".into(),
            then: Then::NotBefore(at_ms),
        })
    };
    for minutes in [1, 2, 4] {
        assert_eq!(office.begins(), ["a"]);
        office.ends("a", not_before(office.now_ms));
        office.now_ms += minutes * MINUTE;
        assert_eq!(office.doing("a").again_ms, Some(office.now_ms));
    }
    assert_eq!(office.begins(), ["a"]);
    let later = office.now_ms + 9 * HOUR;
    office.ends("a", not_before(later));
    assert_eq!(office.doing("a").again_ms, Some(later));
    office.now_ms = later;
    assert_eq!(office.begins(), ["a"]);
    office.ends("a", not_before(u64::MAX));
    let tomorrow = later + 24 * HOUR;
    assert_eq!(office.doing("a").again_ms, Some(tomorrow), "no longer");
}

#[test]
fn more_to_do_waits_with_the_rest_after_a_failure() {
    let mut office = Office::new();
    let asked = Job {
        every: Every::ONLY_WHEN_ASKED,
        ..job("a", None)
    };
    office.work.want(asked, counts);
    office.work.there_is_more(&key("nobody wants it"));
    let failed = |then| {
        let why = "no".into();
        Err(Failed { why, then })
    };
    let later = START + HOUR;
    for (did, goes_on) in [
        (Ok(Next::Usual), true),
        (failed(Then::Next(Next::Usual)), true),
        (failed(Then::Next(Next::At(later))), true),
        (failed(Then::LessOften), false),
        (failed(Then::NotBefore(later)), false),
    ] {
        office.work.again(&key("a"));
        assert_eq!(office.begins(), ["a"]);
        office.work.there_is_more(&key("a"));
        office.ends("a", did.clone());
        assert_eq!(office.begins().len(), usize::from(goes_on), "{did:?}");
        if goes_on {
            office.ends("a", did.clone());
        }
        office.work.there_is_more(&key("a"));
        assert_eq!(office.begins().len(), usize::from(goes_on), "{did:?}");
        if goes_on {
            office.ends("a", did);
        }
    }
    assert_eq!(office.doing("a").again_ms, Some(later));
    office.work.again(&key("a"));
    assert_eq!(office.begins(), ["a"], "somebody chose something else");
}

#[test]
fn whats_new_while_it_runs_isnt_lost_when_it_puts_itself_off() {
    let mut office = Office::new();
    office.wants("a", None);
    assert_eq!(office.begins(), ["a"]);
    office.work.again(&key("a"));
    office.work.at(&key("a"), START + MINUTE, START);
    office.ends("a", failed());
    assert_eq!(office.begins(), ["a"]);
    office.work.at(&key("a"), START + MINUTE, START);
    office.ends("a", failed());
    assert!(office.begins().is_empty());
}

#[test]
fn a_sign_in_that_fails_is_tried_again_sooner_than_the_rest() {
    let mut office = Office::new();
    let its = JobKey::new(JobKind::SignIns, "a");
    let wants = Job {
        key: its.clone(),
        ..job("a", None)
    };
    office.work.want(wants, counts);
    for minutes in [1, 2, 4, 8, 10, 10] {
        assert_eq!(office.begins(), ["a"]);
        office.work.ended(&its, End::Did(failed()), office.now_ms);
        office.now_ms += minutes * MINUTE;
        assert_eq!(office.work.slots[&its].at_ms, Some(office.now_ms));
    }
}

#[test]
fn whoever_needs_it_now_only_waits_after_it_just_failed() {
    let mut office = Office::new();
    let rest = Duration::from_secs(10);
    let needs = |office: &mut Office| {
        let now_ms = office.now_ms;
        let asking = office
            .work
            .now_unless_it_just_failed(&key("a"), rest, now_ms);
        asking.is_some()
    };
    assert!(!needs(&mut office), "nobody looks after it");
    office.wants("a", None);
    assert!(needs(&mut office) && needs(&mut office), "both wait for it");
    office.begins();
    office.ends("a", failed());
    office.now_ms += 9_999;
    assert!(!needs(&mut office));
    office.now_ms += 1;
    assert!(needs(&mut office));
    office.begins();
    office.ends("a", failed());
    assert_eq!(office.doing("a").again_ms, Some(START + MINUTE));

    office.now_ms += 10_000;
    let on_trial = office.work.hold(&[JobKind::Skills]);
    assert!(!needs(&mut office), "it's held");
    drop(on_trial);
    let moves = office.work.hold_still(&[]);
    assert!(!needs(&mut office), "all of it is");
    drop(moves);
    assert!(needs(&mut office));
}

#[test]
fn one_that_goes_round_is_held_back_for_the_rest_of_the_minute() {
    let mut office = Office::new();
    let mut times = 0;
    office.wants("fine", Some(START));
    for _ in 0..2 * MOST_IN_A_MINUTE {
        office.wants("round", None);
        for which in office.begins() {
            assert_eq!(which, "round");
            office.ends("round", Ok(Next::Never));
            times += 1;
        }
    }
    assert_eq!(times, MOST_IN_A_MINUTE);
    assert_eq!(office.waits(), Some(MINUTE));
    drop(office.work.now(&key("round"), office.now_ms));
    assert_eq!(office.begins(), ["round"], "somebody asked for it");
    office.ends("round", Ok(Next::Never));
    office.wants("round", None);
    assert!(office.begins().is_empty());
    office.now_ms += MINUTE;
    assert_eq!(office.begins(), ["round"]);
}

#[test]
fn one_that_failed_for_good_goes() {
    let mut office = Office::new();
    office.wants("a", None);
    assert_eq!(office.begins(), ["a"]);
    let failed = Failed {
        why: "no".into(),
        then: Then::Next(Next::Never),
    };
    office.ends("a", Err(failed));
    assert!(office.work.slots.is_empty());
}

#[derive(Clone, Debug)]
enum Happens {
    TimePasses(u64),
    ItEnds { is_put_off_by: Option<u64> },
    IsWantedAgain,
    HasMore,
    IsAskedFor,
    IsNeeded,
    AnotherIsAskedFor,
}

fn happens() -> impl Strategy<Value = Happens> {
    let put_off = option::of(0..3 * HOUR);
    let ends = put_off.prop_map(|is_put_off_by| Happens::ItEnds { is_put_off_by });
    prop_oneof![
        4 => (0..20 * MINUTE).prop_map(Happens::TimePasses),
        6 => ends,
        2 => Just(Happens::IsWantedAgain),
        2 => Just(Happens::HasMore),
        1 => Just(Happens::IsAskedFor),
        2 => Just(Happens::IsNeeded),
        1 => Just(Happens::AnotherIsAskedFor),
    ]
}

proptest! {
    #![proptest_config(meh_testing::proptest_config(256))]

    #[test]
    fn nothing_makes_a_failing_one_run_by_itself_more_often(
        all in vec(happens(), 1..300),
        of in prop_oneof![Just(JobKind::Skills), Just(JobKind::SignIns)],
    ) {
        let mut office = Office::new();
        let [its, another] = ["a", "b"].map(|which| JobKey::new(of, which));
        let wants = |office: &mut Office, key: &JobKey, last_ms| {
            let job = Job { key: key.clone(), ..job("", last_ms) };
            office.work.want(job, counts);
        };
        wants(&mut office, &its, None);
        wants(&mut office, &another, Some(START));
        let (mut by_itself, mut not_before) = (0, 0);
        let (mut runs, mut is_asked) = (false, false);
        for it in all {
            let now_ms = office.now_ms;
            match it {
                Happens::TimePasses(ms) => office.now_ms += ms,
                Happens::ItEnds { is_put_off_by } if runs => {
                    let mut failed = Failed::from(RpcError::from("no"));
                    let until = is_put_off_by.map(|ms| now_ms + ms);
                    failed.then = until.map_or(Then::LessOften, Then::NotBefore);
                    office.work.ended(&its, End::Did(Err(failed)), now_ms);
                    if !is_asked {
                        not_before = now_ms + MINUTE;
                    }
                    not_before = not_before.max(until.unwrap_or_default());
                    (runs, is_asked) = (false, false);
                }
                Happens::ItEnds { .. } => {}
                Happens::IsWantedAgain => wants(&mut office, &its, None),
                Happens::HasMore => office.work.there_is_more(&its),
                Happens::IsAskedFor => {
                    drop(office.work.now(&its, now_ms));
                    is_asked |= !runs;
                }
                Happens::IsNeeded => {
                    let rest = Duration::from_secs(10);
                    let asking = office.work.now_unless_it_just_failed(&its, rest, now_ms);
                    is_asked |= !runs && asking.is_some();
                }
                Happens::AnotherIsAskedFor => drop(office.work.now(&another, now_ms)),
            }
            let now_ms = office.now_ms;
            for which in office.begins() {
                if which == "b" {
                    office.work.ended(&another, End::Did(failed()), now_ms);
                    continue;
                }
                prop_assert!(!std::mem::replace(&mut runs, true), "it runs twice at once");
                if !is_asked {
                    prop_assert!(now_ms >= not_before, "it ran again too soon");
                    by_itself += 1;
                }
            }
        }
        let minutes = (office.now_ms - START) / MINUTE;
        let longest = ms(longest_wait(of)) / MINUTE;
        let most = 1 + u64::from((minutes + 1).ilog2()) + minutes / longest;
        prop_assert!(by_itself <= most, "{by_itself} times in {minutes} minutes");
    }
}
