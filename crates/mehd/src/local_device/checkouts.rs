use super::LocalDevice;
use crate::{
    habitat::{LivesIn, MadeSince},
    log_error, now_ms,
    store::Local,
    worker::{Update, WorkerError},
};
use meh_link::api::usage::{Made, TurnUsed};
use meh_proto::{
    event::{CheckedOut, Event, EventKind},
    id::{ProjectId, ThreadId},
    remote::web_address,
};
use std::{
    collections::{HashMap, VecDeque},
    time::Duration,
};
use tokio::{
    sync::broadcast::error::RecvError,
    task::{Id, JoinSet},
    time::Instant,
};

const AT_ONCE: usize = 4;
const EVENTS_MEANWHILE: usize = 200;

#[derive(Clone, Copy, Debug)]
struct Asked {
    thread: ThreadId,
    project: ProjectId,
    at: u64,
    since: Instant,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum For {
    #[default]
    Checkouts,
    Commits,
}

#[derive(Default)]
struct Looks {
    what: For,
    waiting: VecDeque<Asked>,
    running: JoinSet<()>,
    threads: HashMap<Id, ThreadId>,
}

impl Looks {
    fn at(what: For) -> Self {
        Self {
            what,
            ..Self::default()
        }
    }

    fn asks(&mut self, asked: Asked) {
        self.waiting.retain(|other| other.thread != asked.thread);
        self.waiting.push_back(asked);
    }

    fn next(&mut self) -> Option<Asked> {
        if self.running.len() >= AT_ONCE {
            return None;
        }
        let is_free = |asked: &Asked| !self.threads.values().any(|busy| *busy == asked.thread);
        let next = self.waiting.iter().position(is_free)?;
        self.waiting.remove(next)
    }

    fn begin(&mut self, local_device: &LocalDevice) {
        while let Some(asked) = self.next() {
            let (local_device, what) = (local_device.clone(), self.what);
            let look = async move {
                match what {
                    For::Checkouts => local_device.keep_what_is_checked_out(asked).await,
                    For::Commits => local_device.count_commits(asked).await,
                }
            };
            let id = self.running.spawn(look).id();
            self.threads.insert(id, asked.thread);
        }
    }

    async fn one_is_over(&mut self) {
        let Some(over) = self.running.join_next_with_id().await else {
            return std::future::pending().await;
        };
        let id = over.map_or_else(|error| error.id(), |(id, ())| id);
        self.threads.remove(&id);
    }
}

impl LocalDevice {
    pub async fn follow_checkouts(self) {
        let mut updates = self.worker().updates();
        let mut looks = Looks::at(For::Checkouts);
        let mut counts = Looks::at(For::Commits);
        self.makes_up_for(&mut counts);
        loop {
            looks.begin(&self);
            counts.begin(&self);
            let update = tokio::select! {
                () = looks.one_is_over() => continue,
                () = counts.one_is_over() => continue,
                update = updates.recv() => update,
            };
            match update {
                Ok(Update::Event {
                    thread,
                    project,
                    event,
                    ..
                }) if begins_or_ends(&event) => {
                    let asked = Asked {
                        thread,
                        project,
                        at: event.seq,
                        since: Instant::now(),
                    };
                    if self.state().threads_go_to().is_some() {
                        looks.asks(asked);
                    }
                    if !matches!(event.kind, EventKind::TurnStarted) {
                        counts.asks(asked);
                    }
                }
                Err(RecvError::Lagged(_)) => self.makes_up_for(&mut counts),
                Ok(_) => {}
                Err(RecvError::Closed) => return,
            }
        }
    }

    fn makes_up_for(&self, counts: &mut Looks) {
        let uncounted = self.worker().commits_uncounted(None);
        let uncounted = log_error("couldn't see which commits aren't counted", uncounted);
        for turn in uncounted.unwrap_or_default() {
            counts.asks(Asked {
                thread: turn.thread,
                project: turn.project,
                at: turn.seq,
                since: Instant::now(),
            });
        }
    }

    async fn count_commits(&self, Asked { thread, .. }: Asked) {
        let Ok(local) = self.worker().local(thread) else {
            return;
        };
        if local.lives_in == LivesIn::Folder || local.removed {
            return;
        }
        let uncounted = self.worker().commits_uncounted(Some(thread));
        let uncounted = log_error("couldn't see which commits aren't counted", uncounted);
        for turn in uncounted.unwrap_or_default() {
            let counted = self.count_what_it_made(&turn, &local).await;
            if log_error("couldn't count what a turn committed", counted) != Some(true) {
                return;
            }
        }
    }

