use meh_proto::thread::Summary;

const STAYS_ONCE_ARCHIVED_MS: u64 = 30 * 24 * 60 * 60 * 1000;

#[must_use]
pub fn may_let_go(summary: &Summary, now_ms: u64) -> bool {
    let archived_at_ms = summary.archived.and(summary.archived_at_ms);
    !summary.pinned
        && archived_at_ms.is_some_and(|at| now_ms.saturating_sub(at) >= STAYS_ONCE_ARCHIVED_MS)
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
