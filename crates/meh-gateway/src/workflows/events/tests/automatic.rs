use super::*;
use meh_link::api::{There, thread_rpc::EventsArrived};
use meh_proto::{
    event::Archived,
    extension::{ExtensionId, InstalledExtension},
};
use std::collections::BTreeSet;

const TICKETS: &str = "tickets";

fn extension(thread_events: Value) -> InstalledExtension {
    let manifest = json!({
        "name": TICKETS,
        "description": "Passes on tickets.",
        "extensions": {"tools.meh": {
            "api": 23, "name": "Tickets", "thread_events": thread_events,
        }},
    });
    let service = json!({"name": TICKETS, "url": "https://tickets.acme.dev/mcp"});
    let kept = json!({"manifest": manifest.to_string(), "service": service});
    serde_json::from_value(kept).unwrap()
}

fn declared() -> Value {
    json!([{
        "event": CREATED,
        "arguments": {"repository": "{repository}", "branch": "{branch}"},
    }])
}

fn automatic(gateway: &Gateway) -> BTreeSet<(ThreadId, String)> {
    let book = book(gateway);
    let all = book.listeners.iter().filter(|(_, its)| its.is_automatic);
    all.map(|((id, thread), _)| {
        let its = &book.subscriptions[id];
        assert_eq!(its.thread, Some(*thread));
        (*thread, its.arguments["branch"].to_string())
    })
    .collect()
}

impl Office {
    async fn with_thread_events(thread_events: Value) -> Self {
        let office = Self::new().await;
        for project in office.projects {
            let remote = Some("https://github.com/acme/web".to_owned());
            office
                .gateway
                .set(Adds::Remote {
                    id: project,
                    remote,
                })
                .unwrap();
        }
        let kept = extension(thread_events);
        let installs = |state: &mut State| {
            state.extensions.insert(TICKETS.to_owned(), kept);
        };
        office.bench.edits(installs).unwrap();
        office.says_hello(&office.gateway, vec![]);
        for at in [0, 1] {
            office.is_on_branch(at, "fix");
        }
        drop(tokio::spawn(office.gateway.clone().works()));
        office
    }

    async fn listening() -> Self {
        let office = Self::with_thread_events(declared()).await;
        office.listens([(0, "fix"), (1, "fix")]).await;
        office
    }

    fn is_on_branch(&self, at: usize, branch: &str) {
        let there = There {
            branch: Some(branch.to_owned()),
            ..There::default()
        };
        let thread = self.threads[at];
        self.worker
            .reports(&self.gateway, Report::There { thread, there });
    }

    async fn listens(&self, expected: impl IntoIterator<Item = (usize, &str)>) {
        let expected = expected.into_iter();
        let expected: BTreeSet<_> = expected
            .map(|(at, branch)| (self.threads[at], json!(branch).to_string()))
            .collect();
        meh_testing::until(async || automatic(&self.gateway), |its| *its == expected).await;
    }

    fn subscription(&self, at: usize) -> EventSubscriptionId {
        let book = book(&self.gateway);
        let mut all = book.listeners.keys();
        all.find(|(_, its)| *its == self.threads[at]).unwrap().0
    }

    fn reports(&self, at: usize, change: impl FnOnce(&mut meh_proto::thread::Summary)) {
        let mut its = summary(ProfileId::made_at(1));
        change(&mut its);
        let report = Report::Thread {
            thread: self.threads[at],
            target: self.projects[at].into(),
            summary: its.into(),
        };
        self.worker.reports(&self.gateway, report);
    }

    async fn arrives(&mut self) -> (u64, ThreadId, EventsArrived) {
        loop {
            let order = self.worker.next_order().await;
            if let GatewayRequest::Thread(its) = order.what
                && let ThreadRequest::EventsArrived(arrived) = its.command
            {
                return (order.id, its.thread, arrived);
            }
        }
    }

    fn baggage_of(&self, polls: &[meh_testing::ReceivedPoll]) -> BTreeSet<String> {
        let all = polls.iter().filter_map(|its| its.baggage.clone());
        all.collect()
    }
}