    async fn count_what_it_made(
        &self,
        turn: &TurnUsed,
        local: &Local,
    ) -> Result<bool, WorkerError> {
        let (worker, thread) = (self.worker(), turn.thread);
        let counted = worker.commits_counted(thread)?;
        let mut next = worker.next_turn_began_ms(thread, turn.seq)?;
        let (made, until) = loop {
            let now = now_ms();
            let made = if local.is_chat {
                Some(MadeSince {
                    made: Some(Made::default()),
                    upto: None,
                })
            } else {
                let habitat = worker.habitat_of(thread, local);
                if !habitat.is_ready_for_live_queries() {
                    return Ok(false);
                }
                habitat.made_since(counted.clone(), next).await?
            };
            let since = worker.next_turn_began_ms(thread, turn.seq)?;
            if since == next {
                break (made, next.unwrap_or(now));
            }
            next = since;
        };
        let Some(made) = made else {
            return Ok(false);
        };
        worker.made(thread, turn.seq, &made, until)?;
        Ok(true)
    }

    async fn keep_what_is_checked_out(&self, asked: Asked) {
        let Asked { thread, at, .. } = asked;
        let Ok(local) = self.worker().local(thread) else {
            return;
        };
        if local.is_chat
            || local.lives_in == LivesIn::Folder
            || local.removed
            || asked.is_too_late()
        {
            return;
        }
        let state = self.state();
        let project = state.projects.get(&asked.project);
        let remote = project.and_then(|project| project.remote.as_deref());
        let repository = remote.and_then(web_address);
        let habitat = self.worker().habitat_of(thread, &local);
        let looked = habitat.checked_out().await;
        let Some(found) = log_error("couldn't see what's checked out", looked).flatten() else {
            return;
        };
        if asked.is_too_late() || self.went_on_after(thread, at) {
            return;
        }
        let (commit, branch) = found;
        let kept = EventKind::checked_out(CheckedOut {
            at,
            commit,
            branch,
            repository,
        });
        let kept = self.worker().record(thread, kept).await;
        log_error("couldn't keep what's checked out", kept);
    }

    fn went_on_after(&self, thread: ThreadId, at: u64) -> bool {
        let meanwhile = self.worker().after(thread, at, EVENTS_MEANWHILE);
        meanwhile.map_or(true, |events| {
            events.len() == EVENTS_MEANWHILE || events.iter().any(could_have_committed)
        })
    }
}

impl Asked {
    fn is_too_late(&self) -> bool {
        self.since.elapsed() >= Duration::from_millis(CheckedOut::KNOWN_WITHIN_MS)
    }
}

fn begins_or_ends(event: &Event) -> bool {
    matches!(
        event.kind,
        EventKind::TurnStarted | EventKind::TurnFinished { .. }
    )
}

fn could_have_committed(event: &Event) -> bool {
    begins_or_ends(event) || matches!(event.kind, EventKind::Step(_))
}

#[cfg(test)]
mod tests {
    use super::super::tests::with_a_thread;
    use super::*;
    use crate::{
        adapter::{Catalog, Command, Inspected, Launch, NotStarted, Prepared, Reply},
        git::git,
        repository::fixture::give_identity,
        runner::SignInSpec,
        test_worker,
    };
    use meh_link::shared::{Export, ExportTo, Project};
    use meh_proto::{
        event::{Step, TurnEnd, Usage},
        id::ProfileId,
        profile::Harness,
    };
    use std::{
        path::{Path, PathBuf},
        sync::Arc,
    };

    struct NeverReady;

    impl Catalog for NeverReady {
        fn prepare(&self, _: Launch) -> Reply<'_, Prepared, NotStarted> {
            Box::pin(std::future::pending())
        }
        fn set_profile(&self, _: ProfileId, _: Harness, _: SignInSpec) {}
        fn inspect<'a>(&'a self, _: Harness, _: &'a SignInSpec) -> Reply<'a, Inspected> {
            unreachable!()
        }
        fn sign_in(&self, _: Harness, _: Option<&Path>) -> Result<Command, String> {
            unreachable!()
        }
    }

    struct Shop {
        _folder: meh_testing::TestDir,
        local_device: LocalDevice,
        thread: ThreadId,
        place: PathBuf,
    }

