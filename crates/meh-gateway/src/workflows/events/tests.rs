mod automatic;

use super::{delivery, polling::poll, *};
use crate::{
    Gateway, Keep, While,
    base::{secrets::SecretId, work::Next},
    components::{
        connectors,
        events::{self, Book},
    },
    test_harness::{Adds, Bench, Worker, allow, connector, hello, internet_of, project, summary},
};
use meh_link::{
    api::{
        GatewayRequest, Report, ThreadRequest, WorkerInfo,
        background_jobs::{JobKey, JobKind},
        events::{EventOutcome, EventReceipt, JoinedSubscription},
        settings::Change,
        thread_rpc::EventHappened,
        worker_rpc::SubscribeToEvent,
    },
    rpc::{RpcError, RpcErrorKind},
    shared::{LegacyScope, McpServer, ProjectScope, State},
};
use meh_proto::{
    event::{Awaited, Wait},
    id::{EventSubscriptionId, ProfileId, ProjectId, ThreadId, WaitId},
};
use meh_testing::{EventServer, PollFailure, polled_event};
use serde_json::{Value, json};

const CREATED: &str = "ticket.created";

struct Office {
    bench: Bench,
    gateway: Gateway,
    worker: Worker,
    server: EventServer,
    threads: [ThreadId; 2],
    projects: [ProjectId; 2],
}

impl Office {
    async fn new() -> Self {
        let server = EventServer::start().await;
        let bench = Bench::on(internet_of(server.router()).await);
        let gateway = bench.gateway.clone();
        let worker = Worker::joins(&gateway, 2);
        let projects = [1, 2].map(ProjectId::made_at);
        for (id, name) in projects.into_iter().zip(["api", "web"]) {
            gateway.set(project(id, name)).unwrap();
        }
        let url = format!("http://0.0.0.0:{}/mcp", server.port);
        let secrets = [("Authorization".to_owned(), "KEY".to_owned())];
        let added = Adds::Connector {
            id: connector(),
            name: "Tracker".into(),
            server: McpServer::Http {
                url,
                secrets: secrets.into(),
                sign_in: false,
            },
        };
        gateway.set(added).unwrap();
        let threads = [1, 2].map(ThreadId::made_at);
        for (thread, project) in threads.into_iter().zip(projects) {
            let report = Report::Thread {
                thread,
                target: project.into(),
                summary: summary(ProfileId::made_at(1)).into(),
            };
            worker.reports(&gateway, report);
        }
        let office = Self {
            bench,
            gateway,
            worker,
            server,
            threads,
            projects,
        };
        office.has_key("one");
        office
    }

    fn has_key(&self, key: &str) {
        let (connector, name) = (connector(), "KEY".to_owned());
        let id = SecretId::Connector { connector, name };
        self.bench.is_given(&id, key).unwrap();
    }

    fn is_used_in(&self, scope: LegacyScope) {
        let change = Change::UseIn {
            whose: connector().into(),
            from: ProjectScope::default(),
            used_in: scope.into(),
        };
        self.gateway.set(change).unwrap();
    }

    fn asked(&self, at: usize, arguments: Value) -> SubscribeToEvent {
        let now_ms = crate::now_ms();
        SubscribeToEvent {
            thread: self.threads[at],
            wait: WaitId::made_at(now_ms),
            until_ms: now_ms + 60 * 60 * 1000,
            connector: "tracker".into(),
            event: CREATED.into(),
            arguments,
        }
    }

    async fn asks(&self, asked: SubscribeToEvent) -> Result<JoinedSubscription, String> {
        let joined = subscribe(&self.gateway, self.worker.id, asked).await;
        joined.map_err(|error| error.to_string())
    }

    async fn waits(&self, at: usize) -> EventSubscriptionId {
        let joined = self.asks(self.asked(at, json!({}))).await;
        joined.unwrap().subscription
    }

    async fn polls(&self, id: EventSubscriptionId) -> Next {
        polls(&self.gateway, id).await
    }