#[tokio::test]
async fn open_threads_listen_by_themselves_until_theyre_archived_or_gone() {
    let office = Office::listening().await;
    let id = office.subscription(0);
    let arguments = &book(&office.gateway).subscriptions[&id].arguments;
    assert_eq!(
        *arguments,
        json!({"branch": "fix", "repository": "acme/web"})
    );
    office.is_on_branch(0, "other");
    assert_eq!(automatic(&office.gateway).len(), 2);
    office.listens([(0, "other"), (1, "fix")]).await;
    office.reports(0, |its| its.archived = Some(Archived::ByHand));
    assert_eq!(automatic(&office.gateway).len(), 1, "it ended at once");
    let thread = office.threads[1];
    office
        .worker
        .reports(&office.gateway, Report::ThreadGone { thread });
    assert_eq!(book(&office.gateway), Book::default());
}

#[tokio::test]
async fn a_restored_thread_listens_again() {
    let office = Office::listening().await;
    office.reports(0, |its| its.archived = Some(Archived::ByHand));
    office.listens([(1, "fix")]).await;
    office.reports(0, |_| ());
    office.listens([(0, "fix"), (1, "fix")]).await;
}

#[tokio::test]
async fn threads_listen_only_while_the_extension_is_on_and_used_there() {
    let office = Office::listening().await;
    let id: ExtensionId = TICKETS.parse().unwrap();
    let edits = |change: &dyn Fn(&mut State)| office.bench.edits(change).unwrap();
    edits(&|state| {
        state.extensions_off.insert(id.to_string());
    });
    office.listens([]).await;
    edits(&|state| {
        state.extensions_off.remove(id.as_str());
    });
    office.listens([(0, "fix"), (1, "fix")]).await;
    edits(&|state| {
        state.extensions.remove(id.as_str());
    });
    office.listens([]).await;
    assert_eq!(book(&office.gateway), Book::default());
}

#[tokio::test]
async fn an_extensions_event_is_listed_once_beside_a_connectors() {
    let office = Office::with_thread_events(json!([])).await;
    let listed = list(&office.gateway, office.worker.id, office.threads[0]).await;
    let listed = listed.unwrap().into_iter();
    let listed: Vec<_> = listed.map(|its| (its.whose, its.name)).collect();
    let extension: ExtensionId = TICKETS.parse().unwrap();
    assert_eq!(
        listed,
        [
            (connector().into(), CREATED.to_owned()),
            (extension.into(), CREATED.to_owned()),
        ]
    );
}

#[tokio::test]
async fn an_event_that_needs_what_a_thread_lacks_is_left_out() {
    let events = json!([
        {"event": "ticket.closed", "arguments": {"repository": "{repository}"}},
        declared()[0],
    ]);
    let office = Office::with_thread_events(events).await;
    for project in office.projects {
        let (id, remote) = (project, None);
        office.gateway.set(Adds::Remote { id, remote }).unwrap();
    }
    office.listens([]).await;
}

#[tokio::test]
async fn subthreads_on_one_branch_never_share_a_subscription_or_an_event() {
    let mut office = Office::with_thread_events(declared()).await;
    let parent = ThreadId::made_at(9);
    for at in [0, 1] {
        office.reports(at, |its| its.parent = Some(parent));
    }
    office.listens([(0, "fix"), (1, "fix")]).await;
    let (one, other) = (office.subscription(0), office.subscription(1));
    assert_ne!(one, other);
    office.polls(one).await;
    office.polls(other).await;
    let polls = office.server.polls();
    let all = office.baggage_of(&polls);
    assert_eq!(all.len(), 2, "{all:?}");
    let parents: BTreeSet<_> = all
        .iter()
        .map(|its| its.split_once("gen_ai.conversation.parent_id=").unwrap().1)
        .collect();
    assert_eq!(parents.len(), 1, "{all:?}");
    office.server.fire(CREATED, json!({"n": 1}));
    office.polls(one).await;
    let (_, thread, arrived) = office.arrives().await;
    assert_eq!((thread, arrived.subscription), (office.threads[0], one));
    assert_eq!(
        (arrived.connector.as_str(), heard(&arrived.outcome)),
        ("Tickets", vec!["e1"])
    );
    let book = book(&office.gateway);
    let second = &book.listeners[&(other, office.threads[1])];
    assert!(second.outcome.is_empty());
}

