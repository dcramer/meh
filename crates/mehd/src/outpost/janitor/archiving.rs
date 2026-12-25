use crate::{now_ms, outpost::Outpost, worker::WorkerError};
use meh_link::{
    answer::Failure,
    api::{Threads, family, root},
    shared::Archiving,
};
use meh_proto::{
    event::{Archived, PrState},
    id::ThreadId,
    thread::{Doing, Later, Summary},
};
use std::collections::BTreeMap;

const STALE_MS: u64 = 7 * 24 * 60 * 60 * 1000;

fn may_leave(summary: &Summary) -> bool {
    let wanted = summary.pinned || summary.restored;
    !wanted && summary.now().doing == Doing::Over
}

fn completed(summary: &Summary) -> Option<Archived> {
    match summary.stays_for()?.state {
        PrState::Merged => Some(Archived::Merged),
        PrState::Closed => Some(Archived::Closed),
        PrState::Open | PrState::Draft => None,
    }
}

fn leaves_after(summary: &Summary, rules: &Archiving) -> Option<u64> {
    let is_completed = may_leave(summary) && completed(summary).is_some();
    rules.completed_after_ms.filter(|_| is_completed)
}

fn due(summary: &Summary, kept_ms: u64, rules: &Archiving, now_ms: u64) -> Option<Archived> {
    if !may_leave(summary) {
        return None;
    }
    let idle = now_ms.saturating_sub(summary.last_active_ms);
    if let Some(after) = leaves_after(summary, rules) {
        return completed(summary).filter(|_| idle >= after);
    }
    let unused = idle.min(now_ms.saturating_sub(kept_ms));
    let has_open = summary.open_pull_requests().next().is_some();
    let is_due = rules.unused_after_ms.is_some_and(|after| unused >= after);
    (is_due && !has_open && summary.unread.is_none()).then_some(Archived::Unused)
}

fn goes_by_itself(all: &Threads, thread: ThreadId) -> bool {
    root(all, thread).is_some_and(|root| {
        let is_root = all[&thread].summary.parent.is_none();
        is_root || root.summary.pinned
    })
}

fn stale(summary: &Summary, kept_ms: u64, now_ms: u64) -> bool {
    let since = summary.last_active_ms.max(kept_ms);
    summary.now().doing == Doing::Over
        && !summary.pinned
        && summary.parent.is_none()
        && summary.pr.is_none()
        && now_ms.saturating_sub(since) >= STALE_MS
}

fn keeps_its_family(summary: &Summary) -> bool {
    let now = summary.now();
    let wakes_up = matches!(now.doing, Doing::Later(Later::WakeUp { .. }));
    let is_kept = (summary.pinned || summary.restored) && summary.archived.is_none();
    let has_open = summary.archived.is_none() && summary.open_pull_requests().next().is_some();
    is_kept || has_open || now.is_running() || wakes_up || summary.goes_on_by_itself()
}

fn has_family_to_stay_for(all: &Threads, thread: ThreadId) -> bool {
    let below = family(all, thread);
    below.iter().any(|id| keeps_its_family(&all[id].summary))
}

impl Outpost {
    pub async fn archive_finished(&self, times: impl Fn() -> Archiving) -> Result<(), WorkerError> {
        let (state, mut due_in) = (self.state(), BTreeMap::<_, Vec<_>>::new());
        for its in self.worker().look_up(|reads| reads.open_threads())? {
            let is_due = due(&its.summary, its.kept_ms, &times(), now_ms()).is_some();
            let is_shared = state.projects.contains_key(&its.project);
            if is_due && is_shared && !self.stays_with_its_root(&its.summary) {
                due_in
                    .entry(its.project)
                    .or_default()
                    .push((its.id, its.kept_ms));
            }
        }
        for (project, due) in due_in {
            let mut leave = vec![];
            for (thread, kept_ms) in due {
                let why = self.why_it_leaves(thread, kept_ms, &times()).await?;
                if why.is_some() {
                    leave.push((thread, kept_ms));
                }
            }
            if leave.is_empty() {
                continue;
            }
            let Ok(all) = self.with_families(project).await?.all() else {
                continue;
            };
            for (thread, kept_ms) in leave {
                if goes_by_itself(&all, thread)
                    && !has_family_to_stay_for(&all, thread)
                    && let Some(why) = self.why_it_leaves(thread, kept_ms, &times()).await?
                {
                    self.archive(thread, why).await?;
                }
            }
        }
        Ok(())
    }

