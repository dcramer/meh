use meh_proto::{id::ThreadId, thread::Summary};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

#[must_use]
pub fn may_let_go(summary: &Summary, stays_ms: Option<u64>, now_ms: u64) -> bool {
    if summary.has_expired() {
        return true;
    }
    let archived_at_ms = summary.archived.and(summary.archived_at_ms);
    let since_ms = archived_at_ms.map(|at| at.max(summary.last_active_ms));
    let is_over = |(at, stays)| now_ms.saturating_sub(at) >= stays;
    since_ms.zip(stays_ms).is_some_and(is_over)
}

#[must_use]
pub fn may_make_room(summary: &Summary, now_ms: u64) -> bool {
    let just_archived_ms = Due::STAYS_FOR.as_millis() as u64;
    may_let_go(summary, Some(just_archived_ms), now_ms)
}

#[must_use]
pub fn makes_room<'a>(
    threads: impl IntoIterator<Item = (ThreadId, &'a Summary, u64)>,
    most_bytes: u64,
    now_ms: u64,
) -> Vec<ThreadId> {
    let mut threads: Vec<_> = threads.into_iter().collect();
    threads.retain(|(_, summary, _)| summary.archived.is_some() && !summary.has_expired());
    let mut all_bytes: u64 = threads.iter().map(|(_, _, bytes)| bytes).sum();
    threads.retain(|(_, summary, bytes)| *bytes > 0 && may_make_room(summary, now_ms));
    threads.sort_by_key(|(thread, summary, _)| {
        let used_ms = summary.archived_at_ms.max(Some(summary.last_active_ms));
        (used_ms, *thread)
    });
    let goes = threads.into_iter().take_while(|(_, _, bytes)| {
        let is_over = all_bytes > most_bytes;
        all_bytes = all_bytes.saturating_sub(*bytes);
        is_over
    });
    goes.map(|(thread, _, _)| thread).collect()
}

#[derive(Debug, Default)]
pub struct Due(HashMap<ThreadId, Instant>);

impl Due {
    pub const STAYS_FOR: Duration = Duration::from_secs(60 * 60);

    pub fn look<'a>(
        &mut self,
        threads: impl IntoIterator<Item = (ThreadId, &'a Summary)>,
        stays_ms: Option<u64>,
        now_ms: u64,
        at: Instant,
    ) -> Vec<ThreadId> {
        let (mut may, mut due) = (vec![], HashMap::new());
        for (thread, summary) in threads {
            if summary.has_expired() {
                may.push(thread);
            } else if may_let_go(summary, stays_ms, now_ms) {
                due.insert(thread, *self.0.get(&thread).unwrap_or(&at));
            }
        }
        self.0 = due;
        let for_long = |since: &Instant| at.saturating_duration_since(*since) >= Self::STAYS_FOR;
        let due = self.0.iter().filter(|(_, since)| for_long(since));
        may.extend(due.map(|(thread, _)| *thread));
        may.sort_unstable();
        may
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        event::{Archived, Event, EventKind, ModelChoice},
        id::{DeviceId, MessageId, ProfileId},
    };

    const DAY: u64 = 24 * 60 * 60 * 1000;
    const MONTH: Option<u64> = Some(30 * DAY);

    fn after(kinds: impl IntoIterator<Item = (u64, EventKind)>) -> Summary {
        let created = EventKind::Created {
            title: "t".into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            parent: None,
            is_sandboxed: false,
        };
        let mut summary = Summary::start(&Event {
            seq: 1,
            at_ms: 0,
            kind: created,
        })
        .unwrap();
        for (seq, (at_ms, kind)) in (2..).zip(kinds) {
            summary.apply(&Event { seq, at_ms, kind }).unwrap();
        }
        summary
    }

    fn archived(at_ms: u64) -> (u64, EventKind) {
        let why = Archived::ByHand;
        (at_ms, EventKind::archived(why))
    }

    #[test]
    fn it_goes_thirty_days_after_archiving_and_never_before() {
        let summary = after([archived(DAY)]);
        assert!(!may_let_go(&summary, MONTH, 0), "the clock was set back");
        assert!(!may_let_go(&summary, MONTH, 31 * DAY - 1));
        assert!(may_let_go(&summary, MONTH, 31 * DAY));
        assert!(
            !may_let_go(&after([]), MONTH, 1000 * DAY),
            "it isn't archived"
        );
    }