#[tokio::test]
async fn an_arrived_event_is_sent_until_its_taken_and_then_listening_goes_on() {
    let mut office = Office::listening().await;
    let id = office.subscription(0);
    office.polls(id).await;
    office.server.fire(CREATED, json!({"n": 1}));
    office.polls(id).await;
    let (order, _, arrived) = office.arrives().await;
    assert!(!book(&office.gateway).is_active(id, crate::now_ms()));
    let receipt = EventReceipt {
        is_over: true,
        taken: Some(arrived.outcome.taken()),
    };
    office.worker.answers(&office.gateway, order, &receipt);
    let is_active = async || book(&office.gateway).is_active(id, crate::now_ms());
    meh_testing::until(is_active, |its| *its).await;
    office.polls(id).await;
    assert!(office.outcome(0).is_empty(), "it came once");
}

#[tokio::test]
async fn a_server_that_doesnt_know_the_thread_yet_is_asked_again() {
    let office = Office::listening().await;
    let id = office.subscription(0);
    let unknown = PollFailure::rpc(-32023);
    office.server.set(|its| its.fails_polls = Some(unknown));
    for _ in 0..8 {
        let now_ms = crate::now_ms();
        let Next::At(at_ms) = office.polls(id).await else {
            panic!("it gave up");
        };
        assert!(at_ms >= now_ms + 30_000 && at_ms <= now_ms + 11 * 60_000);
        assert!(office.outcome(0).ended.is_none());
    }
    office.server.set(|its| its.fails_polls = None);
    office.polls(id).await;
    office.server.fire(CREATED, json!({}));
    office.polls(id).await;
    assert_eq!(heard(&office.outcome(0)), ["e1"]);
}

#[tokio::test]
async fn a_server_that_refuses_an_event_is_asked_much_less_often() {
    let office = Office::listening().await;
    let id = office.subscription(0);
    let forbidden = PollFailure::rpc(-32024);
    office.server.set(|its| its.fails_polls = Some(forbidden));
    let now_ms = crate::now_ms();
    let next = office.polls(id).await;
    assert!(
        matches!(next, Next::At(at) if at >= now_ms + 60 * 60_000),
        "{next:?}"
    );
    assert_eq!(automatic(&office.gateway).len(), 2);
}

#[tokio::test]
async fn a_wait_for_an_event_thats_refused_is_told_so_at_once() {
    let office = Office::with_thread_events(json!([{"event": CREATED}])).await;
    let listens = async || automatic_count(&office.gateway);
    meh_testing::until(listens, |its| *its == 2).await;
    office
        .server
        .set(|its| its.fails_polls = Some(PollFailure::rpc(-32024)));
    office.polls(office.subscription(0)).await;
    let mut asked = office.asked(0, json!({}));
    asked.connector = "tickets".into();
    let polls = office.server.polls().len();
    office.asks(asked.clone()).await.unwrap_err();
    assert!(office.server.polls().len() > polls);
    office.server.set(|its| its.fails_polls = None);
    let joined = office.asks(asked).await.unwrap();
    assert_eq!(joined.subscription, office.subscription(0));
}

fn automatic_count(gateway: &Gateway) -> usize {
    let book = book(gateway);
    book.listeners
        .values()
        .filter(|its| its.is_automatic)
        .count()
}