    fn shows(&self, at: usize, waits: Vec<Wait>) {
        let mut its = summary(ProfileId::made_at(1));
        its.waits = waits;
        let report = Report::Thread {
            thread: self.threads[at],
            target: self.projects[at].into(),
            summary: its.into(),
        };
        self.worker.reports(&self.gateway, report);
    }

    async fn waits_and_shows(&self, at: usize) -> (EventSubscriptionId, Wait) {
        let asked = self.asked(at, json!({}));
        let (id, until_ms) = (asked.wait, asked.until_ms);
        let joined = self.asks(asked).await.unwrap();
        let wait = Wait {
            id,
            what: Awaited::Event {
                connector: joined.connector,
                event: joined.event,
                subscription: joined.subscription,
            },
            text: "ticket.created from Tracker".into(),
            until_ms,
            has_deadline: false,
            is_automatic: false,
            auto_track: Default::default(),
        };
        self.shows(at, vec![wait.clone()]);
        (joined.subscription, wait)
    }

    fn says_hello(&self, gateway: &Gateway, waits: Vec<Wait>) {
        let mut first = summary(ProfileId::made_at(1));
        first.waits = waits;
        let second = summary(ProfileId::made_at(1));
        let threads = [
            (self.threads[0], (self.projects[0], first)),
            (self.threads[1], (self.projects[1], second)),
        ];
        let info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        self.worker.reports(gateway, hello(info, threads));
    }

    async fn is_sent(&mut self) -> (u64, EventHappened) {
        loop {
            let order = self.worker.next_order().await;
            if let GatewayRequest::Thread(its) = order.what
                && let ThreadRequest::EventHappened(its) = its.command
            {
                return (order.id, its);
            }
        }
    }

    fn outcome(&self, at: usize) -> EventOutcome {
        outcome(&self.gateway, self.threads[at])
    }

    fn cursors(&self) -> Vec<Option<String>> {
        let all = self.server.polls().into_iter();
        all.map(|its| its.cursor).collect()
    }
}

fn change(gateway: &Gateway, change: impl FnOnce(&mut Book)) {
    let saved = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            events::edit(step, change)
        })
    });
    saved.unwrap();
}

fn book(gateway: &Gateway) -> Book {
    gateway.with(|core| events::of(&core.view()).clone())
}

async fn polls(gateway: &Gateway, id: EventSubscriptionId) -> Next {
    change(gateway, |book| {
        let its = book.subscriptions.get_mut(&id);
        its.unwrap().progress.next_ms = 0;
    });
    poll(gateway.clone(), id).await.unwrap()
}

fn outcome(gateway: &Gateway, thread: ThreadId) -> EventOutcome {
    let all = book(gateway).listeners.into_iter();
    let mut its = all.filter(|((_, its), _)| *its == thread);
    its.next().unwrap().1.outcome
}

fn heard(outcome: &EventOutcome) -> Vec<&str> {
    outcome.events.iter().map(|its| its.id.as_str()).collect()
}

#[tokio::test]
async fn each_thread_has_its_own_subscription_to_the_same_event() {
    let office = Office::new().await;
    let first = office.asked(0, json!({"project": "web", "n": 1.0}));
    let again = office.asked(0, json!({"n": 1, "project": "web"}));
    let second = office.asked(1, json!({"n": 1, "project": "web"}));
    let first = office.asks(first).await.unwrap();
    assert_eq!(first.connector, "Tracker");
    let again = office.asks(again).await.unwrap();
    assert_eq!(first.subscription, again.subscription);
    let second = office.asks(second).await.unwrap();
    assert_ne!(first.subscription, second.subscription);
    let polls = office.server.polls();
    let baggage: Vec<_> = polls
        .iter()
        .map(|its| its.baggage.clone().unwrap())
        .collect();
    assert_eq!(baggage.len(), 2);
    assert!(
        baggage
            .iter()
            .all(|its| its.starts_with("gen_ai.conversation.id="))
    );
    assert_ne!(baggage[0], baggage[1]);
    office.server.fire(CREATED, json!({"project": "web"}));
    office.polls(second.subscription).await;
    assert_eq!(heard(&office.outcome(1)), ["e1"]);
    assert!(office.outcome(0).is_empty());
}

