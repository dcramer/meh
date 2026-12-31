use super::{
    super::Look,
    super::tests::with,
    cache::{Answer, Held, LookedFor, Took},
    *,
};
use crate::shared::error::Error;
use meh_proto::{
    event::{Awaited, Checks, PrState, PrStatus},
    id::ThreadId,
};
use std::collections::BTreeMap;

fn id(number: u64) -> PrId {
    PrId::new("acme/api", number).unwrap()
}

fn titled(title: &str) -> PrDetail {
    let pr = serde_json::json!({
        "number": 1, "url": "https://github.com/acme/api/pull/1", "title": title,
        "branch": "meh/fix-it", "state": "open", "checks": [], "reviews": [], "comments": [],
        "mergeable": "yes", "changes_requested": false,
    });
    serde_json::from_value(pr).unwrap()
}

fn look(number: u64) -> Look {
    let who = Some("dana".into());
    let asked_ms = number * 1000;
    Look {
        who,
        number,
        asked_ms,
    }
}

fn read(title: &str) -> Answer {
    Answer::Read(Box::new(titled(title)), title.to_owned())
}

fn takes(pulls: &mut Pulls, number: u64, answer: Answer) -> Took {
    pulls.takes(&look(number), &BTreeMap::new(), [(id(1), answer)].into())
}

fn is(pulls: &Pulls) -> (&str, u64, Option<&str>) {
    let known = pulls.known(&id(1)).unwrap();
    (&known.is.title, known.as_of_ms, known.trouble.as_deref())
}

#[test]
fn only_what_changed_is_read_and_is_news() {
    let mut pulls = Pulls::default();
    let first = takes(&mut pulls, 1, Answer::Peeked("one".into()));
    assert_eq!(first.to_read, [(id(1), "one".to_owned())].into());
    assert_eq!(takes(&mut pulls, 1, read("one")).news.len(), 1);
    let same = takes(&mut pulls, 2, Answer::Peeked("one".into()));
    assert!(same.news.is_empty() && same.to_read.is_empty());
    assert_eq!(is(&pulls), ("one", 2000, None), "it's still so");
    let changed = takes(&mut pulls, 3, Answer::Peeked("two".into()));
    assert_eq!((changed.news.len(), changed.to_read.len()), (0, 1));
    assert_eq!(takes(&mut pulls, 3, read("two")).news.len(), 1);
}

#[test]
fn it_knows_since_when_nothing_happened() {
    let mut pulls = Pulls::default();
    let mut after = |number, answer| {
        takes(&mut pulls, number, answer);
        pulls.changed_ms(&id(1))
    };
    assert_eq!(after(1, read("one")), 1000);
    assert_eq!(after(2, Answer::Peeked("one".into())), 1000);
    assert_eq!(after(3, read("one")), 1000, "only its mark changed");
    let down = Answer::Failed(Error::Unreachable("GitHub"));
    assert_eq!(after(4, down), 1000);
    assert_eq!(after(5, read("two")), 5000);
}

#[test]
fn an_old_answer_with_its_trouble_is_better_than_none() {
    let mut pulls = Pulls::default();
    let down = || Answer::Failed(Error::Unreachable("GitHub"));
    let none = takes(&mut pulls, 1, down());
    assert!(none.news.is_empty() && pulls.known(&id(1)).is_none());
    takes(&mut pulls, 2, read("one"));
    assert_eq!(takes(&mut pulls, 3, down()).news.len(), 1);
    let trouble = Some("couldn't reach GitHub");
    assert_eq!(is(&pulls), ("one", 2000, trouble));
    assert!(takes(&mut pulls, 4, down()).news.is_empty(), "it's known");
    let back = takes(&mut pulls, 5, Answer::Peeked("one".into()));
    assert_eq!((back.news.len(), back.to_read.len()), (1, 0));
    assert_eq!(is(&pulls), ("one", 5000, None));
}

#[test]
fn the_answer_to_a_later_look_stays_whichever_comes_last() {
    let mut pulls = Pulls::default();
    takes(&mut pulls, 1, read("one"));
    takes(&mut pulls, 3, read("merged"));
    for late in [
        read("late"),
        Answer::Peeked("late".into()),
        Answer::Failed(Error::Unreachable("GitHub")),
    ] {
        let took = takes(&mut pulls, 2, late);
        assert!(took.news.is_empty() && took.to_read.is_empty());
        assert_eq!(is(&pulls), ("merged", 3000, None));
    }
}

#[test]
fn a_later_look_that_failed_loses_no_answer_and_its_trouble_stays() {
    let mut pulls = Pulls::default();
    takes(&mut pulls, 1, read("open"));
    let down = || Answer::Failed(Error::Unreachable("GitHub"));
    takes(&mut pulls, 4, down());
    let took = takes(&mut pulls, 3, Answer::Peeked("merged".into()));
    assert_eq!(took.to_read.len(), 1);
    assert_eq!(takes(&mut pulls, 3, read("merged")).news.len(), 1);
    let trouble = Some("couldn't reach GitHub");
    assert_eq!(is(&pulls), ("merged", 3000, trouble));
    takes(&mut pulls, 2, read("open"));
    assert_eq!(is(&pulls), ("merged", 3000, trouble));
    takes(&mut pulls, 5, Answer::Peeked("merged".into()));
    assert_eq!(is(&pulls), ("merged", 5000, None));
}