    async fn why_it_leaves(
        &self,
        thread: ThreadId,
        kept_ms: u64,
        times: &Archiving,
    ) -> Result<Option<Archived>, WorkerError> {
        let Ok(summary) = self.worker().summary(thread) else {
            return Ok(None);
        };
        let why = due(&summary, kept_ms, times, now_ms());
        if why.is_none() || self.has_a_busy_family(thread)? {
            return Ok(None);
        }
        Ok(why)
    }

    fn stays_with_its_root(&self, summary: &Summary) -> bool {
        let Some(mut above) = summary.parent else {
            return false;
        };
        loop {
            match self.worker().summary(above) {
                Ok(Summary {
                    parent: Some(parent),
                    ..
                }) => above = parent,
                Ok(root) => return !root.pinned,
                Err(_) => return false,
            }
        }
    }

    fn has_a_busy_family(&self, thread: ThreadId) -> Result<bool, WorkerError> {
        let is_busy = |id: ThreadId| {
            let summary = self.worker().summary(id);
            self.is_open(id)
                || summary.is_ok_and(|it| keeps_its_family(&it))
                || self.worker().holds_a_message(id).unwrap_or(true)
        };
        Ok(is_busy(thread) || self.family(thread)?.into_iter().any(is_busy))
    }

    pub async fn archives_after(&self, thread: ThreadId) -> Result<Option<u64>, Failure> {
        let summary = self.worker().summary(thread)?;
        let after = leaves_after(&summary, &self.worker().advanced().archiving());
        if after.is_none() || summary.archived.is_some() {
            return Ok(None);
        }
        let project = self.worker().project(thread)?;
        let all = self.with_families(project).await?.all()?;
        let goes = goes_by_itself(&all, thread) && !has_family_to_stay_for(&all, thread);
        Ok(after.filter(|_| goes))
    }

    pub(super) async fn find_stale(&self) -> Result<(), WorkerError> {
        let mut found = BTreeMap::new();
        for its in self.worker().look_up(|reads| reads.open_threads())? {
            let (thread, summary, kept) = (its.id, its.summary, its.kept_ms);
            let is_stale = stale(&summary, kept, now_ms());
            if is_stale
                && !self.worker().is_folder(thread)
                && !self.nothing_to_keep(thread).await.unwrap_or(true)
            {
                found.insert(thread, true);
            }
        }
        self.knows_all_there(found, |there| &mut there.is_stale);
        Ok(())
    }

    pub fn keep(&self, thread: ThreadId) -> Result<(), WorkerError> {
        self.worker().keep(thread, now_ms())?;
        self.knows_there(thread, false, |there| &mut there.is_stale);
        Ok(())
    }