#[tokio::test]
async fn asking_twice_for_the_same_wait_changes_nothing() {
    let office = Office::new().await;
    let asked = office.asked(0, json!({}));
    let first = office.asks(asked.clone()).await.unwrap();
    let before = book(&office.gateway);
    assert_eq!(office.asks(asked).await.unwrap(), first);
    assert_eq!(book(&office.gateway), before);
}

#[tokio::test]
async fn what_cant_be_received_is_said_at_once_and_leaves_nothing() {
    let office = Office::new().await;
    let refused = async |change: fn(&mut SubscribeToEvent)| {
        let mut asked = office.asked(0, json!({}));
        change(&mut asked);
        office.asks(asked).await.unwrap_err()
    };
    office.server.set(|its| {
        let mut pushed = polled_event("ticket.closed");
        pushed["delivery"] = json!(["webhook"]);
        its.events.push(pushed);
    });
    let why = refused(|asked| asked.connector = "Shop".into()).await;
    assert!(why.contains("no connector called Shop"), "{why}");
    let why = refused(|asked| asked.event = "ticket.lost".into()).await;
    assert!(why.contains("no event called ticket.lost"), "{why}");
    let why = refused(|asked| asked.event = "ticket.closed".into()).await;
    assert!(why.contains("webhook relay extension"), "{why}");
    office.server.set(|its| {
        let mut pushed = polled_event("ticket.moved");
        pushed["delivery"] = json!(["push"]);
        its.events.push(pushed);
    });
    let listed = connectors::list_events_again(&office.gateway, connector().into());
    listed.await.unwrap();
    let why = refused(|asked| asked.event = "ticket.moved".into()).await;
    assert!(why.contains("delivery method that meh supports"), "{why}");
    let why = refused(|asked| asked.arguments = json!([1])).await;
    assert!(why.contains("object"), "{why}");
    let why = refused(|asked| asked.arguments = json!({"a": "b".repeat(9000)})).await;
    assert!(why.contains("8 KB"), "{why}");
    let forbidden = PollFailure::rpc(-32024);
    office.server.set(|its| its.fails_polls = Some(forbidden));
    refused(|_| ()).await;
    assert_eq!(book(&office.gateway), Book::default());
}

#[tokio::test]
async fn only_events_that_can_be_received_are_listed() {
    let office = Office::new().await;
    office.server.set(|its| {
        let mut pushed = polled_event("ticket.closed");
        pushed["delivery"] = json!(["webhook"]);
        its.events.push(pushed);
    });
    let list = async || {
        let listed = list(&office.gateway, office.worker.id, office.threads[0]).await;
        listed.unwrap()
    };
    let names: Vec<_> = list().await.into_iter().map(|its| its.name).collect();
    assert_eq!(names, [CREATED]);
    office.is_used_in(LegacyScope::Group("Work".to_owned()));
    assert_eq!(list().await, []);
    assert_eq!(office.server.times_listed(), 1, "it kept them");
}

#[tokio::test]
async fn a_restart_neither_loses_nor_repeats_an_event() {
    let office = Office::new().await;
    let id = office.waits(0).await;
    office.server.fire(CREATED, json!({"n": 1}));
    office.polls(id).await;
    let again = office.bench.opened_again();
    assert_eq!(heard(&outcome(&again, office.threads[0])), ["e1"]);
    assert_eq!(book(&again), book(&office.gateway));
}

#[tokio::test]
async fn what_happens_while_the_gateway_is_off_comes_when_its_back() {
    let office = Office::new().await;
    let id = office.waits(0).await;
    office.server.fire(CREATED, json!({"n": 1}));
    office.server.fire(CREATED, json!({"n": 2}));
    let again = office.bench.opened_again();
    polls(&again, id).await;
    let its = outcome(&again, office.threads[0]);
    assert_eq!((heard(&its), its.missed_since_ms), (vec!["e1", "e2"], None));
    polls(&again, id).await;
    assert_eq!(heard(&outcome(&again, office.threads[0])), ["e1", "e2"]);
}

