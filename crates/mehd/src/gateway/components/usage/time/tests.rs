use super::*;
use meh_link::api::Listed;
use meh_proto::{
    event::{Event, EventKind, ModelChoice},
    id::{DeviceId, ProfileId, ProjectId, QuestionId},
    thread::{Rest, Summary},
};
use std::sync::LazyLock;

const S: u64 = 1000;
static TOP: LazyLock<ThreadId> = LazyLock::new(|| ThreadId::made_at(0));
static BELOW: LazyLock<ThreadId> = LazyLock::new(|| ThreadId::made_at(5 * S));

fn past(thread: ThreadId, began: u64, ended: u64, by_itself: bool, rests: &[Rest]) -> Past {
    Past {
        thread,
        ended_ms: ended * S,
        turn: UnderWay {
            began_ms: began * S,
            by_itself,
            rests: rests.to_vec(),
        },
    }
}

fn rest(from: u64, to: u64, for_you: bool) -> Rest {
    Rest {
        from_ms: from * S,
        to_ms: Some(to * S),
        for_you,
    }
}

type Said<'a> = &'a [(u64, EventKind)];

fn threads(all: &[(ThreadId, Option<ThreadId>, Said)]) -> Threads {
    let listed = all.iter().map(|(thread, parent, events)| {
        let created = EventKind::Created {
            title: "It".into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            parent: *parent,
            is_sandboxed: false,
        };
        let event = |seq, at, kind| Event {
            seq,
            at_ms: at * S,
            kind,
        };
        let mut summary = Summary::start(&event(1, 0, created)).unwrap();
        for (seq, (at, kind)) in (2..).zip(events.iter().cloned()) {
            summary.apply(&event(seq, at, kind)).unwrap();
        }
        let listed = Listed::new(DeviceId::made_at(1), ProjectId::made_at(1), summary);
        (*thread, listed)
    });
    listed.collect()
}

fn asked(blocks: bool) -> EventKind {
    EventKind::Asked {
        id: QuestionId::made_at(1),
        question: "Which?".into(),
        choices: vec![],
        pick: None,
        blocks,
        offer: None,
    }
}

fn went(all: &Threads, past: &[Past], now: u64) -> Vec<(SpentOn, u64, Option<u64>)> {
    let found = spent(all, *TOP, past, now * S);
    let found = found.into_iter();
    found
        .map(|it| (it.spent, it.from_ms / S, it.to_ms.map(|to| to / S)))
        .collect()
}

use SpentOn::{Waiting, Work, You};

#[test]
fn a_finished_thread_stops_the_clock_and_says_what_it_waited_for() {
    let all = threads(&[(*TOP, None, &[])]);
    let past = [
        past(*TOP, 0, 10, false, &[rest(4, 6, true)]),
        past(*TOP, 20, 30, false, &[]),
        past(*TOP, 50, 60, true, &[rest(52, 58, false)]),
    ];
    let expected = [
        (Work, 0, Some(4)),
        (You, 4, Some(6)),
        (Work, 6, Some(10)),
        (You, 10, Some(20)),
        (Work, 20, Some(30)),
        (Waiting, 30, Some(50)),
        (Work, 50, Some(52)),
        (Waiting, 52, Some(58)),
        (Work, 58, Some(60)),
    ];
    assert_eq!(went(&all, &past, 500), expected);
}

#[test]
fn the_clock_goes_on_while_it_works_and_while_it_needs_you() {
    let begins = (20, EventKind::TurnStarted);
    let earlier = [past(*TOP, 0, 10, false, &[])];
    let works = threads(&[(*TOP, None, std::slice::from_ref(&begins))]);
    let since = [(Work, 0, Some(10)), (Waiting, 10, Some(20))];
    let expected = [since[0], since[1], (Work, 20, None)];
    assert_eq!(went(&works, &earlier, 90), expected);
    let held = threads(&[(*TOP, None, &[begins, (30, asked(true))])]);
    let expected = [since[0], since[1], (Work, 20, Some(30)), (You, 30, None)];
    assert_eq!(went(&held, &earlier, 90), expected);
    let asks = threads(&[(*TOP, None, &[(8, asked(false))])]);
    let expected = [(Work, 0, Some(10)), (You, 10, None)];
    assert_eq!(went(&asks, &earlier, 90), expected);
}

#[test]
fn subthreads_that_work_at_once_count_once() {
    let begins = [(40, EventKind::TurnStarted)];
    let all = threads(&[(*TOP, None, &[]), (*BELOW, Some(*TOP), &begins)]);
    let deleted = ThreadId::made_at(6 * S);
    let past = [
        past(*TOP, 0, 10, false, &[]),
        past(*BELOW, 5, 20, true, &[]),
        past(deleted, 8, 30, true, &[]),
    ];
    let expected = [
        (Work, 0, Some(30)),
        (Waiting, 30, Some(40)),
        (Work, 40, None),
    ];
    assert_eq!(went(&all, &past, 50), expected);
}

#[test]
fn a_moment_between_two_turns_isnt_a_wait() {
    let all = threads(&[(*TOP, None, &[])]);
    let mut turns = [
        past(*TOP, 0, 10, false, &[]),
        past(*TOP, 10, 20, false, &[]),
    ];
    turns[1].turn.began_ms += 900;
    assert_eq!(went(&all, &turns, 50), [(Work, 0, Some(20))]);
}

#[test]
fn a_device_whose_clock_is_ahead_doesnt_make_it_longer() {
    let all = threads(&[(*TOP, None, &[(70, EventKind::TurnStarted)])]);
    let past = [past(*TOP, 0, 60, false, &[])];
    assert_eq!(went(&all, &past, 50), [(Work, 0, None)]);
}