    async fn nothing_to_keep(&self, thread: ThreadId) -> Result<bool, WorkerError> {
        let local = self.worker().local(thread)?;
        let habitat = self.worker().habitat_of(thread, &local);
        match local.removed {
            true => habitat.has_nothing_saved().await,
            false => habitat.is_untouched().await,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use meh_link::api::Listed;
    use meh_proto::{
        event::{Awaited, Checks, Event, EventKind, ModelChoice, PrStatus, PullRequest, Wait},
        id::{DeviceId, ProfileId, ProjectId, WaitId},
    };
    use meh_testing::Pretend as _;

    pub const HOUR: u64 = 60 * 60 * 1000;

    pub fn a_wait() -> Wait {
        Wait {
            id: WaitId::made_at(1),
            what: Awaited::Checks { pr: None },
            text: "checks".into(),
            until_ms: 1,
        }
    }

    pub fn thread(pr: Option<PrState>) -> Summary {
        let choice = ModelChoice {
            model: "m".into(),
            effort: None,
        };
        let (title, profile) = ("t".into(), ProfileId::made_at(1));
        let kind = EventKind::Created {
            title,
            profile,
            choice,
            parent: None,
            is_sandboxed: false,
        };
        let mut summary = Summary::start(&Event {
            seq: 1,
            at_ms: 0,
            kind,
        })
        .unwrap();
        summary.pr = pr.map(|state| PullRequest {
            node: String::new(),
            title: String::new(),
            number: 1,
            url: "u".into(),
            state,
            checks: Checks::None,
            changes_requested: false,
            status: PrStatus::of(state, Checks::None, false),
        });
        summary
    }

    #[test]
    fn a_completed_thread_leaves_after_an_hour_or_like_any_other() {
        let rules = Archiving::default();
        let at = |pr, now| due(&thread(pr), 0, &rules, now);
        assert_eq!(at(Some(PrState::Merged), HOUR - 1), None);
        assert_eq!(at(Some(PrState::Merged), HOUR), Some(Archived::Merged));
        assert_eq!(at(Some(PrState::Closed), HOUR - 1), None);
        assert_eq!(at(Some(PrState::Closed), HOUR), Some(Archived::Closed));
        assert_eq!(at(Some(PrState::Open), 1000 * HOUR), None);
        let several = |states: &[PrState]| {
            let mut its = thread(None);
            let all = states.iter().zip(1..).map(|(state, number)| PullRequest {
                number,
                ..thread(Some(*state)).pr.unwrap()
            });
            its.has_pull_requests(all.collect());
            due(&its, 0, &rules, 72 * HOUR)
        };
        let (open, merged, closed) = (PrState::Open, PrState::Merged, PrState::Closed);
        assert_eq!(several(&[merged, closed]), Some(Archived::Closed));
        assert_eq!(several(&[closed, merged]), Some(Archived::Merged));
        assert_eq!(several(&[open, merged]), None);
        let month = 30 * 24 * HOUR;
        let like_others = Archiving {
            completed_after_ms: None,
            ..rules
        };
        for state in [merged, closed] {
            let mut its = thread(Some(state));
            assert_eq!(due(&its, 0, &like_others, month - 1), None);
            let unused = Some(Archived::Unused);
            assert_eq!(due(&its, 0, &like_others, month), unused);
            its.unread = Some(1);
            assert_eq!(due(&its, 0, &like_others, month), None);
        }
        let never = Archiving {
            completed_after_ms: None,
            unused_after_ms: None,
        };
        assert_eq!(due(&thread(Some(merged)), 0, &never, 99 * month), None);
        let later = Archiving {
            completed_after_ms: Some(2 * month),
            ..rules
        };
        assert_eq!(due(&thread(Some(merged)), 0, &later, month), None);
    }

    #[test]
    fn whatever_nobody_used_for_a_month_goes() {
        let month = 30 * 24 * HOUR;
        let at = |thread: &Summary, kept_ms, now| {
            let why = due(thread, kept_ms, &Archiving::default(), now);
            assert!(matches!(why, None | Some(Archived::Unused)));
            why.is_some()
        };
        let mut old = thread(None);
        assert!(!at(&old, 0, month - 1) && at(&old, 0, month));
        assert!(!at(&old, 1, month), "you said to keep it");
        assert!(at(&old, 1, month + 1));
        assert!(!at(&thread(Some(PrState::Open)), 0, month));
        old.unread = Some(1);
        assert!(!at(&old, 0, month), "its answer is all there is");
    }

    #[test]
    fn a_finished_pull_request_isnt_the_end_of_a_thread_that_goes_on() {
        let goes_on: [fn(&mut Summary); 5] = [
            |s| s.waits = vec![a_wait()],
            |s| s.pretend("due", true),
            |s| {
                s.pretend("failed", true);
                s.waits = vec![a_wait()];
            },
            |s| {
                s.pretend("failed", true);
                s.pretend("due", true);
            },
            |s| {
                s.wake_ups = vec![meh_proto::event::WakeUp {
                    id: "c".into(),
                    text: "Look at the release".into(),
                    at_ms: None,
                }];
            },
        ];
        let long = 1000 * HOUR;
        let goes = |summary: &Summary| due(summary, 0, &Archiving::default(), long);
        for pr in [Some(PrState::Merged), Some(PrState::Closed), None] {
            for (at, change) in goes_on.iter().enumerate() {
                let mut summary = thread(pr);
                change(&mut summary);
                assert_eq!(goes(&summary), None, "{pr:?}, {at}");
                assert!(!stale(&summary, 0, long), "{pr:?}, {at}");
            }
            let mut over = thread(pr);
            over.pretend("failed", true);
            assert!(goes(&over).is_some(), "{pr:?}: it failed, and that's all");
        }
    }

    #[test]
    fn it_says_when_a_thread_leaves_only_if_it_would() {
        let rules = Archiving::default();
        let mut its = thread(Some(PrState::Merged));
        assert_eq!(leaves_after(&its, &rules), Some(HOUR));
        assert_eq!(leaves_after(&thread(Some(PrState::Open)), &rules), None);
        assert_eq!(leaves_after(&thread(None), &rules), None);
        its.waits = vec![a_wait()];
        assert_eq!(leaves_after(&its, &rules), None, "it still waits");
        its.waits = vec![];
        its.pinned = true;
        assert_eq!(leaves_after(&its, &rules), None);
    }

    #[test]
    fn a_family_stays_while_one_of_it_runs_or_goes_on() {
        let wakes_up = |s: &mut Summary| {
            s.pretend("failed", true);
            s.wake_ups = vec![meh_proto::event::WakeUp {
                id: "c".into(),
                text: "Look at the release".into(),
                at_ms: None,
            }];
        };
        let stays: [fn(&mut Summary); 6] = [
            wakes_up,
            |s| s.pretend("running", true),
            |s| {
                s.pretend("running", true);
                s.pretend("blocked", true);
            },
            |s| s.pretend("due", true),
            |s| s.waits = vec![a_wait()],
            |s| {
                s.pretend("paused_until_ms", 1);
                s.pretend("auto_resume", true);
            },
        ];
        for (at, change) in stays.iter().enumerate() {
            let mut summary = thread(None);
            change(&mut summary);
            assert!(keeps_its_family(&summary), "{at}");
            summary.archived = Some(Archived::ByHand);
            assert!(!keeps_its_family(&summary), "{at}, archived");
        }
        assert!(!keeps_its_family(&thread(None)));
    }

    #[test]
    fn what_you_havent_read_stays_unless_its_work_landed_or_was_dropped() {
        let unread = |pr| {
            let mut unread = thread(pr);
            unread.unread = Some(1);
            due(&unread, 0, &Archiving::default(), 1000 * HOUR)
        };
        assert_eq!(unread(None), None, "its answer is all there is");
        assert_eq!(unread(Some(PrState::Merged)), Some(Archived::Merged));
        assert_eq!(unread(Some(PrState::Closed)), Some(Archived::Closed));
    }

    #[test]
    fn meh_asks_about_work_left_for_a_week() {
        let week = 7 * 24 * HOUR;
        assert!(!stale(&thread(None), 0, week - 1));
        assert!(stale(&thread(None), 0, week));
        assert!(!stale(&thread(None), 1, week), "you said to keep it");
        assert!(stale(&thread(None), 1, week + 1));
        assert!(!stale(&thread(Some(PrState::Open)), 0, week));
        let mut pinned = thread(None);
        pinned.pinned = true;
        assert!(!stale(&pinned, 0, week));
    }

    #[test]
    fn a_subthread_goes_with_its_root_unless_that_is_pinned() {
        let [root, child, grandchild] = [1, 2, 3].map(ThreadId::made_at);
        let (worker, project) = (DeviceId::made_at(1), ProjectId::made_at(1));
        let listed = |parent, pinned| {
            let mut summary = thread(None);
            (summary.parent, summary.pinned) = (parent, pinned);
            Listed::new(worker, project, summary)
        };
        let by_themselves = |root_pinned, child_pinned| {
            let all = Threads::from([
                (root, listed(None, root_pinned)),
                (child, listed(Some(root), child_pinned)),
                (grandchild, listed(Some(child), false)),
            ]);
            [root, child, grandchild].map(|id| goes_by_itself(&all, id))
        };
        assert_eq!(by_themselves(false, false), [true, false, false]);
        assert_eq!(by_themselves(true, false), [true, true, true]);
        assert_eq!(by_themselves(false, true), [true, false, false]);
        let unknown_root = Threads::from([(child, listed(Some(root), false))]);
        assert!(!goes_by_itself(&unknown_root, child));
    }

    #[test]
    fn a_family_goes_on_wherever_the_one_that_does_is() {
        let [root, child, grandchild] = [1, 2, 3].map(ThreadId::made_at);
        let below = |change: fn(&mut Summary)| {
            let mut all = Threads::new();
            for (id, parent) in [(root, None), (child, Some(root)), (grandchild, Some(child))] {
                let mut summary = thread(None);
                summary.parent = parent;
                if id == grandchild {
                    change(&mut summary);
                }
                let worker = DeviceId::made_at(u64::from(id == grandchild));
                let project = ProjectId::made_at(1);
                let listed = Listed::new(worker, project, summary);
                all.insert(id, listed);
            }
            [root, child, grandchild].map(|id| has_family_to_stay_for(&all, id))
        };
        assert_eq!(below(|_| {}), [false; 3]);
        assert_eq!(below(|s| s.pretend("due", true)), [true, true, false]);
        assert_eq!(below(|s| s.waits = vec![a_wait()]), [true, true, false]);
        assert_eq!(below(|s| s.pinned = true), [true, true, false]);
        assert_eq!(below(|s| s.restored = true), [true, true, false]);
        let put_away = |s: &mut Summary| {
            (s.pinned, s.archived) = (true, Some(Archived::ByHand));
        };
        assert_eq!(below(put_away), [false; 3]);
    }

    #[test]
    fn never_while_someone_might_still_want_it() {
        let busy: [fn(&mut Summary); 7] = [
            |s| s.pretend("running", true),
            |s| {
                s.background = vec![meh_proto::event::BackgroundTask {
                    id: "b1".into(),
                    subject: "Run the tests".into(),
                    since_ms: None,
                    is_left: false,
                    helper: None,
                }];
            },
            |s| s.question = Some(meh_proto::id::QuestionId::made_at(1)),
            |s| s.pretend("paused_until_ms", 1),
            |s| s.waits = vec![a_wait()],
            |s| s.pinned = true,
            |s| s.restored = true,
        ];
        for make_busy in busy {
            let mut summary = thread(None);
            make_busy(&mut summary);
            assert_eq!(due(&summary, 0, &Archiving::default(), 1000 * HOUR), None);
        }
    }

    #[tokio::test]
    async fn a_thread_whose_pull_request_opened_again_no_longer_leaves() {
        use meh_proto::{known::Known, pr::PrDetail};

        let folder = meh_testing::Folder::new();
        let outpost = crate::no_agents::outpost(&folder);
        let thread = crate::outpost::tests::with_a_thread(&outpost, &folder).await;
        let at_once = Archiving {
            completed_after_ms: Some(0),
            unused_after_ms: Some(0),
        };
        outpost.worker().stop_turn(thread).await.unwrap();
        for (as_of_ms, state, why) in [
            (1, PrState::Closed, Some(Archived::Closed)),
            (2, PrState::Open, None),
        ] {
            let is = PrDetail {
                state,
                ..crate::world::pull_requests::opened()
            };
            let looked = Known {
                is,
                as_of_ms,
                trouble: None,
            };
            outpost.take_pr(thread, &looked).await.unwrap();
            let leaves = outpost.why_it_leaves(thread, 0, &at_once).await.unwrap();
            assert_eq!(leaves, why);
        }
    }

    #[tokio::test]
    async fn whether_a_subthread_can_go_is_known_here_if_its_root_is() {
        let folder = meh_testing::Folder::new();
        let outpost = crate::no_agents::outpost(&folder);
        let root = crate::outpost::tests::with_a_thread(&outpost, &folder).await;
        let below = |parent| {
            let mut its = thread(Some(PrState::Merged));
            its.parent = parent;
            its
        };
        assert!(!outpost.stays_with_its_root(&below(None)));
        assert!(outpost.stays_with_its_root(&below(Some(root))));
        let elsewhere = ThreadId::made_at(99);
        assert!(!outpost.stays_with_its_root(&below(Some(elsewhere))));
        outpost.worker().pin(root, true).await.unwrap();
        assert!(!outpost.stays_with_its_root(&below(Some(root))));
    }
}