#[tokio::test]
async fn an_extension_thats_turned_off_takes_back_what_a_thread_was_sent() {
    let mut office = Office::listening().await;
    let id = office.subscription(0);
    office.polls(id).await;
    office.server.fire(CREATED, json!({"n": 1}));
    office.polls(id).await;
    let (order, _, arrived) = office.arrives().await;
    let receipt = EventReceipt {
        is_over: true,
        taken: Some(arrived.outcome.taken()),
    };
    office.worker.answers(&office.gateway, order, &receipt);
    let off = |state: &mut State| {
        state.extensions_off.insert(TICKETS.to_owned());
    };
    office.bench.edits(off).unwrap();
    office.listens([]).await;
    let on = |state: &mut State| {
        state.extensions_off.remove(TICKETS);
    };
    office.bench.edits(on).unwrap();
    office.listens([(0, "fix"), (1, "fix")]).await;
    let (order, thread, arrived) = office.arrives().await;
    assert_eq!((thread, arrived.subscription), (office.threads[0], id));
    assert!(arrived.outcome.says_only_that_it_ended());
    let receipt = EventReceipt {
        is_over: true,
        taken: Some(arrived.outcome.taken()),
    };
    office.worker.answers(&office.gateway, order, &receipt);
    let is_over = async || {
        let its = &book(&office.gateway).listeners[&(id, thread)];
        its.is_automatic && !its.is_withdrawn
    };
    meh_testing::until(is_over, |its| *its).await;
}

#[tokio::test]
async fn a_poll_never_goes_out_for_a_project_that_left_the_extension() {
    let office = Office::listening().await;
    let id = office.subscription(0);
    office.polls(id).await;
    let polls = office.server.polls().len();
    let gateway = &office.gateway;
    let off = |state: &mut State| {
        state.extensions_off.insert(TICKETS.to_owned());
    };
    office.bench.edits(off).unwrap();
    poll(gateway.clone(), id).await.unwrap();
    assert_eq!(office.server.polls().len(), polls);
    assert_eq!(automatic_count(gateway), 0);
}

#[tokio::test]
async fn a_promoted_run_listens_from_then_on() {
    let office = Office::with_thread_events(json!([])).await;
    let thread = office.threads[0];
    let gateway = &office.gateway;
    let run = meh_link::api::ListedAutomation {
        id: meh_proto::id::AutomationId::made_at(1),
        run: meh_proto::id::AutomationRunId::made_at(1),
        owner: office.projects[0].into(),
        promoted: false,
    };
    gateway.with(|core| {
        let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            crate::components::threads::set_automation(step, thread, run)
        });
        saved.unwrap();
    });
    let kept = extension(declared());
    let installs = |state: &mut State| {
        state.extensions.insert(TICKETS.to_owned(), kept);
    };
    office.bench.edits(installs).unwrap();
    office.listens([(1, "fix")]).await;
    gateway
        .with(|core| {
            let by = office.worker.id;
            crate::workflows::threads::reparent::promote_automation_if_needed(
                core, by, thread, false,
            )
        })
        .unwrap();
    assert_eq!(automatic(gateway).len(), 2);
}

#[tokio::test]
async fn a_wait_its_device_never_saved_leaves_its_event_to_the_thread() {
    let mut office = Office::with_thread_events(json!([{"event": CREATED}])).await;
    let listens = async || automatic_count(&office.gateway);
    meh_testing::until(listens, |its| *its == 2).await;
    let (id, thread) = (office.subscription(0), office.threads[0]);
    office.polls(id).await;
    let mut asked = office.asked(0, json!({}));
    asked.connector = "tickets".into();
    office.asks(asked).await.unwrap();
    office.server.fire(CREATED, json!({}));
    office.polls(id).await;
    let long_ago = crate::now_ms() - 60 * 60 * 1000;
    change(&office.gateway, |book| {
        let listener = book.listeners.get_mut(&(id, thread)).unwrap();
        listener.waits[0].asked_ms = long_ago;
    });
    office.gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<events::State>()
            .come_online(office.worker.id, long_ago);
    });
    let gateway = office.gateway.clone();
    drop(tokio::spawn(delivery::deliver(gateway, thread)));
    let (_, to, arrived) = office.arrives().await;
    assert_eq!((to, heard(&arrived.outcome)), (thread, vec!["e1"]));
}
