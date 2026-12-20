use crate::gateway::{
    Gateway, GatewayError, Result,
    bench::{Bench, Worker, allow_writes, summary},
};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{Report, StartThread, ThreadCommand, What, WorkerInfo, order, parcels::Parcel},
    shared::{Profile, Project, Where},
};
use meh_proto::{
    content::Block,
    event::{Archived, Event, EventKind, ModelChoice},
    id::{DeviceId, MessageId, ParcelId, ProfileId, ProjectId, ThreadId},
    profile::{Account, Harness},
};
use meh_testing::soon;
use rusqlite::Connection;
use serde_json::{Value, json};
use tokio::task::JoinHandle;

struct Home {
    bench: Bench,
    gateway: Gateway,
    near: Worker,
    far: Worker,
    start: StartThread,
    is_older: bool,
}

fn start_of(thread: ThreadId) -> impl Fn(&What) -> bool {
    move |what| matches!(what, What::Start(order::Start { start, .. }) if start.id == thread)
}

fn message(id: MessageId) -> impl Fn(&What) -> bool {
    move |what| {
        let What::Thread(order::Thread { command, .. }) = what else {
            return false;
        };
        let send = |command: &ThreadCommand| matches!(command, ThreadCommand::Send { id: its, .. } if *its == Some(id));
        matches!(command, meh_link::api::ForThread::ThreadCommand(command) if send(command))
    }
}

impl Home {
    fn new() -> Self {
        let bench = Bench::new();
        let gateway = bench.gateway.clone();
        let (near, far) = (Worker::joins(&gateway, 2), Worker::joins(&gateway, 3));
        let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(1));
        let added = bench.edits(|state| {
            let its = Project {
                name: "api".into(),
                remote: Some("https://example.com/api.git".into()),
                ..Project::default()
            };
            state.projects.insert(project, its);
            let account = Account::Subscription {
                email: None,
                plan: None,
            };
            let its = Profile {
                name: "Codex".into(),
                harness: Harness::Codex,
                account,
                group: None,
            };
            state.profiles.insert(profile, its);
        });
        added.unwrap();
        let start = StartThread {
            id: ThreadId::made_at(1),
            on: Where::Anywhere,
            project,
            profile,
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            content: vec![Block::text("Fix the race")],
            parent: None,
            sender: None,
            title: None,
            notes: Default::default(),
            message: Some(MessageId::made_at(1)),
        };
        let home = Self {
            bench,
            gateway,
            near,
            far,
            start,
            is_older: false,
        };
        home.says_hello(&home.near, true);
        home.says_hello(&home.far, false);
        home
    }

    fn says_hello(&self, worker: &Worker, has_checkout: bool) {
        let mut info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        info.threads.hears_once = !self.is_older;
        info.threads.takes_files = !self.is_older;
        info.agents.profiles.insert(self.start.profile);
        info.agents.installed = vec![Harness::Codex.name().into()];
        if has_checkout {
            info.projects.has.insert(self.start.project);
        }
        let hello = Report::Hello {
            info,
            threads: Default::default(),
            projects: Default::default(),
            profiles: Default::default(),
        };
        worker.reports(&self.gateway, hello);
    }

    fn starts(&self) -> JoinHandle<Result<DeviceId>> {
        let (gateway, start) = (self.gateway.clone(), self.start.clone());
        tokio::spawn(async move { gateway.begin(None, start, None, None).await })
    }

    fn is_not_updated(&mut self) {
        self.is_older = true;
        self.says_hello(&self.near, true);
        self.lists();
    }

    fn tells(&self, by: Option<DeviceId>, command: ThreadCommand) -> JoinHandle<Result<Value>> {
        let (gateway, near, thread) = (self.gateway.clone(), self.near.id, self.start.id);
        tokio::spawn(async move {
            let told = gateway.pass_to_thread(near, by, thread, command.into(), None);
            told.await
        })
    }

    fn link_drops(&mut self) {
        let gateway = self.gateway.clone();
        gateway.unlink(self.near.id, self.near.link);
        self.near.comes_back(&gateway);
        self.says_hello(&self.near, true);
    }

    fn restarts(&mut self) {
        self.gateway = self.bench.opened_again();
        self.near.comes_back(&self.gateway);
        self.far.comes_back(&self.gateway);
    }

    fn lists(&self) {
        let report = Report::Thread {
            thread: self.start.id,
            project: self.start.project,
            summary: Box::new(summary(self.start.profile)),
        };
        self.near.reports(&self.gateway, report);
    }

    async fn is_deleted(&mut self) {
        let (gateway, thread) = (self.gateway.clone(), self.start.id);
        let deleting = tokio::spawn(async move {
            let delete = ThreadCommand::Delete.into();
            gateway.command(gateway.id(), thread, delete).await
        });
        let delete = |what: &What| matches!(what, What::Thread(its) if its.command == ThreadCommand::Delete.into());
        let order = self.near.is_asked(delete).await;
        let gone = Report::ThreadGone { thread };
        self.near.reports(&self.gateway, gone);
        self.near.answers(&self.gateway, order, &());
        soon(deleting).await.unwrap().unwrap();
    }
}

