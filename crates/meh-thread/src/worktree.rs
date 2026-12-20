use meh_proto::thread::{Doing, OnItsDevice, Status, Summary};

pub const STAYS_ARCHIVED_MS: u64 = 5 * 60 * 1000;
const STAYS_UNSAVED_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const MAY_STILL_BE_USED_MS: u64 = 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Worktree {
    pub is_for_a_chat: bool,
    pub has_unsaved: bool,
    pub is_dropped: bool,
    pub worked_in_ms: Option<u64>,
}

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
pub fn when_it_goes(summary: &Summary, its: Worktree, finished_stays_ms: Option<u64>) -> Goes {
    let may_make_room = |at_ms: u64| (!its.is_for_a_chat).then_some(at_ms);
    if summary.pinned && !its.is_dropped {
        return Goes::NEVER;
    }
    if let Some(archived_at_ms) = summary.archived.and(summary.archived_at_ms) {
        let stays_ms = match its.has_unsaved {
            true => STAYS_UNSAVED_MS,
            false => STAYS_ARCHIVED_MS,
        };
        return Goes {
            at_ms: Some(archived_at_ms.saturating_add(stays_ms)),
            for_room_at_ms: may_make_room(archived_at_ms.saturating_add(STAYS_ARCHIVED_MS)),
        };
    }
    if its.is_for_a_chat || !is_finished(summary) {
        return Goes::NEVER;
    }
    let used_ms = summary.last_active_ms.max(its.worked_in_ms.unwrap_or(0));
    let stays_ms = finished_stays_ms.filter(|_| !summary.restored);
    Goes {
        at_ms: stays_ms.map(|stays_ms| used_ms.saturating_add(stays_ms)),
        for_room_at_ms: may_make_room(summary.last_active_ms.saturating_add(MAY_STILL_BE_USED_MS)),
    }
}

fn is_finished(summary: &Summary) -> bool {
    let needs = Status::of(summary, OnItsDevice::default()).needs;
    summary.now().doing == Doing::Over && needs.is_none()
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

    const MINUTE: u64 = 60 * 1000;
    const HOUR: u64 = 60 * MINUTE;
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

    fn goes(summary: &Summary, its: Worktree) -> (Option<u64>, Option<u64>) {
        let goes = when_it_goes(summary, its, Some(DAY));
        (goes.at_ms, goes.for_room_at_ms)
    }

    const CLEAN: Worktree = Worktree {
        is_for_a_chat: false,
        has_unsaved: false,
        is_dropped: false,
        worked_in_ms: None,
    };
    const UNSAVED: Worktree = Worktree {
        has_unsaved: true,
        ..CLEAN
    };

    #[test]
    fn an_archived_one_goes_in_minutes_and_with_unsaved_work_in_a_week() {
        let soon = Some(DAY + 5 * MINUTE);
        assert_eq!(goes(&archived_at(DAY), CLEAN), (soon, soon));
        assert_eq!(goes(&archived_at(DAY), UNSAVED), (Some(8 * DAY), soon));
    }

    #[test]
    fn a_finished_one_goes_a_day_after_anyone_used_it() {
        let finished = finished_at(DAY);
        let for_room = Some(DAY + HOUR);
        assert_eq!(goes(&finished, CLEAN), (Some(2 * DAY), for_room));
        assert_eq!(goes(&finished, UNSAVED), (Some(2 * DAY), for_room));
        let worked_in = Worktree {
            worked_in_ms: Some(3 * DAY),
            ..CLEAN
        };
        assert_eq!(goes(&finished, worked_in), (Some(4 * DAY), for_room));
        let until_archived = when_it_goes(&finished, CLEAN, None);
        assert_eq!(until_archived.at_ms, None);
        assert_eq!(until_archived.for_room_at_ms, for_room);
        let mut restored = finished;
        restored.restored = true;
        assert_eq!(goes(&restored, CLEAN), (None, for_room));
    }

    #[test]
    fn a_pinned_one_stays_also_once_archived_unless_you_drop_it() {
        let mut pinned = archived_at(DAY);
        pinned.pinned = true;
        assert_eq!(goes(&pinned, CLEAN), (None, None));
        let dropped = Worktree {
            is_dropped: true,
            ..CLEAN
        };
        assert_eq!(goes(&pinned, dropped).0, Some(DAY + 5 * MINUTE));
        let mut pinned = finished_at(DAY);
        pinned.pinned = true;
        assert_eq!(goes(&pinned, CLEAN), (None, None));
    }

    #[test]
    fn a_chats_folder_goes_only_once_its_archived_and_never_for_room() {
        let chat = |its| Worktree {
            is_for_a_chat: true,
            ..its
        };
        assert_eq!(goes(&finished_at(DAY), chat(CLEAN)), (None, None));
        let archived = archived_at(DAY);
        assert_eq!(goes(&archived, chat(CLEAN)), (Some(DAY + 5 * MINUTE), None));
        assert_eq!(goes(&archived, chat(UNSAVED)), (Some(8 * DAY), None));
    }

    #[test]
    fn one_that_isnt_done_stays_however_long_its_quiet() {
        let wait = Wait {
            id: WaitId::made_at(1),
            what: Awaited::Checks,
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
            assert_eq!(goes(&summary, CLEAN), (None, None), "{at}");
        }
        let mut waits = finished_at(0);
        waits.waits = vec![wait];
        assert_eq!(goes(&waits, CLEAN), (None, None));
    }

    #[test]
    fn it_is_due_from_that_moment_on() {
        let goes = when_it_goes(&archived_at(0), UNSAVED, None);
        assert!(!goes.is_due(7 * DAY - 1) && goes.is_due(7 * DAY));
        assert!(!goes.may_make_room(5 * MINUTE - 1) && goes.may_make_room(5 * MINUTE));
        assert!(!Goes::NEVER.is_due(u64::MAX) && !Goes::NEVER.may_make_room(u64::MAX));
    }
}