    #[test]
    fn what_expired_makes_nothing_else_go() {
        let (older, newer) = (after([archived(DAY)]), after([archived(2 * DAY)]));
        let expired = after([archived(2 * DAY), (2 * DAY, EventKind::Expired)]);
        let [first, second] = [1, 2].map(ThreadId::made_at);
        let goes =
            |newer: &Summary| makes_room([(first, &older, 60), (second, newer, 60)], 100, 9 * DAY);
        assert_eq!(goes(&newer), [first]);
        assert_eq!(goes(&expired), []);
    }

    #[test]
    fn it_goes_when_you_chose_or_stays_forever() {
        let summary = after([archived(DAY)]);
        assert!(!may_let_go(&summary, Some(7 * DAY), 8 * DAY - 1));
        assert!(may_let_go(&summary, Some(7 * DAY), 8 * DAY));
        assert!(!may_let_go(&summary, None, 10_000 * DAY));
    }

    #[test]
    fn the_least_recently_used_make_room_whole_and_no_more_than_needed() {
        let [old, newer, newest, open] = [1, 2, 3, 4].map(ThreadId::made_at);
        let all = [
            (newest, after([archived(9 * DAY)])),
            (old, after([archived(3 * DAY)])),
            (newer, after([archived(5 * DAY)])),
            (open, after([])),
        ];
        let goes = |most, now_ms| {
            let all = all.iter().map(|(thread, summary)| (*thread, summary, 10));
            makes_room(all, most, now_ms)
        };
        assert_eq!(goes(30, 20 * DAY), []);
        assert_eq!(goes(29, 20 * DAY), [old]);
        assert_eq!(goes(15, 20 * DAY), [old, newer]);
        assert_eq!(goes(0, 20 * DAY), [old, newer, newest]);
        assert_eq!(goes(0, 9 * DAY), [old, newer], "that was archived just now");
    }

    #[test]
    fn one_archived_while_the_clock_was_behind_counts_from_what_it_did_last() {
        let said = EventKind::note("Hi");
        let summary = after([(100 * DAY, said), archived(DAY)]);
        assert!(!may_let_go(&summary, MONTH, 130 * DAY - 1));
        assert!(may_let_go(&summary, MONTH, 130 * DAY));
    }

    #[test]
    fn a_clock_thats_ahead_for_a_moment_lets_nothing_go() {
        let (thread, summary) = (ThreadId::made_at(1), after([archived(DAY)]));
        let (mut due, start) = (Due::default(), Instant::now());
        let mut looks = |day: u64, minutes: u64| {
            let at = start + Duration::from_secs(minutes * 60);
            due.look([(thread, &summary)], MONTH, day * DAY, at)
        };
        assert_eq!(looks(500, 0), []);
        assert_eq!(looks(500, 59), []);
        assert_eq!(looks(2, 60), [], "it's right again");
        assert_eq!(looks(31, 120), [], "it starts over");
        assert_eq!(looks(31, 180), [thread]);
        assert_eq!(looks(31, 181), [thread]);
    }

    #[test]
    fn what_an_expired_one_had_goes_at_once_whatever_the_setting() {
        let (thread, summary) = (
            ThreadId::made_at(1),
            after([archived(DAY), (DAY, EventKind::Expired)]),
        );
        for stays_ms in [MONTH, None] {
            assert!(may_let_go(&summary, stays_ms, DAY));
            let goes = Due::default().look([(thread, &summary)], stays_ms, DAY, Instant::now());
            assert_eq!(goes, [thread]);
        }
    }

    #[test]
    fn a_pinned_one_goes_like_any_other_once_archived() {
        let pinned = (0, EventKind::Pinned { pinned: true });
        let summary = after([pinned, archived(DAY)]);
        assert!(!may_let_go(&summary, MONTH, 31 * DAY - 1));
        assert!(may_let_go(&summary, MONTH, 31 * DAY));
    }

    #[test]
    fn restoring_one_stops_its_clock_and_archiving_it_starts_over() {
        let said = EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![],
            device: Some(DeviceId::made_at(1)),
            queued: false,
            from: None,
        };
        for comes_back in [EventKind::Restored, said] {
            let restored = [archived(DAY), (20 * DAY, comes_back)];
            assert!(!may_let_go(&after(restored.clone()), MONTH, 1000 * DAY));
            let again = after(restored.into_iter().chain([archived(40 * DAY)]));
            assert!(!may_let_go(&again, MONTH, 70 * DAY - 1));
            assert!(may_let_go(&again, MONTH, 70 * DAY));
        }
    }
}
