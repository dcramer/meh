use crate::{local_device::LocalDevice, now_ms, worker::WorkerError};
use meh_link::{
    api::{Threads, ancestors, family},
    rpc::RpcError,
    shared::Archiving,
};
use meh_proto::{
    event::{Archived, PrState},
    id::ThreadId,
    thread::{Activity, IdleReason, Summary},
};
use std::collections::BTreeMap;

const STALE_MS: u64 = 7 * 24 * 60 * 60 * 1000;

fn may_leave(summary: &Summary) -> bool {
    let wanted = summary.pinned || summary.restored;
    !wanted && summary.is_over()
}

fn completed(summary: &Summary) -> Option<Archived> {
    match summary.stays_for()?.state {
        PrState::Merged => Some(Archived::Merged),
        PrState::Closed => Some(Archived::Closed),
        PrState::Open | PrState::Draft => None,
    }
}

fn leaves_after(summary: &Summary, rules: &Archiving) -> Option<u64> {
    let is_completed =
        summary.parent.is_some() && may_leave(summary) && completed(summary).is_some();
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
    (is_due && !has_open && !summary.is_unread()).then_some(Archived::Unused)
}

fn stale(summary: &Summary, kept_ms: u64, now_ms: u64) -> bool {
    let since = summary.last_active_ms.max(kept_ms);
    summary.is_over()
        && !summary.pinned
        && summary.parent.is_none()
        && summary.pr.is_none()
        && now_ms.saturating_sub(since) >= STALE_MS
}

fn keeps_its_family(summary: &Summary) -> bool {
    let now = summary.now();
    let wakes_up = matches!(now.doing, Activity::Later(IdleReason::WakeUp { .. }));
    let is_kept = (summary.pinned || summary.restored) && summary.archived.is_none();
    let has_open = summary.archived.is_none() && summary.open_pull_requests().next().is_some();
    is_kept || has_open || now.is_running() || wakes_up || summary.goes_on_by_itself()
}

fn has_family_to_stay_for(all: &Threads, thread: ThreadId) -> bool {
    let below = family(all, thread);
    below.iter().any(|id| keeps_its_family(&all[id].summary))
}

fn leaves_in(
    all: &Threads,
    thread: ThreadId,
    summary: &Summary,
    kept_ms: u64,
    rules: &Archiving,
    now_ms: u64,
) -> Option<Archived> {
    let known = all.get(&thread)?;
    if known.target.space().is_some() || has_family_to_stay_for(all, thread) {
        return None;
    }
    let mut summary = summary.clone();
    summary.parent = known.summary.parent;
    due(&summary, kept_ms, rules, now_ms)
}

fn depth_in(all: &Threads, thread: ThreadId) -> usize {
    let parent = |id| all.get(&id)?.summary.parent;
    ancestors(thread, parent).count()
}