#[tokio::test]
async fn a_restarted_gateway_polls_by_itself() {
    let office = Office::new().await;
    let id = office.waits(0).await;
    change(&office.gateway, |book| {
        let its = book.subscriptions.get_mut(&id);
        its.unwrap().progress.next_ms = 0;
    });
    office.server.fire(CREATED, json!({}));
    let again = office.bench.opened_again();
    drop(tokio::spawn(again.clone().works()));
    let its = async || outcome(&again, office.threads[0]);
    meh_testing::until(its, |its| heard(its) == ["e1"]).await;
}

#[tokio::test]
async fn an_answer_thats_not_saved_is_asked_for_again() {
    let office = Office::new().await;
    let id = office.waits(0).await;
    office.server.fire(CREATED, json!({}));
    change(&office.gateway, |book| {
        let its = book.subscriptions.get_mut(&id);
        its.unwrap().progress.next_ms = 0;
    });
    let database = office.bench.refuse("INSERT ON event_subscriptions");
    assert!(poll(office.gateway.clone(), id).await.is_err());
    assert_eq!(office.outcome(0), EventOutcome::default());
    allow(&database);
    office.polls(id).await;
    assert_eq!(heard(&office.outcome(0)), ["e1"]);
}

#[tokio::test]
async fn another_key_starts_from_now_and_says_so() {
    let office = Office::new().await;
    let id = office.waits(0).await;
    office.polls(id).await;
    office.has_key("two");
    office.polls(id).await;
    assert_eq!(office.cursors(), [None, Some("0".into()), None]);
    assert!(office.outcome(0).missed_since_ms.is_some());
}

#[tokio::test]
async fn trouble_that_passes_keeps_the_cursor() {
    for failure in [
        PollFailure::http(401),
        PollFailure::http(503),
        PollFailure {
            retry_after: Some(90),
            ..PollFailure::http(429)
        },
        PollFailure::rpc(-32603),
        PollFailure::rpc(-32025),
    ] {
        let office = Office::new().await;
        let id = office.waits(0).await;
        office.server.fire(CREATED, json!({}));
        let asked_s = failure.retry_after.unwrap_or(30);
        let said = format!("{failure:?}");
        office.server.set(|its| its.fails_polls = Some(failure));
        let before_ms = crate::now_ms();
        let Next::At(next_ms) = office.polls(id).await else {
            panic!("it tries again");
        };
        assert!(next_ms >= before_ms + asked_s * 1000, "{said}");
        assert_eq!(office.outcome(0), EventOutcome::default(), "{said}");
        office.server.set(|its| its.fails_polls = None);
        let again = office.bench.opened_again();
        polls(&again, id).await;
        let its = outcome(&again, office.threads[0]);
        assert_eq!((heard(&its), its.missed_since_ms), (vec!["e1"], None));
    }
}

#[tokio::test]
async fn a_busy_connector_rests_for_all_of_its_events() {
    let office = Office::new().await;
    let id = office.waits(0).await;
    let other = office
        .asks(office.asked(0, json!({"project": "api"})))
        .await;
    let other = other.unwrap().subscription;
    let busy = PollFailure {
        retry_after: Some(90),
        ..PollFailure::http(429)
    };
    office.server.set(|its| its.fails_polls = Some(busy));
    office.polls(id).await;
    let before = office.server.polls().len();
    office.polls(other).await;
    assert_eq!(office.server.polls().len(), before);
}

#[tokio::test]
async fn a_wait_ends_when_its_event_cant_come_any_more() {
    let ended = async |change: fn(&Office)| {
        let office = Office::new().await;
        let id = office.waits(0).await;
        change(&office);
        office.polls(id).await;
        office.outcome(0).ended.unwrap()
    };
    let why = ended(|office| {
        let forbidden = PollFailure::rpc(-32024);
        office.server.set(|its| its.fails_polls = Some(forbidden));
    });
    assert!(why.await.contains("doesn't let this account"));
    let why = ended(|office| office.server.set(|its| its.events.clear()));
    assert!(why.await.contains("doesn't offer"));
    let why = ended(|office| {
        let changed = PollFailure::rpc(-32026);
        office.server.set(|its| its.fails_polls = Some(changed));
    });
    assert!(why.await.contains("changed that event"));
    let why = ended(|office| {
        let removed = |state: &mut State| drop(state.connectors.remove(&connector()));
        office.bench.edits(removed).unwrap();
    });
    assert!(why.await.contains("can't use that connector"));
}

