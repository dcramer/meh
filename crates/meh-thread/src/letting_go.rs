use meh_proto::{id::ThreadId, thread::Summary};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const STAYS_ONCE_ARCHIVED_MS: u64 = 30 * 24 * 60 * 60 * 1000;

#[must_use]
pub fn may_let_go(summary: &Summary, now_ms: u64) -> bool {
    let archived_at_ms = summary.archived.and(summary.archived_at_ms);
    let since_ms = archived_at_ms.map(|at| at.max(summary.last_active_ms));
    !summary.pinned
        && since_ms.is_some_and(|at| now_ms.saturating_sub(at) >= STAYS_ONCE_ARCHIVED_MS)
}

#[derive(Debug, Default)]
pub struct Due(HashMap<ThreadId, Instant>);

impl Due {
    pub const STAYS_FOR: Duration = Duration::from_secs(60 * 60);

    pub fn look<'a>(
        &mut self,
        threads: impl IntoIterator<Item = (ThreadId, &'a Summary)>,
        now_ms: u64,
        at: Instant,
    ) -> Vec<ThreadId> {
        let due = threads
            .into_iter()
            .filter(|(_, summary)| may_let_go(summary, now_ms));
        let since = due.map(|(thread, _)| (thread, *self.0.get(&thread).unwrap_or(&at)));
        self.0 = since.collect();
        let for_long = |since: &Instant| at.saturating_duration_since(*since) >= Self::STAYS_FOR;
        let mut may: Vec<_> = self.0.iter().filter(|(_, since)| for_long(since)).collect();
        may.sort_unstable();
        may.into_iter().map(|(thread, _)| *thread).collect()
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

    fn after(kinds: impl IntoIterator<Item = (u64, EventKind)>) -> Summary {
        let created = EventKind::Created {
            title: "t".into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            parent: None,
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
        (at_ms, EventKind::Archived { why })
    }

    #[test]
    fn it_goes_thirty_days_after_archiving_and_never_before() {
        let summary = after([archived(DAY)]);
        assert!(!may_let_go(&summary, 0), "the clock was set back");
        assert!(!may_let_go(&summary, 31 * DAY - 1));
        assert!(may_let_go(&summary, 31 * DAY));
        assert!(!may_let_go(&after([]), 1000 * DAY), "it isn't archived");
    }

    #[test]
    fn one_archived_while_the_clock_was_behind_counts_from_what_it_did_last() {
        let said = EventKind::note("Hi");
        let summary = after([(100 * DAY, said), archived(DAY)]);
        assert!(!may_let_go(&summary, 130 * DAY - 1));
        assert!(may_let_go(&summary, 130 * DAY));
    }

    #[test]
    fn a_clock_thats_ahead_for_a_moment_lets_nothing_go() {
        let (thread, summary) = (ThreadId::made_at(1), after([archived(DAY)]));
        let (mut due, start) = (Due::default(), Instant::now());
        let mut looks = |day: u64, minutes: u64| {
            let at = start + Duration::from_secs(minutes * 60);
            due.look([(thread, &summary)], day * DAY, at)
        };
        assert_eq!(looks(500, 0), []);
        assert_eq!(looks(500, 59), []);
        assert_eq!(looks(2, 60), [], "it's right again");
        assert_eq!(looks(31, 120), [], "it starts over");
        assert_eq!(looks(31, 180), [thread]);
        assert_eq!(looks(31, 181), [thread]);
    }

    #[test]
    fn what_someone_pinned_stays_until_they_unpin_it() {
        let pinned = |pinned| (2 * DAY, EventKind::Pinned { pinned });
        let summary = after([archived(DAY), pinned(true)]);
        assert!(!may_let_go(&summary, 1000 * DAY));
        let summary = after([archived(DAY), pinned(true), pinned(false)]);
        assert!(may_let_go(&summary, 31 * DAY));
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
            assert!(!may_let_go(&after(restored.clone()), 1000 * DAY));
            let again = after(restored.into_iter().chain([archived(40 * DAY)]));
            assert!(!may_let_go(&again, 70 * DAY - 1));
            assert!(may_let_go(&again, 70 * DAY));
        }
    }
}