impl LocalDevice {
    pub async fn archive_finished(&self, times: impl Fn() -> Archiving) -> Result<(), WorkerError> {
        let (state, mut due_in) = (self.state(), BTreeMap::<_, Vec<_>>::new());
        for its in self.worker().look_up(|reads| reads.open_threads())? {
            let is_due = due(&its.summary, its.kept_ms, &times(), now_ms()).is_some();
            let is_shared = its.target.space().is_none() && state.has_target(its.target);
            if is_due && is_shared {
                due_in
                    .entry(its.target)
                    .or_default()
                    .push((its.id, its.kept_ms));
            }
        }
        for (target, due) in due_in {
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
            let Ok(all) = self.project_threads_with_families(target).await?.into_all() else {
                continue;
            };
            leave.sort_by_key(|(thread, _)| depth_in(&all, *thread));
            for (thread, kept_ms) in leave {
                if let Some(why) = self
                    .why_it_leaves_in(&all, thread, kept_ms, &times())
                    .await?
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

    async fn why_it_leaves_in(
        &self,
        all: &Threads,
        thread: ThreadId,
        kept_ms: u64,
        times: &Archiving,
    ) -> Result<Option<Archived>, WorkerError> {
        let Ok(summary) = self.worker().summary(thread) else {
            return Ok(None);
        };
        let why = leaves_in(all, thread, &summary, kept_ms, times, now_ms());
        if why.is_none() || self.has_a_busy_family(thread)? {
            return Ok(None);
        }
        Ok(why)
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

    pub async fn archives_after(&self, thread: ThreadId) -> Result<Option<u64>, RpcError> {
        let mut summary = self.worker().summary(thread)?;
        let rules = self.worker().advanced().archiving();
        if summary.archived.is_some()
            || !may_leave(&summary)
            || completed(&summary).is_none()
            || rules.completed_after_ms.is_none()
        {
            return Ok(None);
        }
        let target = self.worker().target(thread)?;
        if target.space().is_some() {
            return Ok(None);
        }
        let all = self
            .project_threads_with_families(target)
            .await?
            .into_all()?;
        let Some(known) = all.get(&thread) else {
            return Ok(None);
        };
        summary.parent = known.summary.parent;
        let goes = !has_family_to_stay_for(&all, thread);
        Ok(leaves_after(&summary, &rules).filter(|_| goes))
    }

    pub(super) async fn find_stale(&self) -> Result<(), WorkerError> {
        let mut found = BTreeMap::new();
        for its in self.worker().look_up(|reads| reads.open_threads())? {
            let (thread, summary, kept) = (its.id, its.summary, its.kept_ms);
            let is_stale = stale(&summary, kept, now_ms());
            if is_stale
                && !self.worker().is_plain_folder(thread)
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
        event::{Awaited, Checks, PrStatus, PullRequest, Wait},
        id::{DeviceId, ProfileId, ProjectId, WaitId},
    };
    use meh_testing::PatchSummary as _;

    pub const HOUR: u64 = 60 * 60 * 1000;

    pub fn a_wait() -> Wait {
        Wait {
            id: WaitId::made_at(1),
            what: Awaited::Checks { pr: None },
            text: "checks".into(),
            until_ms: 1,
            has_deadline: false,
            is_automatic: false,
            auto_track: Default::default(),
        }
    }

    pub fn thread(pr: Option<PrState>) -> Summary {
        let mut summary = meh_testing::thread_summary("t", ProfileId::made_at(1), 0);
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

    fn subthread(pr: Option<PrState>) -> Summary {
        let mut summary = thread(pr);
        summary.parent = Some(ThreadId::made_at(1));
        summary
    }

    #[test]
    fn a_completed_subthread_leaves_after_an_hour_while_a_root_waits_for_the_idle_limit() {
        let rules = Archiving::default();
        let at = |pr, now| due(&subthread(pr), 0, &rules, now);
        assert_eq!(at(Some(PrState::Merged), HOUR - 1), None);
        assert_eq!(at(Some(PrState::Merged), HOUR), Some(Archived::Merged));
        assert_eq!(at(Some(PrState::Closed), HOUR - 1), None);
        assert_eq!(at(Some(PrState::Closed), HOUR), Some(Archived::Closed));
        assert_eq!(at(Some(PrState::Open), 1000 * HOUR), None);
        let several = |states: &[PrState]| {
            let mut its = subthread(None);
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
        for state in [merged, closed] {
            let mut root = thread(Some(state));
            assert_eq!(due(&root, 0, &rules, HOUR), None);
            assert_eq!(due(&root, 0, &rules, month - 1), None);
            assert_eq!(due(&root, 0, &rules, month), Some(Archived::Unused));
            root.unread = Some(1);
            assert_eq!(due(&root, 0, &rules, month), None);
        }
        let like_others = Archiving {
            completed_after_ms: None,
            ..rules
        };
        for state in [merged, closed] {
            let mut its = subthread(Some(state));
            assert_eq!(due(&its, 0, &like_others, month - 1), None);
            let unused = Some(Archived::Unused);
            assert_eq!(due(&its, 0, &like_others, month), unused);
            its.unread = Some(1);
            assert_eq!(due(&its, 0, &like_others, month), unused);
        }
        let never = Archiving {
            completed_after_ms: None,
            unused_after_ms: None,
        };
        assert_eq!(due(&subthread(Some(merged)), 0, &never, 99 * month), None);
        assert_eq!(
            due(
                &thread(Some(merged)),
                0,
                &Archiving {
                    unused_after_ms: None,
                    ..rules
                },
                99 * month
            ),
            None
        );
        let later = Archiving {
            completed_after_ms: Some(2 * month),
            ..rules
        };
        assert_eq!(due(&subthread(Some(merged)), 0, &later, month), None);
    }

    #[test]
    fn whatever_nobody_used_for_a_month_goes() {
        let month = 30 * 24 * HOUR;
        let at = |thread: &Summary, kept_ms, now| {
            let why = due(thread, kept_ms, &Archiving::default(), now);
            assert!(matches!(why, None | Some(Archived::Unused)));
            why.is_some()
        };
        let old = thread(None);
        assert!(!at(&old, 0, month - 1) && at(&old, 0, month));
        assert!(!at(&old, 1, month), "you said to keep it");
        assert!(at(&old, 1, month + 1));
    }

    #[test]
    fn a_finished_pull_request_isnt_the_end_of_a_thread_that_goes_on() {
        let goes_on: [fn(&mut Summary); 5] = [
            |s| s.waits = vec![a_wait()],
            |s| s.patch("due", true),
            |s| {
                s.patch("failed", true);
                s.waits = vec![a_wait()];
            },
            |s| {
                s.patch("failed", true);
                s.patch("due", true);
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
                let mut summary = subthread(pr);
                change(&mut summary);
                assert_eq!(goes(&summary), None, "{pr:?}, {at}");
                let mut root = thread(pr);
                change(&mut root);
                assert_eq!(goes(&root), None, "root {pr:?}, {at}");
                assert!(!stale(&root, 0, long), "{pr:?}, {at}");
            }
            let mut over = subthread(pr);
            over.patch("failed", true);
            assert!(goes(&over).is_some(), "{pr:?}: it failed, and that's all");
        }
    }

    #[test]
    fn it_says_when_a_thread_leaves_only_if_it_would() {
        let rules = Archiving::default();
        assert_eq!(leaves_after(&thread(Some(PrState::Merged)), &rules), None);
        assert_eq!(leaves_after(&thread(Some(PrState::Closed)), &rules), None);
        let mut its = subthread(Some(PrState::Merged));
        assert_eq!(leaves_after(&its, &rules), Some(HOUR));
        assert_eq!(leaves_after(&subthread(Some(PrState::Open)), &rules), None);
        assert_eq!(leaves_after(&subthread(None), &rules), None);
        its.waits = vec![a_wait()];
        assert_eq!(leaves_after(&its, &rules), None, "it still waits");
        its.waits = vec![];
        its.pinned = true;
        assert_eq!(leaves_after(&its, &rules), None);
    }

    #[test]
    fn a_family_stays_while_one_of_it_runs_or_goes_on() {
        let wakes_up = |s: &mut Summary| {
            s.patch("failed", true);
            s.wake_ups = vec![meh_proto::event::WakeUp {
                id: "c".into(),
                text: "Look at the release".into(),
                at_ms: None,
            }];
        };
        let stays: [fn(&mut Summary); 6] = [
            wakes_up,
            |s| s.patch("running", true),
            |s| {
                s.patch("running", true);
                s.patch("blocked", true);
            },
            |s| s.patch("due", true),
            |s| s.waits = vec![a_wait()],
            |s| {
                s.patch("paused_until_ms", 1);
                s.patch("auto_resume", true);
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
    fn what_you_havent_read_stays_unless_a_subthreads_work_landed_or_was_dropped() {
        let unread = |mut its: Summary| {
            its.unread = Some(1);
            due(&its, 0, &Archiving::default(), 1000 * HOUR)
        };
        assert_eq!(unread(thread(None)), None, "its answer is all there is");
        assert_eq!(unread(thread(Some(PrState::Merged))), None);
        assert_eq!(unread(thread(Some(PrState::Closed))), None);
        assert_eq!(
            unread(subthread(None)),
            Some(Archived::Unused),
            "subthreads are never unread"
        );
        assert_eq!(
            unread(subthread(Some(PrState::Merged))),
            Some(Archived::Merged)
        );
        assert_eq!(
            unread(subthread(Some(PrState::Closed))),
            Some(Archived::Closed)
        );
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
    fn a_thread_that_a_space_started_leaves_like_any_other_subthread() {
        use meh_proto::{id::SpaceId, thread::ThreadTarget};

        let [space, child, closed, grandchild] = [1, 2, 3, 4].map(ThreadId::made_at);
        let worker = DeviceId::made_at(1);
        let listed = |target: ThreadTarget, parent, pr| {
            let mut summary = thread(pr);
            summary.parent = parent;
            Listed::new(worker, target, summary)
        };
        let project: ThreadTarget = ProjectId::made_at(1).into();
        let rules = Archiving::default();
        let all = Threads::from([
            (
                space,
                listed(SpaceId::made_at(1).into(), None, Some(PrState::Merged)),
            ),
            (child, listed(project, Some(space), Some(PrState::Merged))),
            (closed, listed(project, Some(space), Some(PrState::Closed))),
            (
                grandchild,
                listed(project, Some(child), Some(PrState::Merged)),
            ),
        ]);
        let leaves =
            |all: &Threads, id, now_ms| leaves_in(all, id, &all[&id].summary, 0, &rules, now_ms);
        assert_eq!(leaves(&all, child, HOUR - 1), None);
        assert_eq!(leaves(&all, child, HOUR), Some(Archived::Merged));
        assert_eq!(leaves(&all, closed, HOUR - 1), None);
        assert_eq!(leaves(&all, closed, HOUR), Some(Archived::Closed));
        assert_eq!(leaves(&all, grandchild, HOUR), Some(Archived::Merged));
        assert_eq!(leaves_after(&all[&child].summary, &rules), Some(HOUR));
        assert_eq!(leaves_after(&all[&closed].summary, &rules), Some(HOUR));
        let month = 30 * 24 * HOUR;
        assert_eq!(leaves(&all, space, HOUR), None);
        assert_eq!(leaves(&all, space, month), None);
        assert_eq!(leaves_after(&all[&space].summary, &rules), None);
        let mut stale_unread_child = all[&child].summary.clone();
        stale_unread_child.pr = None;
        stale_unread_child.unread = Some(1);
        assert_eq!(
            leaves_in(&all, child, &stale_unread_child, 0, &rules, month),
            Some(Archived::Unused)
        );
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
        assert_eq!(below(|s| s.patch("due", true)), [true, true, false]);
        assert_eq!(below(|s| s.waits = vec![a_wait()]), [true, true, false]);
        assert_eq!(below(|s| s.pinned = true), [true, true, false]);
        assert_eq!(below(|s| s.restored = true), [true, true, false]);
        let put_away = |s: &mut Summary| {
            (s.pinned, s.archived) = (true, Some(Archived::ByHand));
        };
        assert_eq!(below(put_away), [false; 3]);
    }

    #[test]
    fn a_pending_detach_or_adopt_on_the_gateway_decides_whether_a_completed_pr_leaves() {
        let [root, child, grandchild] = [1, 2, 3].map(ThreadId::made_at);
        let (worker, project) = (DeviceId::made_at(1), ProjectId::made_at(1));
        let listed = |parent| {
            let mut summary = thread(Some(PrState::Merged));
            summary.parent = parent;
            Listed::new(worker, project, summary)
        };
        let rules = Archiving::default();

        let detached = Threads::from([(root, listed(None)), (child, listed(None))]);
        let stale_child = subthread(Some(PrState::Merged));
        assert_eq!(
            leaves_in(&detached, child, &stale_child, 0, &rules, HOUR),
            None
        );
        assert_eq!(
            leaves_in(&detached, child, &stale_child, 0, &rules, 30 * 24 * HOUR),
            Some(Archived::Unused)
        );

        let adopted = Threads::from([(root, listed(None)), (child, listed(Some(root)))]);
        let stale_root = thread(Some(PrState::Merged));
        assert_eq!(
            leaves_in(&adopted, child, &stale_root, 0, &rules, HOUR),
            Some(Archived::Merged)
        );

        let missing = Threads::from([(root, listed(None))]);
        assert_eq!(
            leaves_in(&missing, child, &stale_child, 0, &rules, HOUR),
            None
        );

        let deep = Threads::from([
            (root, listed(None)),
            (child, listed(Some(root))),
            (grandchild, listed(Some(child))),
        ]);
        let mut order = [grandchild, child, root];
        order.sort_by_key(|id| depth_in(&deep, *id));
        assert_eq!(order, [root, child, grandchild]);
    }

    #[test]
    fn never_while_someone_might_still_want_it() {
        let busy: [fn(&mut Summary); 6] = [
            |s| s.patch("running", true),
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
            |s| s.patch("paused_until_ms", 1),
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
    async fn a_subthread_whose_pull_request_opened_again_no_longer_leaves() {
        use meh_proto::{cached::Cached, pr::PrDetail};

        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        let root = crate::local_device::tests::with_a_thread(&local_device, &folder).await;
        let thread =
            crate::local_device::tests::with_a_subthread(&local_device, &folder, root).await;
        let at_once = Archiving {
            completed_after_ms: Some(0),
            unused_after_ms: Some(0),
        };
        local_device.worker().stop_turn(thread).await.unwrap();
        for (as_of_ms, state, why) in [
            (1, PrState::Closed, Some(Archived::Closed)),
            (2, PrState::Open, None),
        ] {
            let is = PrDetail {
                state,
                ..crate::simulation::pull_requests::sample_open_pr()
            };
            let looked = Cached {
                is,
                as_of_ms,
                trouble: None,
            };
            local_device.take_pr(thread, &looked).await.unwrap();
            let leaves = local_device
                .why_it_leaves(thread, 0, &at_once)
                .await
                .unwrap();
            assert_eq!(leaves, why);
        }
    }
}
