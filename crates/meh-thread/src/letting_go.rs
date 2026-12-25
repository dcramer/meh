use meh_proto::{id::ThreadId, thread::Summary};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const JUST_ARCHIVED_MS: u64 = 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub stays_ms: Option<u64>,
    pub most_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AsArchived {
    pub archived_at_ms: u64,
    pub last_active_ms: u64,
}

impl AsArchived {
    #[must_use]
    pub fn of(summary: &Summary) -> Option<Self> {
        let archived_at_ms = summary.archived.and(summary.archived_at_ms)?;
        (!summary.has_expired()).then_some(Self {
            archived_at_ms,
            last_active_ms: summary.last_active_ms,
        })
    }

    fn used_ms(self) -> u64 {
        self.archived_at_ms.max(self.last_active_ms)
    }

    fn is_unused_for(self, ms: u64, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.used_ms()) >= ms
    }
}

#[must_use]
pub fn what_expires(
    archived: impl IntoIterator<Item = (ThreadId, AsArchived, u64)>,
    rules: Rules,
    now_ms: u64,
) -> Vec<(ThreadId, AsArchived)> {
    let mut all: Vec<_> = archived.into_iter().collect();
    all.sort_by_key(|(thread, seen, _)| (seen.used_ms(), *thread));
    let may_go = |seen: AsArchived| seen.is_unused_for(JUST_ARCHIVED_MS, now_ms);
    let is_over = |seen: AsArchived| {
        let stays_ms = rules.stays_ms;
        may_go(seen) && stays_ms.is_some_and(|ms| seen.is_unused_for(ms, now_ms))
    };
    let (mut goes, stays): (Vec<_>, Vec<_>) =
        all.into_iter().partition(|(_, seen, _)| is_over(*seen));
    let mut left: u64 = stays.iter().map(|(_, _, bytes)| bytes).sum();
    let is_too_much = |left: u64| rules.most_bytes.is_some_and(|most| left > most);
    let has_some = |(_, seen, bytes): &(_, AsArchived, u64)| *bytes > 0 && may_go(*seen);
    for its in stays.into_iter().filter(has_some) {
        if !is_too_much(left) {
            break;
        }
        left -= its.2;
        goes.push(its);
    }
    goes.into_iter()
        .map(|(thread, seen, _)| (thread, seen))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AsExpired {
    pub expired_at_ms: u64,
    pub last_active_ms: u64,
}

impl AsExpired {
    #[must_use]
    pub fn of(summary: &Summary) -> Option<Self> {
        Some(Self {
            expired_at_ms: summary.expired_at_ms?,
            last_active_ms: summary.last_active_ms,
        })
    }
}

#[must_use]
pub fn expired_long_ago(
    summary: &Summary,
    stays_ms: Option<u64>,
    now_ms: u64,
) -> Option<AsExpired> {
    let seen = AsExpired::of(summary)?;
    let used_ms = seen.expired_at_ms.max(seen.last_active_ms);
    let used_ms = summary
        .archived_at_ms
        .map_or(used_ms, |at_ms| used_ms.max(at_ms));
    (now_ms.saturating_sub(used_ms) >= stays_ms?).then_some(seen)
}

#[derive(Debug)]
pub struct Due<S>(HashMap<ThreadId, (S, Instant)>);

impl<S> Default for Due<S> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<S: Copy + PartialEq> Due<S> {
    pub const STAYS_FOR: Duration = Duration::from_secs(60 * 60);

    pub fn for_long(&mut self, due: Vec<(ThreadId, S)>, at: Instant) -> Vec<(ThreadId, S)> {
        let since = |(thread, seen): &(ThreadId, S)| match self.0.get(thread) {
            Some((before, since)) if before == seen => *since,
            _ => at,
        };
        let since: Vec<_> = due.iter().map(since).collect();
        let mut all: Vec<_> = due.into_iter().zip(since).collect();
        all.sort_by_key(|(_, since)| *since);
        let kept = all.iter();
        self.0 = kept
            .map(|((thread, seen), since)| (*thread, (*seen, *since)))
            .collect();
        let is_long = |since: Instant| at.saturating_duration_since(since) >= Self::STAYS_FOR;
        let long = all.into_iter().filter(|(_, since)| is_long(*since));
        long.map(|(its, _)| its).collect()
    }

    pub fn starts_over(&mut self, thread: ThreadId) {
        self.0.remove(&thread);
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
    const MONTH: Rules = Rules {
        stays_ms: Some(30 * DAY),
        most_bytes: None,
    };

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

    fn expires(summary: &Summary, rules: Rules, now_ms: u64) -> bool {
        let its = AsArchived::of(summary).map(|seen| (ThreadId::made_at(1), seen, 0));
        !what_expires(its, rules, now_ms).is_empty()
    }

    #[test]
    fn it_expires_thirty_days_after_archiving_and_never_before() {
        let summary = after([archived(DAY)]);
        assert!(!expires(&summary, MONTH, 0), "the clock was set back");
        assert!(!expires(&summary, MONTH, 31 * DAY - 1));
        assert!(expires(&summary, MONTH, 31 * DAY));
        assert!(!expires(&after([]), MONTH, 1000 * DAY), "it's open");
        let expired = after([archived(DAY), (2 * DAY, EventKind::Expired)]);
        assert!(!expires(&expired, MONTH, 1000 * DAY), "it has already");
    }

    #[test]
    fn an_expired_one_goes_once_its_time_is_over_and_never_by_default() {
        let expired = after([archived(DAY), (40 * DAY, EventKind::Expired)]);
        let month = Some(30 * DAY);
        let goes = |summary, now_ms| {
            let its = expired_long_ago(summary, month, now_ms)?;
            Some(its.expired_at_ms)
        };
        assert_eq!(goes(&expired, 0), None, "the clock was set back");
        assert_eq!(goes(&expired, 70 * DAY - 1), None);
        assert_eq!(goes(&expired, 70 * DAY), Some(40 * DAY));
        assert_eq!(expired_long_ago(&expired, None, 1000 * DAY), None);
        let only_archived = after([archived(DAY)]);
        assert_eq!(goes(&only_archived, 1000 * DAY), None);
        let behind = after([archived(50 * DAY), (DAY, EventKind::Expired)]);
        assert_eq!(goes(&behind, 80 * DAY - 1), None, "its clock was wrong");
        assert_eq!(goes(&behind, 80 * DAY), Some(DAY));
    }

    #[test]
    fn it_expires_when_you_chose_or_never() {
        let summary = after([archived(DAY)]);
        let week = Rules {
            stays_ms: Some(7 * DAY),
            ..MONTH
        };
        assert!(!expires(&summary, week, 8 * DAY - 1));
        assert!(expires(&summary, week, 8 * DAY));
        assert!(!expires(&summary, Rules::default(), 10_000 * DAY));
    }

    #[test]
    fn the_least_recently_used_make_room_whole_and_no_more_than_needed() {
        let [old, newer, newest, empty] = [1, 2, 3, 4].map(ThreadId::made_at);
        let archived_on = |day| AsArchived {
            archived_at_ms: day * DAY,
            last_active_ms: 0,
        };
        let all = [
            (newest, archived_on(9), 10),
            (old, archived_on(3), 10),
            (empty, archived_on(1), 0),
            (newer, archived_on(5), 10),
        ];
        let goes = |stays_ms, most_bytes, day| {
            let rules = Rules {
                stays_ms,
                most_bytes: Some(most_bytes),
            };
            let goes = what_expires(all, rules, day * DAY).into_iter();
            goes.map(|(thread, _)| thread).collect::<Vec<_>>()
        };
        assert_eq!(goes(None, 30, 20), []);
        assert_eq!(goes(None, 29, 20), [old]);
        assert_eq!(goes(None, 15, 20), [old, newer]);
        assert_eq!(goes(None, 0, 20), [old, newer, newest]);
        assert_eq!(goes(None, 5, 9), [old, newer], "that was archived just now");
        assert_eq!(goes(Some(16 * DAY), 20, 20), [empty, old], "time made room");
        assert_eq!(goes(Some(16 * DAY), 10, 20), [empty, old, newer]);
    }

    #[test]
    fn one_archived_just_now_stays_but_takes_room() {
        let seen = |hour: u64| AsArchived {
            archived_at_ms: hour * JUST_ARCHIVED_MS,
            last_active_ms: 0,
        };
        let (old, new) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let goes = |stays_ms, most_bytes| {
            let rules = Rules {
                stays_ms,
                most_bytes,
            };
            let all = [(old, seen(1), 4), (new, seen(9), 4)];
            let goes = what_expires(all, rules, 9 * JUST_ARCHIVED_MS + 1);
            goes.into_iter()
                .map(|(thread, _)| thread)
                .collect::<Vec<_>>()
        };
        assert_eq!(goes(None, Some(8)), []);
        assert_eq!(goes(None, Some(5)), [old]);
        assert_eq!(goes(None, Some(1)), [old]);
        assert_eq!(goes(Some(0), None), [old]);
    }

    #[test]
    fn one_archived_while_the_clock_was_behind_counts_from_what_it_did_last() {
        let said = EventKind::note("Hi");
        let summary = after([(100 * DAY, said), archived(DAY)]);
        assert!(!expires(&summary, MONTH, 130 * DAY - 1));
        assert!(expires(&summary, MONTH, 130 * DAY));
    }

    #[test]
    fn its_due_for_an_hour_as_it_is_before_it_goes() {
        let thread = ThreadId::made_at(1);
        let seen = |last_active_ms| AsArchived {
            archived_at_ms: 1,
            last_active_ms,
        };
        let (mut due, start) = (Due::default(), Instant::now());
        let mut looks = |its: Option<AsArchived>, minutes: u64| {
            let its = its.map(|seen| (thread, seen)).into_iter().collect();
            let goes = due.for_long(its, start + Duration::from_secs(minutes * 60));
            goes.len()
        };
        assert_eq!(looks(Some(seen(1)), 0), 0);
        assert_eq!(looks(Some(seen(1)), 59), 0);
        assert_eq!(looks(None, 60), 0, "the clock is right again");
        assert_eq!(looks(Some(seen(1)), 120), 0, "it starts over");
        assert_eq!(looks(Some(seen(2)), 180), 0, "somebody renamed it");
        assert_eq!(looks(Some(seen(2)), 239), 0);
        assert_eq!(looks(Some(seen(2)), 240), 1);
        assert_eq!(looks(Some(seen(2)), 241), 1);
    }

    #[test]
    fn one_that_was_refused_goes_behind_the_others() {
        let all = [1, 2, 3].map(|n| (ThreadId::made_at(n), ()));
        let (mut due, start) = (Due::default(), Instant::now());
        let mut looks = |hours: u32, refused: Option<ThreadId>| {
            let long = due.for_long(all.to_vec(), start + Due::<()>::STAYS_FOR * hours);
            refused.inspect(|thread| due.starts_over(*thread));
            long
        };
        assert_eq!(looks(0, None), []);
        assert_eq!(looks(1, Some(all[0].0)), all);
        assert_eq!(looks(2, None), all[1..]);
        assert_eq!(looks(3, None), [all[1], all[2], all[0]]);
    }

    #[test]
    fn a_pinned_one_goes_like_any_other_once_archived() {
        let pinned = (0, EventKind::Pinned { pinned: true });
        let summary = after([pinned, archived(DAY)]);
        assert!(!expires(&summary, MONTH, 31 * DAY - 1));
        assert!(expires(&summary, MONTH, 31 * DAY));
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
            assert!(!expires(&after(restored.clone()), MONTH, 1000 * DAY));
            let again = after(restored.into_iter().chain([archived(40 * DAY)]));
            assert!(!expires(&again, MONTH, 70 * DAY - 1));
            assert!(expires(&again, MONTH, 70 * DAY));
        }
    }
}