    impl Shop {
        async fn opens() -> Self {
            let folder = meh_testing::TestDir::new();
            let local_device =
                test_worker::local_device_with_catalog(&folder, Arc::new(NeverReady));
            let thread = with_a_thread(&local_device, &folder).await;
            let worker = local_device.worker().clone();
            let place = async || worker.local(thread).unwrap().worktree.folder().to_owned();
            let place = meh_testing::until(place, |place| place.join(".git").exists()).await;
            give_identity(&place);
            Self {
                _folder: folder,
                local_device,
                thread,
                place,
            }
        }

        fn sends_threads(&self) {
            let export = Export {
                to: ExportTo::Sentry {
                    dsn: "http://public@127.0.0.1:1/42".into(),
                },
                since_ms: 0,
            };
            let mut state = self.local_device.state();
            state.export = Some(export);
            let project = Project {
                remote: Some("https://dana:secret@github.com/acme/api.git".into()),
                ..Project::default()
            };
            state.projects.insert(self.project(), project);
            self.local_device.set_state(state);
        }

        fn project(&self) -> ProjectId {
            self.local_device.worker().project(self.thread).unwrap()
        }

        fn events(&self) -> Vec<Event> {
            self.local_device
                .worker()
                .after(self.thread, 0, 100)
                .unwrap()
        }

        fn kept(&self) -> Vec<CheckedOut> {
            let kept = self
                .events()
                .into_iter()
                .filter_map(|event| match event.kind {
                    EventKind::CheckedOut(kept) => Some(kept),
                    _ => None,
                });
            kept.collect()
        }

        async fn has(&self, kind: EventKind) -> u64 {
            let worker = self.local_device.worker();
            worker.record(self.thread, kind).await.unwrap();
            let events = self.events().into_iter();
            events.rev().find(begins_or_ends).unwrap().seq
        }

        fn commit(&self) -> String {
            git(&self.place, ["rev-parse", "HEAD"]).unwrap()
        }

        fn asks(&self, at: u64) -> Asked {
            Asked {
                thread: self.thread,
                project: self.project(),
                at,
                since: Instant::now(),
            }
        }
    }

    fn ends() -> EventKind {
        EventKind::turn_finished(TurnEnd::Finished, Usage::default())
    }

    #[tokio::test]
    async fn a_turn_keeps_where_it_started_and_ended_once_threads_go_somewhere() {
        let shop = Shop::opens().await;
        tokio::spawn(shop.local_device.clone().follow_checkouts());
        meh_testing::comes_to_rest().await;
        for kind in [EventKind::TurnStarted, ends()] {
            shop.has(kind).await;
        }
        meh_testing::comes_to_rest().await;
        shop.sends_threads();

        let began = shop.has(EventKind::TurnStarted).await;
        let before = shop.commit();
        meh_testing::until(async || shop.kept().len(), |count| *count == 1).await;
        let commit = "-c user.name=T -c user.email=t@example.com commit -q --allow-empty -m More";
        git(&shop.place, commit.split(' ')).unwrap();
        let ended = shop.has(ends()).await;
        meh_testing::until(async || shop.kept().len(), |count| *count == 2).await;

        let kept = shop.kept();
        assert_eq!((kept[0].at, &kept[0].commit), (began, &before));
        assert_eq!((kept[1].at, &kept[1].commit), (ended, &shop.commit()));
        assert_ne!(kept[0].commit, kept[1].commit);
        assert!(kept[0].branch.is_some() && kept[0].branch == kept[1].branch);
        for its in kept {
            let address = its.repository.as_deref();
            assert_eq!(address, Some("https://github.com/acme/api"));
        }
    }

    #[tokio::test]
    async fn what_a_turn_committed_is_counted_and_sent_without_threads_going_anywhere() {
        let shop = Shop::opens().await;
        let mut updates = shop.local_device.worker().updates();
        tokio::spawn(shop.local_device.clone().follow_checkouts());
        meh_testing::comes_to_rest().await;
        shop.has(EventKind::TurnStarted).await;
        std::fs::write(shop.place.join("more"), "a\nb\n").unwrap();
        git(&shop.place, ["add", "--all"]).unwrap();
        git(&shop.place, ["commit", "-q", "-m", "More"]).unwrap();
        let ended = shop.has(ends()).await;
        let made = async || {
            let turns = shop.local_device.worker().used_after(0, 9).unwrap();
            assert_eq!(turns.len(), 1, "a turn is there once");
            (turns[0].seq, turns[0].number, turns[0].made)
        };
        let (seq, number, made) = meh_testing::until(made, |its| its.2.is_some()).await;
        assert_eq!((seq, number), (ended, 2), "it's handed over again");
        let made = made.unwrap();
        assert_eq!((made.commits, made.added, made.removed), (1, 2, 0));
        let heard = std::iter::from_fn(|| updates.try_recv().ok());
        assert!(
            heard
                .into_iter()
                .any(|it| matches!(it, Update::CommitsCounted))
        );
        assert_eq!(shop.kept(), []);
    }

