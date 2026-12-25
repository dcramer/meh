use meh_proto::{id::ThreadId, thread::Summary};

const JUST_ARCHIVED_MS: u64 = 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub stays_ms: Option<u64>,
    pub most_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MayExpire {
    pub thread: ThreadId,
    pub archived_at_ms: u64,
    pub last_active_ms: u64,
    pub bytes: u64,
}

impl MayExpire {
    #[must_use]
    pub fn of(thread: ThreadId, summary: &Summary, bytes: u64) -> Option<Self> {
        let archived_at_ms = summary.archived.and(summary.archived_at_ms)?;
        (!summary.has_expired()).then_some(Self {
            thread,
            archived_at_ms,
            last_active_ms: summary.last_active_ms,
            bytes,
        })
    }

    fn is_archived_for(&self, ms: u64, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.archived_at_ms) >= ms
    }
}

#[must_use]
pub fn what_expires(
    archived: impl IntoIterator<Item = MayExpire>,
    rules: Rules,
    now_ms: u64,
) -> Vec<MayExpire> {
    let mut all: Vec<_> = archived.into_iter().collect();
    all.sort_by_key(|its| (its.last_active_ms, its.thread));
    let is_over = |its: &MayExpire| {
        let stays_ms = rules.stays_ms;
        stays_ms.is_some_and(|ms| its.is_archived_for(ms, now_ms))
    };
    let (mut goes, stays): (Vec<_>, Vec<_>) = all.into_iter().partition(is_over);
    let mut left: u64 = stays.iter().map(|its| its.bytes).sum();
    let makes_room =
        |its: &MayExpire| its.bytes > 0 && its.is_archived_for(JUST_ARCHIVED_MS, now_ms);
    for its in stays.into_iter().filter(makes_room) {
        if rules.most_bytes.is_none_or(|most| left <= most) {
            break;
        }
        left -= its.bytes;
        goes.push(its);
    }
    goes
}

#[must_use]
pub fn expired_long_ago(summary: &Summary, stays_ms: Option<u64>, now_ms: u64) -> bool {
    let since = summary.expired_at_ms.zip(stays_ms);
    since.is_some_and(|(at_ms, stays_ms)| now_ms.saturating_sub(at_ms) >= stays_ms)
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
        let its = MayExpire::of(ThreadId::made_at(1), summary, 0);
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
        assert!(!expired_long_ago(&expired, month, 70 * DAY - 1));
        assert!(expired_long_ago(&expired, month, 70 * DAY));
        assert!(!expired_long_ago(&expired, None, 1000 * DAY));
        let only_archived = after([archived(DAY)]);
        assert!(!expired_long_ago(&only_archived, month, 1000 * DAY));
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

    fn used_and_archived(thread: ThreadId, used_ms: u64, at_ms: u64, bytes: u64) -> MayExpire {
        MayExpire {
            thread,
            archived_at_ms: at_ms,
            last_active_ms: used_ms,
            bytes,
        }
    }

    #[test]
    fn the_least_recently_used_make_room_whole_and_no_more_than_needed() {
        let [old, newer, newest, empty] = [1, 2, 3, 4].map(ThreadId::made_at);
        let all = [
            used_and_archived(newest, 8 * DAY, 9 * DAY, 10),
            used_and_archived(old, DAY, 5 * DAY, 10),
            used_and_archived(empty, 0, DAY, 0),
            used_and_archived(newer, 2 * DAY, 3 * DAY, 10),
        ];
        let goes = |stays_ms, most_bytes, day| {
            let rules = Rules {
                stays_ms,
                most_bytes: Some(most_bytes),
            };
            let goes = what_expires(all, rules, day * DAY).into_iter();
            goes.map(|its| its.thread).collect::<Vec<_>>()
        };
        assert_eq!(goes(None, 30, 20), []);
        assert_eq!(goes(None, 29, 20), [old]);
        assert_eq!(goes(None, 15, 20), [old, newer]);
        assert_eq!(goes(None, 0, 20), [old, newer, newest]);
        assert_eq!(goes(None, 5, 9), [old, newer], "that was archived just now");
        assert_eq!(
            goes(Some(16 * DAY), 20, 20),
            [empty, newer],
            "time made room"
        );
        assert_eq!(goes(Some(16 * DAY), 10, 20), [empty, newer, old]);
    }

    #[test]
    fn one_archived_just_now_stays_but_takes_room() {
        let (old, new) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let hour = JUST_ARCHIVED_MS;
        let all = [
            used_and_archived(old, 0, hour, 4),
            used_and_archived(new, 0, 9 * hour, 4),
        ];
        let goes = |most_bytes| {
            let rules = Rules {
                stays_ms: None,
                most_bytes: Some(most_bytes),
            };
            let goes = what_expires(all, rules, 9 * hour + 1).into_iter();
            goes.map(|its| its.thread).collect::<Vec<_>>()
        };
        assert_eq!(goes(8), []);
        assert_eq!(goes(5), [old]);
        assert_eq!(goes(1), [old]);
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