#[tokio::test]
async fn a_wait_ends_when_what_it_watches_stays_gone_though_the_event_is_listed() {
    let office = Office::new().await;
    let id = office.waits(0).await;
    let is_gone = |is_gone: bool| {
        let failure = is_gone.then(|| PollFailure {
            status: 200,
            ..PollFailure::rpc(-32023)
        });
        office.server.set(|its| its.fails_polls = failure);
    };
    is_gone(true);
    office.polls(id).await;
    assert_eq!(office.outcome(0), EventOutcome::default());
    is_gone(false);
    office.polls(id).await;
    is_gone(true);
    office.polls(id).await;
    assert_eq!(office.outcome(0), EventOutcome::default(), "it was back");
    office.polls(id).await;
    let why = office.outcome(0).ended.unwrap();
    assert!(why.ends_with("watch: refused with -32023"), "{why}");
}

#[tokio::test]
async fn a_cursor_the_server_doesnt_know_is_dropped_and_told() {
    let office = Office::new().await;
    let id = office.waits(0).await;
    office.server.set(|its| its.refuses_cursors = true);
    office.server.fire(CREATED, json!({}));
    office.polls(id).await;
    assert_eq!(office.cursors(), [None, Some("0".into()), None]);
    let its = office.outcome(0);
    assert!(its.missed_since_ms.is_some() && its.ended.is_none());
}

#[tokio::test]
async fn only_who_may_still_use_the_connector_gets_its_events() {
    let office = Office::new().await;
    let id = office.waits(0).await;
    let other = office.waits(1).await;
    office.is_used_in(LegacyScope::Project(office.projects[1]));
    office.server.fire(CREATED, json!({}));
    office.polls(id).await;
    office.polls(other).await;
    assert!(office.outcome(0).ended.is_some() && office.outcome(0).events.is_empty());
    assert_eq!(heard(&office.outcome(1)), ["e1"]);
}

#[tokio::test]
async fn a_thread_gets_a_page_and_the_rest_when_it_waits_again() {
    let office = Office::new().await;
    let id = office.waits(0).await;
    office.server.set(|its| its.poll_page = 2);
    for n in 0..3 {
        office.server.fire(CREATED, json!({"n": n}));
    }
    office.polls(id).await;
    assert_eq!(heard(&office.outcome(0)), ["e1", "e2"]);
    change(&office.gateway, |book| {
        for its in book.listeners.values_mut() {
            (its.waits, its.outcome) = (vec![], EventOutcome::default());
        }
    });
    assert_eq!(office.waits(0).await, id);
    office.polls(id).await;
    assert_eq!(heard(&office.outcome(0)), ["e3"]);
}

#[tokio::test]
async fn a_deleted_thread_leaves_no_subscription() {
    let office = Office::new().await;
    office.waits(0).await;
    let thread = office.threads[0];
    office
        .worker
        .reports(&office.gateway, Report::ThreadGone { thread });
    assert_eq!(book(&office.gateway), Book::default());
    assert_eq!(book(&office.bench.opened_again()), Book::default());
}

fn receipt(sent: &EventHappened) -> EventReceipt {
    EventReceipt {
        is_over: true,
        taken: Some(sent.outcome.taken()),
    }
}