#[test]
fn whats_wanted_newer_is_met_by_a_look_that_began_after() {
    let mut pulls = Pulls::default();
    takes(&mut pulls, 1, read("one"));
    let met = |after_ms, after_look, now| {
        let wanted = Wanted {
            after_ms,
            after_look,
        };
        pulls.that_meets(&id(1), wanted, now).is_some()
    };
    assert!(met(999, 1, 5000), "it's recent enough");
    assert!(!met(1000, 1, 5000), "it's too old");
    assert!(!met(999, 1, 500), "it's from the future");
    assert!(met(9000, 0, 5000), "it was asked for after");
}

#[test]
fn whats_kept_is_read_as_it_was() {
    let kept = serde_json::json!({
        "is": titled("one"), "as_of_ms": 7, "trouble": "couldn't reach GitHub", "mark": "one",
        "changed_ms": 5,
    });
    let held: Held = serde_json::from_value(kept.clone()).unwrap();
    assert_eq!(serde_json::to_value(&held).unwrap(), kept);
    let mut pulls = Pulls::of(BTreeMap::from([(id(1), held)]));
    assert_eq!(is(&pulls), ("one", 7, Some("couldn't reach GitHub")));
    let same = takes(&mut pulls, 1, Answer::Peeked("one".into()));
    assert!(same.to_read.is_empty(), "it isn't read again");
}

#[test]
fn only_a_look_that_worked_says_what_it_looked_for() {
    let mut pulls = Pulls::default();
    let wait = WaitId::made_at(1);
    let its = LookedFor::from([(ThreadId::made_at(1), vec![wait])]);
    let looked_for = BTreeMap::from([(id(1), its.clone())]);
    let mut looks = |number, looked_for: &BTreeMap<_, _>, answer| {
        let took = pulls.takes(&look(number), looked_for, [(id(1), answer)].into());
        let is_told = took.to_tell.contains(&id(1));
        (is_told, pulls.looked_for(&id(1)).cloned())
    };
    let nothing = BTreeMap::new();
    let same = || Answer::Peeked("one".into());
    let down = || Answer::Failed(Error::Unreachable("GitHub"));
    assert_eq!(
        looks(1, &nothing, read("one")),
        (true, Some(LookedFor::new()))
    );
    assert_eq!(looks(2, &nothing, same()), (false, Some(LookedFor::new())));
    assert_eq!(looks(3, &looked_for, same()), (true, Some(its.clone())));
    assert_eq!(
        looks(4, &looked_for, down()),
        (true, None),
        "its trouble is news"
    );
    assert_eq!(looks(5, &looked_for, down()), (false, None));
    assert_eq!(looks(6, &looked_for, same()), (true, Some(its)));
    assert_eq!(looks(7, &nothing, same()), (false, Some(LookedFor::new())));
}

#[test]
fn a_thread_that_begins_to_wait_or_gives_up_wants_a_look() {
    let begins_at_all = |before: Option<&Summary>, now: &Summary| {
        let mut its = prs_of(now);
        its.any(|(id, pr)| begins_to_wait(before, now, (&id, pr)))
    };
    let begins = |before: &Summary, now: &Summary| begins_at_all(Some(before), now);
    let rests = with(1, None);
    let waits = with(1, Some(Awaited::Checks { pr: None }));
    assert!(begins(&rests, &waits) && begins_at_all(None, &waits));
    assert!(!begins(&waits, &waits) && !begins(&waits, &rests));
    assert!(
        begins(&with(2, Some(Awaited::Checks { pr: None })), &waits),
        "it's another one"
    );

    let mut gave_up = rests.clone();
    let pr = gave_up.pr.as_mut().unwrap();
    pr.status = PrStatus::of(PrState::Open, Checks::Failing, false);
    assert!(begins(&rests, &gave_up) && begins(&waits, &gave_up));
    let mut says_more = gave_up.clone();
    says_more.seq += 1;
    assert!(!begins(&gave_up, &says_more), "it's known already");
}

#[test]
fn a_small_clock_step_back_never_stamps_a_later_look_older() {
    use super::super::monotonic_asked_ms;

    let minute = 60_000;
    let first = monotonic_asked_ms(0, 100 * minute);
    assert_eq!(first, 100 * minute);
    assert_eq!(
        monotonic_asked_ms(first, 100 * minute - 5),
        first,
        "a small NTP/VM backward adjustment keeps timestamps monotonic for workers"
    );
    assert_eq!(
        monotonic_asked_ms(first, 99 * minute),
        first,
        "any backward step within the worker's clock_stepped_back threshold clamps"
    );
    assert_eq!(
        monotonic_asked_ms(first, 10 * minute),
        10 * minute,
        "a large clock step back resets in lockstep with clock_stepped_back"
    );
}
