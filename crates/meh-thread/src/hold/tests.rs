use super::Hold;
use crate::{
    Account, DeliveryState, EnqueueOutcome, ItemKind, QueuedItem, RunnerState, ThreadInput, arrives,
};
use EnqueueOutcome::{Queues, Starts, Waits};
use WaitsForYou::{AThreadStoppedIt, CutOff, Failed, NoRoom, OutOfTurns, Unknown, YouStoppedIt};
use meh_proto::{event::Archived, thread::WaitsForYou};

const REASONS: [WaitsForYou; 8] = [
    YouStoppedIt,
    AThreadStoppedIt,
    Failed,
    CutOff,
    NoRoom,
    WaitsForYou::Archived,
    OutOfTurns,
    Unknown,
];
const YOURS: ItemKind = ItemKind::Message {
    from_a_person: true,
};
const A_THREADS: ItemKind = ItemKind::Message {
    from_a_person: false,
};

fn item(id: &str, what: ItemKind) -> QueuedItem {
    let (id, starts) = (id.to_owned(), true);
    QueuedItem { id, what, starts }
}

fn held(why: Option<WaitsForYou>) -> Hold {
    let mut hold = Hold::default();
    why.into_iter().for_each(|why| hold.set(why));
    hold
}

#[test]
#[rustfmt::skip]
fn what_goes_next_once_a_stopped_turn_is_over() {
    let (yours, more) = (|| item("yours", YOURS), || item("more", YOURS));
    let (answer, threads) = (|| item("answer", ItemKind::Answer { from_a_person: true }), || item("a thread's", A_THREADS));
    let none = || vec![];
    for (case, before, had_begun, waited, came_back, waits, goes) in [
        ("nothing waits", None, true, none(), "", none(), false),
        ("what you wrote before the stop", None, true, vec![yours()], "", vec![yours()], true),
        ("what you wrote after it", None, true, none(), "", vec![yours()], true),
        ("your answer", None, true, none(), "", vec![answer()], true),
        ("what you took back", None, true, vec![yours()], "", none(), false),
        ("a thread's message", None, true, none(), "", vec![threads()], false),
        ("a wait that ended", None, true, none(), "", vec![item("ended wait", ItemKind::News)], false),
        ("what the turn was for", None, true, none(), "yours", vec![yours()], false),
        ("and something after it", None, true, none(), "yours", vec![yours(), more()], true),
        ("what was held before", Some(Failed), true, vec![yours()], "", vec![yours()], false),
        ("and something after it", Some(Failed), true, vec![yours()], "", vec![yours(), more()], true),
        ("something after it was out of turns", Some(OutOfTurns), true, vec![threads()], "", vec![threads(), yours()], true),
        ("what was about to start", None, false, vec![yours()], "", vec![yours()], false),
        ("what you wrote after it was", None, false, vec![yours()], "", vec![yours(), more()], true),
    ] {
        let mut hold = held(before);
        hold.stop(YouStoppedIt, had_begun, &waited);
        hold.stays([came_back.to_owned()]);
        assert!(hold.is_stopping() && hold.why().is_some(), "{case}");
        let mut saved: Hold = serde_json::from_str(&serde_json::to_string(&hold).unwrap()).unwrap();
        saved.is_over(&waits);
        assert_eq!(saved.why().is_none(), goes, "{case}");
        assert!(!saved.is_stopping(), "{case}");
    }
}

#[test]
fn stopping_twice_doesnt_hold_what_you_wrote_in_between() {
    let mut hold = Hold::default();
    hold.stop(YouStoppedIt, true, &[]);
    hold.stop(YouStoppedIt, true, &[item("yours", YOURS)]);
    hold.is_over(&[item("yours", YOURS)]);
    assert_eq!(hold.why(), None);
}

#[test]
fn an_archive_lets_nothing_go_and_keeps_its_reason_until_its_over() {
    let mut hold = Hold::default();
    hold.stop(YouStoppedIt, true, &[]);
    assert_eq!(hold.archives(), None);
    hold = Hold::default();
    hold.archive(Archived::Merged);
    assert_eq!(hold.archives(), Some(Archived::Merged));
    hold.is_over(&[item("yours", YOURS)]);
    assert_eq!(hold.archives(), None);
    assert_eq!(hold.why(), Some(WaitsForYou::Archived));
}

#[test]
#[rustfmt::skip]
fn who_ends_a_hold() {
    for why in REASONS {
        let needs_you = matches!(why, YouStoppedIt | OutOfTurns);
        for (case, from_a_person, is_stopping, was_taken_back, stays) in [
            ("you do", true, false, false, false),
            ("you do as it stops", true, true, false, false),
            ("not with what you took back", true, true, true, true),
            ("a thread may", false, false, false, needs_you),
            ("a thread may as it stops", false, true, false, needs_you),
        ] {
            let mut hold = held(Some(why));
            if is_stopping {
                hold.stop(why, true, &[]);
                hold.stays(["began it".to_owned()]);
            }
            hold.hears(from_a_person);
            let new = item("new", if from_a_person { YOURS } else { A_THREADS });
            let came_back = item("began it", YOURS);
            let waits = if was_taken_back { vec![came_back] } else { vec![came_back, new] };
            hold.is_over(&waits);
            assert_eq!(hold.why(), stays.then_some(why), "{case}: {why:?}");
        }
    }
}