fn say(id: MessageId, seen: Option<u64>) -> ThreadCommand {
    ThreadCommand::Send {
        id: Some(id),
        content: vec![Block::text("Look again")],
        from: None,
        seen,
    }
}

fn is_reading(what: &What) -> bool {
    matches!(what, What::Read(_))
}

fn kind<T: std::fmt::Debug>(refused: Result<T>) -> FailureKind {
    match refused {
        Err(GatewayError::Worker(Failure { kind, .. })) => kind,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_start_asked_for_again_goes_to_the_same_device_also_after_a_restart() {
    let mut home = Home::new();
    let its = home.start.id;
    let _lost = home.starts();
    home.near.is_asked(start_of(its)).await;

    home.restarts();
    home.says_hello(&home.near, false);
    home.says_hello(&home.far, true);
    let again = home.starts();
    let order = home.near.is_asked(start_of(its)).await;
    home.near.answers(&home.gateway, order, &its);
    assert_eq!(soon(again).await.unwrap().unwrap(), home.near.id);
    assert!(home.far.wasnt_asked(start_of(its)));
}

#[tokio::test]
async fn files_only_go_to_a_device_that_takes_them() {
    let mut home = Home::new();
    let its = home.start.id;
    let parcel = || {
        let (id, from) = (ParcelId::made_at(1), ThreadId::made_at(1));
        let files = vec![];
        Some(Parcel { id, from, files })
    };
    home.is_older = true;
    home.says_hello(&home.near, true);
    let start = home.start.clone();
    let refused = home.gateway.begin(None, start, None, parcel()).await;
    assert_eq!(kind(refused), FailureKind::TooOld);
    assert!(home.near.wasnt_asked(start_of(its)));

    home.is_older = false;
    home.says_hello(&home.near, false);
    home.says_hello(&home.far, true);
    let again = home.starts();
    let order = home.far.is_asked(start_of(its)).await;
    home.far.answers(&home.gateway, order, &its);
    assert_eq!(soon(again).await.unwrap().unwrap(), home.far.id);

    home.is_not_updated();
    let said = ThreadCommand::Send {
        id: None,
        content: vec![Block::text("Look")],
        from: None,
        seen: None,
    };
    let near = home.near.id;
    let told = home
        .gateway
        .pass_to_thread(near, None, its, said.into(), parcel());
    assert_eq!(kind(told.await), FailureKind::TooOld);
    assert!(
        home.near
            .wasnt_asked(|what| matches!(what, What::Thread(_)))
    );
}

#[tokio::test]
async fn a_start_its_device_refused_may_go_to_another() {
    let mut home = Home::new();
    let its = home.start.id;
    let starting = home.starts();
    let order = home.near.is_asked(start_of(its)).await;
    let result = Err(Failure::from("it couldn't be cloned"));
    home.near
        .reports(&home.gateway, Report::Answer { order, result });
    assert_eq!(kind(soon(starting).await.unwrap()), FailureKind::Other);

    home.restarts();
    home.says_hello(&home.near, false);
    home.says_hello(&home.far, true);
    let again = home.starts();
    let order = home.far.is_asked(start_of(its)).await;
    home.far.answers(&home.gateway, order, &its);
    assert_eq!(soon(again).await.unwrap().unwrap(), home.far.id);
}

#[tokio::test]
async fn one_refusal_doesnt_free_a_start_that_was_asked_for_twice() {
    let mut home = Home::new();
    let its = home.start.id;
    let first = home.starts();
    let one = home.near.is_asked(start_of(its)).await;
    let second = home.starts();
    let other = home.near.is_asked(start_of(its)).await;
    let result = Err(Failure::from("it couldn't be cloned"));
    home.near
        .reports(&home.gateway, Report::Answer { order: one, result });
    soon(first).await.unwrap().unwrap_err();

    home.says_hello(&home.near, false);
    home.says_hello(&home.far, true);
    let third = home.starts();
    let last = home.near.is_asked(start_of(its)).await;
    for order in [other, last] {
        home.near.answers(&home.gateway, order, &its);
    }
    soon(second).await.unwrap().unwrap();
    soon(third).await.unwrap().unwrap();
    assert!(home.far.wasnt_asked(start_of(its)));
}

#[tokio::test]
async fn a_start_that_cant_be_saved_isnt_sent() {
    let mut home = Home::new();
    let its = home.start.id;
    let before = home.bench.everything();
    let database = home.bench.refuse_write(1);
    let refused = soon(home.starts()).await.unwrap().unwrap_err();
    assert!(matches!(refused, GatewayError::Store(_)), "{refused}");
    allow_writes(&database);
    assert_eq!(home.bench.everything(), before);
    assert!(home.near.wasnt_asked(start_of(its)));
    assert!(home.far.wasnt_asked(start_of(its)));
}

#[tokio::test]
async fn a_start_that_comes_after_its_thread_was_deleted_is_refused() {
    let mut home = Home::new();
    home.lists();
    home.is_deleted().await;
    for _ in 0..2 {
        let refused = soon(home.starts()).await.unwrap();
        assert_eq!(kind(refused), FailureKind::Gone);
        home.restarts();
        home.says_hello(&home.near, true);
    }
    let its = home.start.id;
    assert!(home.near.wasnt_asked(start_of(its)));
}

#[tokio::test]
async fn what_a_device_says_was_deleted_isnt_started_elsewhere() {
    let mut home = Home::new();
    let its = home.start.id;
    let starting = home.starts();
    let order = home.near.is_asked(start_of(its)).await;
    let result = Err(Failure::new(FailureKind::Gone, "this thread was deleted"));
    home.near
        .reports(&home.gateway, Report::Answer { order, result });
    soon(starting).await.unwrap().unwrap_err();
    assert_eq!(kind(soon(home.starts()).await.unwrap()), FailureKind::Gone);
}

#[tokio::test]
async fn where_a_start_went_is_known_for_thirty_days() {
    let mut home = Home::new();
    let database = Connection::open(home.bench.database()).unwrap();
    let day = 24 * 60 * 60 * 1000;
    let (old, newer) = (ThreadId::made_at(2), ThreadId::made_at(3));
    for (thread, days) in [(old, 31), (newer, 29)] {
        let at_ms = crate::now_ms() - days * day;
        let held = json!({"on": home.far.id, "at_ms": at_ms});
        let keep = "INSERT INTO kept (kind, id, held) VALUES ('placed', ?1, ?2)";
        let its = [thread.to_string(), held.to_string()];
        database.execute(keep, its).unwrap();
    }
    home.restarts();
    home.says_hello(&home.near, true);
    let its = home.start.id;
    let _starting = home.starts();
    home.near.is_asked(start_of(its)).await;
    let core = home.gateway.core();
    let goes_to = |thread| core.parts.threads.placed_on(thread).unwrap();
    assert_eq!(goes_to(old), None);
    assert_eq!(goes_to(newer), Some(home.far.id));
}

#[tokio::test]
async fn an_agents_message_is_sent_again_as_the_same_when_the_link_drops() {
    let mut home = Home::new();
    home.lists();
    let id = MessageId::made_at(4);
    let command = ThreadCommand::Send {
        id: Some(id),
        content: vec![Block::text("Look again")],
        from: None,
        seen: None,
    };
    let sending = home.tells(None, command);
    home.near.is_asked(message(id)).await;
    home.link_drops();
    let order = home.near.is_asked(message(id)).await;
    assert!(!sending.is_finished());
    home.near.answers(&home.gateway, order, &());
    soon(sending).await.unwrap().unwrap();
}

#[tokio::test]
async fn an_agents_message_isnt_sent_again_to_a_device_that_would_hear_it_twice() {
    let mut home = Home::new();
    home.is_not_updated();
    let id = MessageId::made_at(4);
    let sending = home.tells(None, say(id, None));
    home.near.is_asked(message(id)).await;
    home.link_drops();
    let refused = soon(sending).await.unwrap().unwrap_err();
    assert!(matches!(refused, GatewayError::TooSlow(_)), "{refused}");
    assert!(home.near.wasnt_asked(message(id)));
}

#[tokio::test]
async fn what_waited_for_an_older_device_goes_unless_it_came_or_the_thread_moved_on() {
    let (id, writer) = (MessageId::made_at(4), DeviceId::made_at(8));
    let came = EventKind::UserMessage {
        id,
        content: vec![],
        device: Some(writer),
        queued: false,
        from: None,
    };
    let archived = EventKind::Archived {
        why: Archived::ByHand,
    };
    for (since, goes) in [
        (None, Ok(true)),
        (Some(came), Ok(false)),
        (Some(archived), Err(FailureKind::Archived)),
    ] {
        let mut home = Home::new();
        home.is_not_updated();
        let sending = home.tells(Some(writer), say(id, Some(4)));
        let event = |kind| Event {
            seq: 5,
            at_ms: 1,
            kind,
        };
        let page: Vec<_> = since.into_iter().map(event).collect();
        let order = home.near.is_asked(is_reading).await;
        home.near.answers(&home.gateway, order, &page);
        if !page.is_empty() {
            let order = home.near.is_asked(is_reading).await;
            home.near.answers(&home.gateway, order, &json!([]));
        }
        if goes == Ok(true) {
            let order = home.near.is_asked(message(id)).await;
            home.near.answers(&home.gateway, order, &());
        }
        let sent = soon(sending).await.unwrap();
        match goes {
            Ok(_) => assert_eq!(sent.unwrap(), Value::Null),
            Err(why) => assert_eq!(kind(sent), why),
        }
        assert!(home.near.wasnt_asked(message(id)));
    }
}

#[tokio::test]
async fn a_second_try_waits_for_the_first_and_so_does_a_removal_on_an_older_device() {
    for is_older in [false, true] {
        let mut home = Home::new();
        home.lists();
        if is_older {
            home.is_not_updated();
        }
        let id = MessageId::made_at(4);
        let first = home.tells(Some(DeviceId::made_at(8)), say(id, None));
        let order = home.near.is_asked(message(id)).await;
        let next = match is_older {
            true => ThreadCommand::Remove { message: id },
            false => say(id, None),
        };
        let second = home.tells(Some(DeviceId::made_at(8)), next);
        tokio::task::yield_now().await;
        assert!(
            home.near
                .wasnt_asked(|what| matches!(what, What::Thread(_)))
        );
        home.near.answers(&home.gateway, order, &());
        soon(first).await.unwrap().unwrap();
        let order = home.near.is_asked(|what| matches!(what, What::Thread(_)));
        let order = order.await;
        home.near.answers(&home.gateway, order, &());
        soon(second).await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn a_thread_its_device_lost_isnt_taken_for_deleted() {
    let home = Home::new();
    home.lists();
    home.says_hello(&home.near, true);
    let core = home.gateway.core();
    assert!(!core.index.threads.contains_key(&home.start.id));
    assert!(core.parts.threads.placed_on(home.start.id).is_ok());
}