#[tokio::test]
async fn an_event_is_sent_to_the_thread_that_waits_until_it_has_it() {
    let mut office = Office::new().await;
    drop(tokio::spawn(office.gateway.clone().works()));
    office.says_hello(&office.gateway, vec![]);
    let (id, wait) = office.waits_and_shows(0).await;
    office.server.fire(CREATED, json!({}));
    office.polls(id).await;
    let (_, sent) = office.is_sent().await;
    assert_eq!((sent.wait, heard(&sent.outcome)), (wait.id, vec!["e1"]));
    office.gateway.unlink(office.worker.id, office.worker.link);
    office.worker.comes_back(&office.gateway);
    office.says_hello(&office.gateway, vec![]);
    let (order, again) = office.is_sent().await;
    assert_eq!(again, sent, "nobody said that the thread has it");
    office
        .worker
        .answers(&office.gateway, order, &receipt(&again));
    let its = async || office.outcome(0);
    meh_testing::until(its, EventOutcome::is_empty).await;
    office.shows(0, vec![]);
    let was_asked = |what: &GatewayRequest| {
        matches!(what, GatewayRequest::Thread(its)
            if matches!(its.command, ThreadRequest::EventHappened(_)))
    };
    meh_testing::comes_to_rest().await;
    assert!(office.worker.wasnt_asked(was_asked));
}

#[tokio::test]
async fn an_event_that_came_before_a_restart_is_sent_after_it() {
    let mut office = Office::new().await;
    let (id, wait) = office.waits_and_shows(0).await;
    office.server.fire(CREATED, json!({}));
    office.polls(id).await;
    let again = office.bench.opened_again();
    drop(tokio::spawn(again.clone().works()));
    office.worker.comes_back(&again);
    office.says_hello(&again, vec![wait.clone()]);
    let (_, sent) = office.is_sent().await;
    assert_eq!((sent.wait, heard(&sent.outcome)), (wait.id, vec!["e1"]));
}

#[tokio::test]
async fn an_older_device_keeps_its_wait_and_the_gateway_the_event() {
    let mut office = Office::new().await;
    drop(tokio::spawn(office.gateway.clone().works()));
    office.says_hello(&office.gateway, vec![]);
    let (id, _) = office.waits_and_shows(0).await;
    office.server.fire(CREATED, json!({}));
    office.polls(id).await;
    let (order, _) = office.is_sent().await;
    let why = RpcError::new(RpcErrorKind::TooOld, "what?");
    office.worker.refuses(&office.gateway, order, why);
    meh_testing::comes_to_rest().await;
    assert_eq!(heard(&office.outcome(0)), ["e1"]);
}

#[tokio::test]
async fn a_wait_the_gateway_knows_nothing_of_ends() {
    let mut office = Office::new().await;
    drop(tokio::spawn(office.gateway.clone().works()));
    let (_, wait) = office.waits_and_shows(0).await;
    let thread = office.threads[0];
    change(&office.gateway, |book| book.forget_thread(thread));
    office.says_hello(&office.gateway, vec![wait.clone()]);
    let (_, sent) = office.is_sent().await;
    assert_eq!(sent.wait, wait.id);
    assert!(sent.outcome.ended.unwrap().contains("lost track"));
}

#[tokio::test]
async fn a_wait_its_device_never_saved_is_looked_for_while_it_stays_online() {
    let office = Office::new().await;
    office.says_hello(&office.gateway, vec![]);
    let thread = office.threads[0];
    let key = JobKey::new(JobKind::EventDeliveries, thread.to_string());
    let before_ms = crate::now_ms();
    office.waits(0).await;
    let begun = office.gateway.with(|core| {
        let now_ms = crate::now_ms();
        core.view().work(|work| work.begin(&office.gateway, now_ms))
    });
    assert!(begun.iter().any(|its| its.key == key));
    let next = delivery::deliver(office.gateway.clone(), thread).await;
    let Next::At(at_ms) = next.unwrap() else {
        panic!("it looks again");
    };
    assert!(at_ms >= before_ms + 2 * 60 * 1000);
}

#[tokio::test]
async fn a_busy_connector_isnt_asked_for_another_event() {
    let office = Office::new().await;
    let busy = PollFailure {
        retry_after: Some(90),
        ..PollFailure::http(429)
    };
    office.server.set(|its| its.fails_polls = Some(busy));
    for arguments in [json!({}), json!({"project": "api"})] {
        let why = office.asks(office.asked(0, arguments)).await.unwrap_err();
        assert!(why.contains("less often"), "{why}");
    }
    assert_eq!(office.server.polls().len(), 1);
    assert_eq!(book(&office.gateway), Book::default());
}