#[test]
fn only_a_reason_that_needs_you_outlasts_the_next() {
    for before in REASONS {
        let mut hold = held(Some(before));
        hold.next_turn_is_free = true;
        hold.set(NoRoom);
        let stays = matches!(before, YouStoppedIt | OutOfTurns);
        assert_eq!(hold.why(), Some(if stays { before } else { NoRoom }));
        assert!(!hold.next_turn_is_free);
    }
}

#[test]
fn a_restored_thread_is_held_only_if_something_would_start_it() {
    for why in REASONS {
        for waits in [vec![], vec![item("yours", YOURS)]] {
            let mut hold = held(Some(why));
            hold.is_restored(&waits);
            let is_let_go = why == WaitsForYou::Archived && waits.is_empty();
            assert_eq!(hold.why().is_none(), is_let_go, "{why:?}, {waits:?}");
        }
    }
}

#[test]
fn a_thread_restored_before_its_sure_what_was_read_holds_only_what_comes_back() {
    let came_back = item("yours", YOURS);
    for (waits, holds) in [(vec![], false), (vec![came_back.clone()], true)] {
        let mut hold = Hold::default();
        hold.archive(Archived::ByHand);
        hold.is_restored(&[]);
        hold.stays([came_back.id.clone()]);
        hold.is_over(&waits);
        assert_eq!(hold.why(), holds.then_some(WaitsForYou::Archived));
    }
}

#[test]
fn an_older_mehd_reads_that_its_stopping() {
    let mut hold = Hold::default();
    hold.stop(YouStoppedIt, true, &[]);
    let saved = |hold: &Hold| serde_json::to_value(hold).unwrap()["is_stopping"].clone();
    assert_eq!(saved(&hold), true);
    hold.is_over(&[]);
    assert_eq!(saved(&hold), false);
}

#[test]
#[rustfmt::skip]
fn a_stop_an_older_mehd_saved_is_one() {
    for (saved, is_stopping, archives) in [
        (r#"{}"#, false, None),
        (r#"{"is_stopping":false,"waits_for_you":"archived"}"#, false, None),
        (r#"{"is_stopping":true}"#, true, None),
        (r#"{"is_stopping":true,"waits_for_you":"you_stopped_it"}"#, true, None),
        (r#"{"is_stopping":true,"waits_for_you":"archived"}"#, true, Some(Archived::ByHand)),
    ] {
        let hold: Hold = serde_json::from_str(saved).unwrap();
        assert_eq!((hold.is_stopping(), hold.archives()), (is_stopping, archives), "{saved}");
    }
}

#[test]
#[rustfmt::skip]
fn what_arrives_starts_a_turn_or_shows_as_queued() {
    let rests = ThreadInput {
        state: RunnerState::Resting,
        is_behind: false,
        told: DeliveryState::Heard,
        waiting: vec![],
        waits_for_you: None,
        interrupts: false,
        next_turn_is_free: false,
        goes_on_for_its_goal: false,
        has_session: true,
        has_place: false,
        account: Account::Ready,
        is_agent_off: false,
        asks_a_person: false,
    };
    let is_off = ThreadInput { is_agent_off: true, ..rests.clone() };
    let works = RunnerState::Working { takes_more: true };
    for (case, thread, what, arrival) in [
        ("at rest", rests.clone(), YOURS, Starts),
        ("your answer", rests.clone(), ItemKind::Answer { from_a_person: true }, Starts),
        ("a thread's", rests.clone(), A_THREADS, Starts),
        ("archived, so it comes back", ThreadInput { state: RunnerState::Archived, ..rests.clone() }, YOURS, Starts),
        ("news waits", ThreadInput { waiting: vec![item("news", ItemKind::News)], ..rests.clone() }, YOURS, Starts),
        ("behind another", ThreadInput { waiting: vec![item("a thread's", A_THREADS)], ..rests.clone() }, YOURS, Queues),
        ("held", ThreadInput { waits_for_you: Some(YouStoppedIt), ..rests.clone() }, A_THREADS, Queues),
        ("in line", ThreadInput { state: RunnerState::InLine, ..rests.clone() }, YOURS, Queues),
        ("it works", ThreadInput { state: works, ..rests.clone() }, YOURS, Queues),
        ("it stops", ThreadInput { state: RunnerState::Stopping, ..rests.clone() }, YOURS, Queues),
        ("its worktree comes back", ThreadInput { state: RunnerState::Preparing, ..rests.clone() }, YOURS, Queues),
        ("its agent starts", ThreadInput { state: RunnerState::Starting { in_a_turn: false }, ..rests.clone() }, YOURS, Queues),
        ("a limit", ThreadInput { state: RunnerState::Paused, ..rests.clone() }, YOURS, Queues),
        ("signed out", ThreadInput { state: RunnerState::SignedOut, ..rests.clone() }, ItemKind::Answer { from_a_person: true }, Queues),
        ("its session is asked", ThreadInput { told: DeliveryState::Asked, ..rests }, YOURS, Queues),
        ("its agent is off", is_off.clone(), A_THREADS, Waits(WaitsForYou::AgentOff)),
        ("its agent is off in a turn", ThreadInput { state: works, ..is_off }, A_THREADS, Queues),
    ] {
        assert_eq!(arrives(thread, what), arrival, "{case}");
    }
}
