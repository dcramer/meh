use super::Desk;
use crate::{habitat::LivesIn, log_error, worker::Update};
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

#[derive(Default)]
struct Looks {
    waiting: VecDeque<Asked>,
    running: JoinSet<()>,
    threads: HashMap<Id, ThreadId>,
}

impl Looks {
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

    fn begin(&mut self, desk: &Desk) {
        while let Some(asked) = self.next() {
            let desk = desk.clone();
            let look = async move { desk.keep_what_is_checked_out(asked).await };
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

impl Desk {
    pub async fn follow_checkouts(self) {
        let mut updates = self.worker().updates();
        let mut looks = Looks::default();
        loop {
            looks.begin(&self);
            let update = tokio::select! {
                () = looks.one_is_over() => continue,
                update = updates.recv() => update,
            };
            match update {
                Ok(Update::Event {
                    thread,
                    project,
                    event,
                    ..
                }) if begins_or_ends(&event) && self.state().threads_go_to().is_some() => {
                    looks.asks(Asked {
                        thread,
                        project,
                        at: event.seq,
                        since: Instant::now(),
                    });
                }
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            }
        }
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
        no_agents,
        repository::fixture::give_identity,
        runner::SignInSpec,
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
        _folder: meh_testing::Folder,
        desk: Desk,
        thread: ThreadId,
        place: PathBuf,
    }

    impl Shop {
        async fn opens() -> Self {
            let folder = meh_testing::Folder::new();
            let desk = no_agents::desk_with(&folder, Arc::new(NeverReady));
            let thread = with_a_thread(&desk, &folder).await;
            let worker = desk.worker().clone();
            let place = async || worker.local(thread).unwrap().worktree.folder().to_owned();
            let place = meh_testing::until(place, |place| place.join(".git").exists()).await;
            give_identity(&place);
            Self {
                _folder: folder,
                desk,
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
            let mut state = self.desk.state();
            state.export = Some(export);
            let project = Project {
                remote: Some("https://dana:secret@github.com/acme/api.git".into()),
                ..Project::default()
            };
            state.projects.insert(self.project(), project);
            self.desk.set_state(state);
        }

        fn project(&self) -> ProjectId {
            self.desk.worker().project(self.thread).unwrap()
        }

        fn events(&self) -> Vec<Event> {
            self.desk.worker().after(self.thread, 0, 100).unwrap()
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
            let worker = self.desk.worker();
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
        tokio::spawn(shop.desk.clone().follow_checkouts());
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
            shop.desk.keep_what_is_checked_out(asked).await;
            assert_eq!(shop.kept(), []);
        }
        shop.desk.keep_what_is_checked_out(shop.asks(next)).await;
        assert_eq!(shop.kept()[0].at, next);

        let runs: Step = serde_json::from_value(serde_json::json!({
            "id": "a", "action": "run", "subject": "git commit", "status": "running",
        }))
        .unwrap();
        let worker = shop.desk.worker();
        let runs = worker.record(shop.thread, EventKind::Step(runs));
        runs.await.unwrap();
        shop.desk.keep_what_is_checked_out(shop.asks(next)).await;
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
