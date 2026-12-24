use meh_proto::thread::{Doing, OnItsDevice, Status, Summary};

pub const STAYS_ARCHIVED_MS: u64 = 60 * 60 * 1000;
const MAY_STILL_BE_USED_MS: u64 = 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Goes {
    pub at_ms: Option<u64>,
    pub for_room_at_ms: Option<u64>,
}

impl Goes {
    const NEVER: Self = Self {
        at_ms: None,
        for_room_at_ms: None,
    };

    #[must_use]
    pub fn is_due(self, now_ms: u64) -> bool {
        self.at_ms.is_some_and(|at_ms| at_ms <= now_ms)
    }

    #[must_use]
    pub fn may_make_room(self, now_ms: u64) -> bool {
        self.for_room_at_ms.is_some_and(|at_ms| at_ms <= now_ms)
    }
}

#[must_use]
pub fn when_it_goes(
    summary: &Summary,
    worked_in_ms: Option<u64>,
    finished_stays_ms: Option<u64>,
) -> Goes {
    if let Some(archived_at_ms) = summary.archived.and(summary.archived_at_ms) {
        let after_a_while = archived_at_ms.saturating_add(STAYS_ARCHIVED_MS);
        let at_ms = match summary.has_expired() {
            true => 0,
            false => after_a_while,
        };
        return Goes {
            at_ms: Some(at_ms),
            for_room_at_ms: Some(at_ms),
        };
    }
    if !is_finished(summary) {
        return Goes::NEVER;
    }
    let used_ms = summary.last_active_ms.max(worked_in_ms.unwrap_or(0));
    let stays_ms = finished_stays_ms.filter(|_| !summary.restored);
    Goes {
        at_ms: stays_ms.map(|stays_ms| used_ms.saturating_add(stays_ms)),
        for_room_at_ms: Some(summary.last_active_ms.saturating_add(MAY_STILL_BE_USED_MS)),
    }
}

#[must_use]
pub fn is_finished(summary: &Summary) -> bool {
    let needs = Status::of(summary, OnItsDevice::default()).needs;
    summary.now().doing == Doing::Over && needs.is_none() && !summary.pinned
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        event::{Archived, Awaited, Event, EventKind, ModelChoice, Wait},
        id::{ProfileId, QuestionId, WaitId},
        thread::WaitsForYou,
    };
    use meh_testing::Pretend as _;

    const HOUR: u64 = 60 * 60 * 1000;
    const DAY: u64 = 24 * HOUR;

    fn finished_at(last_active_ms: u64) -> Summary {
        let kind = EventKind::Created {
            title: "t".into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            parent: None,
            is_sandboxed: false,
        };
        let at_ms = last_active_ms;
        Summary::start(&Event {
            seq: 1,
            at_ms,
            kind,
        })
        .unwrap()
    }

    fn archived_at(at_ms: u64) -> Summary {
        let mut summary = finished_at(0);
        summary.archived = Some(Archived::ByHand);
        summary.archived_at_ms = Some(at_ms);
        summary
    }

    fn goes(summary: &Summary, worked_in_ms: Option<u64>) -> (Option<u64>, Option<u64>) {
        let goes = when_it_goes(summary, worked_in_ms, Some(DAY));
        (goes.at_ms, goes.for_room_at_ms)
    }

    #[test]
    fn every_archived_one_goes_in_an_hour_also_when_room_is_short() {
        let its_time = (Some(DAY + HOUR), Some(DAY + HOUR));
        for why in [Archived::ByHand, Archived::WithParent, Archived::Merged] {
            let mut archived = archived_at(DAY);
            archived.archived = Some(why);
            assert_eq!(goes(&archived, None), its_time);
            archived.pinned = true;
            assert_eq!(goes(&archived, None), its_time, "a pin changes nothing");
        }
    }

    #[test]
    fn an_expired_ones_goes_at_once() {
        let mut expired = archived_at(DAY);
        expired.expired_at_ms = Some(DAY + 1);
        assert!(
            when_it_goes(&expired, None, None).is_due(0),
            "its clock was ahead"
        );
    }

    #[test]
    fn a_finished_one_goes_a_day_after_anyone_used_it() {
        let finished = finished_at(DAY);
        let for_room = Some(DAY + HOUR);
        assert_eq!(goes(&finished, None), (Some(2 * DAY), for_room));
        assert_eq!(goes(&finished, Some(3 * DAY)), (Some(4 * DAY), for_room));
        let until_archived = when_it_goes(&finished, None, None);
        assert_eq!(until_archived.at_ms, None);
        assert_eq!(until_archived.for_room_at_ms, for_room);
        let mut restored = finished;
        restored.restored = true;
        assert_eq!(goes(&restored, None), (None, for_room));
    }

    #[test]
    fn a_pinned_one_stays_until_its_archived() {
        let mut pinned = finished_at(DAY);
        pinned.pinned = true;
        assert_eq!(goes(&pinned, None), (None, None));
    }

    #[test]
    fn one_that_isnt_done_stays_however_long_its_quiet() {
        let wait = Wait {
            id: WaitId::made_at(1),
            what: Awaited::Checks { pr: None },
            text: "checks".into(),
            until_ms: 1,
        };
        let not_done: [fn(&mut Summary); 4] = [
            |s| s.pretend("running", true),
            |s| s.pretend("due", true),
            |s| s.question = Some(QuestionId::made_at(1)),
            |s| s.waits_for_you = Some(WaitsForYou::OutOfTurns),
        ];
        for (at, change) in not_done.iter().enumerate() {
            let mut summary = finished_at(0);
            change(&mut summary);
            assert_eq!(goes(&summary, None), (None, None), "{at}");
        }
        let mut waits = finished_at(0);
        waits.waits = vec![wait];
        assert_eq!(goes(&waits, None), (None, None));
    }

    #[test]
    fn it_is_due_from_that_moment_on() {
        let goes = when_it_goes(&archived_at(0), None, None);
        assert!(!goes.is_due(HOUR - 1) && goes.is_due(HOUR));
        assert!(!goes.may_make_room(HOUR - 1) && goes.may_make_room(HOUR));
        assert!(!Goes::NEVER.is_due(u64::MAX) && !Goes::NEVER.may_make_room(u64::MAX));
    }
}