    #[tokio::test]
    async fn each_turn_gets_its_own_commits_also_when_mehd_wasnt_there_to_count() {
        let shop = Shop::opens().await;
        let commit = |name: &str, later_s: u64| {
            let date = format!("{} +0000", now_ms() / 1000 + later_s);
            let mut git = std::process::Command::new("git");
            git.current_dir(&shop.place).env("GIT_COMMITTER_DATE", date);
            git.args(["commit", "-q", "--allow-empty", "-m", name]);
            assert!(git.status().unwrap().success());
        };
        shop.has(EventKind::TurnStarted).await;
        commit("one", 0);
        shop.has(ends()).await;
        shop.has(EventKind::TurnStarted).await;
        commit("two", 5);
        commit("three", 5);
        shop.has(ends()).await;
        tokio::spawn(shop.local_device.clone().follow_checkouts());
        let made = async || {
            let turns = shop.local_device.worker().used_after(0, 9).unwrap();
            let made = turns.iter().filter_map(|turn| Some(turn.made?.commits));
            made.collect::<Vec<_>>()
        };
        meh_testing::until(made, |made| *made == [1, 2]).await;
        shop.has(EventKind::TurnStarted).await;
        shop.has(ends()).await;
        meh_testing::until(made, |made| *made == [1, 2, 0]).await;
    }

    #[tokio::test]
    async fn what_was_seen_after_the_agent_went_on_isnt_kept() {
        let shop = Shop::opens().await;
        shop.sends_threads();
        let began = shop.has(EventKind::TurnStarted).await;
        shop.has(ends()).await;
        let next = shop.has(EventKind::TurnStarted).await;
        let late = Asked {
            since: Instant::now()
                .checked_sub(Duration::from_millis(CheckedOut::KNOWN_WITHIN_MS))
                .unwrap(),
            ..shop.asks(next)
        };
        for asked in [shop.asks(began), late] {
            shop.local_device.keep_what_is_checked_out(asked).await;
            assert_eq!(shop.kept(), []);
        }
        shop.local_device
            .keep_what_is_checked_out(shop.asks(next))
            .await;
        assert_eq!(shop.kept()[0].at, next);

        let runs: Step = serde_json::from_value(serde_json::json!({
            "id": "a", "action": "run", "subject": "git commit", "status": "running",
        }))
        .unwrap();
        let worker = shop.local_device.worker();
        let runs = worker.record(shop.thread, EventKind::Step(runs));
        runs.await.unwrap();
        shop.local_device
            .keep_what_is_checked_out(shop.asks(next))
            .await;
        assert_eq!(shop.kept().len(), 1, "that could be its own commit");
    }

    #[tokio::test]
    async fn a_thread_is_looked_at_once_at_a_time_and_only_for_the_last_that_happened() {
        let threads: Vec<_> = (0..9).map(ThreadId::made_at).collect();
        let project = ProjectId::made_at(1);
        let asked = |thread: usize, at| Asked {
            thread: threads[thread],
            project,
            at,
            since: Instant::now(),
        };
        let mut looks = Looks::default();
        let begins = |looks: &mut Looks| {
            let next = looks.next()?;
            let id = looks.running.spawn(std::future::pending()).id();
            looks.threads.insert(id, next.thread);
            Some((next.thread, next.at))
        };
        let is = |thread: usize, at| Some((threads[thread], at));
        looks.asks(asked(1, 1));
        assert_eq!(begins(&mut looks), is(1, 1));
        looks.asks(asked(1, 2));
        looks.asks(asked(1, 3));
        assert_eq!(begins(&mut looks), None, "it's being looked at");
        for thread in 2..9 {
            looks.asks(asked(thread, 1));
        }
        let more: Vec<_> = std::iter::from_fn(|| begins(&mut looks)).collect();
        assert_eq!(more.len(), AT_ONCE - 1);
        assert_eq!(more[0], (threads[2], 1));
        looks.running.abort_all();
        looks.one_is_over().await;
        assert_eq!((looks.threads.len(), looks.running.len()), (AT_ONCE - 1, 3));
        while !looks.threads.is_empty() {
            looks.one_is_over().await;
        }
        assert_eq!(begins(&mut looks), is(1, 3));
    }
}
